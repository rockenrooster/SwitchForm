//! SwitchForm: a tiny tray app that switches the Windows default audio devices from a flyout, a tray menu or
//! global hotkeys. Hotkeys are bound to a device's endpoint id *and* its name, so a wireless dongle that comes
//! back with a new endpoint (another USB port, a driver update) keeps its hotkey.

#![windows_subsystem = "windows"]
// Nested ifs often read better than let-chains here (same choice as MediaForm).
#![allow(clippy::collapsible_if)]

mod app;
mod audio;
mod config;
mod flyout;
mod gfx;
mod hotkey;
mod osd;
mod priority;
mod theme;
mod tray;
mod update;
mod win;

/// The release version (VERSION, x.y.z.w).
pub const VERSION: &str = env!("APP_VERSION");

fn main() {
    priority::lower();
    win::install_panic_log();
    std::process::exit(app::run());
}
