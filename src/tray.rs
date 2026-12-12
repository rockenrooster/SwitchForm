//! The notification-area icon: added (and re-added after Explorer restarts), its tooltip, and an icon drawn
//! from the icon font that shows the current output (speakers, headphones, display...) in the taskbar's colour.

use std::ffi::c_void;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    HBITMAP, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLIP_DEFAULT_PRECIS, CreateBitmap,
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FW_NORMAL, GdiFlush, HGDIOBJ, OUT_TT_PRECIS,
    SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_RESPECT_QUIET_TIME, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, DestroyIcon, HICON, ICONINFO};
use windows::core::PCWSTR;

use crate::win::wide;

const ID: u32 = 1;

pub struct Tray {
    hwnd: HWND,
    pub added: bool,
    icon: HICON,
    tip: String,
}

impl Tray {
    pub fn new(hwnd: HWND) -> Tray {
        Tray {
            hwnd,
            added: false,
            icon: HICON::default(),
            tip: String::new(),
        }
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: crate::app::WM_APP_TRAY,
            hIcon: self.icon,
            ..Default::default()
        };
        let tip: Vec<u16> = self.tip.encode_utf16().take(d.szTip.len() - 1).collect();
        d.szTip[..tip.len()].copy_from_slice(&tip);
        d
    }

    /// Adds the icon (after removing any stale one). False if the taskbar isn't there yet.
    pub fn add(&mut self) -> bool {
        let mut d = self.data();
        // SAFETY: the structure is complete and lives for the calls.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            self.added = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
            if self.added {
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
        }
        self.added
    }

    /// Changes the icon and tooltip (takes ownership of `icon`).
    pub fn set(&mut self, icon: Option<HICON>, tip: &str) {
        let old = icon.map(|i| std::mem::replace(&mut self.icon, i));
        self.tip = tip.to_string();
        if self.added {
            let d = self.data();
            // SAFETY: the structure is complete and lives for the call.
            if !unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) }.as_bool() {
                // The icon went away (Explorer restarted without telling us): put it back.
                self.add();
            }
        }
        if let Some(old) = old.filter(|o| !o.is_invalid()) {
            // SAFETY: an icon we made and no longer show.
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
    }

    /// A notification from the icon (shown as a Windows toast; clicking it sends NIN_BALLOONUSERCLICK).
    pub fn notify(&mut self, title: &str, text: &str) {
        if !self.added {
            return;
        }
        let mut d = self.data();
        d.uFlags |= NIF_INFO;
        d.dwInfoFlags = NIIF_USER | NIIF_RESPECT_QUIET_TIME;
        d.hBalloonIcon = self.icon;
        let t: Vec<u16> = title.encode_utf16().take(d.szInfoTitle.len() - 1).collect();
        d.szInfoTitle[..t.len()].copy_from_slice(&t);
        let b: Vec<u16> = text.encode_utf16().take(d.szInfo.len() - 1).collect();
        d.szInfo[..b.len()].copy_from_slice(&b);
        // SAFETY: the structure is complete and lives for the call.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    pub fn remove(&mut self) {
        if self.added {
            let d = self.data();
            // SAFETY: the structure lives for the call.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            }
            self.added = false;
        }
    }

    /// Where the icon is on screen (None when it is hidden in the overflow area or not added).
    pub fn rect(&self) -> Option<RECT> {
        let id = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            ..Default::default()
        };
        // SAFETY: the structure lives for the call.
        unsafe { Shell_NotifyIconGetRect(&id).ok() }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        if !self.icon.is_invalid() {
            // SAFETY: our own icon.
            unsafe {
                let _ = DestroyIcon(self.icon);
            }
        }
    }
}

/// Draws `glyph` from `font` as a `size`×`size` icon: white for a dark taskbar, near-black for a light one.
pub fn render_icon(glyph: char, font: &str, light_taskbar: bool, size: i32) -> Option<HICON> {
    let size = size.clamp(16, 64);
    let px = glyph_pixels(glyph, font, light_taskbar, size)?;
    icon_from_pixels(&px, size)
}

fn dib(size: i32) -> Option<(HBITMAP, *mut u32)> {
    let bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    // SAFETY: out-pointer to a local; the caller deletes the bitmap.
    let dib = unsafe { CreateDIBSection(None, &bi, DIB_RGB_COLORS, &mut bits, None, 0) }.ok()?;
    Some((dib, bits as *mut u32))
}

/// The glyph as straight-alpha ARGB pixels, top row first.
pub fn glyph_pixels(glyph: char, font: &str, light_taskbar: bool, size: i32) -> Option<Vec<u32>> {
    let face = wide(font);
    // SAFETY: GDI objects are created, selected, used and deleted here; `bits` points into the DIB section,
    // which lives until DeleteObject.
    unsafe {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let Some((bmp, bits)) = dib(size) else {
            let _ = DeleteDC(dc);
            return None;
        };
        let old_bmp = SelectObject(dc, HGDIOBJ(bmp.0));
        // The icon fonts draw their glyphs on a 1-em square; a whole-pixel em keeps strokes crisp.
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_TT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            PCWSTR(face.as_ptr()),
        );
        let old_font = SelectObject(dc, HGDIOBJ(font.0));
        SetTextColor(dc, COLORREF(0x00FF_FFFF));
        SetBkMode(dc, TRANSPARENT);
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: size,
            bottom: size,
        };
        let mut buf = [0u16; 2];
        let text = glyph.encode_utf16(&mut buf);
        DrawTextW(dc, text, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        let _ = GdiFlush();

        // White-on-black coverage becomes the alpha of a solid colour (straight alpha, as icons want).
        let src = std::slice::from_raw_parts(bits, (size * size) as usize);
        let rgb: u32 = if light_taskbar { 0x1A1A1A } else { 0xFFFFFF };
        let px = src
            .iter()
            .map(|p| {
                let a = (p >> 8) & 0xFF;
                if a == 0 { 0 } else { (a << 24) | rgb }
            })
            .collect();

        SelectObject(dc, old_font);
        SelectObject(dc, old_bmp);
        let _ = DeleteObject(HGDIOBJ(font.0));
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(dc);
        Some(px)
    }
}

fn icon_from_pixels(px: &[u32], size: i32) -> Option<HICON> {
    let (color, bits) = dib(size)?;
    // SAFETY: `bits` holds size×size pixels; the bitmaps are deleted after CreateIconIndirect copied them.
    unsafe {
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits, (size * size) as usize);
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(HGDIOBJ(mask.0));
        let _ = DeleteObject(HGDIOBJ(color.0));
        icon
    }
}

/// `--preview-icons file.bmp`: every tray icon at 16, 20, 24 and 32 px on a dark and a light taskbar, blown up
/// 4× so they can be checked by eye.
pub fn preview(path: &std::path::Path) -> bool {
    use crate::audio::{GLYPH_HEADPHONES, GLYPH_HEADSET, GLYPH_MIC, GLYPH_MONITOR, GLYPH_SPEAKERS};
    let font = crate::gfx::icon_font_name(None);
    let glyphs = [GLYPH_SPEAKERS, GLYPH_HEADPHONES, GLYPH_HEADSET, GLYPH_MONITOR, GLYPH_MIC, '\u{E74F}'];
    let sizes = [16, 20, 24, 32];
    let (zoom, cell) = (4usize, 40usize);
    let w = glyphs.len() * cell * zoom;
    let h = sizes.len() * 2 * cell * zoom;
    let mut img = vec![0u32; w * h];
    for (band, light) in [false, true].into_iter().enumerate() {
        let bg: u32 = if light { 0xEEEEEE } else { 0x1C1C1C };
        for (si, &size) in sizes.iter().enumerate() {
            let row = band * sizes.len() + si;
            for (gi, &g) in glyphs.iter().enumerate() {
                let px = glyph_pixels(g, font, light, size).unwrap_or_default();
                for y in 0..cell * zoom {
                    for x in 0..cell * zoom {
                        let (sx, sy) = (x / zoom, y / zoom);
                        let mut c = bg;
                        if sx < size as usize && sy < size as usize {
                            if let Some(p) = px.get(sy * size as usize + sx) {
                                let a = p >> 24;
                                let mix = |s: u32, d: u32| (s * a + d * (255 - a)) / 255;
                                let ch = |v: u32, sh: u32| (v >> sh) & 0xFF;
                                c = (mix(ch(*p, 16), ch(bg, 16)) << 16) | (mix(ch(*p, 8), ch(bg, 8)) << 8) | mix(ch(*p, 0), ch(bg, 0));
                            }
                        }
                        img[(row * cell * zoom + y) * w + gi * cell * zoom + x] = c;
                    }
                }
            }
        }
    }
    // A plain 32-bit BMP, bottom row first.
    let mut out = Vec::with_capacity(54 + img.len() * 4);
    let size = 54 + img.len() as u32 * 4;
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(h as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in (0..h).rev() {
        for x in 0..w {
            out.extend_from_slice(&img[y * w + x].to_le_bytes());
        }
    }
    std::fs::write(path, out).is_ok()
}
