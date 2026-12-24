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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_screen_locked_callable() {
        let _ = is_screen_locked();
        assert!(system_idle_seconds() >= 0.0);
    }
}
