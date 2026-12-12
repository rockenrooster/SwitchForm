//! The app: windows, the message loop, the tray, hotkeys and switching.
//!
//! Everything runs on one thread. The state lives in a thread-local and each window procedure borrows it
//! briefly; anything that runs a modal loop (menus) or ends the app runs after the borrow ends (`After`).
//! A message that arrives while the state is borrowed (sent by our own ShowWindow and the like) is left to
//! the default handling. Every window procedure catches panics, logs them and carries on.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{CreateMutexW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CS_DBLCLKS, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW, GetCursorPos, GetMessageW,
    GetSystemMetrics, GetWindowThreadProcessId, HICON, HMENU, IDC_ARROW, IMAGE_ICON,
    KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadImageW, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SM_CXSMICON, SM_MENUDROPALIGNMENT,
    SetForegroundWindow, SetMenuDefaultItem, SetTimer, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage,
    WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_DEVICECHANGE, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_DWMCOLORIZATIONCOLORCHANGED, WM_HOTKEY, WM_MBUTTONUP, WM_NULL, WM_POWERBROADCAST, WM_SETTINGCHANGE,
    WM_ENDSESSION, WM_QUERYENDSESSION, WM_THEMECHANGED, WM_TIMER, WM_USER, WNDCLASSEXW, WNDPROC, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::audio::{Audio, Device, Flow, Snapshot};
use crate::config::{Action, DeviceRef, Settings};
use crate::flyout::{Flyout, Page};
use crate::gfx::Renderer;
use crate::osd::{Note, Osd};
use crate::theme::Theme;
use crate::tray::Tray;
use crate::update::{self, UpdateService};
use crate::{flyout, gfx, osd, tray, win};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_DEVICES: u32 = WM_APP + 2;
pub const WM_APP_SHOW: u32 = WM_APP + 3;
pub const WM_APP_QUIT: u32 = WM_APP + 4;
/// The updater's state changed (posted from its threads).
pub const WM_APP_UPDATE: u32 = WM_APP + 5;

const T_REFRESH: usize = 1;
const T_HOTKEY_RETRY: usize = 2;
const T_TRAY_RETRY: usize = 3;
const T_GFX_IDLE: usize = 4;
pub const T_OSD_HIDE: usize = 5;
pub const T_OSD_GONE: usize = 6;
pub const T_POLL: usize = 7;
const T_AUDIO_RETRY: usize = 8;
pub const T_UPDATE_CHECK: usize = 9;

/// The first update check waits until start-up (and sign-in) has settled; then one every 12 hours.
pub const UPDATE_FIRST_MS: u32 = 60_000;
pub const UPDATE_EVERY_MS: u32 = 12 * 60 * 60 * 1000;

const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

const MAIN_CLASS: PCWSTR = w!("SwitchForm.Main");

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app state, or returns None while it is borrowed further up the stack or gone.
pub fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|c| {
        let mut g = c.try_borrow_mut().ok()?;
        g.as_mut().map(f)
    })
}

/// Work done after the app state is no longer borrowed.
pub enum After {
    Nothing,
    TrayMenu(POINT),
    RowMenu(usize, POINT),
    Quit,
}

pub fn run_after(after: Option<After>) {
    match after.unwrap_or(After::Nothing) {
        After::Nothing => {}
        After::TrayMenu(pt) => tray_menu(pt),
        After::RowMenu(i, pt) => flyout::row_menu(i, pt),
        After::Quit => quit(),
    }
}

/// Calls `f`, turning a panic into a log line and the default handling.
pub fn guarded(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    f: impl FnOnce(HWND, u32, WPARAM, LPARAM) -> LRESULT,
) -> LRESULT {
    match catch_unwind(AssertUnwindSafe(|| f(hwnd, msg, wp, lp))) {
        Ok(r) => r,
        // SAFETY: default handling of the message we were given.
        Err(_) => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

pub struct App {
    pub main: HWND,
    pub tray: Tray,
    pub audio: Option<Audio>,
    pub snap: Snapshot,
    pub settings: Settings,
    pub theme: Theme,
    /// Per binding: Windows refused the key (another program holds it).
    pub failed: Vec<bool>,
    registered: usize,
    pub gfx: Option<Renderer>,
    gfx_used: Instant,
    pub fly: Flyout,
    pub osd: Osd,
    tray_key: Option<(char, bool, i32)>,
    pub autostart: bool,
    pub updater: Arc<UpdateService>,
    /// What the last update download ended with: the verified installer, or why it failed.
    update_job: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    /// Why the last download or install failed (shown in Settings until the next try).
    pub update_error: Option<String>,
}

pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quiet = args.iter().any(|a| a == "--autostart");
    let quit_running = args.iter().any(|a| a == "--quit");
    // Started again by the installer after an update: quietly, with a pop-up saying so.
    let updated = args.iter().any(|a| a == "--updated");
    let quiet = quiet || updated;
    if let Some(i) = args.iter().position(|a| a == "--preview-icons") {
        let path = args.get(i + 1).map(std::path::PathBuf::from).unwrap_or_else(|| win::data_dir().join("icons.bmp"));
        return if tray::preview(&path) { 0 } else { 1 };
    }
    if args.iter().any(|a| a == "--self-check") {
        // build.ps1: the built exe can verify a signature (and refuse a tampered one), its version parses, and the
        // key it trusts is a real key.
        let key_ok = update::crypto::pem_to_der(update::PUBLIC_KEY_PEM)
            .and_then(|der| update::crypto::parse_public_key_der(&der))
            .is_some();
        let ok = update::crypto::self_test() && update::Version::parse(crate::VERSION).is_some() && key_ok;
        return if ok { 0 } else { 1 };
    }
    if let Some(i) = args.iter().position(|a| a == "--diag") {
        return diag(args.get(i + 1).map(|s| s.as_str()));
    }

    // SAFETY: plain calls; the mutex handle stays open until the process ends.
    unsafe {
        let _instance_lock = CreateMutexW(None, false, w!("Local\\SwitchForm.Instance"));
        if GetLastError() == ERROR_ALREADY_EXISTS || quit_running {
            if quit_running {
                // `--quit`: ask a running SwitchForm to exit, and wait (up to 5 s) until it has, so a script or the
                // uninstaller can replace or remove its files right after.
                if let Ok(h) = FindWindowW(MAIN_CLASS, PCWSTR::null()) {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
                    let _ = PostMessageW(Some(h), WM_APP_QUIT, WPARAM(0), LPARAM(0));
                    if let Ok(process) = process {
                        WaitForSingleObject(process, 5000);
                        let _ = CloseHandle(process);
                    }
                }
            } else if !quiet {
                if let Ok(h) = FindWindowW(MAIN_CLASS, PCWSTR::null()) {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    let _ = AllowSetForegroundWindow(pid);
                    let _ = PostMessageW(Some(h), WM_APP_SHOW, WPARAM(0), LPARAM(0));
                }
            }
            return 0;
        }
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok();
    }

    // SAFETY: window creation on this (the UI) thread.
    let (main, fly, osd) = unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        register_class(instance, MAIN_CLASS, Some(main_proc));
        register_class(instance, flyout::CLASS, Some(flyout::proc));
        register_class(instance, osd::CLASS, Some(osd::proc));
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let Ok(main) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            MAIN_CLASS,
            w!("SwitchForm"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        ) else {
            win::log("could not create the main window");
            return 1;
        };
        (main, flyout::create(instance), osd::create(instance))
    };

    let app = App::new(main, fly, osd);
    APP.with(|c| *c.borrow_mut() = Some(app));
    with_app(|a| a.start(quiet, updated));

    // SAFETY: the standard message loop.
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    drop(APP.with(|c| c.borrow_mut().take()));
    // SAFETY: balances CoInitializeEx.
    unsafe { CoUninitialize() };
    0
}

unsafe fn register_class(instance: HINSTANCE, name: PCWSTR, proc: WNDPROC) {
    // SAFETY: the class structure is complete; the icon is the exe's own (resource 1).
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: proc,
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: app_icon(32),
            lpszClassName: name,
            ..Default::default()
        };
        RegisterClassExW(&class);
    }
}

/// The exe's icon at `size` pixels (none if the build had no icon).
fn app_icon(size: i32) -> HICON {
    // SAFETY: loads a resource of our own module.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        LoadImageW(Some(instance), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, size, size, LR_DEFAULTCOLOR)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    guarded(hwnd, msg, wp, lp, |hwnd, msg, wp, lp| {
        match msg {
            WM_APP_TRAY => {
                let event = (lp.0 & 0xFFFF) as u32;
                let pt = POINT {
                    x: (wp.0 & 0xFFFF) as u16 as i16 as i32,
                    y: ((wp.0 >> 16) & 0xFFFF) as u16 as i16 as i32,
                };
                run_after(with_app(|a| a.on_tray(event, pt)));
                LRESULT(0)
            }
            WM_APP_DEVICES => {
                with_app(|a| a.schedule_refresh(150));
                LRESULT(0)
            }
            WM_APP_SHOW => {
                with_app(|a| a.show_flyout());
                LRESULT(0)
            }
            WM_APP_QUIT => {
                run_after(Some(After::Quit));
                LRESULT(0)
            }
            WM_APP_UPDATE => {
                run_after(with_app(|a| a.on_update_status()));
                LRESULT(0)
            }
            // Windows is ending the session, or an installer's Restart Manager asks us to close: exit cleanly.
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => {
                if wp.0 != 0 {
                    run_after(Some(After::Quit));
                }
                LRESULT(0)
            }
            WM_HOTKEY => {
                with_app(|a| a.on_hotkey(wp.0 as i32));
                LRESULT(0)
            }
            WM_TIMER => {
                with_app(|a| a.on_timer(wp.0));
                LRESULT(0)
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
                with_app(|a| a.on_theme_change());
                // SAFETY: default handling.
                unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                with_app(|a| a.update_tray(true));
                LRESULT(0)
            }
            WM_DEVICECHANGE => {
                // DBT_DEVNODES_CHANGED: a backup for Core Audio's own notifications.
                if wp.0 == 7 {
                    with_app(|a| a.schedule_refresh(500));
                }
                LRESULT(1)
            }
            WM_POWERBROADCAST => {
                // PBT_APMRESUMEAUTOMATIC: the audio service may have restarted while asleep.
                if wp.0 == 0x12 {
                    with_app(|a| a.on_resume());
                }
                LRESULT(1)
            }
            WM_CLOSE => LRESULT(0),
            WM_DESTROY => {
                // SAFETY: plain call.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            m if m != 0 && m == TASKBAR_CREATED.load(Ordering::Relaxed) => {
                with_app(|a| a.on_taskbar_created());
                LRESULT(0)
            }
            // SAFETY: default handling.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    })
}

impl App {
    fn new(main: HWND, fly: HWND, osd: HWND) -> App {
        let theme = Theme::load();
        win::menu_theme(theme.dark);
        App {
            main,
            tray: Tray::new(main),
            audio: None,
            snap: Snapshot::default(),
            settings: Settings::load(),
            theme,
            failed: Vec::new(),
            registered: 0,
            gfx: None,
            gfx_used: Instant::now(),
            fly: Flyout::new(fly),
            osd: Osd::new(osd),
            tray_key: None,
            autostart: win::autostart(),
            updater: Arc::new(UpdateService::new(update::Version::parse(crate::VERSION).unwrap_or_default())),
            update_job: Arc::new(Mutex::new(None)),
            update_error: None,
        }
    }

    fn start(&mut self, quiet: bool, updated: bool) {
        win::log(&format!("SwitchForm {} started (Windows build {})", crate::VERSION, win::build()));
        if !Settings::exists() {
            self.settings.save();
        }
        win::heal_autostart();
        self.open_audio();
        self.refresh();
        self.register_hotkeys();
        if !self.tray.add() {
            // The taskbar isn't up yet (early at sign-in): keep trying.
            self.timer(T_TRAY_RETRY, 2000);
        }
        self.update_tray(true);
        flyout::apply_frame(self.fly.hwnd, &self.theme);
        flyout::apply_frame(self.osd.hwnd, &self.theme);
        self.timer(T_GFX_IDLE, 15_000);
        let main = self.main.0 as isize;
        self.updater.set_status_callback(move || {
            // SAFETY: PostMessage is safe from any thread; a stale window just fails.
            unsafe {
                let _ = PostMessageW(Some(HWND(main as *mut _)), WM_APP_UPDATE, WPARAM(0), LPARAM(0));
            }
        });
        if let Some(v) = std::env::var("SWITCHFORM_FAKE_UPDATE").ok().and_then(|v| update::Version::parse(&v)) {
            self.updater.pretend_update(v);
        } else if self.settings.check_updates {
            self.timer(T_UPDATE_CHECK, UPDATE_FIRST_MS);
        }
        trim_memory();
        if updated {
            win::log(&format!("updated to {}", crate::VERSION));
            self.osd_show(Note::Info(format!("SwitchForm updated to {}", crate::VERSION)));
        }
        if !quiet {
            self.show_flyout();
        }
    }

    pub fn timer(&self, id: usize, ms: u32) {
        // SAFETY: a timer on our own window.
        unsafe { SetTimer(Some(self.main), id, ms, None) };
    }

    pub fn kill_timer(&self, id: usize) {
        // SAFETY: a timer on our own window.
        unsafe {
            let _ = KillTimer(Some(self.main), id);
        }
    }

    fn open_audio(&mut self) {
        if self.audio.is_some() {
            return;
        }
        match Audio::new(self.main) {
            Ok(a) => {
                self.audio = Some(a);
                self.kill_timer(T_AUDIO_RETRY);
            }
            Err(e) => {
                win::log(&format!("audio not available yet: {e}"));
                self.timer(T_AUDIO_RETRY, 5000);
            }
        }
    }

    pub fn schedule_refresh(&self, ms: u32) {
        self.timer(T_REFRESH, ms);
    }

    /// Reads the device list again (starting Core Audio over if it fails) and updates what shows it.
    pub fn refresh(&mut self) {
        let mut snap = self.audio.as_mut().map(|a| a.snapshot());
        if !matches!(snap, Some(Ok(_))) {
            if let Some(Err(e)) = &snap {
                win::log(&format!("reading devices failed, reconnecting: {e}"));
            }
            self.audio = None;
            self.open_audio();
            snap = self.audio.as_mut().map(|a| a.snapshot());
        }
        if let Some(Ok(s)) = snap {
            self.snap = s;
        }
        self.freshen_names();
        self.update_tray(false);
        if self.fly.visible {
            self.fly_read_volume();
            self.fly_render(false);
        }
    }

    /// Keeps stored names current when a bound device is renamed (matched by id), so the name fallback
    /// keeps working after a later id change.
    fn freshen_names(&mut self) {
        let snap = &self.snap;
        let mut changed = false;
        let mut fix = |r: &mut DeviceRef| {
            if let Some(d) = snap.list(r.flow).iter().find(|d| d.active() && d.id == r.id) {
                if d.name != r.name && !d.name.is_empty() {
                    r.name = d.name.clone();
                    changed = true;
                }
            }
        };
        for f in &mut self.settings.favourites {
            fix(f);
        }
        for b in &mut self.settings.bindings {
            if let Action::Device(r) = &mut b.action {
                fix(r);
            }
        }
        if changed {
            self.settings.save();
        }
    }

    pub fn update_tray(&mut self, force: bool) {
        let dev = self.snap.default_device(Flow::Render);
        let glyph = dev.map(|d| d.glyph()).unwrap_or('\u{E74F}');
        // SAFETY: plain calls.
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
        let key = (glyph, self.theme.taskbar_light, size);
        let icon = if force || self.tray_key != Some(key) {
            self.tray_key = Some(key);
            Some(
                tray::render_icon(glyph, gfx::icon_font_name(None), self.theme.taskbar_light, size)
                    .unwrap_or_else(|| app_icon(size)),
            )
        } else {
            None
        };
        let name = |f: Flow| {
            self.snap
                .default_device(f)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "none".to_string())
        };
        let tip = format!("Output: {}\nInput: {}", name(Flow::Render), name(Flow::Capture));
        self.tray.set(icon, &tip);
    }

    /// (Re)registers every binding's key. While a key is being recorded none are registered, so the
    /// flyout sees the keys instead. Keys another program holds are retried every 10 seconds.
    pub fn register_hotkeys(&mut self) {
        // SAFETY: hotkeys on our own window.
        unsafe {
            for id in 1..=self.registered {
                let _ = UnregisterHotKey(Some(self.main), id as i32);
            }
        }
        self.registered = 0;
        self.failed = vec![false; self.settings.bindings.len()];
        flyout::set_record_hook(self.fly.recording.is_some(), self.fly.hwnd);
        if self.fly.recording.is_some() {
            self.kill_timer(T_HOTKEY_RETRY);
            return;
        }
        for (i, b) in self.settings.bindings.iter().enumerate() {
            // SAFETY: as above.
            let ok = unsafe {
                RegisterHotKey(
                    Some(self.main),
                    (i + 1) as i32,
                    HOT_KEY_MODIFIERS(b.key.mods) | MOD_NOREPEAT,
                    b.key.vk,
                )
            }
            .is_ok();
            if !ok {
                win::log(&format!("hotkey {} is held by another program; will retry", b.key.label()));
            }
            self.failed[i] = !ok;
        }
        self.registered = self.settings.bindings.len();
        if self.failed.iter().any(|f| *f) {
            self.timer(T_HOTKEY_RETRY, 10_000);
        } else {
            self.kill_timer(T_HOTKEY_RETRY);
        }
    }

    fn retry_hotkeys(&mut self) {
        let mut any = false;
        for i in 0..self.failed.len() {
            if !self.failed[i] {
                continue;
            }
            let b = &self.settings.bindings[i];
            // SAFETY: a hotkey on our own window.
            let ok = unsafe {
                RegisterHotKey(Some(self.main), (i + 1) as i32, HOT_KEY_MODIFIERS(b.key.mods) | MOD_NOREPEAT, b.key.vk)
            }
            .is_ok();
            if ok {
                win::log(&format!("hotkey {} registered", b.key.label()));
                self.failed[i] = false;
                any = true;
            }
        }
        if !self.failed.iter().any(|f| *f) {
            self.kill_timer(T_HOTKEY_RETRY);
        }
        if any && self.fly.visible {
            self.fly_render(false);
        }
    }

    fn on_hotkey(&mut self, id: i32) {
        if self.fly.recording.is_some() || id < 1 {
            return;
        }
        let Some(b) = self.settings.bindings.get(id as usize - 1).cloned() else {
            return;
        };
        // A fresh list: the device may have arrived a moment ago.
        self.refresh();
        match b.action {
            Action::Device(r) => match r.resolve(&self.snap).cloned() {
                Some(d) => {
                    self.switch_to(&d, true);
                }
                None => self.osd_show(Note::Missing(r.name.clone())),
            },
            Action::Cycle(f) => self.cycle(f),
        }
    }

    /// Makes `d` the default (and the communications default with dual switch). `popup` shows the result.
    pub fn switch_to(&mut self, d: &Device, popup: bool) -> bool {
        let comm = self.settings.dual_switch;
        let r = match self.audio.as_mut() {
            Some(a) => a.set_default(&d.id, true, comm),
            None => Err(windows::core::Error::empty()),
        };
        match r {
            Ok(()) => {
                self.refresh();
                if popup && self.settings.popup {
                    self.osd_show(Note::Switched(d.clone()));
                }
                true
            }
            Err(e) => {
                win::log(&format!("switching to {} failed: {e}", d.name));
                if popup {
                    self.osd_show(Note::Failed(d.name.clone()));
                }
                false
            }
        }
    }

    pub fn set_comm(&mut self, d: &Device) {
        if let Some(a) = self.audio.as_mut() {
            if let Err(e) = a.set_default(&d.id, false, true) {
                win::log(&format!("setting {} for communications failed: {e}", d.name));
            }
        }
        self.refresh();
    }

    /// Connected devices that are favourites (when two or more are connected), else every connected one.
    fn cycle_pool(&self, flow: Flow) -> Vec<Device> {
        let active: Vec<&Device> = self.snap.list(flow).iter().filter(|d| d.active()).collect();
        let favs: Vec<&Device> = active
            .iter()
            .copied()
            .filter(|d| {
                self.settings
                    .favourites
                    .iter()
                    .any(|f| f.flow == flow && f.resolve(&self.snap).map(|x| x.id == d.id).unwrap_or(false))
            })
            .collect();
        let pool = if favs.len() >= 2 { favs } else { active };
        pool.into_iter().cloned().collect()
    }

    pub fn cycle(&mut self, flow: Flow) {
        self.refresh();
        let pool = self.cycle_pool(flow);
        if pool.is_empty() {
            self.osd_show(Note::Info(format!("No {} device connected", flow.label().to_lowercase())));
            return;
        }
        let cur = self.snap.default[flow.index()].clone();
        let next = match pool.iter().position(|d| Some(&d.id) == cur.as_ref()) {
            Some(i) => pool[(i + 1) % pool.len()].clone(),
            None => pool[0].clone(),
        };
        self.switch_to(&next, true);
    }

    fn on_timer(&mut self, id: usize) {
        match id {
            T_REFRESH => {
                self.kill_timer(T_REFRESH);
                self.refresh();
            }
            T_HOTKEY_RETRY => self.retry_hotkeys(),
            T_TRAY_RETRY => {
                if self.tray.add() {
                    self.kill_timer(T_TRAY_RETRY);
                    self.update_tray(true);
                }
            }
            T_GFX_IDLE => self.release_gfx_if_idle(),
            T_OSD_HIDE => self.osd_fade_out(),
            T_OSD_GONE => self.osd_hide(),
            T_POLL => self.fly_poll(),
            T_UPDATE_CHECK => {
                self.timer(T_UPDATE_CHECK, UPDATE_EVERY_MS);
                if self.settings.check_updates {
                    self.check_for_updates();
                }
            }
            T_AUDIO_RETRY => {
                self.open_audio();
                if self.audio.is_some() {
                    self.refresh();
                }
            }
            _ => {}
        }
    }

    fn on_tray(&mut self, event: u32, pt: POINT) -> After {
        match event {
            NIN_SELECT | NIN_KEYSELECT => {
                if self.settings.quick_switch {
                    self.cycle(Flow::Render);
                } else if self.fly.visible {
                    self.hide_flyout();
                } else if !self.fly.just_hidden() {
                    self.show_flyout();
                }
                After::Nothing
            }
            WM_CONTEXTMENU => {
                self.hide_flyout();
                After::TrayMenu(pt)
            }
            WM_MBUTTONUP => {
                self.cycle(Flow::Render);
                After::Nothing
            }
            NIN_BALLOONUSERCLICK => {
                self.show_settings();
                After::Nothing
            }
            _ => After::Nothing,
        }
    }

    fn on_theme_change(&mut self) {
        let t = Theme::load();
        if t == self.theme {
            return;
        }
        self.theme = t;
        win::menu_theme(self.theme.dark);
        flyout::apply_frame(self.fly.hwnd, &self.theme);
        flyout::apply_frame(self.osd.hwnd, &self.theme);
        self.update_tray(true);
        if self.fly.visible {
            self.fly_render(false);
        }
    }

    fn on_resume(&mut self) {
        self.audio = None;
        self.open_audio();
        self.refresh();
        self.register_hotkeys();
        if self.settings.check_updates && self.update_check_due(Duration::from_secs(12 * 3600)) {
            self.timer(T_UPDATE_CHECK, UPDATE_FIRST_MS);
        }
    }

    // ---------------------------------------------------------------- updates

    /// No check has finished in the last `age`.
    pub fn update_check_due(&self, age: Duration) -> bool {
        self.updater.last_check().is_none_or(|t| t.elapsed() > age)
    }

    /// Checks GitHub on a thread of its own; WM_APP_UPDATE says when it's done.
    pub fn check_for_updates(&mut self) {
        if self.updater.is_checking() || self.updater.is_downloading() {
            return;
        }
        let updater = Arc::clone(&self.updater);
        let _ = std::thread::Builder::new().name("update check".into()).spawn(move || {
            updater.check();
        });
    }

    /// Downloads and verifies the update on a thread; installing follows in `on_update_status`.
    pub fn install_update(&mut self) {
        if self.updater.is_downloading() || self.updater.available().is_none() {
            return;
        }
        self.update_error = None;
        let updater = Arc::clone(&self.updater);
        let job = Arc::clone(&self.update_job);
        let dir = win::data_dir().join("Updates");
        let _ = std::thread::Builder::new().name("update download".into()).spawn(move || {
            let outcome = updater.download_latest(&dir).map_err(|e| e.message);
            if let Ok(mut slot) = job.lock() {
                *slot = Some(outcome);
            }
            // The download's last state change came before the outcome was stored: say so once more.
            updater.poke();
        });
        self.fly_render(false);
    }

    fn on_update_status(&mut self) -> After {
        let job = self.update_job.lock().ok().and_then(|mut slot| slot.take());
        match job {
            Some(Ok(path)) => match self.run_installer(&path) {
                Ok(()) => return After::Quit,
                Err(e) => {
                    win::log(&format!("update not installed: {e}"));
                    self.update_error = Some(e);
                }
            },
            Some(Err(e)) => {
                win::log(&format!("update download failed: {e}"));
                self.update_error = Some(e);
            }
            None => {}
        }
        // A newer version, announced once from the tray.
        if let Some(v) = self.updater.available() {
            let text = v.to_string();
            if self.settings.announced_update != text && !self.fly.visible {
                self.settings.announced_update = text.clone();
                self.settings.save();
                self.tray.notify(
                    &format!("SwitchForm {text} is available"),
                    "Click here, or open Settings in SwitchForm, to install it.",
                );
            }
        }
        if let Some(r) = self.updater.last_result().filter(|r| r.failed) {
            win::log(&format!("update check failed: {}", r.message));
        }
        if self.fly.visible {
            self.fly_render(false);
        }
        After::Nothing
    }

    /// Checks the installer once more and starts it silently (at normal priority: it is not a background job).
    /// The installer closes nothing of ours: we exit right after, and it starts SwitchForm again when done.
    fn run_installer(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.updater.verify_downloaded(path).map_err(|e| e.message)?;
        win::log(&format!("installing update from {}", path.display()));
        if win::shell_open(&path.to_string_lossy(), Some(update::INSTALLER_ARGUMENTS)) {
            Ok(())
        } else {
            Err("Windows did not start the installer.".into())
        }
    }

    pub fn show_settings(&mut self) {
        if !self.fly.visible {
            self.show_flyout();
        }
        self.fly.page = Page::Settings;
        self.fly_render(false);
    }

    fn on_taskbar_created(&mut self) {
        self.tray.added = false;
        if !self.tray.add() {
            self.timer(T_TRAY_RETRY, 2000);
        }
        self.update_tray(true);
    }

    /// The graphics, made on first use.
    pub fn ensure_gfx(&mut self) -> bool {
        if self.gfx.is_none() {
            match Renderer::new() {
                Ok(r) => self.gfx = Some(r),
                Err(e) => {
                    win::log(&format!("graphics unavailable: {e}"));
                    return false;
                }
            }
        }
        self.gfx_used = Instant::now();
        true
    }

    /// Lets the graphics go (after a drawing error, or when idle); they are made again when needed.
    pub fn drop_gfx(&mut self) {
        self.fly.canvas = None;
        self.osd.canvas = None;
        self.gfx = None;
    }

    fn release_gfx_if_idle(&mut self) {
        if self.gfx.is_some()
            && !self.fly.visible
            && !self.osd.visible
            && self.gfx_used.elapsed() > Duration::from_secs(30)
        {
            self.drop_gfx();
            trim_memory();
        }
    }

    fn shutdown(&mut self) {
        // SAFETY: hotkeys on our own window.
        unsafe {
            for id in 1..=self.registered {
                let _ = UnregisterHotKey(Some(self.main), id as i32);
            }
        }
        self.registered = 0;
        flyout::set_record_hook(false, self.fly.hwnd);
        self.tray.remove();
        self.drop_gfx();
        self.audio = None;
        win::log("SwitchForm exited");
    }

    /// The tray's right-click menu: devices (favourites only when some are connected), then commands.
    fn build_tray_menu(&self) -> Option<(HMENU, Vec<(u32, Device)>)> {
        // SAFETY: menu calls on a menu we own until DestroyMenu.
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let mut ids = Vec::new();
            let mut next = 1000u32;
            for flow in [Flow::Render, Flow::Capture] {
                let pool = self.menu_devices(flow);
                let head = wide_str(flow.label());
                let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(head.as_ptr()));
                if pool.is_empty() {
                    let none = wide_str("   No device connected");
                    let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(none.as_ptr()));
                }
                for d in pool {
                    let mut label = format!("   {}", d.name.replace('&', "&&"));
                    if let Some(b) = self.settings.bindings.iter().find(|b| {
                        matches!(&b.action, Action::Device(r) if r.resolve(&self.snap).map(|x| x.id == d.id).unwrap_or(false))
                    }) {
                        label.push('\t');
                        label.push_str(&b.key.label());
                    }
                    let text = wide_str(&label);
                    let checked = self.snap.default[flow.index()].as_deref() == Some(d.id.as_str());
                    let flags = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
                    let _ = AppendMenuW(menu, flags, next as usize, PCWSTR(text.as_ptr()));
                    ids.push((next, d));
                    next += 1;
                }
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            }
            if let Some(v) = self.updater.available() {
                let text = wide_str(&format!("Install update {v}"));
                let _ = AppendMenuW(menu, MF_STRING, 5, PCWSTR(text.as_ptr()));
            }
            for (id, label) in [(1u32, "Open SwitchForm"), (2, "Settings"), (3, "Sound settings")] {
                let text = wide_str(label);
                let _ = AppendMenuW(menu, MF_STRING, id as usize, PCWSTR(text.as_ptr()));
            }
            let _ = SetMenuDefaultItem(menu, 1, 0);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            let exit = wide_str("Exit");
            let _ = AppendMenuW(menu, MF_STRING, 4, PCWSTR(exit.as_ptr()));
            Some((menu, ids))
        }
    }

    fn menu_devices(&self, flow: Flow) -> Vec<Device> {
        let active: Vec<Device> = self.snap.list(flow).iter().filter(|d| d.active()).cloned().collect();
        let favs: Vec<Device> = active
            .iter()
            .filter(|d| {
                self.settings
                    .favourites
                    .iter()
                    .any(|f| f.flow == flow && f.resolve(&self.snap).map(|x| x.id == d.id).unwrap_or(false))
            })
            .cloned()
            .collect();
        if favs.is_empty() { active } else { favs }
    }

    fn tray_command(&mut self, cmd: u32, ids: &[(u32, Device)]) -> After {
        match cmd {
            1 => self.show_flyout(),
            2 => self.show_settings(),
            5 => {
                self.show_settings();
                self.install_update();
            }
            3 => {
                win::shell_open("ms-settings:sound", None);
            }
            4 => return After::Quit,
            _ => {
                if let Some((_, d)) = ids.iter().find(|(id, _)| *id == cmd) {
                    let d = d.clone();
                    self.switch_to(&d, false);
                }
            }
        }
        After::Nothing
    }
}

/// Hands unused pages back to Windows (they come back from the standby list in microseconds if needed).
fn trim_memory() {
    use windows::Win32::System::ProcessStatus::K32EmptyWorkingSet;
    use windows::Win32::System::Threading::GetCurrentProcess;
    // SAFETY: the pseudo-handle for this process.
    unsafe {
        let _ = K32EmptyWorkingSet(GetCurrentProcess());
    }
}

pub fn wide_str(s: &str) -> Vec<u16> {
    win::wide(s)
}

fn tray_menu(pt: POINT) {
    let Some(Some((menu, ids))) = with_app(|a| a.build_tray_menu()) else {
        return;
    };
    let Some(main) = with_app(|a| a.main) else { return };
    // SAFETY: the documented tray-menu sequence: foreground first so the menu closes on an outside
    // click, and a posted message after so a second right-click works.
    let cmd = unsafe {
        let _ = SetForegroundWindow(main);
        let align = if GetSystemMetrics(SM_MENUDROPALIGNMENT) != 0 { TPM_RIGHTALIGN } else { TPM_LEFTALIGN };
        let mut p = pt;
        if p.x == 0 && p.y == 0 {
            let _ = GetCursorPos(&mut p);
        }
        let cmd = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | align).0,
            p.x,
            p.y,
            main,
            None,
        );
        let _ = PostMessageW(Some(main), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    };
    if cmd != 0 {
        run_after(with_app(|a| a.tray_command(cmd, &ids)));
    }
}

fn quit() {
    let app = APP.with(|c| c.try_borrow_mut().ok().and_then(|mut g| g.take()));
    if let Some(mut a) = app {
        a.shutdown();
        let (main, fly, osd) = (a.main, a.fly.hwnd, a.osd.hwnd);
        drop(a);
        // SAFETY: our own windows; destroying the main one ends the message loop.
        unsafe {
            let _ = DestroyWindow(fly);
            let _ = DestroyWindow(osd);
            let _ = DestroyWindow(main);
        }
    }
}

/// `SwitchForm.exe --diag [file]`: writes what SwitchForm sees (devices, defaults, how each binding resolves)
/// to `file` (default: diag.txt in the settings folder).
fn diag(out: Option<&str>) -> i32 {
    use std::fmt::Write as _;
    // SAFETY: COM for this thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok();
    }
    let mut t = String::new();
    let _ = writeln!(t, "SwitchForm {} diagnostics, Windows build {}", crate::VERSION, win::build());
    let _ = writeln!(t, "theme: {:?}", Theme::load());
    let _ = writeln!(t, "icon font: {}", gfx::icon_font_name(None));
    let _ = writeln!(t, "start with Windows: {}", win::autostart());
    match Audio::new(HWND::default()).and_then(|mut a| a.snapshot()) {
        Ok(snap) => {
            for flow in [Flow::Render, Flow::Capture] {
                let _ = writeln!(t, "\n== {} (default {:?}, communications {:?})", flow.label(), snap.default[flow.index()], snap.comm[flow.index()]);
                for d in snap.list(flow) {
                    let _ = writeln!(
                        t,
                        "  [{}] state={} form={} glyph=U+{:04X} {} | desc={:?} iface={:?}",
                        if d.active() { "on " } else { "off" },
                        d.state,
                        d.form,
                        d.glyph() as u32,
                        d.id,
                        d.desc,
                        d.iface
                    );
                }
            }
            let s = Settings::load();
            let _ = writeln!(t, "\n== Settings ({})", crate::config::path().display());
            for b in &s.bindings {
                let target = match &b.action {
                    Action::Device(r) => match r.resolve(&snap) {
                        Some(d) => format!("{} -> {} [{}]", r.name, d.name, if d.id == r.id { "by id" } else { "by name" }),
                        None => format!("{} -> not connected", r.name),
                    },
                    Action::Cycle(f) => format!("next {}", f.label().to_lowercase()),
                };
                let _ = writeln!(t, "  hotkey {}: {}", b.key.label(), target);
            }
            for f in &s.favourites {
                let _ = writeln!(t, "  favourite {} -> {}", f.name, f.resolve(&snap).map(|d| d.name.as_str()).unwrap_or("not connected"));
            }
        }
        Err(e) => {
            let _ = writeln!(t, "Core Audio failed: {e}");
        }
    }
    let path = out.map(std::path::PathBuf::from).unwrap_or_else(|| win::data_dir().join("diag.txt"));
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")));
    let ok = std::fs::write(&path, t).is_ok();
    // SAFETY: balances CoInitializeEx.
    unsafe { CoUninitialize() };
    if ok { 0 } else { 1 }
}

