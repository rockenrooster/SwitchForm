//! Settings: options, favourite devices and hotkey bindings, in `%APPDATA%\SwitchForm\settings.ini`.
//!
//! Plain `key = value` lines so the file can be read and fixed by hand. Devices are stored by endpoint id
//! *and* friendly name; a binding is never dropped because its device is missing. Writes go to a temporary
//! file that then replaces the old one, so a crash mid-write can't lose the settings.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use crate::audio::{Device, Flow, Snapshot};
use crate::hotkey::Hotkey;
use crate::win;

#[derive(Clone, Debug, PartialEq)]
pub struct DeviceRef {
    pub flow: Flow,
    pub id: String,
    pub name: String,
}

impl DeviceRef {
    pub fn of(d: &Device) -> DeviceRef {
        DeviceRef {
            flow: d.flow,
            id: d.id.clone(),
            name: d.name.clone(),
        }
    }

    /// The connected device this means (by id, else by name), if any.
    pub fn resolve<'a>(&self, snap: &'a Snapshot) -> Option<&'a Device> {
        snap.resolve(self.flow, &self.id, &self.name)
    }

    fn encode(&self) -> String {
        format!("{} | {} | {}", self.flow.key(), self.id, self.name)
    }

    fn decode(s: &str) -> Option<DeviceRef> {
        let mut p = s.splitn(3, '|');
        let flow = Flow::parse(p.next()?)?;
        let id = p.next()?.trim().to_string();
        let name = p.next().unwrap_or("").trim().to_string();
        (!id.is_empty() || !name.is_empty()).then_some(DeviceRef { flow, id, name })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Device(DeviceRef),
    /// The next device of this direction (favourites, or every connected one).
    Cycle(Flow),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub key: Hotkey,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Switch the default communications device too.
    pub dual_switch: bool,
    /// Left-click on the tray icon switches to the next output instead of opening the flyout.
    pub quick_switch: bool,
    /// Show the pop-up when a hotkey switches.
    pub popup: bool,
    pub show_disconnected: bool,
    pub show_disabled: bool,
    /// Look for a new release on GitHub (a minute after start, then twice a day).
    pub check_updates: bool,
    /// The newest version the tray has already announced (each is announced once).
    pub announced_update: String,
    pub favourites: Vec<DeviceRef>,
    pub bindings: Vec<Binding>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            dual_switch: true,
            quick_switch: false,
            popup: true,
            show_disconnected: false,
            show_disabled: false,
            check_updates: true,
            announced_update: String::new(),
            favourites: Vec::new(),
            bindings: Vec::new(),
        }
    }
}

pub fn path() -> PathBuf {
    win::data_dir().join("settings.ini")
}

impl Settings {
    /// Whether a settings file exists yet (first run otherwise).
    pub fn exists() -> bool {
        path().is_file()
    }

    pub fn load() -> Settings {
        match fs::read_to_string(path()) {
            Ok(text) => Settings::parse(&text),
            Err(_) => Settings::default(),
        }
    }

    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            let on = v == "1" || v.eq_ignore_ascii_case("true");
            match k {
                "dual_switch" => s.dual_switch = on,
                "quick_switch" => s.quick_switch = on,
                "popup" => s.popup = on,
                "show_disconnected" => s.show_disconnected = on,
                "show_disabled" => s.show_disabled = on,
                "check_updates" => s.check_updates = on,
                "announced_update" => s.announced_update = v.to_string(),
                "favourite" => {
                    if let Some(r) = DeviceRef::decode(v) {
                        s.favourites.push(r);
                    }
                }
                "hotkey" => {
                    if let Some(b) = decode_binding(v) {
                        s.bindings.push(b);
                    }
                }
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let b = |v: bool| if v { 1 } else { 0 };
        let mut t = String::from(
            "# SwitchForm settings. Devices are matched by id, then by name, so a device that comes back\n\
             # with a new id keeps its hotkey. hotkey = modifiers,key | action | ...\n\
             # (modifiers: 1 Alt, 2 Ctrl, 4 Shift, 8 Win; key: a Windows virtual-key code)\n",
        );
        t += &format!("dual_switch = {}\n", b(self.dual_switch));
        t += &format!("quick_switch = {}\n", b(self.quick_switch));
        t += &format!("popup = {}\n", b(self.popup));
        t += &format!("show_disconnected = {}\n", b(self.show_disconnected));
        t += &format!("show_disabled = {}\n", b(self.show_disabled));
        t += &format!("check_updates = {}\n", b(self.check_updates));
        if !self.announced_update.is_empty() {
            t += &format!("announced_update = {}\n", self.announced_update);
        }
        for f in &self.favourites {
            t += &format!("favourite = {}\n", f.encode());
        }
        for bnd in &self.bindings {
            let action = match &bnd.action {
                Action::Device(r) => format!("device | {}", r.encode()),
                Action::Cycle(f) => format!("cycle | {}", f.key()),
            };
            t += &format!("# {}\nhotkey = {} | {}\n", bnd.key.label(), bnd.key.encode(), action);
        }
        t
    }

    pub fn save(&self) {
        if let Err(e) = self.try_save() {
            win::log(&format!("saving settings failed: {e}"));
        }
    }

    fn try_save(&self) -> std::io::Result<()> {
        let dir = win::data_dir();
        fs::create_dir_all(&dir)?;
        let tmp = dir.join("settings.ini.tmp");
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(self.to_text().as_bytes())?;
            f.sync_all()?;
        }
        fs::rename(&tmp, path())
    }
}

fn decode_binding(v: &str) -> Option<Binding> {
    let (key, rest) = v.split_once('|')?;
    let key = Hotkey::decode(key)?;
    let (kind, rest) = rest.split_once('|')?;
    let action = match kind.trim() {
        "device" => Action::Device(DeviceRef::decode(rest)?),
        "cycle" => Action::Cycle(Flow::parse(rest)?),
        _ => return None,
    };
    Some(Binding { key, action })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::{MOD_ALT, MOD_CONTROL};

    #[test]
    fn round_trip() {
        let mut s = Settings::default();
        s.quick_switch = true;
        s.favourites.push(DeviceRef {
            flow: Flow::Render,
            id: "{0.0.0.00000000}.{16a8baa8-bb1e-49f7-9fdc-91ff4cf04992}".into(),
            name: "Speakers (G733 Gaming Headset)".into(),
        });
        s.bindings.push(Binding {
            key: Hotkey { mods: MOD_CONTROL | MOD_ALT, vk: 0x53 },
            action: Action::Device(s.favourites[0].clone()),
        });
        s.bindings.push(Binding {
            key: Hotkey { mods: MOD_CONTROL, vk: 0x48 },
            action: Action::Cycle(Flow::Capture),
        });
        let text = s.to_text();
        assert_eq!(Settings::parse(&text), s);
    }

    #[test]
    fn bad_lines_are_skipped() {
        let s = Settings::parse("hotkey = nonsense\nfavourite = sideways | x\npopup = 0\n[section]\n");
        assert!(s.bindings.is_empty() && s.favourites.is_empty());
        assert!(!s.popup);
    }
}
