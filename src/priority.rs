//! SwitchForm is a background program: it runs at the lowest CPU, I/O and memory priority so it never competes
//! with a game. Programs it starts inherit that, so anything the user sees (Sound settings, the Sound control
//! panel) is started through [`normal_for`]. Same pattern as Cloudform's `priority.rs`.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::System::Threading::{
    GetCurrentProcess, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_MODE_BACKGROUND_BEGIN,
    PROCESS_MODE_BACKGROUND_END, SetPriorityClass,
};

static LOWERED: AtomicBool = AtomicBool::new(false);
static SWITCH: Mutex<()> = Mutex::new(());

fn set(low: bool) {
    // SAFETY: the pseudo-handle for this process; a failed call leaves the priority as it was.
    unsafe {
        let me = GetCurrentProcess();
        if low {
            let _ = SetPriorityClass(me, PROCESS_MODE_BACKGROUND_BEGIN); // I/O and memory: very low
            let _ = SetPriorityClass(me, IDLE_PRIORITY_CLASS);
        } else {
            let _ = SetPriorityClass(me, PROCESS_MODE_BACKGROUND_END);
            let _ = SetPriorityClass(me, NORMAL_PRIORITY_CLASS);
        }
    }
}

/// Lowest CPU, I/O and memory priority for the rest of this process and what it starts.
pub fn lower() {
    let _g = SWITCH.lock().unwrap_or_else(|p| p.into_inner());
    set(true);
    LOWERED.store(true, Ordering::Relaxed);
}

/// Runs `start` (which starts a program the user sees) at normal priority, so that program doesn't inherit
/// ours; back to lowest after.
pub fn normal_for<T>(start: impl FnOnce() -> T) -> T {
    let _g = SWITCH.lock().unwrap_or_else(|p| p.into_inner());
    if !LOWERED.load(Ordering::Relaxed) {
        return start();
    }
    set(false);
    let r = start();
    set(true);
    r
}
