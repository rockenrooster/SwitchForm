//! Colours from the Windows theme: dark or light apps and taskbar, the accent colour, and whether the acrylic
//! backdrop is available. Values follow Windows 11's Fluent palette, with hover and pressed states made a
//! little stronger so they are easy to see.

use crate::win;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

/// sRGB colour with straight alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }
    pub const fn white(a: f32) -> Color {
        Color { r: 1.0, g: 1.0, b: 1.0, a }
    }
    pub const fn black(a: f32) -> Color {
        Color { r: 0.0, g: 0.0, b: 0.0, a }
    }
    pub const fn alpha(self, a: f32) -> Color {
        Color { r: self.r, g: self.g, b: self.b, a }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub taskbar_light: bool,
    /// The acrylic system backdrop shows behind the flyout (Windows 11 22H2+, transparency effects on).
    pub backdrop: bool,
    pub accent: Color,
    pub on_accent: Color,
    pub text: Color,
    pub text2: Color,
    pub text3: Color,
    pub hover: Color,
    pub pressed: Color,
    pub selected: Color,
    pub card: Color,
    pub stroke: Color,
    pub divider: Color,
    /// Window background where there is no backdrop.
    pub bg: Color,
    /// Painted over the acrylic, to keep text readable over busy wallpapers.
    pub tint: Color,
    pub track: Color,
    pub thumb: Color,
    pub danger: Color,
    pub warn: Color,
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

impl Theme {
    pub fn load() -> Theme {
        let dword = |name| win::reg_dword(HKEY_CURRENT_USER, PERSONALIZE, name);
        let dark = dword("AppsUseLightTheme").map(|v| v == 0).unwrap_or(false);
        let taskbar_light = dword("SystemUsesLightTheme").map(|v| v != 0).unwrap_or(false);
        let transparency = dword("EnableTransparency").map(|v| v != 0).unwrap_or(true);
        let backdrop = win::build() >= 22621 && transparency;
        let accent = accent(dark);
        if dark {
            Theme {
                dark,
                taskbar_light,
                backdrop,
                accent,
                on_accent: Color::black(1.0),
                text: Color::white(1.0),
                text2: Color::white(0.79),
                text3: Color::white(0.55),
                hover: Color::white(0.09),
                pressed: accent.alpha(0.30),
                selected: accent.alpha(0.15),
                card: Color::white(0.06),
                stroke: Color::white(0.10),
                divider: Color::white(0.09),
                bg: Color::rgb(0x20, 0x20, 0x20),
                tint: Color::rgb(0x1C, 0x1C, 0x1C).alpha(0.30),
                track: Color::white(0.42),
                thumb: Color::rgb(0x45, 0x45, 0x45),
                danger: Color::rgb(0xFF, 0x99, 0xA4),
                warn: Color::rgb(0xFC, 0xE1, 0x00),
            }
        } else {
            Theme {
                dark,
                taskbar_light,
                backdrop,
                accent,
                on_accent: Color::white(1.0),
                text: Color::black(0.90),
                text2: Color::black(0.62),
                text3: Color::black(0.45),
                hover: Color::black(0.06),
                pressed: accent.alpha(0.22),
                selected: accent.alpha(0.12),
                card: Color::white(0.70),
                stroke: Color::black(0.09),
                divider: Color::black(0.08),
                bg: Color::rgb(0xF3, 0xF3, 0xF3),
                tint: Color::rgb(0xF6, 0xF6, 0xF6).alpha(0.30),
                track: Color::black(0.45),
                thumb: Color::white(1.0),
                danger: Color::rgb(0xC4, 0x2B, 0x1C),
                warn: Color::rgb(0x9D, 0x5D, 0x00),
            }
        }
    }
}

/// The accent shade Windows 11 uses for fills: Light 2 in dark mode, Dark 1 in light mode.
fn accent(dark: bool) -> Color {
    let palette = win::reg_binary(
        HKEY_CURRENT_USER,
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent",
        "AccentPalette",
    );
    if let Some(p) = palette.filter(|p| p.len() >= 32) {
        let i = if dark { 4 } else { 16 };
        return Color::rgb(p[i], p[i + 1], p[i + 2]);
    }
    if dark {
        Color::rgb(0x60, 0xCD, 0xFF)
    } else {
        Color::rgb(0x00, 0x5F, 0xB8)
    }
}
