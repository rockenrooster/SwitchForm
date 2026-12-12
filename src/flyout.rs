//! The flyout: Output / Input tabs listing devices with the default marked, a favourite star and a hotkey
//! chip per device, the default device's volume, and a settings page. `pass` lays out, draws and records
//! where each clickable thing is, in one go; it runs once to measure and once to draw.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE, DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, ClientToScreen, EndPaint, PAINTSTRUCT, ScreenToClient};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos, GetForegroundWindow,
    GetWindowThreadProcessId, HTCLIENT, HWND_TOPMOST, MA_ACTIVATE, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP,
    WM_SYSCHAR, WM_SYSKEYDOWN, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    WS_THICKFRAME,
};
use windows::core::{PCWSTR, w};

use crate::app::{After, App, T_POLL, guarded, run_after, wide_str, with_app};
use crate::audio::{DISABLED, Device, Flow, NOT_PRESENT, UNPLUGGED, normalize};
use crate::config::{Action, Binding, DeviceRef};
use crate::gfx::{Align, Canvas, Painter, Rect, Renderer, contains, intersect, rect};
use crate::hotkey::{self, Capture, Hotkey};
use crate::theme::{Color, Theme};
use crate::win::{self, Monitor};

pub const CLASS: PCWSTR = w!("SwitchForm.Flyout");
/// A key seen by the recording hook: wParam the virtual key, lParam the modifiers.
const WM_APP_KEY: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 10;

pub const W: f32 = 360.0;
const WM_MOUSELEAVE: u32 = 0x02A3;
const HEADER: f32 = 60.0;
const FOOTER: f32 = 64.0;
const ROW_H: f32 = 56.0;
const SLIDER_L: f32 = 64.0;
const SLIDER_R: f32 = W - 62.0;

const G_SETTINGS: char = '\u{E713}';
const G_BACK: char = '\u{E72B}';
const G_STAR: char = '\u{E734}';
const G_STAR_ON: char = '\u{E735}';
const G_KEYBOARD: char = '\u{E765}';
const G_CLOSE: char = '\u{E711}';
const G_OPEN: char = '\u{E8A7}';
const G_POWER: char = '\u{E7E8}';
const G_MUTE: char = '\u{E74F}';
const G_VOL0: char = '\u{E992}';
const G_VOL1: char = '\u{E993}';
const G_VOL2: char = '\u{E994}';
const G_VOL3: char = '\u{E995}';
const G_MIC_OFF: char = '\u{EC54}';
const G_SYNC: char = '\u{E895}';
const G_DOWNLOAD: char = '\u{E896}';
const G_CHECK: char = '\u{E73E}';
const G_WARNING: char = '\u{E7BA}';

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Devices,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Opt {
    Startup,
    Dual,
    Quick,
    Popup,
    Disconnected,
    Disabled,
    AutoUpdate,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Tab(Flow),
    Gear,
    Back,
    Row(usize),
    Chip(usize),
    Star(usize),
    Mute,
    Slider,
    Toggle(Opt),
    CycleChip(Flow),
    BindChip(usize),
    BindRemove(usize),
    SoundSettings,
    SoundPanel,
    Exit,
    UpdateInstall,
    UpdateCheck,
    UpdateNotes,
}

/// What a hotkey being recorded will be for.
#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Device(DeviceRef),
    Cycle(Flow),
    Binding(usize),
}

/// One line of the device list: a device Windows lists, or one known only from settings (a favourite or a
/// hotkey whose device is not connected).
pub struct Row {
    pub dev: Device,
    pub r: DeviceRef,
    pub connected: bool,
    pub default: bool,
    pub comm: bool,
    pub fav: bool,
    pub binding: Option<usize>,
}

pub struct Flyout {
    pub hwnd: HWND,
    pub canvas: Option<Canvas>,
    pub visible: bool,
    was_active: bool,
    hidden_at: Option<Instant>,
    pub page: Page,
    pub tab: Flow,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    pub recording: Option<Record>,
    /// Why the last key pressed while recording wasn't taken.
    hint: Option<&'static str>,
    scroll: f32,
    max_scroll: f32,
    monitor: Option<Monitor>,
    placed: Option<(i32, i32, i32, i32)>,
    hits: Vec<(Rect, Hit)>,
    vol: Option<(f32, bool)>,
    dragging: bool,
    tracking: bool,
}

impl Flyout {
    pub fn new(hwnd: HWND) -> Flyout {
        Flyout {
            hwnd,
            canvas: None,
            visible: false,
            was_active: false,
            hidden_at: None,
            page: Page::Devices,
            tab: Flow::Render,
            hover: None,
            pressed: None,
            recording: None,
            hint: None,
            scroll: 0.0,
            max_scroll: 0.0,
            monitor: None,
            placed: None,
            hits: Vec::new(),
            vol: None,
            dragging: false,
            tracking: false,
        }
    }

    /// Closed a moment ago, by the same click that is now asking to open it.
    pub fn just_hidden(&self) -> bool {
        self.hidden_at.map(|t| t.elapsed() < Duration::from_millis(350)).unwrap_or(false)
    }

    fn dpi(&self) -> u32 {
        self.monitor.as_ref().map(|m| m.dpi).unwrap_or(96)
    }
}

pub fn create(instance: HINSTANCE) -> HWND {
    // SAFETY: window creation on the UI thread.
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("SwitchForm"),
            // A thick frame (removed again in WM_NCCALCSIZE) gets the window manager's shadow and rounded corners.
            WS_POPUP | WS_THICKFRAME,
            0,
            0,
            360,
            400,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap_or_default()
    }
}

/// Rounded corners, dark or light frame, and the acrylic backdrop behind the transparent parts.
pub fn apply_frame(hwnd: HWND, theme: &Theme) {
    // SAFETY: attributes of our own window; ignored on systems without them.
    unsafe {
        let dark: i32 = theme.dark as i32;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const i32).cast(), 4);
        let corner: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as *const _, 4);
        if win::build() >= 22621 {
            let backdrop: DWM_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW;
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop as *const _ as *const _, 4);
        }
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
    }
}

fn client_pt(lp: LPARAM) -> (i32, i32) {
    ((lp.0 & 0xFFFF) as u16 as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32)
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    guarded(hwnd, msg, wp, lp, |hwnd, msg, wp, lp| {
        // SAFETY (whole block): default handling and plain calls on our own window.
        unsafe {
            match msg {
                WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
                WM_NCHITTEST => LRESULT(HTCLIENT as isize),
                WM_ERASEBKGND => LRESULT(1),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                    LRESULT(0)
                }
                WM_MOUSEACTIVATE => LRESULT(MA_ACTIVATE as isize),
                WM_ACTIVATE => {
                    let active = (wp.0 & 0xFFFF) != 0;
                    with_app(|a| a.fly_activate(active));
                    LRESULT(0)
                }
                WM_CLOSE => {
                    // Alt+F4 closes the flyout, never the app.
                    with_app(|a| a.hide_flyout());
                    LRESULT(0)
                }
                WM_MOUSEMOVE => {
                    let (x, y) = client_pt(lp);
                    with_app(|a| a.fly_mouse_move(x, y));
                    LRESULT(0)
                }
                WM_MOUSELEAVE => {
                    with_app(|a| a.fly_mouse_leave());
                    LRESULT(0)
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    let (x, y) = client_pt(lp);
                    with_app(|a| a.fly_down(x, y));
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    let (x, y) = client_pt(lp);
                    run_after(with_app(|a| a.fly_up(x, y)));
                    LRESULT(0)
                }
                WM_RBUTTONUP => {
                    let (x, y) = client_pt(lp);
                    run_after(with_app(|a| a.fly_right_click(x, y)));
                    LRESULT(0)
                }
                WM_MOUSEWHEEL => {
                    let delta = ((wp.0 >> 16) & 0xFFFF) as u16 as i16;
                    let (sx, sy) = client_pt(lp);
                    let mut p = POINT { x: sx, y: sy };
                    let _ = ScreenToClient(hwnd, &mut p);
                    with_app(|a| a.fly_wheel(delta, p.x, p.y));
                    LRESULT(0)
                }
                WM_APP_KEY => {
                    with_app(|a| a.fly_record_key(wp.0 as u32, lp.0 as u32));
                    LRESULT(0)
                }
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    if with_app(|a| a.fly_key(wp.0 as u32)).unwrap_or(false) {
                        LRESULT(0)
                    } else {
                        DefWindowProcW(hwnd, msg, wp, lp)
                    }
                }
                // No beeps for keys typed while recording a hotkey.
                WM_CHAR | WM_SYSCHAR if with_app(|a| a.fly.recording.is_some()).unwrap_or(false) => LRESULT(0),
                WM_CAPTURECHANGED => {
                    with_app(|a| a.fly_capture_lost());
                    LRESULT(0)
                }
                // We size for the monitor ourselves when showing.
                WM_DPICHANGED => LRESULT(0),
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
    })
}

/// Drawing and hit recording; without a painter it only records (the measuring pass).
struct Ui<'a> {
    p: Option<&'a Painter<'a>>,
    r: &'a Renderer,
    t: &'a Theme,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    hits: Vec<(Rect, Hit)>,
    clip: Option<Rect>,
}

impl Ui<'_> {
    fn hit(&mut self, r: Rect, h: Hit) {
        let r = match &self.clip {
            Some(c) => match intersect(&r, c) {
                Some(r) => r,
                None => return,
            },
            None => r,
        };
        self.hits.push((r, h));
    }
    fn hovered(&self, h: Hit) -> bool {
        self.hover == Some(h)
    }
    fn is_pressed(&self, h: Hit) -> bool {
        self.pressed == Some(h) && self.hover == Some(h)
    }
    /// The hover / pressed background of a button-like thing.
    fn state_bg(&self, r: Rect, radius: f32, h: Hit) {
        if self.is_pressed(h) {
            self.round(r, radius, self.t.pressed);
        } else if self.hovered(h) {
            self.round(r, radius, self.t.hover);
        }
    }
    fn fill(&self, r: Rect, c: Color) {
        if let Some(p) = self.p {
            p.fill(r, c);
        }
    }
    fn round(&self, r: Rect, radius: f32, c: Color) {
        if let Some(p) = self.p {
            p.round(r, radius, c);
        }
    }
    fn stroke(&self, r: Rect, radius: f32, c: Color, w: f32) {
        if let Some(p) = self.p {
            p.stroke_round(r, radius, c, w);
        }
    }
    fn circle(&self, x: f32, y: f32, radius: f32, c: Color) {
        if let Some(p) = self.p {
            p.circle(x, y, radius, c);
        }
    }
    fn ring(&self, x: f32, y: f32, radius: f32, c: Color, w: f32) {
        if let Some(p) = self.p {
            p.ring(x, y, radius, c, w);
        }
    }
    fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, c: Color) {
        if let Some(p) = self.p {
            p.line(x0, y0, x1, y1, c, 1.0);
        }
    }
    fn text(&self, s: &str, f: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, r: Rect, c: Color, a: Align) {
        if let Some(p) = self.p {
            p.text(s, f, r, c, a);
        }
    }
    fn glyph(&self, g: char, f: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, r: Rect, c: Color) {
        if let Some(p) = self.p {
            p.glyph(g, f, r, c);
        }
    }
    fn begin_clip(&mut self, r: Rect) {
        self.clip = Some(r);
        if let Some(p) = self.p {
            p.clip(r);
        }
    }
    fn end_clip(&mut self) {
        self.clip = None;
        if let Some(p) = self.p {
            p.unclip();
        }
    }
}

enum Chip {
    Key(String, bool),
    Recording(Option<&'static str>),
    Add,
    Set,
}

impl App {
    // ---------------------------------------------------------------- model

    /// Whether settings entry `r` means the device on `row`.
    fn ref_is(&self, r: &DeviceRef, dev: &Device, connected: bool) -> bool {
        if r.flow != dev.flow {
            return false;
        }
        match r.resolve(&self.snap) {
            Some(d) => connected && d.id == dev.id,
            None => !connected && (r.id == dev.id || (!r.name.is_empty() && normalize(&r.name) == normalize(&dev.name))),
        }
    }

    pub fn rows(&self, flow: Flow) -> Vec<Row> {
        let s = &self.settings;
        let mut rows: Vec<Row> = Vec::new();
        for d in self.snap.list(flow) {
            let show = d.active()
                || (s.show_disconnected && d.state & (NOT_PRESENT | UNPLUGGED) != 0)
                || (s.show_disabled && d.state & DISABLED != 0);
            if show {
                rows.push(Row {
                    dev: d.clone(),
                    r: DeviceRef::of(d),
                    connected: d.active(),
                    default: false,
                    comm: false,
                    fav: false,
                    binding: None,
                });
            }
        }
        // Favourites and hotkeys whose device isn't connected stay visible, dimmed.
        let refs = s.favourites.iter().chain(s.bindings.iter().filter_map(|b| match &b.action {
            Action::Device(r) => Some(r),
            _ => None,
        }));
        for r in refs {
            if r.flow != flow || r.resolve(&self.snap).is_some() {
                continue;
            }
            if rows.iter().any(|row| !row.connected && self.ref_is(r, &row.dev, false)) {
                continue;
            }
            let dev = match self.snap.known(flow, &r.id) {
                Some(d) => d.clone(),
                None => Device::ghost(flow, &r.id, &r.name),
            };
            rows.push(Row {
                dev,
                r: r.clone(),
                connected: false,
                default: false,
                comm: false,
                fav: false,
                binding: None,
            });
        }
        for row in &mut rows {
            row.default = self.snap.default[flow.index()].as_deref() == Some(row.dev.id.as_str()) && row.connected;
            row.comm = self.snap.comm[flow.index()].as_deref() == Some(row.dev.id.as_str()) && row.connected;
            row.fav = s.favourites.iter().any(|f| self.ref_is(f, &row.dev, row.connected));
            row.binding = s
                .bindings
                .iter()
                .position(|b| matches!(&b.action, Action::Device(r) if self.ref_is(r, &row.dev, row.connected)));
        }
        rows.sort_by_key(|r| !r.connected);
        rows
    }

    fn binding_for(&self, rec: &Record) -> Option<usize> {
        let b = &self.settings.bindings;
        match rec {
            Record::Binding(i) => (*i < b.len()).then_some(*i),
            Record::Cycle(f) => b.iter().position(|x| x.action == Action::Cycle(*f)),
            Record::Device(r) => {
                let target = r.resolve(&self.snap).map(|d| d.id.clone());
                b.iter().position(|x| match &x.action {
                    Action::Device(o) => {
                        o.flow == r.flow
                            && (o.id == r.id
                                || (target.is_some() && o.resolve(&self.snap).map(|d| d.id.clone()) == target)
                                || normalize(&o.name) == normalize(&r.name))
                    }
                    _ => false,
                })
            }
        }
    }

    /// Gives `rec` the key `hk`; a key does one thing, so any other binding of it is dropped.
    fn assign(&mut self, rec: Record, hk: Hotkey) {
        let idx = match self.binding_for(&rec) {
            Some(i) => {
                self.settings.bindings[i].key = hk;
                i
            }
            None => {
                let action = match rec {
                    Record::Device(r) => Action::Device(r),
                    Record::Cycle(f) => Action::Cycle(f),
                    Record::Binding(_) => return,
                };
                self.settings.bindings.push(Binding { key: hk, action });
                self.settings.bindings.len() - 1
            }
        };
        let mut i = 0;
        self.settings.bindings.retain(|b| {
            let keep = b.key != hk || i == idx;
            i += 1;
            keep
        });
        self.settings.save();
    }

    fn clear_binding(&mut self, rec: &Record) {
        if let Some(i) = self.binding_for(rec) {
            self.settings.bindings.remove(i);
            self.settings.save();
        }
    }

    fn toggle_fav(&mut self, row: &Row) {
        let before = self.settings.favourites.len();
        let keep: Vec<bool> =
            self.settings.favourites.iter().map(|f| !self.ref_is(f, &row.dev, row.connected)).collect();
        let mut k = keep.into_iter();
        self.settings.favourites.retain(|_| k.next().unwrap_or(true));
        if self.settings.favourites.len() == before {
            self.settings.favourites.push(row.r.clone());
        }
        self.settings.save();
    }

    /// Removes a disconnected device's favourite and hotkey.
    fn forget(&mut self, row: &Row) {
        let favs: Vec<bool> = self.settings.favourites.iter().map(|f| !self.ref_is(f, &row.dev, false)).collect();
        let binds: Vec<bool> = self
            .settings
            .bindings
            .iter()
            .map(|b| !matches!(&b.action, Action::Device(r) if self.ref_is(r, &row.dev, false)))
            .collect();
        let mut f = favs.into_iter();
        self.settings.favourites.retain(|_| f.next().unwrap_or(true));
        let mut b = binds.into_iter();
        self.settings.bindings.retain(|_| b.next().unwrap_or(true));
        self.settings.save();
        self.register_hotkeys();
    }

    // ---------------------------------------------------------------- showing

    pub fn show_flyout(&mut self) {
        self.refresh();
        self.autostart = win::autostart();
        let anchor = match self.tray.rect() {
            Some(r) => POINT {
                x: (r.left + r.right) / 2,
                y: (r.top + r.bottom) / 2,
            },
            None => {
                let mut p = POINT::default();
                // SAFETY: out-pointer to a local.
                unsafe {
                    let _ = GetCursorPos(&mut p);
                }
                p
            }
        };
        self.fly.monitor = Some(win::monitor_at(anchor.x, anchor.y));
        self.fly.page = Page::Devices;
        self.fly.scroll = 0.0;
        self.fly.hover = None;
        self.fly.pressed = None;
        self.fly.recording = None;
        self.fly.placed = None;
        self.fly_read_volume();
        if !self.fly_render(true) {
            return;
        }
        self.fly.visible = true;
        self.fly.was_active = false;
        // SAFETY: plain calls on our own window. The tray click (or the starting user) gave us the right
        // to take the foreground.
        unsafe {
            let _ = SetForegroundWindow(self.fly.hwnd);
            if GetForegroundWindow().0 == self.fly.hwnd.0 {
                self.fly.was_active = true;
            }
        }
        self.timer(T_POLL, 250);
    }

    pub fn hide_flyout(&mut self) {
        if !self.fly.visible {
            return;
        }
        self.fly.visible = false;
        self.fly.hidden_at = Some(Instant::now());
        self.fly.hover = None;
        self.fly.pressed = None;
        self.fly.dragging = false;
        let was_recording = self.fly.recording.take().is_some();
        // SAFETY: plain calls on our own window.
        unsafe {
            let _ = ReleaseCapture();
            let _ = ShowWindow(self.fly.hwnd, SW_HIDE);
        }
        self.kill_timer(T_POLL);
        if was_recording {
            self.register_hotkeys();
        }
    }

    pub fn fly_activate(&mut self, active: bool) {
        if active {
            self.fly.was_active = true;
        } else if self.fly.visible {
            self.hide_flyout();
        }
    }

    /// While shown: follows volume changes made elsewhere, and closes if another program took the
    /// foreground without our window hearing about it.
    pub fn fly_poll(&mut self) {
        if !self.fly.visible {
            self.kill_timer(T_POLL);
            return;
        }
        // SAFETY: plain calls.
        unsafe {
            let fg = GetForegroundWindow();
            if self.fly.was_active && fg.0 != self.fly.hwnd.0 && !fg.0.is_null() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                if pid != GetCurrentProcessId() {
                    self.hide_flyout();
                    return;
                }
            }
        }
        if !self.fly.dragging {
            let before = self.fly.vol;
            self.fly_read_volume();
            if self.fly.vol != before {
                self.fly_render(false);
            }
        }
    }

    pub fn fly_read_volume(&mut self) {
        let tab = self.fly.tab;
        self.fly.vol = self.audio.as_mut().and_then(|a| a.volume(tab));
    }

    /// Lays out, sizes, places and draws the flyout. False if it could not be drawn.
    pub fn fly_render(&mut self, show: bool) -> bool {
        if !self.ensure_gfx() {
            return false;
        }
        if self.fly.canvas.is_none() {
            match Canvas::new(self.gfx.as_ref().unwrap(), self.fly.hwnd) {
                Ok(c) => self.fly.canvas = Some(c),
                Err(e) => {
                    win::log(&format!("flyout canvas failed: {e}"));
                    self.drop_gfx();
                    return false;
                }
            }
        }
        let dpi = self.fly.dpi();
        let scale = dpi as f32 / 96.0;
        let work = self.fly.monitor.as_ref().map(|m| m.work).unwrap_or_default();
        let work_h = ((work.bottom - work.top) as f32 / scale).max(300.0);
        let footer = if self.fly.page == Page::Devices { FOOTER } else { 0.0 };

        let r = self.gfx.as_ref().unwrap();
        let content = {
            let mut ui = Ui { p: None, r, t: &self.theme, hover: None, pressed: None, hits: Vec::new(), clip: None };
            self.pass(&mut ui, f32::MAX)
        };
        let max_body = (work_h - 48.0 - HEADER - footer).max(140.0);
        let body = content.min(max_body);
        let total = (HEADER + body + footer).ceil();
        self.fly.max_scroll = (content - body).max(0.0);
        self.fly.scroll = self.fly.scroll.clamp(0.0, self.fly.max_scroll);

        let w_px = (W * scale).round() as i32;
        let h_px = (total * scale).round() as i32;
        let (x, y) = self.fly_place(w_px, h_px);

        let mut canvas = self.fly.canvas.take().unwrap();
        let mut hits = Vec::new();
        let res = canvas.draw(r, w_px as u32, h_px as u32, dpi, |p| {
            let mut ui = Ui {
                p: Some(p),
                r,
                t: &self.theme,
                hover: self.fly.hover,
                pressed: self.fly.pressed,
                hits: Vec::new(),
                clip: None,
            };
            self.pass(&mut ui, total);
            hits = ui.hits;
        });
        self.fly.canvas = Some(canvas);
        if let Err(e) = res {
            win::log(&format!("drawing the flyout failed: {e}"));
            self.drop_gfx();
            return false;
        }
        self.fly.hits = hits;

        let placed = (x, y, w_px, h_px);
        if show || self.fly.placed != Some(placed) {
            self.fly.placed = Some(placed);
            let flags = if show { SWP_NOACTIVATE | SWP_SHOWWINDOW } else { SWP_NOACTIVATE };
            // SAFETY: our own window.
            unsafe {
                let _ = SetWindowPos(self.fly.hwnd, Some(HWND_TOPMOST), x, y, w_px, h_px, flags);
            }
        }
        true
    }

    /// Windows 11 style: in the corner by the notification area, 12 px from the taskbar; beside it when the
    /// taskbar is on a side.
    fn fly_place(&self, w: i32, h: i32) -> (i32, i32) {
        let Some(m) = &self.fly.monitor else { return (0, 0) };
        let gap = (12 * m.dpi / 96) as i32;
        let (wa, full) = (m.work, m.full);
        if wa.left > full.left {
            (wa.left + gap, wa.bottom - h - gap)
        } else if wa.top > full.top {
            (wa.right - w - gap, wa.top + gap)
        } else if wa.bottom < full.bottom || wa.right == full.right {
            // Bottom taskbar, or an auto-hidden one: stay clear of where it pops up.
            let lift = if wa.bottom < full.bottom { 0 } else { (36 * m.dpi / 96) as i32 };
            (wa.right - w - gap, wa.bottom - h - gap - lift)
        } else {
            (wa.right - w - gap, wa.bottom - h - gap)
        }
    }

    // ---------------------------------------------------------------- input

    fn logical(&self, x: i32, y: i32) -> (f32, f32) {
        let s = self.fly.dpi() as f32 / 96.0;
        (x as f32 / s, y as f32 / s)
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.fly.hits.iter().rev().find(|(r, _)| contains(r, x, y)).map(|(_, h)| *h)
    }

    pub fn fly_mouse_move(&mut self, x: i32, y: i32) {
        if !self.fly.tracking {
            let mut t = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.fly.hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: the structure lives for the call.
            self.fly.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
        }
        let (x, y) = self.logical(x, y);
        if self.fly.dragging {
            self.set_volume_at(x);
            return;
        }
        let h = self.hit_at(x, y);
        if h != self.fly.hover {
            self.fly.hover = h;
            self.fly_render(false);
        }
    }

    pub fn fly_mouse_leave(&mut self) {
        self.fly.tracking = false;
        if self.fly.hover.is_some() && !self.fly.dragging {
            self.fly.hover = None;
            self.fly_render(false);
        }
    }

    pub fn fly_down(&mut self, x: i32, y: i32) {
        let (x, y) = self.logical(x, y);
        let h = self.hit_at(x, y);
        self.fly.pressed = h;
        self.fly.hover = h;
        // SAFETY: our own window.
        unsafe { SetCapture(self.fly.hwnd) };
        if h == Some(Hit::Slider) {
            self.fly.dragging = true;
            self.set_volume_at(x);
            return;
        }
        self.fly_render(false);
    }

    pub fn fly_up(&mut self, x: i32, y: i32) -> After {
        let (x, y) = self.logical(x, y);
        let h = self.hit_at(x, y);
        let p = self.fly.pressed.take();
        let dragged = std::mem::take(&mut self.fly.dragging);
        // SAFETY: plain call.
        unsafe {
            let _ = ReleaseCapture();
        }
        self.fly.hover = h;
        let after = match (h, dragged) {
            (Some(h), false) if Some(h) == p => self.fly_click(h),
            _ => After::Nothing,
        };
        if self.fly.visible {
            self.fly_render(false);
        }
        after
    }

    pub fn fly_capture_lost(&mut self) {
        if self.fly.dragging || self.fly.pressed.is_some() {
            self.fly.dragging = false;
            self.fly.pressed = None;
            self.fly_render(false);
        }
    }

    pub fn fly_right_click(&mut self, x: i32, y: i32) -> After {
        if self.fly.page != Page::Devices {
            return After::Nothing;
        }
        let (lx, ly) = self.logical(x, y);
        let i = match self.hit_at(lx, ly) {
            Some(Hit::Row(i) | Hit::Chip(i) | Hit::Star(i)) => i,
            _ => return After::Nothing,
        };
        let mut pt = POINT { x, y };
        // SAFETY: out-pointer to a local.
        unsafe {
            let _ = ClientToScreen(self.fly.hwnd, &mut pt);
        }
        After::RowMenu(i, pt)
    }

    pub fn fly_wheel(&mut self, delta: i16, x: i32, y: i32) {
        let (_, ly) = self.logical(x, y);
        let steps = delta as f32 / 120.0;
        let total = self.fly.placed.map(|p| p.3 as f32 / (self.fly.dpi() as f32 / 96.0)).unwrap_or(0.0);
        let over_footer = self.fly.page == Page::Devices && ly > total - FOOTER;
        if over_footer || self.fly.max_scroll <= 0.0 {
            if self.fly.page == Page::Devices {
                if let Some((v, _)) = self.fly.vol {
                    let tab = self.fly.tab;
                    if let Some(a) = self.audio.as_mut() {
                        a.set_volume(tab, ((v * 50.0).round() + steps) / 50.0);
                    }
                    self.fly_read_volume();
                    self.fly_render(false);
                }
            }
            return;
        }
        self.fly.scroll = (self.fly.scroll - steps * 48.0).clamp(0.0, self.fly.max_scroll);
        let (lx, ly) = self.logical(x, y);
        self.fly_render(false);
        self.fly.hover = self.hit_at(lx, ly);
        self.fly_render(false);
    }

    fn set_volume_at(&mut self, x: f32) {
        let v = ((x - SLIDER_L) / (SLIDER_R - SLIDER_L)).clamp(0.0, 1.0);
        let v = (v * 100.0).round() / 100.0;
        let tab = self.fly.tab;
        if let Some(a) = self.audio.as_mut() {
            a.set_volume(tab, v);
        }
        self.fly_read_volume();
        self.fly_render(false);
    }

    pub fn fly_key(&mut self, vk: u32) -> bool {
        if self.fly.recording.is_some() {
            // Only reached when the recording hook isn't there.
            self.fly_record_key(vk, hotkey::held_mods());
            return true;
        }
        match vk {
            0x1B => {
                if self.fly.page == Page::Settings {
                    self.fly.page = Page::Devices;
                    self.fly.scroll = 0.0;
                    self.fly_render(false);
                } else {
                    self.hide_flyout();
                }
                true
            }
            0x09 | 0x25 | 0x27 if self.fly.page == Page::Devices => {
                let next = if self.fly.tab == Flow::Render { Flow::Capture } else { Flow::Render };
                self.set_tab(next);
                true
            }
            _ => false,
        }
    }

    /// A key pressed while a hotkey is being recorded.
    pub fn fly_record_key(&mut self, vk: u32, mods: u32) {
        let Some(rec) = self.fly.recording.clone() else { return };
        match hotkey::capture(vk, mods) {
            Capture::Wait => return,
            Capture::NeedsModifier => self.fly.hint = Some("Add Ctrl, Alt, Shift or Win"),
            Capture::Reserved => self.fly.hint = Some("Windows uses that one"),
            Capture::Cancel => {
                self.fly.recording = None;
                self.register_hotkeys();
            }
            Capture::Clear => {
                self.clear_binding(&rec);
                self.fly.recording = None;
                self.register_hotkeys();
            }
            Capture::Key(hk) => {
                self.assign(rec, hk);
                self.fly.recording = None;
                self.register_hotkeys();
            }
        }
        self.fly_render(false);
    }

    fn set_tab(&mut self, f: Flow) {
        self.fly.tab = f;
        self.fly.scroll = 0.0;
        self.fly_read_volume();
        self.fly_render(false);
    }

    fn start_record(&mut self, rec: Record) {
        if self.fly.recording.as_ref() == Some(&rec) {
            self.fly.recording = None;
        } else {
            self.fly.recording = Some(rec);
        }
        self.fly.hint = None;
        self.register_hotkeys();
    }

    fn fly_click(&mut self, h: Hit) -> After {
        match h {
            Hit::Tab(f) => self.set_tab(f),
            Hit::Gear => {
                self.fly.page = Page::Settings;
                self.fly.scroll = 0.0;
                self.autostart = win::autostart();
                if self.settings.check_updates && self.update_check_due(Duration::from_secs(3600)) {
                    self.check_for_updates();
                }
            }
            Hit::UpdateInstall => self.install_update(),
            Hit::UpdateCheck => {
                self.update_error = None;
                self.check_for_updates();
            }
            Hit::UpdateNotes => {
                win::shell_open(&crate::update::releases_page(), None);
            }
            Hit::Back => {
                self.fly.page = Page::Devices;
                self.fly.scroll = 0.0;
                if self.fly.recording.take().is_some() {
                    self.register_hotkeys();
                }
            }
            Hit::Row(i) => {
                let rows = self.rows(self.fly.tab);
                if let Some(row) = rows.get(i).filter(|r| r.connected) {
                    let d = row.dev.clone();
                    self.switch_to(&d, false);
                }
            }
            Hit::Chip(i) => {
                if let Some(row) = self.rows(self.fly.tab).into_iter().nth(i) {
                    self.start_record(Record::Device(row.r));
                }
            }
            Hit::Star(i) => {
                if let Some(row) = self.rows(self.fly.tab).into_iter().nth(i) {
                    self.toggle_fav(&row);
                }
            }
            Hit::Mute => {
                let tab = self.fly.tab;
                if let (Some((_, m)), Some(a)) = (self.fly.vol, self.audio.as_mut()) {
                    a.set_mute(tab, !m);
                }
                self.fly_read_volume();
            }
            Hit::Slider => {}
            Hit::Toggle(o) => {
                let s = &mut self.settings;
                match o {
                    Opt::Startup => {
                        win::set_autostart(!self.autostart);
                        self.autostart = win::autostart();
                    }
                    Opt::Dual => s.dual_switch = !s.dual_switch,
                    Opt::Quick => s.quick_switch = !s.quick_switch,
                    Opt::Popup => s.popup = !s.popup,
                    Opt::Disconnected => s.show_disconnected = !s.show_disconnected,
                    Opt::Disabled => s.show_disabled = !s.show_disabled,
                    Opt::AutoUpdate => s.check_updates = !s.check_updates,
                }
                if o == Opt::AutoUpdate {
                    if self.settings.check_updates {
                        self.timer(crate::app::T_UPDATE_CHECK, crate::app::UPDATE_EVERY_MS);
                        if self.update_check_due(Duration::from_secs(3600)) {
                            self.check_for_updates();
                        }
                    } else {
                        self.kill_timer(crate::app::T_UPDATE_CHECK);
                    }
                }
                if o != Opt::Startup {
                    self.settings.save();
                }
            }
            Hit::CycleChip(f) => self.start_record(Record::Cycle(f)),
            Hit::BindChip(i) => self.start_record(Record::Binding(i)),
            Hit::BindRemove(i) => {
                if i < self.settings.bindings.len() {
                    self.settings.bindings.remove(i);
                    self.settings.save();
                    self.fly.recording = None;
                    self.register_hotkeys();
                }
            }
            Hit::SoundSettings => {
                self.hide_flyout();
                win::shell_open("ms-settings:sound", None);
            }
            Hit::SoundPanel => {
                self.hide_flyout();
                win::shell_open("control.exe", Some("mmsys.cpl"));
            }
            Hit::Exit => return After::Quit,
        }
        After::Nothing
    }

    fn build_row_menu(&self, i: usize) -> Option<(windows::Win32::UI::WindowsAndMessaging::HMENU, HWND)> {
        let row = self.rows(self.fly.tab).into_iter().nth(i)?;
        // SAFETY: menu calls on a menu we own until DestroyMenu.
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let add = |id: usize, label: &str, enabled: bool| {
                let t = wide_str(label);
                let flags = if enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
                let _ = AppendMenuW(menu, flags, id, PCWSTR(t.as_ptr()));
            };
            add(1, "Set as default device", row.connected && !row.default);
            add(2, "Set as default communications device", row.connected && !row.comm);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(3, if row.fav { "Remove from favourites" } else { "Add to favourites" }, true);
            add(4, if row.binding.is_some() { "Change hotkey" } else { "Set hotkey" }, true);
            if row.binding.is_some() {
                add(5, "Remove hotkey", true);
            }
            if !row.connected && (row.fav || row.binding.is_some()) {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                add(6, "Forget this device", true);
            }
            Some((menu, self.fly.hwnd))
        }
    }

    fn row_command(&mut self, i: usize, cmd: u32) {
        let Some(row) = self.rows(self.fly.tab).into_iter().nth(i) else { return };
        match cmd {
            1 => {
                self.switch_to(&row.dev, false);
            }
            2 => self.set_comm(&row.dev),
            3 => self.toggle_fav(&row),
            4 => self.start_record(Record::Device(row.r.clone())),
            5 => {
                if let Some(b) = row.binding {
                    self.settings.bindings.remove(b);
                    self.settings.save();
                    self.register_hotkeys();
                }
            }
            6 => self.forget(&row),
            _ => {}
        }
        if self.fly.visible {
            self.fly_render(false);
        }
    }

    // ---------------------------------------------------------------- drawing

    /// Lays out (and draws, with a painter) the page; returns the height of its scrolling body.
    fn pass(&self, ui: &mut Ui, total: f32) -> f32 {
        let t = ui.t;
        if total < f32::MAX {
            let all = rect(0.0, 0.0, W, total);
            ui.fill(all, if t.backdrop { t.tint } else { t.bg });
        }
        match self.fly.page {
            Page::Devices => self.devices_page(ui, total),
            Page::Settings => self.settings_page(ui, total),
        }
    }

    fn scrollbar(&self, ui: &Ui, body: &Rect, content: f32) {
        if self.fly.max_scroll <= 0.0 {
            return;
        }
        let vis = body.bottom - body.top;
        let thumb = (vis * vis / content).max(24.0);
        let y = body.top + (vis - thumb) * (self.fly.scroll / self.fly.max_scroll);
        ui.round(rect(W - 6.0, y + 3.0, 3.0, thumb - 6.0), 1.5, ui.t.text3);
    }

    fn devices_page(&self, ui: &mut Ui, total: f32) -> f32 {
        let t = ui.t;
        let f = &ui.r.fonts;

        // Tabs: a segmented control with an accent pill under the selected side.
        let seg = rect(12.0, 12.0, W - 24.0 - 44.0, 36.0);
        ui.round(seg, 8.0, t.card);
        ui.stroke(seg, 8.0, t.stroke, 1.0);
        let half = (seg.right - seg.left - 6.0) / 2.0;
        for (k, flow) in [Flow::Render, Flow::Capture].into_iter().enumerate() {
            let r = rect(seg.left + 3.0 + k as f32 * half, seg.top + 3.0, half, 30.0);
            let h = Hit::Tab(flow);
            ui.hit(r, h);
            let sel = self.fly.tab == flow;
            if sel {
                ui.round(r, 6.0, if t.dark { Color::white(0.10) } else { Color::white(0.95) });
                ui.stroke(r, 6.0, t.stroke, 1.0);
                let cx = (r.left + r.right) / 2.0;
                ui.round(rect(cx - 8.0, r.bottom - 3.0, 16.0, 3.0), 1.5, t.accent);
            } else {
                ui.state_bg(r, 6.0, h);
            }
            let (glyph, label) = match flow {
                Flow::Render => (crate::audio::GLYPH_SPEAKERS, "Output"),
                Flow::Capture => (crate::audio::GLYPH_MIC, "Input"),
            };
            let font = if sel { &f.strong } else { &f.body };
            let lw = ui.r.measure(label, font);
            let x0 = (r.left + r.right) / 2.0 - (16.0 + 8.0 + lw) / 2.0;
            let c = if sel { t.text } else { t.text2 };
            ui.glyph(glyph, &f.icon, rect(x0, r.top, 16.0, 30.0), c);
            ui.text(label, font, rect(x0 + 24.0, r.top, lw + 4.0, 30.0), c, Align::Left);
        }
        let gear = rect(W - 12.0 - 36.0, 12.0, 36.0, 36.0);
        ui.hit(gear, Hit::Gear);
        ui.state_bg(gear, 8.0, Hit::Gear);
        ui.glyph(G_SETTINGS, &f.icon, gear, t.text);
        if self.updater.available().is_some() {
            // An update is waiting (Settings has it).
            ui.circle(gear.right - 8.0, gear.top + 8.0, 4.5, t.accent);
        }

        // Device rows.
        let footer_top = if total < f32::MAX { total - FOOTER } else { f32::MAX };
        let body = rect(0.0, HEADER, W, footer_top - HEADER);
        ui.begin_clip(body);
        let start = HEADER - self.fly.scroll;
        let mut y = start;
        let rows = self.rows(self.fly.tab);
        if rows.is_empty() {
            let msg = match self.fly.tab {
                Flow::Render => "No output devices",
                Flow::Capture => "No input devices",
            };
            ui.text(msg, &f.body, rect(0.0, y, W, 64.0), t.text3, Align::Center);
            y += 64.0;
        }
        for (i, row) in rows.iter().enumerate() {
            self.draw_row(ui, i, row, rect(8.0, y, W - 16.0, ROW_H));
            y += ROW_H + 2.0;
        }
        y += 6.0;
        ui.end_clip();
        let content = y - start;
        if total < f32::MAX {
            self.scrollbar(ui, &body, content);
            self.volume_footer(ui, footer_top);
        }
        content
    }

    fn draw_row(&self, ui: &mut Ui, i: usize, row: &Row, rr: Rect) {
        let t = ui.t;
        let f = &ui.r.fonts;
        let cy = (rr.top + rr.bottom) / 2.0;
        let h = Hit::Row(i);
        ui.hit(rr, h);
        let child = matches!(ui.hover, Some(Hit::Chip(j) | Hit::Star(j)) if j == i);
        let hovered = ui.hovered(h) || child;
        if row.default {
            ui.round(rr, 6.0, t.selected);
        }
        if row.connected {
            if ui.is_pressed(h) {
                ui.round(rr, 6.0, t.pressed);
            } else if hovered {
                ui.round(rr, 6.0, t.hover);
            }
        }
        if row.default {
            ui.round(rect(rr.left + 3.0, cy - 9.0, 3.0, 18.0), 1.5, t.accent);
        }
        let fg = if row.connected { t.text } else { t.text3 };
        let icon_c = if row.default { t.accent } else if row.connected { t.text2 } else { t.text3 };
        ui.glyph(row.dev.glyph(), &f.icon_big, rect(rr.left + 12.0, cy - 14.0, 28.0, 28.0), icon_c);

        // Right side: favourite star, then the hotkey chip.
        let mut right = rr.right - 6.0;
        let star = rect(right - 30.0, cy - 15.0, 30.0, 30.0);
        ui.hit(star, Hit::Star(i));
        if row.fav || hovered {
            ui.state_bg(star, 6.0, Hit::Star(i));
            let (g, c) = if row.fav { (G_STAR_ON, t.accent) } else { (G_STAR, t.text2) };
            ui.glyph(g, &f.icon, star, c);
        }
        right -= 34.0;
        let recording = matches!(&self.fly.recording, Some(Record::Device(r)) if self.ref_is(r, &row.dev, row.connected) || *r == row.r);
        let chip = if recording {
            Some(Chip::Recording(self.fly.hint))
        } else if let Some(b) = row.binding {
            let failed = self.failed.get(b).copied().unwrap_or(false);
            Some(Chip::Key(self.settings.bindings[b].key.label(), failed))
        } else if hovered {
            Some(Chip::Add)
        } else {
            None
        };
        let chip_left = match chip {
            Some(c) => self.chip(ui, right, cy, Hit::Chip(i), c).left,
            None => {
                // Keep the spot clickable so moving onto it shows the button.
                ui.hit(rect(right - 30.0, cy - 15.0, 30.0, 30.0), Hit::Chip(i));
                right
            }
        };

        let tx = rr.left + 52.0;
        let tw = chip_left - 8.0 - tx;
        let font = if row.default { &f.strong } else { &f.body };
        ui.text(row.dev.title(), font, rect(tx, rr.top + 8.0, tw, 21.0), fg, Align::Left);
        let mut sub = row.dev.subtitle().to_string();
        let mut extra = |s: &str| {
            if !sub.is_empty() {
                sub.push_str("  ·  ");
            }
            sub.push_str(s);
        };
        if !row.connected {
            extra(if row.dev.state & DISABLED != 0 { "Disabled" } else { "Not connected" });
        } else if row.comm && !row.default {
            extra("Communications");
        } else if row.default && !row.comm {
            extra("Default");
        }
        ui.text(&sub, &f.small, rect(tx, rr.top + 29.0, tw, 18.0), if row.connected { t.text2 } else { t.text3 }, Align::Left);
    }

    /// A hotkey chip whose right edge is at `right`, centred on `cy`; returns where it went.
    fn chip(&self, ui: &mut Ui, right: f32, cy: f32, h: Hit, kind: Chip) -> Rect {
        let t = ui.t;
        let f = &ui.r.fonts;
        match kind {
            Chip::Add => {
                let r = rect(right - 30.0, cy - 15.0, 30.0, 30.0);
                ui.hit(r, h);
                ui.state_bg(r, 6.0, h);
                ui.glyph(G_KEYBOARD, &f.icon, r, t.text2);
                r
            }
            Chip::Key(label, failed) => {
                let w = ui.r.measure(&label, &f.small_strong) + 20.0;
                let r = rect(right - w, cy - 12.0, w, 24.0);
                ui.hit(r, h);
                ui.round(r, 6.0, t.card);
                ui.state_bg(r, 6.0, h);
                let c = if failed { t.danger } else { t.text };
                ui.stroke(r, 6.0, if failed { t.danger } else { t.stroke }, 1.0);
                ui.text(&label, &f.small_strong, r, c, Align::Center);
                r
            }
            Chip::Set => {
                let label = "Set";
                let w = ui.r.measure(label, &f.small_strong) + 24.0;
                let r = rect(right - w, cy - 12.0, w, 24.0);
                ui.hit(r, h);
                ui.state_bg(r, 6.0, h);
                ui.stroke(r, 6.0, t.stroke, 1.0);
                ui.text(label, &f.small_strong, r, t.text2, Align::Center);
                r
            }
            Chip::Recording(hint) => {
                let label = hint.unwrap_or("Press a shortcut…");
                let w = ui.r.measure(label, &f.small_strong) + 20.0;
                let r = rect(right - w, cy - 12.0, w, 24.0);
                ui.hit(r, h);
                ui.round(r, 6.0, t.accent.alpha(0.12));
                ui.stroke(r, 6.0, t.accent, 1.5);
                ui.text(label, &f.small_strong, r, t.accent, Align::Center);
                r
            }
        }
    }

    fn volume_footer(&self, ui: &mut Ui, top: f32) {
        let t = ui.t;
        let f = &ui.r.fonts;
        ui.line(12.0, top + 0.5, W - 12.0, top + 0.5, t.divider);
        let cy = top + FOOTER / 2.0;
        let flow = self.fly.tab;
        let Some((vol, muted)) = self.fly.vol.filter(|_| self.snap.default_device(flow).is_some()) else {
            let msg = match flow {
                Flow::Render => "No output device",
                Flow::Capture => "No input device",
            };
            ui.text(msg, &f.small, rect(12.0, top, W - 24.0, FOOTER), t.text3, Align::Center);
            return;
        };
        let mb = rect(14.0, cy - 18.0, 36.0, 36.0);
        ui.hit(mb, Hit::Mute);
        ui.state_bg(mb, 6.0, Hit::Mute);
        let glyph = match flow {
            Flow::Capture if muted => G_MIC_OFF,
            Flow::Capture => crate::audio::GLYPH_MIC,
            Flow::Render if muted => G_MUTE,
            Flow::Render if vol <= 0.0 => G_VOL0,
            Flow::Render if vol < 0.34 => G_VOL1,
            Flow::Render if vol < 0.67 => G_VOL2,
            Flow::Render => G_VOL3,
        };
        ui.glyph(glyph, &f.icon, mb, if muted { t.text2 } else { t.text });

        let span = SLIDER_R - SLIDER_L;
        ui.hit(rect(SLIDER_L - 12.0, cy - 18.0, span + 24.0, 36.0), Hit::Slider);
        let x = SLIDER_L + span * vol;
        let fill = if muted { t.text3 } else { t.accent };
        ui.round(rect(SLIDER_L, cy - 2.0, span, 4.0), 2.0, t.track);
        if x > SLIDER_L {
            ui.round(rect(SLIDER_L, cy - 2.0, x - SLIDER_L, 4.0), 2.0, fill);
        }
        ui.circle(x, cy, 10.0, t.thumb);
        ui.ring(x, cy, 10.0, t.stroke, 1.0);
        let inner = if self.fly.dragging {
            5.0
        } else if ui.hovered(Hit::Slider) {
            7.5
        } else {
            6.0
        };
        ui.circle(x, cy, inner, fill);
        let pct = format!("{}", (vol * 100.0).round() as i32);
        ui.text(&pct, &f.body, rect(W - 54.0, cy - 12.0, 40.0, 24.0), t.text, Align::Right);
    }

    fn settings_page(&self, ui: &mut Ui, total: f32) -> f32 {
        let t = ui.t;
        let f = &ui.r.fonts;
        let back = rect(12.0, 12.0, 36.0, 36.0);
        ui.hit(back, Hit::Back);
        ui.state_bg(back, 8.0, Hit::Back);
        ui.glyph(G_BACK, &f.icon, back, t.text);
        ui.text("Settings", &f.title, rect(58.0, 12.0, 200.0, 36.0), t.text, Align::Left);

        let body = rect(0.0, HEADER, W, if total < f32::MAX { total - HEADER } else { f32::MAX });
        ui.begin_clip(body);
        let start = HEADER - self.fly.scroll;
        let mut y = start;
        let s = &self.settings;
        let toggles: [(Opt, &str, Option<&str>, bool); 6] = [
            (Opt::Startup, "Start with Windows", None, self.autostart),
            (Opt::Dual, "Switch the communications device too", Some("Calls follow the device you pick"), s.dual_switch),
            (Opt::Quick, "Left-click on the tray icon switches", Some("Next favourite output, instead of this panel"), s.quick_switch),
            (Opt::Popup, "Show a pop-up when a hotkey switches", None, s.popup),
            (Opt::Disconnected, "Show disconnected devices", None, s.show_disconnected),
            (Opt::Disabled, "Show disabled devices", None, s.show_disabled),
        ];
        for (opt, label, sub, on) in toggles {
            y = self.toggle_row(ui, y, opt, label, sub, on);
        }

        y += 6.0;
        ui.line(20.0, y + 0.5, W - 20.0, y + 0.5, t.divider);
        y += 8.0;
        ui.text("Hotkeys", &f.strong, rect(20.0, y, 200.0, 28.0), t.text, Align::Left);
        y += 30.0;

        for flow in [Flow::Render, Flow::Capture] {
            let label = match flow {
                Flow::Render => "Next output device",
                Flow::Capture => "Next input device",
            };
            let r = rect(8.0, y, W - 16.0, 40.0);
            let cy = y + 20.0;
            ui.text(label, &f.body, rect(20.0, y, W - 160.0, 40.0), t.text, Align::Left);
            let h = Hit::CycleChip(flow);
            let rec = Record::Cycle(flow);
            let kind = if self.fly.recording.as_ref() == Some(&rec) {
                Chip::Recording(self.fly.hint)
            } else {
                match self.binding_for(&rec) {
                    Some(b) => Chip::Key(self.settings.bindings[b].key.label(), self.failed.get(b).copied().unwrap_or(false)),
                    None => Chip::Set,
                }
            };
            self.chip(ui, r.right - 12.0, cy, h, kind);
            y += 42.0;
        }

        let mut any = false;
        for (i, b) in s.bindings.iter().enumerate() {
            let Action::Device(r) = &b.action else { continue };
            any = true;
            let row = rect(8.0, y, W - 16.0, 52.0);
            let cy = y + 26.0;
            let found = r.resolve(&self.snap).cloned();
            let dev = found
                .clone()
                .or_else(|| self.snap.known(r.flow, &r.id).cloned())
                .unwrap_or_else(|| Device::ghost(r.flow, &r.id, &r.name));
            let connected = found.is_some();
            let fg = if connected { t.text } else { t.text2 };
            ui.glyph(dev.glyph(), &f.icon, rect(16.0, cy - 12.0, 24.0, 24.0), if connected { t.text2 } else { t.text3 });
            let failed = self.failed.get(i).copied().unwrap_or(false);
            // Remove button, then the chip.
            let x_btn = rect(row.right - 34.0, cy - 15.0, 30.0, 30.0);
            ui.hit(x_btn, Hit::BindRemove(i));
            ui.state_bg(x_btn, 6.0, Hit::BindRemove(i));
            ui.glyph(G_CLOSE, &f.icon_small, x_btn, t.text2);
            let rec = Record::Binding(i);
            let kind = if self.fly.recording.as_ref() == Some(&rec) {
                Chip::Recording(self.fly.hint)
            } else {
                Chip::Key(b.key.label(), failed)
            };
            let chip = self.chip(ui, x_btn.left - 4.0, cy, Hit::BindChip(i), kind);
            let tw = chip.left - 8.0 - 48.0;
            ui.text(dev.title(), &f.body, rect(48.0, y + 7.0, tw, 20.0), fg, Align::Left);
            let mut sub = r.flow.label().to_string();
            if !dev.subtitle().is_empty() {
                sub = format!("{sub}  ·  {}", dev.subtitle());
            }
            let (sub, sc) = if failed {
                ("In use by another program".to_string(), t.danger)
            } else if !connected {
                (format!("{sub}  ·  Not connected"), t.text3)
            } else {
                (sub, t.text2)
            };
            ui.text(&sub, &f.small, rect(48.0, y + 27.0, tw, 18.0), sc, Align::Left);
            y += 54.0;
        }
        if !any {
            ui.text(
                "Tip: hover a device and click its keyboard button.",
                &f.small,
                rect(20.0, y, W - 40.0, 32.0),
                t.text3,
                Align::Left,
            );
            y += 34.0;
        }

        y += 6.0;
        ui.line(20.0, y + 0.5, W - 20.0, y + 0.5, t.divider);
        y += 8.0;
        y = self.updates_section(ui, y);

        y += 6.0;
        ui.line(20.0, y + 0.5, W - 20.0, y + 0.5, t.divider);
        y += 8.0;
        let mut x = 12.0;
        for (h, g, label) in [(Hit::SoundSettings, G_OPEN, "Sound settings"), (Hit::SoundPanel, G_OPEN, "Control panel")] {
            let w = ui.r.measure(label, &f.body) + 44.0;
            let r = rect(x, y, w, 36.0);
            ui.hit(r, h);
            ui.state_bg(r, 6.0, h);
            ui.glyph(g, &f.icon_small, rect(r.left + 8.0, y, 20.0, 36.0), t.text2);
            ui.text(label, &f.body, rect(r.left + 32.0, y, w - 36.0, 36.0), t.text, Align::Left);
            x += w + 4.0;
        }
        let ew = ui.r.measure("Exit", &f.body) + 44.0;
        let er = rect(W - 12.0 - ew, y, ew, 36.0);
        ui.hit(er, Hit::Exit);
        ui.state_bg(er, 6.0, Hit::Exit);
        ui.glyph(G_POWER, &f.icon_small, rect(er.left + 8.0, y, 20.0, 36.0), t.text2);
        ui.text("Exit", &f.body, rect(er.left + 32.0, y, ew - 36.0, 36.0), t.text, Align::Left);
        y += 44.0;
        ui.end_clip();
        let content = y - start;
        if total < f32::MAX {
            self.scrollbar(ui, &body, content);
        }
        content
    }

    /// "Updates": the automatic check, and a card with where things stand and what can be done.
    fn updates_section(&self, ui: &mut Ui, mut y: f32) -> f32 {
        let t = ui.t;
        let f = &ui.r.fonts;
        ui.text("Updates", &f.strong, rect(20.0, y, 200.0, 28.0), t.text, Align::Left);
        y += 30.0;
        y = self.toggle_row(ui, y, Opt::AutoUpdate, "Check for updates automatically", None, self.settings.check_updates);

        let up = &self.updater;
        let current = crate::VERSION;
        let you_have = format!("You have {current}");
        let card_of = |glyph, gc, title: String, sub: String, link, button| UpdateCard { glyph, gc, title, sub, link, button };
        let UpdateCard { glyph, gc, title, sub, link, button } =
            if up.is_downloading() {
                let pct = up.download_progress().round() as i32;
                let v = up.available().map(|v| v.to_string()).unwrap_or_default();
                card_of(G_DOWNLOAD, t.accent, format!("Downloading {v}…"), format!("{pct}%"), false, None)
            } else if up.is_checking() {
                card_of(G_SYNC, t.text2, "Checking for updates…".into(), you_have, false, None)
            } else if let Some(v) = up.available() {
                match &self.update_error {
                    Some(e) => card_of(G_WARNING, t.danger, format!("{v} didn't install"), e.clone(), false, Some((Hit::UpdateInstall, "Try again", true))),
                    None => card_of(G_DOWNLOAD, t.accent, format!("SwitchForm {v} is available"), "What's new".into(), true, Some((Hit::UpdateInstall, "Install", true))),
                }
            } else {
                match up.last_result() {
                    Some(r) if r.failed => {
                        card_of(G_WARNING, t.warn, "Couldn't check for updates".into(), r.message.clone(), false, Some((Hit::UpdateCheck, "Try again", false)))
                    }
                    // A newer release whose signature or files don't check out: never offered.
                    Some(r) if r.is_update_available => {
                        card_of(G_WARNING, t.warn, "An update was found but not trusted".into(), r.message.clone(), false, Some((Hit::UpdateCheck, "Check again", false)))
                    }
                    Some(_) => {
                        let ago = up.last_check().map(|c| ago(c.elapsed())).unwrap_or_default();
                        card_of(G_CHECK, t.accent, "You're up to date".into(), format!("Version {current} · checked {ago}"), false, Some((Hit::UpdateCheck, "Check now", false)))
                    }
                    None => card_of(G_SYNC, t.text2, format!("SwitchForm {current}"), "Not checked yet".into(), false, Some((Hit::UpdateCheck, "Check now", false))),
                }
            };

        let card = rect(8.0, y + 2.0, W - 16.0, 60.0);
        let cy = (card.top + card.bottom) / 2.0;
        ui.round(card, 8.0, t.card);
        ui.stroke(card, 8.0, t.stroke, 1.0);
        ui.glyph(glyph, &f.icon_big, rect(card.left + 12.0, cy - 14.0, 28.0, 28.0), gc);
        let mut text_right = card.right - 12.0;
        if let Some((h, label, accent)) = button {
            let w = ui.r.measure(label, &f.strong) + 28.0;
            let b = rect(card.right - 12.0 - w, cy - 16.0, w, 32.0);
            ui.hit(b, h);
            if accent {
                let a = if ui.is_pressed(h) { 0.78 } else if ui.hovered(h) { 0.9 } else { 1.0 };
                ui.round(b, 6.0, t.accent.alpha(a));
                ui.text(label, &f.strong, b, t.on_accent, Align::Center);
            } else {
                ui.round(b, 6.0, if t.dark { Color::white(0.06) } else { Color::white(0.9) });
                ui.state_bg(b, 6.0, h);
                ui.stroke(b, 6.0, t.stroke, 1.0);
                ui.text(label, &f.body, b, t.text, Align::Center);
            }
            text_right = b.left - 10.0;
        }
        let tx = card.left + 50.0;
        let tw = text_right - tx;
        ui.text(&title, &f.strong, rect(tx, card.top + 10.0, tw, 20.0), t.text, Align::Left);
        let sub_r = rect(tx, card.top + 31.0, tw, 18.0);
        if link {
            let lw = ui.r.measure(&sub, &f.small) + 18.0;
            let lr = rect(tx - 2.0, sub_r.top, lw.min(tw), 18.0);
            ui.hit(lr, Hit::UpdateNotes);
            let c = if ui.hovered(Hit::UpdateNotes) { t.text } else { t.accent };
            ui.text(&sub, &f.small, rect(tx, sub_r.top, lw, 18.0), c, Align::Left);
            ui.glyph(G_OPEN, &f.icon_small, rect(tx + lw - 16.0, sub_r.top, 14.0, 18.0), c);
            if ui.hovered(Hit::UpdateNotes) {
                ui.line(tx, sub_r.bottom - 2.0, tx + lw - 18.0, sub_r.bottom - 2.0, c);
            }
        } else {
            ui.text(&sub, &f.small, sub_r, t.text2, Align::Left);
        }
        y + 66.0
    }

    fn toggle_row(&self, ui: &mut Ui, y: f32, opt: Opt, label: &str, sub: Option<&str>, on: bool) -> f32 {
        let t = ui.t;
        let f = &ui.r.fonts;
        let h = if sub.is_some() { 54.0 } else { 42.0 };
        let r = rect(8.0, y, W - 16.0, h);
        let hit = Hit::Toggle(opt);
        ui.hit(r, hit);
        ui.state_bg(r, 6.0, hit);
        let tw = W - 16.0 - 12.0 - 64.0;
        match sub {
            Some(s) => {
                ui.text(label, &f.body, rect(20.0, y + 8.0, tw, 20.0), t.text, Align::Left);
                ui.text(s, &f.small, rect(20.0, y + 28.0, tw, 18.0), t.text2, Align::Left);
            }
            None => ui.text(label, &f.body, rect(20.0, y, tw, h), t.text, Align::Left),
        }
        let cy = y + h / 2.0;
        let sw = rect(r.right - 12.0 - 40.0, cy - 10.0, 40.0, 20.0);
        let knob = if ui.hovered(hit) { 7.0 } else { 6.0 };
        if on {
            ui.round(sw, 10.0, t.accent);
            ui.circle(sw.right - 10.0, cy, knob, t.on_accent);
        } else {
            ui.stroke(sw, 10.0, t.text2, 1.0);
            ui.circle(sw.left + 10.0, cy, knob, t.text2);
        }
        y + h + 2.0
    }
}

/// The right-click menu of a device row (runs after the app state is released).
pub fn row_menu(i: usize, pt: POINT) {
    let Some(Some((menu, hwnd))) = with_app(|a| a.build_row_menu(i)) else {
        return;
    };
    // SAFETY: a menu we own, shown from our own window.
    let cmd = unsafe {
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY).0, pt.x, pt.y, hwnd, None);
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    };
    if cmd != 0 {
        with_app(|a| a.row_command(i, cmd));
    }
}

// ---------------------------------------------------------------- recording hook

// While a hotkey is being recorded, a low-level keyboard hook sees keys before Windows hands them to another
// program's hotkey (AudioSwitcher still holding Ctrl+Alt+S, say), so any combination can be recorded; it then
// shows as "in use" until that program lets go. Keys are kept from everything else while recording, the Win
// key included so the Start menu doesn't open. The hook exists only while recording.
static HOOK: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static HOOK_TARGET: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static WIN_DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_record_hook(on: bool, target: HWND) {
    use std::sync::atomic::Ordering;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{HHOOK, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL};
    let current = HOOK.load(Ordering::Relaxed);
    if on && current == 0 {
        HOOK_TARGET.store(target.0 as isize, Ordering::Relaxed);
        WIN_DOWN.store(false, Ordering::Relaxed);
        // SAFETY: a hook procedure in this module, removed when recording ends.
        let h = unsafe {
            let module = GetModuleHandleW(None).unwrap_or_default();
            SetWindowsHookExW(WH_KEYBOARD_LL, Some(record_hook), Some(module.into()), 0)
        };
        match h {
            Ok(h) => HOOK.store(h.0 as isize, Ordering::Relaxed),
            Err(e) => win::log(&format!("recording hook unavailable, using window keys: {e}")),
        }
    } else if !on && current != 0 {
        HOOK.store(0, Ordering::Relaxed);
        // SAFETY: the hook we installed.
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(current as *mut core::ffi::c_void));
        }
    }
}

unsafe extern "system" fn record_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    use std::sync::atomic::Ordering;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{CallNextHookEx, HC_ACTION, KBDLLHOOKSTRUCT, PostMessageW};
    if code == HC_ACTION as i32 && HOOK.load(Ordering::Relaxed) != 0 {
        // SAFETY: for HC_ACTION, lParam points to a KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let msg = wp.0 as u32;
        let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let vk = k.vkCode;
        if vk == 0x5B || vk == 0x5C {
            WIN_DOWN.store(down, Ordering::Relaxed);
            return LRESULT(1);
        }
        if !hotkey::is_modifier(vk) {
            if down {
                // SAFETY: plain calls; PostMessage only queues.
                unsafe {
                    let held = |k: i32| GetAsyncKeyState(k) < 0;
                    let mut mods = 0;
                    if held(0x11) {
                        mods |= hotkey::MOD_CONTROL;
                    }
                    if held(0x12) {
                        mods |= hotkey::MOD_ALT;
                    }
                    if held(0x10) {
                        mods |= hotkey::MOD_SHIFT;
                    }
                    if WIN_DOWN.load(Ordering::Relaxed) {
                        mods |= hotkey::MOD_WIN;
                    }
                    let target = HWND(HOOK_TARGET.load(Ordering::Relaxed) as *mut core::ffi::c_void);
                    let _ = PostMessageW(Some(target), WM_APP_KEY, WPARAM(vk as usize), LPARAM(mods as isize));
                }
            }
            return LRESULT(1);
        }
    }
    // SAFETY: passing the event on.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// What the Updates card shows: an icon and its colour, two lines (the second may be a link to the release notes),
/// and a button (what it does, its label, whether it's the accent-coloured main action).
struct UpdateCard {
    glyph: char,
    gc: Color,
    title: String,
    sub: String,
    link: bool,
    button: Option<(Hit, &'static str, bool)>,
}

/// "just now", "5 minutes ago", "3 hours ago".
fn ago(d: Duration) -> String {
    let m = d.as_secs() / 60;
    match m {
        0 => "just now".into(),
        1 => "a minute ago".into(),
        2..=59 => format!("{m} minutes ago"),
        60..=119 => "an hour ago".into(),
        _ => format!("{} hours ago", m / 60),
    }
}
