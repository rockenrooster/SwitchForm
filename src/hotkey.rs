//! Hotkeys: a modifier set plus a virtual key, their names, and turning a key press into one.

use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, MAPVK_VK_TO_CHAR, MapVirtualKeyW};

pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_SHIFT: u32 = 4;
pub const MOD_WIN: u32 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hotkey {
    pub mods: u32,
    pub vk: u32,
}

impl Hotkey {
    pub fn label(&self) -> String {
        let mut s = String::new();
        for (bit, name) in [(MOD_CONTROL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift"), (MOD_WIN, "Win")] {
            if self.mods & bit != 0 {
                s.push_str(name);
                s.push('+');
            }
        }
        s.push_str(&key_name(self.vk));
        s
    }

    /// "3,83" (modifiers, virtual key), as stored in settings.ini.
    pub fn encode(&self) -> String {
        format!("{},{}", self.mods, self.vk)
    }

    pub fn decode(s: &str) -> Option<Hotkey> {
        let (m, k) = s.trim().split_once(',')?;
        let hk = Hotkey {
            mods: m.trim().parse().ok()?,
            vk: k.trim().parse().ok()?,
        };
        (hk.vk > 0 && hk.vk < 256 && hk.mods & !0xF == 0).then_some(hk)
    }
}

/// What a key press means while a hotkey is being recorded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Capture {
    Key(Hotkey),
    /// Esc on its own.
    Cancel,
    /// Backspace or Delete on its own.
    Clear,
    /// A plain key that would get in the way of typing: needs a modifier.
    NeedsModifier,
    /// A combination Windows itself relies on (Alt+Tab, Alt+F4...).
    Reserved,
    /// A modifier on its own: keep waiting.
    Wait,
}

/// The modifiers held, as this thread's messages have seen them.
pub fn held_mods() -> u32 {
    // SAFETY: plain calls.
    let down = |k: i32| unsafe { GetKeyState(k) } < 0;
    let mut mods = 0;
    if down(0x11) {
        mods |= MOD_CONTROL;
    }
    if down(0x12) {
        mods |= MOD_ALT;
    }
    if down(0x10) {
        mods |= MOD_SHIFT;
    }
    if down(0x5B) || down(0x5C) {
        mods |= MOD_WIN;
    }
    mods
}

pub fn is_modifier(vk: u32) -> bool {
    matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

pub fn capture(vk: u32, mods: u32) -> Capture {
    match vk {
        0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5 => Capture::Wait,
        0x1B if mods == 0 => Capture::Cancel,
        0x08 | 0x2E if mods == 0 => Capture::Clear,
        _ if reserved(mods, vk) => Capture::Reserved,
        _ => {
            // Only keys nothing else uses may go alone: F13-F24, Pause, Scroll Lock, the launch keys.
            let alone = matches!(vk, 0x13 | 0x7C..=0x87 | 0x91 | 0xB4..=0xB7);
            if mods == 0 && !alone {
                Capture::NeedsModifier
            } else {
                Capture::Key(Hotkey { mods, vk })
            }
        }
    }
}

/// Shortcuts that belong to Windows: a hotkey must never take them over.
fn reserved(mods: u32, vk: u32) -> bool {
    const TAB: u32 = 0x09;
    const ESC: u32 = 0x1B;
    const SPACE: u32 = 0x20;
    const F4: u32 = 0x73;
    const DELETE: u32 = 0x2E;
    match mods {
        MOD_ALT => matches!(vk, TAB | ESC | SPACE | F4),
        m if m == MOD_ALT | MOD_SHIFT => matches!(vk, TAB | ESC),
        MOD_CONTROL => vk == ESC,
        m if m == MOD_CONTROL | MOD_SHIFT => vk == ESC,
        m if m == MOD_CONTROL | MOD_ALT => matches!(vk, TAB | DELETE),
        MOD_WIN => matches!(vk, 0x4C | 0x44 | 0x45 | 0x52 | TAB), // Win+L, D, E, R, Tab
        _ => false,
    }
}

pub fn key_name(vk: u32) -> String {
    let s = match vk {
        0x30..=0x39 | 0x41..=0x5A => return char::from(vk as u8).to_string(),
        0x70..=0x87 => return format!("F{}", vk - 0x6F),
        0x60..=0x69 => return format!("Num {}", vk - 0x60),
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num .",
        0x6F => "Num /",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x1B => "Esc",
        0x20 => "Space",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Left",
        0x26 => "Up",
        0x27 => "Right",
        0x28 => "Down",
        0x2C => "Print Screen",
        0x2D => "Insert",
        0x2E => "Delete",
        0x5D => "Menu",
        0x90 => "Num Lock",
        0x91 => "Scroll Lock",
        0xA6 => "Browser Back",
        0xA7 => "Browser Forward",
        0xA8 => "Browser Refresh",
        0xA9 => "Browser Stop",
        0xAA => "Browser Search",
        0xAB => "Browser Favorites",
        0xAC => "Browser Home",
        0xAD => "Mute",
        0xAE => "Volume Down",
        0xAF => "Volume Up",
        0xB0 => "Next Track",
        0xB1 => "Previous Track",
        0xB2 => "Stop",
        0xB3 => "Play/Pause",
        0xB4 => "Mail",
        0xB5 => "Media",
        0xB6 => "App 1",
        0xB7 => "App 2",
        _ => {
            // Punctuation keys: whatever character the current layout puts on them.
            // SAFETY: plain call.
            let ch = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
            return match char::from_u32(ch).filter(|c| !c.is_control() && *c != ' ') {
                Some(c) => c.to_uppercase().collect(),
                None => format!("Key {vk}"),
            };
        }
    };
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_storage() {
        let hk = Hotkey { mods: MOD_CONTROL | MOD_ALT, vk: 0x53 };
        assert_eq!(hk.label(), "Ctrl+Alt+S");
        assert_eq!(Hotkey::decode(&hk.encode()), Some(hk));
        assert_eq!(Hotkey { mods: 0, vk: 0x70 }.label(), "F1");
        assert_eq!(Hotkey::decode("99,1"), None);
        assert_eq!(Hotkey::decode("2,0"), None);
        assert_eq!(Hotkey::decode("x"), None);
    }

    #[test]
    fn capture_rules() {
        assert_eq!(capture(0x53, MOD_CONTROL | MOD_ALT), Capture::Key(Hotkey { mods: 3, vk: 0x53 }));
        assert_eq!(capture(0x87, 0), Capture::Key(Hotkey { mods: 0, vk: 0x87 })); // F24 alone
        assert_eq!(capture(0x70, 0), Capture::NeedsModifier); // F1 alone would steal Help
        assert_eq!(capture(0x41, MOD_SHIFT), Capture::Key(Hotkey { mods: MOD_SHIFT, vk: 0x41 }));
        assert_eq!(capture(0x41, 0), Capture::NeedsModifier);
        assert_eq!(capture(0x09, MOD_ALT), Capture::Reserved);
        assert_eq!(capture(0x73, MOD_ALT), Capture::Reserved);
        assert_eq!(capture(0x1B, 0), Capture::Cancel);
        assert_eq!(capture(0x08, 0), Capture::Clear);
        assert_eq!(capture(0x11, MOD_CONTROL), Capture::Wait);
    }
}
