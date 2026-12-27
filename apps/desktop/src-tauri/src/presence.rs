use std::collections::VecDeque;
use std::time::Duration;
use xiaoju_core::DesktopInteractionState;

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

#[cfg(target_os = "macos")]
pub fn is_screen_locked() -> bool {
    use std::ffi::{c_char, c_void};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSessionCopyCurrentDictionary() -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFDictionaryGetValue(the_dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFBooleanGetValue(boolean: *const c_void) -> bool;
        fn CFRelease(cf: *const c_void);
    }

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    unsafe {
        let dict = CGSessionCopyCurrentDictionary();
        if dict.is_null() {
            return false;
        }
        let key = CFStringCreateWithCString(
            std::ptr::null(),
            b"CGSSessionScreenIsLocked\0".as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );
        let mut locked = false;
        if !key.is_null() {
            let val = CFDictionaryGetValue(dict, key);
            if !val.is_null() && CFGetTypeID(val) == CFBooleanGetTypeID() {
                locked = CFBooleanGetValue(val);
            }
            CFRelease(key);
        }
        CFRelease(dict);
        locked
    }
}

#[cfg(target_os = "windows")]
pub fn is_screen_locked() -> bool {
    use std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn OpenInputDesktop(dw_flags: u32, f_inherit: i32, dw_desired_access: u32) -> *mut c_void;
        fn CloseDesktop(h_desktop: *mut c_void) -> i32;
    }
    const DESKTOP_READOBJECTS: u32 = 0x0001;
    unsafe {
        let hdesk = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if hdesk.is_null() {
            true
        } else {
            CloseDesktop(hdesk);
            false
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn is_screen_locked() -> bool {
    false
}

pub fn spawn_presence_watcher(state: AppState) {
    tokio::spawn(async move {
        const AWAY_THRESHOLD_SEC: f64 = 180.0;
        const DEEP_SLEEP_THRESHOLD_SEC: f64 = 600.0;
        const RETURN_AWAY_MIN_SEC: f64 = 90.0;
        const HYDRATE_INTERVAL_SEC: f64 = 3600.0;
        const TICK_SEC: f64 = 0.5;

        let mut sit_sec: f64 = 0.0;
        let mut last_hydrate_sit: f64 = 0.0;
        let mut max_idle_while_away: f64 = 0.0;
        let mut was_locked: bool = is_screen_locked();
        if was_locked {
            state.set_screen_locked(true, 0.0);
        }

        let mut interval = tokio::time::interval(Duration::from_millis(500));
        loop {
            interval.tick().await;
            let now = crate::state::now_secs();
            let locked = is_screen_locked();

            if locked != was_locked {
                was_locked = locked;
                if locked {
                    sit_sec = 0.0;
                    last_hydrate_sit = 0.0;
                    state.set_screen_locked(true, 0.0);
                    continue;
                } else {
                    max_idle_while_away = 0.0;
                    state.set_screen_locked(false, now);
                    continue;
                }
            }

            if locked {
                // Keep sleep state while locked without advancing seated timer
                continue;
            }

            let idle = system_idle_seconds();
            let present = idle < AWAY_THRESHOLD_SEC;
            let deep_sleep = idle >= DEEP_SLEEP_THRESHOLD_SEC;

            let mut return_ts = 0.0;
            let mut hydrate_ts = 0.0;

            if present {
                if max_idle_while_away >= RETURN_AWAY_MIN_SEC {
                    return_ts = now;
                }
                max_idle_while_away = 0.0;
                sit_sec += TICK_SEC;
                if sit_sec - last_hydrate_sit >= HYDRATE_INTERVAL_SEC {
                    hydrate_ts = now;
                    last_hydrate_sit = sit_sec;
                }
            } else {
                if idle > max_idle_while_away {
                    max_idle_while_away = idle;
                }
                if idle >= AWAY_THRESHOLD_SEC {
                    sit_sec = 0.0;
                    last_hydrate_sit = 0.0;
                }
            }

            state.update_presence_full(present, idle, sit_sec, deep_sleep, hydrate_ts, return_ts);
        }
    });
}

#[cfg(target_os = "macos")]
pub fn system_keydown_idle_seconds() -> f64 {
    // kCGEventKeyDown = 10; reads only elapsed seconds since last keydown (no key content, no Input Monitoring permission).
    let secs = unsafe { CGEventSourceSecondsSinceLastEventType(0, 10) };
    if secs.is_finite() && secs >= 0.0 {
        secs
    } else {
        9999.0
    }
}

#[cfg(target_os = "macos")]
pub fn sample_normalized_cursor() -> Option<(f32, f32)> {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventCreate(source: *const c_void) -> *const c_void;
        fn CGEventGetLocation(event: *const c_void) -> CGPoint;
        fn CGMainDisplayID() -> u32;
        fn CGDisplayPixelsWide(display: u32) -> usize;
        fn CGDisplayPixelsHigh(display: u32) -> usize;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    unsafe {
        let ev = CGEventCreate(std::ptr::null());
        if ev.is_null() {
            return None;
        }
        let pt = CGEventGetLocation(ev);
        CFRelease(ev);
        let main_id = CGMainDisplayID();
        let w = CGDisplayPixelsWide(main_id).max(1) as f64;
        let h = CGDisplayPixelsHigh(main_id).max(1) as f64;
        let nx = ((pt.x / w) * 2.0 - 1.0).clamp(-1.0, 1.0) as f32;
        let ny = ((pt.y / h) * 2.0 - 1.0).clamp(-1.0, 1.0) as f32;
        Some((nx, ny))
    }
}

#[cfg(target_os = "windows")]
pub fn sample_normalized_cursor() -> Option<(f32, f32)> {
    #[repr(C)]
    struct POINT {
        x: i32,
        y: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetCursorPos(lp_point: *mut POINT) -> i32;
        fn GetSystemMetrics(n_index: i32) -> i32;
    }
    let mut pt = POINT { x: 0, y: 0 };
    let ok = unsafe { GetCursorPos(&mut pt) };
    if ok == 0 {
        return None;
    }
    let w = unsafe { GetSystemMetrics(0) }.max(1) as f32;
    let h = unsafe { GetSystemMetrics(1) }.max(1) as f32;
    let nx = ((pt.x as f32 / w) * 2.0 - 1.0).clamp(-1.0, 1.0);
    let ny = ((pt.y as f32 / h) * 2.0 - 1.0).clamp(-1.0, 1.0);
    Some((nx, ny))
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn sample_normalized_cursor() -> Option<(f32, f32)> {
    None
}

#[cfg(not(target_os = "macos"))]
pub fn system_keydown_idle_seconds() -> f64 {
    9999.0
}

/// Pure sliding-window typing cadence tracker (counts bursts only, never key content).
#[derive(Default)]
struct TypingCadenceTracker {
    pulses: VecDeque<f64>,
    prev_key_idle: f64,
    last_pulse_at: f64,
    peak_recent: f32,
    pulse_seq: u32,
    smooth_intensity: f32,
}

impl TypingCadenceTracker {
    fn update(&mut self, now: f64, key_idle: f64, fallback_key_burst: bool) -> (f32, u32, bool) {
        let detected = fallback_key_burst
            || (key_idle < 0.14 && (key_idle < self.prev_key_idle + 0.02 || now - self.last_pulse_at >= 0.095));
        self.prev_key_idle = key_idle;

        if detected && now - self.last_pulse_at >= 0.085 {
            self.last_pulse_at = now;
            self.pulse_seq = self.pulse_seq.wrapping_add(1);
            self.pulses.push_back(now);
        }

        while let Some(&front) = self.pulses.front() {
            if now - front > 3.0 {
                self.pulses.pop_front();
            } else {
                break;
            }
        }

        let since_last = if self.last_pulse_at > 0.0 {
            now - self.last_pulse_at
        } else {
            9999.0
        };
        let raw_intensity = (self.pulses.len() as f32 / 14.0).clamp(0.0, 1.0);
        if self.pulses.is_empty() && since_last > 3.0 {
            self.smooth_intensity = 0.0;
        } else {
            let alpha = if raw_intensity > self.smooth_intensity { 0.42 } else { 0.22 };
            self.smooth_intensity = self.smooth_intensity + (raw_intensity - self.smooth_intensity) * alpha;
            if self.smooth_intensity < 0.02 {
                self.smooth_intensity = 0.0;
            }
        }
        if self.smooth_intensity > self.peak_recent {
            self.peak_recent = self.smooth_intensity;
        }

        let thinking_pause = self.peak_recent >= 0.32 && (3.5..=11.0).contains(&since_last);
        if since_last > 12.0 {
            self.peak_recent = 0.0;
        }
        (self.smooth_intensity, self.pulse_seq, thinking_pause)
    }
}

/// Lightweight 10Hz desktop cursor gaze & typing cadence watcher.
/// Completely silent when no OLED clients are connected, screen is locked, user is away, or disabled in sensing config.
pub fn spawn_desktop_interaction_watcher(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(100));
        let mut last_cursor: Option<(f32, f32)> = None;
        let mut last_cursor_move_at: f64 = 0.0;
        let mut last_sent = DesktopInteractionState::default();
        let mut had_active = false;
        let mut typing = TypingCadenceTracker::default();
        let mut prev_idle_any: f64 = 9999.0;

        loop {
            interval.tick().await;
            if state.events_tx.receiver_count() == 0 {
                continue;
            }
            if !state.get_sensing().cursor_gaze {
                if had_active {
                    had_active = false;
                    let cleared = DesktopInteractionState {
                        ts: crate::state::now_secs(),
                        ..Default::default()
                    };
                    last_sent = cleared.clone();
                    if let Ok(v) = serde_json::to_value(&cleared) {
                        state.broadcast("desktop_interaction", v);
                    }
                }
                continue;
            }

            let (present, locked) = state
                .inner
                .read()
                .map(|g| (g.present, g.screen_locked))
                .unwrap_or((true, false));
            if !present || locked {
                if had_active {
                    had_active = false;
                    let cleared = DesktopInteractionState {
                        ts: crate::state::now_secs(),
                        ..Default::default()
                    };
                    last_sent = cleared.clone();
                    if let Ok(v) = serde_json::to_value(&cleared) {
                        state.broadcast("desktop_interaction", v);
                    }
                }
                continue;
            }

            let now = crate::state::now_secs();
            let cur = sample_normalized_cursor();
            let mut cursor_moved = false;
            if let Some((nx, ny)) = cur {
                if let Some((px, py)) = last_cursor {
                    if (nx - px).abs() > 0.008 || (ny - py).abs() > 0.008 {
                        cursor_moved = true;
                        last_cursor_move_at = now;
                    }
                }
                last_cursor = Some((nx, ny));
            }
            let (cx, cy) = last_cursor.unwrap_or((0.0, 0.0));
            let cursor_active = last_cursor_move_at > 0.0 && (now - last_cursor_move_at) <= 2.8;

            let idle_any = system_idle_seconds();
            let key_idle = system_keydown_idle_seconds();
            // On non-macOS (where key_idle is unavailable), infer keyboard bursts when input idle drops without cursor motion.
            let fallback_key_burst = cfg!(not(target_os = "macos"))
                && !cursor_moved
                && idle_any < 0.14
                && idle_any < prev_idle_any + 0.02;
            prev_idle_any = idle_any;

            let (typing_intensity, typing_pulse, thinking_pause) =
                typing.update(now, key_idle, fallback_key_burst);

            let is_active = cursor_active || typing_intensity > 0.02 || thinking_pause;
            let changed = (cx - last_sent.cursor_x).abs() > 0.024
                || (cy - last_sent.cursor_y).abs() > 0.024
                || cursor_active != last_sent.cursor_active
                || (typing_intensity - last_sent.typing_intensity).abs() > 0.06
                || (typing_pulse != last_sent.typing_pulse && typing_intensity >= 0.12)
                || thinking_pause != last_sent.thinking_pause;

            if changed && (is_active || had_active) {
                had_active = is_active;
                let next = DesktopInteractionState {
                    cursor_x: (cx * 1000.0).round() / 1000.0,
                    cursor_y: (cy * 1000.0).round() / 1000.0,
                    cursor_active,
                    typing_intensity: (typing_intensity * 100.0).round() / 100.0,
                    typing_pulse,
                    thinking_pause,
                    ts: now,
                };
                last_sent = next.clone();
                if let Ok(v) = serde_json::to_value(&next) {
                    state.broadcast("desktop_interaction", v);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_screen_locked_callable() {
        let _ = is_screen_locked();
        assert!(system_idle_seconds() >= 0.0);
        if let Some((x, y)) = sample_normalized_cursor() {
            assert!((-1.0..=1.0).contains(&x));
            assert!((-1.0..=1.0).contains(&y));
        }
    }

    #[test]
    fn test_typing_cadence_and_thinking_pause() {
        let mut tr = TypingCadenceTracker::default();
        let mut intensity = 0.0;
        let mut pulse = 0;
        for i in 0..10 {
            let (v, p, think) = tr.update(10.0 + (i as f64) * 0.12, 0.02, false);
            intensity = v;
            pulse = p;
            assert!(!think);
        }
        assert!(intensity > 0.35, "expected active typing intensity, got {}", intensity);
        assert!(pulse >= 8);
        // Pause for 5 seconds -> should trigger thinking_pause
        let (after_v, _, think) = tr.update(16.2, 5.0, false);
        assert!(after_v < 0.35);
        assert!(think, "expected thinking_pause after sudden stop");
    }
}
