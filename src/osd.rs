//! The switch pop-up: a small card at the bottom of the screen, like Windows' own volume pop-up, saying which
//! device a hotkey switched to (or that its device isn't connected). Never takes focus, and never shows over
//! an exclusive full-screen game.

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, MONITOR_DEFAULTTONEAREST, MonitorFromPoint, MonitorFromWindow, PAINTSTRUCT};
use windows::Win32::UI::Shell::{QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetCursorPos, GetForegroundWindow, HTCLIENT, HWND_TOPMOST, MA_NOACTIVATE,
    SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, WM_ERASEBKGND, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_NCCALCSIZE, WM_NCHITTEST, WM_PAINT, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_THICKFRAME,
};
use windows::core::{PCWSTR, w};

use crate::app::{App, T_OSD_GONE, T_OSD_HIDE, guarded, with_app};
use crate::audio::{Device, split_name};
use crate::gfx::{Align, Canvas, rect};
use crate::win;

pub const CLASS: PCWSTR = w!("SwitchForm.Popup");

const H: f32 = 64.0;
const G_WARNING: char = '\u{E7BA}';
const G_INFO: char = '\u{E946}';
const G_CHECK: char = '\u{E73E}';

pub enum Note {
    Switched(Device),
    /// A hotkey's device isn't connected (its stored name).
    Missing(String),
    /// Windows refused the switch (the device's name).
    Failed(String),
    Info(String),
    /// SwitchForm was just updated to this version.
    Updated(String),
}

pub struct Osd {
    pub hwnd: HWND,
    pub canvas: Option<Canvas>,
    pub visible: bool,
}

impl Osd {
    pub fn new(hwnd: HWND) -> Osd {
        Osd {
            hwnd,
            canvas: None,
            visible: false,
        }
    }
}

pub fn create(instance: HINSTANCE) -> HWND {
    // SAFETY: window creation on the UI thread.
    unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("SwitchForm"),
            WS_POPUP | WS_THICKFRAME,
            0,
            0,
            300,
            64,
            None,
            None,
            Some(instance),
            None,
        )
        .unwrap_or_default()
    }
}

pub unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    guarded(hwnd, msg, wp, lp, |hwnd, msg, wp, lp| {
        // SAFETY (whole block): default handling and plain calls on our own window.
        unsafe {
            match msg {
                WM_NCCALCSIZE if wp.0 != 0 => LRESULT(0),
                WM_NCHITTEST => LRESULT(HTCLIENT as isize),
                WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
                WM_ERASEBKGND => LRESULT(1),
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    BeginPaint(hwnd, &mut ps);
                    let _ = EndPaint(hwnd, &ps);
                    LRESULT(0)
                }
                WM_LBUTTONUP => {
                    with_app(|a| a.osd_hide());
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wp, lp),
            }
        }
    })
}

impl App {
    pub fn osd_show(&mut self, note: Note) {
        // SAFETY: plain call.
        if let Ok(state) = unsafe { SHQueryUserNotificationState() } {
            if state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_PRESENTATION_MODE {
                return;
            }
        }
        if !self.ensure_gfx() {
            return;
        }
        if self.osd.canvas.is_none() {
            match Canvas::new(self.gfx.as_ref().unwrap(), self.osd.hwnd) {
                Ok(c) => self.osd.canvas = Some(c),
                Err(e) => {
                    win::log(&format!("pop-up canvas failed: {e}"));
                    self.drop_gfx();
                    return;
                }
            }
        }
        let t = &self.theme;
        let (glyph, title, sub, color) = match &note {
            Note::Switched(d) => (d.glyph(), d.title().to_string(), d.subtitle().to_string(), t.accent),
            Note::Missing(name) => {
                let (desc, iface) = split_name(name);
                let what = if iface.is_empty() { desc } else { format!("{desc} ({iface})") };
                (G_WARNING, "Not connected".to_string(), what, t.warn)
            }
            Note::Failed(name) => (G_WARNING, "Couldn't switch".to_string(), name.clone(), t.danger),
            Note::Info(s) => (G_INFO, s.clone(), String::new(), t.text2),
            Note::Updated(v) => (G_CHECK, "SwitchForm was updated".to_string(), format!("Version {v}"), t.accent),
        };

        // The monitor the user is looking at: the foreground window's, else the cursor's.
        // SAFETY: plain calls.
        let m = unsafe {
            let fg = GetForegroundWindow();
            let handle = if fg.0.is_null() {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
            };
            win::monitor_info(handle)
        };
        let scale = m.dpi as f32 / 96.0;
        let r = self.gfx.as_ref().unwrap();
        let f = &r.fonts;
        let text_w = r.measure(&title, &f.strong).max(r.measure(&sub, &f.small));
        let w = (text_w + 68.0 + 24.0).clamp(220.0, 440.0);
        let (w_px, h_px) = ((w * scale).round() as i32, (H * scale).round() as i32);
        let x = (m.work.left + m.work.right) / 2 - w_px / 2;
        let lift = (56.0 * scale) as i32;
        let y = if m.work.top > m.full.top { m.work.top + lift } else { m.work.bottom - h_px - lift };

        let mut canvas = self.osd.canvas.take().unwrap();
        let res = canvas.draw(r, w_px as u32, h_px as u32, m.dpi, |p| {
            // Painted fully: the window never activates, so the acrylic would show as flat anyway.
            p.fill(rect(0.0, 0.0, w, H), t.bg);
            p.circle(36.0, H / 2.0, 20.0, color.alpha(0.16));
            p.glyph(glyph, &f.icon_big, rect(16.0, H / 2.0 - 20.0, 40.0, 40.0), color);
            if sub.is_empty() {
                p.text(&title, &f.strong, rect(68.0, 0.0, w - 84.0, H), t.text, Align::Left);
            } else {
                p.text(&title, &f.strong, rect(68.0, 11.0, w - 84.0, 22.0), t.text, Align::Left);
                p.text(&sub, &f.small, rect(68.0, 33.0, w - 84.0, 18.0), t.text2, Align::Left);
            }
        });
        canvas.fade(r, 1.0, 1.0, 0);
        self.osd.canvas = Some(canvas);
        if let Err(e) = res {
            win::log(&format!("drawing the pop-up failed: {e}"));
            self.drop_gfx();
            return;
        }
        // SAFETY: our own window.
        unsafe {
            let _ = SetWindowPos(self.osd.hwnd, Some(HWND_TOPMOST), x, y, w_px, h_px, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
        self.osd.visible = true;
        self.kill_timer(T_OSD_GONE);
        self.timer(T_OSD_HIDE, 1600);
    }

    pub fn osd_fade_out(&mut self) {
        self.kill_timer(T_OSD_HIDE);
        if let (Some(c), Some(r)) = (&self.osd.canvas, &self.gfx) {
            c.fade(r, 1.0, 0.0, 180);
        }
        self.timer(T_OSD_GONE, 200);
    }

    pub fn osd_hide(&mut self) {
        self.kill_timer(T_OSD_HIDE);
        self.kill_timer(T_OSD_GONE);
        if self.osd.visible {
            // SAFETY: our own window.
            unsafe {
                let _ = ShowWindow(self.osd.hwnd, SW_HIDE);
            }
            self.osd.visible = false;
        }
    }
}
