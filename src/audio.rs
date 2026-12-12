//! Core Audio: the endpoint list, the defaults, switching (IPolicyConfig), volume, and change notifications.
//!
//! Device identity is the endpoint id plus the friendly name. Windows gives a USB device a new endpoint id when
//! it reappears on another port or after a driver update (seen on this PC: the G733 dongle), so a binding that
//! no longer finds its id falls back to the same name, ignoring Windows' "2- " duplicate numbering.

use std::ffi::c_void;
use windows::Win32::Devices::FunctionDiscovery::{
    PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName,
};
use windows::Win32::Foundation::{HWND, LPARAM, PROPERTYKEY, WPARAM};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, DEVICE_STATEMASK_ALL, EDataFlow, ERole, IMMDevice, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, PKEY_AudioEndpoint_FormFactor, eCapture, eCommunications,
    eConsole, eMultimedia, eRender,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc, PropVariantToUInt32};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{GUID, PCWSTR, Result};

use crate::win::{take_pwstr, wide};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    Render,
    Capture,
}

impl Flow {
    pub fn index(self) -> usize {
        match self {
            Flow::Render => 0,
            Flow::Capture => 1,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Flow::Render => "render",
            Flow::Capture => "capture",
        }
    }
    pub fn parse(s: &str) -> Option<Flow> {
        match s.trim() {
            "render" => Some(Flow::Render),
            "capture" => Some(Flow::Capture),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Flow::Render => "Output",
            Flow::Capture => "Input",
        }
    }
    fn data_flow(self) -> EDataFlow {
        match self {
            Flow::Render => eRender,
            Flow::Capture => eCapture,
        }
    }
}

pub const ACTIVE: u32 = 1;
pub const DISABLED: u32 = 2;
pub const NOT_PRESENT: u32 = 4;
pub const UNPLUGGED: u32 = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub flow: Flow,
    /// "Speakers (G733 Gaming Headset)"
    pub name: String,
    /// "Speakers": the part the user can rename in the Sound control panel.
    pub desc: String,
    /// "G733 Gaming Headset"
    pub iface: String,
    pub state: u32,
    pub form: u32,
}

pub const GLYPH_SPEAKERS: char = '\u{E7F5}';
pub const GLYPH_HEADPHONES: char = '\u{E7F6}';
pub const GLYPH_HEADSET: char = '\u{E95B}';
pub const GLYPH_MIC: char = '\u{E720}';
pub const GLYPH_MONITOR: char = '\u{E7F4}';
pub const GLYPH_PHONE: char = '\u{E717}';

impl Device {
    pub fn active(&self) -> bool {
        self.state & ACTIVE != 0
    }

    /// The big line: the device's own name ("Speakers", or whatever the user renamed it to).
    pub fn title(&self) -> &str {
        if self.desc.is_empty() { &self.name } else { &self.desc }
    }

    /// The small line: the hardware it belongs to.
    pub fn subtitle(&self) -> &str {
        if self.iface.is_empty() || self.desc.is_empty() { "" } else { &self.iface }
    }

    /// A device known only from settings (not in Windows' list at all any more).
    pub fn ghost(flow: Flow, id: &str, name: &str) -> Device {
        let (desc, iface) = split_name(name);
        Device {
            id: id.to_string(),
            flow,
            name: name.to_string(),
            desc,
            iface,
            state: NOT_PRESENT,
            form: 10,
        }
    }

    pub fn glyph(&self) -> char {
        let n = self.name.to_lowercase();
        let headphones = ["headphone", "headset", "earphone", "earbud", "buds", "airpods"];
        match self.form {
            3 => GLYPH_HEADPHONES,
            5 => GLYPH_HEADSET,
            4 => GLYPH_MIC,
            6 => GLYPH_PHONE,
            9 => GLYPH_MONITOR,
            _ if self.flow == Flow::Capture => GLYPH_MIC,
            _ if headphones.iter().any(|h| n.contains(h)) => GLYPH_HEADPHONES,
            _ => GLYPH_SPEAKERS,
        }
    }
}

/// "Speakers (G733 Gaming Headset)" → ("Speakers", "G733 Gaming Headset"): the last bracketed group, which may
/// itself hold brackets ("Realtek(R) Audio").
pub fn split_name(name: &str) -> (String, String) {
    let b = name.as_bytes();
    if b.last() == Some(&b')') {
        let mut depth = 0i32;
        for i in (0..b.len()).rev() {
            match b[i] {
                b')' => depth += 1,
                b'(' => {
                    depth -= 1;
                    if depth == 0 {
                        if i > 0 && b[i - 1] == b' ' {
                            return (name[..i - 1].to_string(), name[i + 1..b.len() - 1].to_string());
                        }
                        break;
                    }
                }
                _ => {}
            }
        }
    }
    (name.to_string(), String::new())
}

/// Lower case, without the "2- " Windows puts in front of a duplicate device's name.
pub fn normalize(name: &str) -> String {
    let chars: Vec<char> = name.trim().to_lowercase().chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    let mut at_start = true;
    while i < chars.len() {
        if at_start {
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            if j > i && chars.get(j) == Some(&'-') && chars.get(j + 1) == Some(&' ') {
                i = j + 2;
                at_start = false;
                continue;
            }
        }
        let c = chars[i];
        out.push(c);
        at_start = c == '(';
        i += 1;
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub devices: [Vec<Device>; 2],
    pub default: [Option<String>; 2],
    pub comm: [Option<String>; 2],
}

impl Snapshot {
    pub fn list(&self, f: Flow) -> &[Device] {
        &self.devices[f.index()]
    }

    pub fn default_device(&self, f: Flow) -> Option<&Device> {
        let id = self.default[f.index()].as_ref()?;
        self.list(f).iter().find(|d| &d.id == id)
    }

    /// The connected device a binding means: its id, else a connected device with the same name.
    pub fn resolve(&self, flow: Flow, id: &str, name: &str) -> Option<&Device> {
        let list = self.list(flow);
        if let Some(d) = list.iter().find(|d| d.active() && d.id == id) {
            return Some(d);
        }
        let n = normalize(name);
        if n.is_empty() {
            return None;
        }
        list.iter().find(|d| d.active() && normalize(&d.name) == n)
    }

    /// Any device Windows still knows by this id, connected or not.
    pub fn known(&self, flow: Flow, id: &str) -> Option<&Device> {
        self.list(flow).iter().find(|d| d.id == id)
    }
}

// IPolicyConfig: undocumented but stable since Windows 7, and what every audio switcher (and the Sound
// control panel) uses to set the default endpoint. Only SetDefaultEndpoint is called; the methods before it
// are declared just to keep the vtable layout.
#[allow(non_snake_case, dead_code)]
mod policy {
    use std::ffi::c_void;
    use windows::core::{HRESULT, IUnknown, PCWSTR};

    windows_core::interface_decl! {
        unsafe trait IPolicyConfig(IPolicyConfig_Vtbl, IPolicyConfig_Impl): IUnknown
            = 0xf8679f50_850a_41cf_9c72_430f290290c8
        {
            unsafe fn GetMixFormat(&self, id: PCWSTR, format: *mut *mut c_void) -> HRESULT;
            unsafe fn GetDeviceFormat(&self, id: PCWSTR, default: i32, format: *mut *mut c_void) -> HRESULT;
            unsafe fn ResetDeviceFormat(&self, id: PCWSTR) -> HRESULT;
            unsafe fn SetDeviceFormat(&self, id: PCWSTR, endpoint: *mut c_void, mix: *mut c_void) -> HRESULT;
            unsafe fn GetProcessingPeriod(&self, id: PCWSTR, default: i32, period: *mut i64, min: *mut i64) -> HRESULT;
            unsafe fn SetProcessingPeriod(&self, id: PCWSTR, period: *mut i64) -> HRESULT;
            unsafe fn GetShareMode(&self, id: PCWSTR, mode: *mut c_void) -> HRESULT;
            unsafe fn SetShareMode(&self, id: PCWSTR, mode: *mut c_void) -> HRESULT;
            unsafe fn GetPropertyValue(&self, id: PCWSTR, key: *const c_void, value: *mut c_void) -> HRESULT;
            unsafe fn SetPropertyValue(&self, id: PCWSTR, key: *const c_void, value: *mut c_void) -> HRESULT;
            unsafe fn SetDefaultEndpoint(&self, id: PCWSTR, role: i32) -> Result<()>;
            unsafe fn SetEndpointVisibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
        }
    }
}
use policy::IPolicyConfig;

const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

pub struct Audio {
    en: IMMDeviceEnumerator,
    client: IMMNotificationClient,
    policy: Option<IPolicyConfig>,
    volume: [Option<(String, IAudioEndpointVolume)>; 2],
}

impl Audio {
    /// The device enumerator, with change notifications posted to `hwnd` as `WM_APP_DEVICES`.
    pub fn new(hwnd: HWND) -> Result<Audio> {
        // SAFETY: COM calls on the UI thread (COM is initialised there).
        unsafe {
            let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let client: IMMNotificationClient = Notifier { hwnd: hwnd.0 as isize }.into();
            en.RegisterEndpointNotificationCallback(&client)?;
            Ok(Audio {
                en,
                client,
                policy: None,
                volume: [None, None],
            })
        }
    }

    pub fn snapshot(&mut self) -> Result<Snapshot> {
        self.volume = [None, None];
        let mut s = Snapshot::default();
        for flow in [Flow::Render, Flow::Capture] {
            // SAFETY: COM calls on the UI thread.
            let coll = unsafe { self.en.EnumAudioEndpoints(flow.data_flow(), DEVICE_STATE(DEVICE_STATEMASK_ALL))? };
            let n = unsafe { coll.GetCount()? };
            let list = &mut s.devices[flow.index()];
            for i in 0..n {
                if let Ok(dev) = unsafe { coll.Item(i) } {
                    if let Some(d) = read_device(&dev, flow) {
                        list.push(d);
                    }
                }
            }
            list.sort_by_cached_key(|d| (!d.active(), d.title().to_lowercase(), d.iface.to_lowercase()));
            s.default[flow.index()] = self.default_id(flow, eConsole);
            s.comm[flow.index()] = self.default_id(flow, eCommunications);
        }
        Ok(s)
    }

    fn default_id(&self, flow: Flow, role: ERole) -> Option<String> {
        // SAFETY: COM calls on the UI thread; GetId's string is ours to free.
        unsafe {
            let d = self.en.GetDefaultAudioEndpoint(flow.data_flow(), role).ok()?;
            Some(take_pwstr(d.GetId().ok()?))
        }
    }

    /// Makes `id` the default for "everything" (console and multimedia) and, with `comm`, for calls too.
    pub fn set_default(&mut self, id: &str, everything: bool, comm: bool) -> Result<()> {
        let mut roles = Vec::with_capacity(3);
        if everything {
            roles.extend([eConsole, eMultimedia]);
        }
        if comm {
            roles.push(eCommunications);
        }
        let w = wide(id);
        let mut last = Ok(());
        // A second try with a fresh policy object, in case the audio service restarted under the first.
        for _ in 0..2 {
            if self.policy.is_none() {
                // SAFETY: COM call on the UI thread.
                self.policy = Some(unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL)? });
            }
            let p = self.policy.as_ref().unwrap();
            last = Ok(());
            for role in &roles {
                // SAFETY: NUL-terminated id alive for the call.
                if let Err(e) = unsafe { p.SetDefaultEndpoint(PCWSTR(w.as_ptr()), role.0) } {
                    last = Err(e);
                }
            }
            if last.is_ok() {
                return Ok(());
            }
            self.policy = None;
        }
        last
    }

    fn endpoint_volume(&mut self, flow: Flow) -> Option<IAudioEndpointVolume> {
        let id = self.default_id(flow, eConsole)?;
        if let Some((cid, v)) = &self.volume[flow.index()] {
            if *cid == id {
                return Some(v.clone());
            }
        }
        let w = wide(&id);
        // SAFETY: COM calls on the UI thread.
        let v: IAudioEndpointVolume = unsafe {
            let dev = self.en.GetDevice(PCWSTR(w.as_ptr())).ok()?;
            dev.Activate(CLSCTX_ALL, None).ok()?
        };
        self.volume[flow.index()] = Some((id, v.clone()));
        Some(v)
    }

    /// The default device's volume (0..1) and mute.
    pub fn volume(&mut self, flow: Flow) -> Option<(f32, bool)> {
        let v = self.endpoint_volume(flow)?;
        // SAFETY: COM calls on the UI thread.
        unsafe {
            let level = v.GetMasterVolumeLevelScalar().ok()?;
            let mute = v.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            Some((level.clamp(0.0, 1.0), mute))
        }
    }

    pub fn set_volume(&mut self, flow: Flow, level: f32) {
        if let Some(v) = self.endpoint_volume(flow) {
            // SAFETY: COM calls on the UI thread.
            unsafe {
                let _ = v.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
                if level > 0.0 && v.GetMute().map(|b| b.as_bool()).unwrap_or(false) {
                    let _ = v.SetMute(false, std::ptr::null());
                }
            }
        }
    }

    pub fn set_mute(&mut self, flow: Flow, mute: bool) {
        if let Some(v) = self.endpoint_volume(flow) {
            // SAFETY: COM call on the UI thread.
            unsafe {
                let _ = v.SetMute(mute, std::ptr::null());
            }
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        // SAFETY: COM call on the UI thread; no more callbacks arrive once it returns.
        unsafe {
            let _ = self.en.UnregisterEndpointNotificationCallback(&self.client);
        }
    }
}

fn read_device(dev: &IMMDevice, flow: Flow) -> Option<Device> {
    // SAFETY: COM calls on the UI thread.
    unsafe {
        let id = take_pwstr(dev.GetId().ok()?);
        let state = dev.GetState().map(|s: DEVICE_STATE| s.0).unwrap_or(0);
        let store = dev.OpenPropertyStore(STGM_READ).ok()?;
        let name = prop_string(&store, &PKEY_Device_FriendlyName);
        let desc = prop_string(&store, &PKEY_Device_DeviceDesc);
        let iface = prop_string(&store, &PKEY_DeviceInterface_FriendlyName);
        let form = prop_u32(&store, &PKEY_AudioEndpoint_FormFactor).unwrap_or(10);
        let name = if name.is_empty() { desc.clone() } else { name };
        Some(Device {
            id,
            flow,
            name,
            desc,
            iface,
            state,
            form,
        })
    }
}

unsafe fn prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> String {
    // SAFETY: the PROPVARIANT is cleared after use.
    unsafe {
        let Ok(mut v) = store.GetValue(key) else {
            return String::new();
        };
        let s = PropVariantToStringAlloc(&v).map(|p| take_pwstr(p)).unwrap_or_default();
        let _ = PropVariantClear(&mut v);
        s
    }
}

unsafe fn prop_u32(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
    // SAFETY: the PROPVARIANT is cleared after use.
    unsafe {
        let mut v = store.GetValue(key).ok()?;
        let r = PropVariantToUInt32(&v).ok();
        let _ = PropVariantClear(&mut v);
        r
    }
}

/// Receives Core Audio's notifications on its own thread and only posts a message to the UI thread.
struct Notifier {
    hwnd: isize,
}

windows_core::implement_decl! { impl Notifier as Notifier_Impl: [IMMNotificationClient] }

impl Notifier {
    fn poke(&self) {
        // SAFETY: PostMessage is safe from any thread; a stale window just fails.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut c_void)),
                crate::app::WM_APP_DEVICES,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

fn same_key(a: &PROPERTYKEY, b: &PROPERTYKEY) -> bool {
    a.fmtid == b.fmtid && a.pid == b.pid
}

impl IMMNotificationClient_Impl for Notifier_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
        self.poke();
        Ok(())
    }
    fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
        self.poke();
        Ok(())
    }
    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
        self.poke();
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, _flow: EDataFlow, _role: ERole, _id: &PCWSTR) -> Result<()> {
        self.poke();
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _id: &PCWSTR, key: &PROPERTYKEY) -> Result<()> {
        // Names only: other properties (formats, levels) change often and don't affect the list.
        if same_key(key, &PKEY_Device_FriendlyName)
            || same_key(key, &PKEY_Device_DeviceDesc)
            || same_key(key, &PKEY_DeviceInterface_FriendlyName)
        {
            self.poke();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_drops_duplicate_numbering() {
        assert_eq!(normalize("Speakers (2- G733 Gaming Headset)"), "speakers (g733 gaming headset)");
        assert_eq!(normalize("Speakers (G733 Gaming Headset)"), "speakers (g733 gaming headset)");
        assert_eq!(normalize("12- Headphones (USB)"), "headphones (usb)");
        // A display's own number ("3 - XV272U V") is part of its name and stays.
        assert_eq!(normalize("3 - XV272U V (AMD High Definition Audio Device)"), "3 - xv272u v (amd high definition audio device)");
    }

    #[test]
    fn split_names() {
        assert_eq!(
            split_name("Speakers (G733 Gaming Headset)"),
            ("Speakers".to_string(), "G733 Gaming Headset".to_string())
        );
        assert_eq!(
            split_name("Digital Audio (S/PDIF) (Realtek(R) Audio)"),
            ("Digital Audio (S/PDIF)".to_string(), "Realtek(R) Audio".to_string())
        );
        assert_eq!(split_name("Odd"), ("Odd".to_string(), String::new()));
    }

    fn dev(id: &str, name: &str, state: u32) -> Device {
        let (desc, iface) = split_name(name);
        Device { id: id.into(), flow: Flow::Render, name: name.into(), desc, iface, state, form: 1 }
    }

    #[test]
    fn resolve_prefers_id_then_name() {
        let mut s = Snapshot::default();
        s.devices[0] = vec![
            dev("{new}", "Speakers (2- G733 Gaming Headset)", ACTIVE),
            dev("{old}", "Speakers (G733 Gaming Headset)", NOT_PRESENT),
            dev("{rt}", "Speakers (Realtek(R) Audio)", ACTIVE),
        ];
        // The old endpoint is gone: the same headset on its new endpoint answers.
        assert_eq!(s.resolve(Flow::Render, "{old}", "Speakers (G733 Gaming Headset)").unwrap().id, "{new}");
        assert_eq!(s.resolve(Flow::Render, "{rt}", "anything").unwrap().id, "{rt}");
        assert!(s.resolve(Flow::Render, "{gone}", "Headphones (Other)").is_none());
        assert!(s.resolve(Flow::Capture, "{rt}", "Speakers (Realtek(R) Audio)").is_none());
    }
}
