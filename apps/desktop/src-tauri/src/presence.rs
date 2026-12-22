use std::time::Duration;

use crate::state::AppState;

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(source_state_id: i32, event_type: u32) -> f64;
}

#[cfg(target_os = "macos")]
pub fn system_idle_seconds() -> f64 {
    // kCGEventSourceStateCombinedSessionState = 0, kCGAnyInputEventType = u32::MAX
    let secs = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
    if secs.is_finite() && secs >= 0.0 {
        secs
    } else {
        0.0
    }
}

#[cfg(target_os = "windows")]
pub fn system_idle_seconds() -> f64 {
    #[repr(C)]
    struct LastInputInfo {
        cb_size: u32,
        dw_time: u32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetLastInputInfo(plii: *mut LastInputInfo) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetTickCount() -> u32;
    }
    let mut lii = LastInputInfo {
        cb_size: std::mem::size_of::<LastInputInfo>() as u32,
        dw_time: 0,
    };
    let ok = unsafe { GetLastInputInfo(&mut lii) };
    if ok != 0 {
        let now = unsafe { GetTickCount() };
        let elapsed_ms = now.wrapping_sub(lii.dw_time);
        (elapsed_ms as f64) / 1000.0
    } else {
        0.0
    }
}

#[cfg(target_os = "linux")]
pub fn system_idle_seconds() -> f64 {
    // Prefer xprintidle (X11) when installed; returns milliseconds.
    if let Ok(out) = std::process::Command::new("xprintidle").output() {
        if out.status.success() {
            if let Ok(ms) = String::from_utf8_lossy(&out.stdout).trim().parse::<f64>() {
                if ms.is_finite() && ms >= 0.0 {
                    return ms / 1000.0;
                }
            }
        }
    }
    0.0
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
pub fn system_idle_seconds() -> f64 {
    0.0
}

pub fn spawn_presence_watcher(state: AppState) {
    tokio::spawn(async move {
        const AWAY_THRESHOLD_SEC: f64 = 300.0;
        let mut sit_sec: f64 = 0.0;
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let idle = system_idle_seconds();
            let present = idle < AWAY_THRESHOLD_SEC;
            if present {
                sit_sec += 2.0;
            } else {
                sit_sec = 0.0;
            }
            state.update_presence(present, idle, sit_sec);
        }
    });
}
