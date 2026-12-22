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

#[cfg(not(target_os = "macos"))]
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
