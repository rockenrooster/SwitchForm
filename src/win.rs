//! Small Windows helpers: strings, paths, the registry, start-up with Windows, the log.

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use windows::Win32::Foundation::{ERROR_SUCCESS, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, PWSTR, w};

/// NUL-terminated UTF-16.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Copies a string the system allocated with `CoTaskMemAlloc`, then frees it.
///
/// # Safety
/// `p` is null or a NUL-terminated string from `CoTaskMemAlloc` that nothing else frees.
pub unsafe fn take_pwstr(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: per the contract above.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// `%APPDATA%\SwitchForm`: settings and the log.
pub fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            exe_path()
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_default()
        })
        .join("SwitchForm")
}

pub fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// Appends a line to `switchform.log` (kept under 256 KB). Never fails loudly.
pub fn log(msg: &str) {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("switchform.log");
    if std::fs::metadata(&path).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = std::fs::rename(&path, dir.join("switchform.old.log"));
    }
    // SAFETY: plain call.
    let t = unsafe { GetLocalTime() };
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {msg}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        );
    }
}

pub fn install_panic_log() {
    std::panic::set_hook(Box::new(|info| log(&format!("panic: {info}"))));
}

fn reg_raw(root: HKEY, path: &str, name: &str, flags: windows::Win32::System::Registry::REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
    let (p, n) = (wide(path), wide(name));
    let mut size = 0u32;
    // SAFETY: NUL-terminated strings; the first call asks for the size, the second fills a buffer that large.
    unsafe {
        if RegGetValueW(root, PCWSTR(p.as_ptr()), PCWSTR(n.as_ptr()), flags, None, None, Some(&mut size))
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        if RegGetValueW(
            root,
            PCWSTR(p.as_ptr()),
            PCWSTR(n.as_ptr()),
            flags,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        ) != ERROR_SUCCESS
        {
            return None;
        }
        buf.truncate(size as usize);
        Some(buf)
    }
}

pub fn reg_dword(root: HKEY, path: &str, name: &str) -> Option<u32> {
    let b = reg_raw(root, path, name, RRF_RT_REG_DWORD)?;
    Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?))
}

pub fn reg_binary(root: HKEY, path: &str, name: &str) -> Option<Vec<u8>> {
    reg_raw(root, path, name, RRF_RT_REG_BINARY)
}

pub fn reg_string(root: HKEY, path: &str, name: &str) -> Option<String> {
    let b = reg_raw(root, path, name, RRF_RT_REG_SZ)?;
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    Some(String::from_utf16_lossy(&w[..end]))
}

fn reg_set_string(path: &str, name: &str, value: &str) -> bool {
    let (p, n, v) = (wide(path), wide(name), wide(value));
    // SAFETY: NUL-terminated strings; the data length includes the terminator.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(p.as_ptr()),
            PCWSTR(n.as_ptr()),
            REG_SZ.0,
            Some(v.as_ptr().cast()),
            (v.len() * 2) as u32,
        ) == ERROR_SUCCESS
    }
}

fn reg_delete(path: &str, name: &str) {
    let (p, n) = (wide(path), wide(name));
    // SAFETY: NUL-terminated strings.
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(p.as_ptr()), PCWSTR(n.as_ptr()));
    }
}

/// The Windows build number (22621 and later have the acrylic system backdrop).
pub fn build() -> u32 {
    static BUILD: OnceLock<u32> = OnceLock::new();
    *BUILD.get_or_init(|| {
        reg_string(
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
            "CurrentBuildNumber",
        )
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
    })
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const RUN_NAME: &str = "SwitchForm";

fn run_command() -> String {
    format!("\"{}\" --autostart", exe_path().display())
}

/// Starts with Windows: our Run entry exists and Task Manager's "Startup apps" hasn't disabled it.
pub fn autostart() -> bool {
    if reg_string(HKEY_CURRENT_USER, RUN, RUN_NAME).is_none() {
        return false;
    }
    // StartupApproved holds 02 (or absent) for enabled, an odd first byte for disabled.
    match reg_binary(HKEY_CURRENT_USER, APPROVED, RUN_NAME) {
        Some(b) => b.first().map(|x| x & 1 == 0).unwrap_or(true),
        None => true,
    }
}

pub fn set_autostart(on: bool) {
    if on {
        reg_set_string(RUN, RUN_NAME, &run_command());
        // Re-enable it if "Startup apps" had turned it off.
        reg_delete(APPROVED, RUN_NAME);
    } else {
        reg_delete(RUN, RUN_NAME);
    }
}

/// The Run entry follows the exe if it was moved.
pub fn heal_autostart() {
    if let Some(cmd) = reg_string(HKEY_CURRENT_USER, RUN, RUN_NAME) {
        let want = run_command();
        if cmd != want {
            reg_set_string(RUN, RUN_NAME, &want);
        }
    }
}

/// Opens a URI or program the user sees, at normal priority. False if Windows could not start it.
pub fn shell_open(file: &str, args: Option<&str>) -> bool {
    let f = wide(file);
    let a = args.map(wide);
    crate::priority::normal_for(|| {
        // SAFETY: NUL-terminated strings alive for the call.
        let r = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(f.as_ptr()),
                a.as_ref().map(|a| PCWSTR(a.as_ptr())).unwrap_or(PCWSTR::null()),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecute's success is a "handle" above 32.
        r.0 as usize > 32
    })
}

pub struct Monitor {
    pub work: RECT,
    pub full: RECT,
    pub dpi: u32,
}

pub fn monitor_at(x: i32, y: i32) -> Monitor {
    // SAFETY: plain calls with out-pointers to locals.
    unsafe {
        let handle = MonitorFromPoint(windows::Win32::Foundation::POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        monitor_info(handle)
    }
}

pub fn monitor_info(handle: HMONITOR) -> Monitor {
    // SAFETY: out-pointers to locals.
    unsafe {
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(handle, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        Monitor {
            work: mi.rcWork,
            full: mi.rcMonitor,
            dpi: dx.max(96),
        }
    }
}

/// Dark context menus to match the system (undocumented uxtheme exports, Windows 10 1903 and later; the
/// same calls Notepad++ and many tray apps make). Does nothing where they don't exist.
pub fn menu_theme(dark: bool) {
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::PCSTR;
    if build() < 18362 {
        return;
    }
    // SAFETY: the ordinals have these signatures on every build from 18362 on.
    unsafe {
        let Ok(ux) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return;
        };
        if let Some(f) = GetProcAddress(ux, PCSTR(135 as *const u8)) {
            let set_mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set_mode(if dark { 2 } else { 3 }); // ForceDark / ForceLight
        }
        if let Some(f) = GetProcAddress(ux, PCSTR(136 as *const u8)) {
            let flush: unsafe extern "system" fn() = std::mem::transmute(f);
            flush();
        }
    }
}
