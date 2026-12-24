use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::{OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use xiaoju_core::UpdateCheckResult;

use crate::config;
use crate::state::now_secs;

static LAST_UPDATE_RESULT: OnceLock<RwLock<Option<UpdateCheckResult>>> = OnceLock::new();

fn update_cache() -> &'static RwLock<Option<UpdateCheckResult>> {
    LAST_UPDATE_RESULT.get_or_init(|| RwLock::new(None))
}

pub fn get_cached_update() -> Option<UpdateCheckResult> {
    update_cache().read().ok().and_then(|g| g.clone())
}

pub fn current_app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "unknown"
    }
}

/// Respect standard open-source `DO_NOT_TRACK=1` env var.
pub fn is_do_not_track() -> bool {
    matches!(
        std::env::var("DO_NOT_TRACK").ok().as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    )
}

/// Resolve update/telemetry endpoint:
/// 1) user config override (`telemetry.endpoint`),
/// 2) compile-time `XIAOJU_UPDATE_ENDPOINT` (injected in official release builds).
/// Returns `None` in local dev builds so `cargo run` never phones home by default.
pub fn resolve_endpoint(cfg_endpoint: &str) -> Option<String> {
    let trimmed = cfg_endpoint.trim();
    if !trimmed.is_empty() {
        return Some(trimmed.to_string());
    }
    option_env!("XIAOJU_UPDATE_ENDPOINT")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn utc_day_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Compact UTC day number string (sufficient for once-per-day throttling)
    format!("day-{}", secs / 86_400)
}

/// Generate a random RFC 4122 UUID v4 with zero extra crate dependencies.
pub fn generate_uuid_v4() -> String {
    let mut b = [0u8; 16];
    let mut filled = false;
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut b).is_ok() {
                filled = true;
            }
        }
    }
    if !filled {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for chunk in b.chunks_mut(8) {
            let mut h = RandomState::new().build_hasher();
            h.write_u128(nanos);
            let v = h.finish().to_le_bytes();
            chunk.copy_from_slice(&v[..chunk.len()]);
        }
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn ensure_install_id() -> String {
    let mut cfg = config::load_config();
    if cfg.telemetry.install_id.trim().len() >= 8 {
        return cfg.telemetry.install_id;
    }
    let id = generate_uuid_v4();
    cfg.telemetry.install_id = id.clone();
    let _ = config::save_config(&cfg);
    id
}

/// Perform update check (and optional anonymous install heartbeat if enabled).
/// - `manual == false`: background auto-check (skips if disabled, DNT=1, or already pinged today).
/// - `manual == true`: user clicked "检查更新" (always checks; omits `install_id` if telemetry disabled).
pub async fn check_for_updates(manual: bool) -> UpdateCheckResult {
    let cur = current_app_version().to_string();
    let mut cfg = config::load_config();
    let telemetry_allowed = cfg.telemetry.enabled && !is_do_not_track();

    let Some(endpoint) = resolve_endpoint(&cfg.telemetry.endpoint) else {
        let res = UpdateCheckResult {
            current_ver: cur.clone(),
            latest_ver: cur,
            has_update: false,
            force_update: false,
            download_url: String::new(),
            release_url: String::new(),
            changelog: String::new(),
            checked_at: now_secs(),
            error: if manual {
                Some("未配置更新检查地址（本地开发版默认关闭）".into())
            } else {
                None
            },
        };
        if let Ok(mut g) = update_cache().write() {
            *g = Some(res.clone());
        }
        return res;
    };

    let today = utc_day_stamp();
    if !manual {
        if !telemetry_allowed || cfg.telemetry.last_ping_day == today {
            return get_cached_update().unwrap_or(UpdateCheckResult {
                current_ver: cur.clone(),
                latest_ver: cur,
                checked_at: now_secs(),
                ..Default::default()
            });
        }
    }

    let install_id = if telemetry_allowed {
        ensure_install_id()
    } else {
        String::new()
    };

    let payload = serde_json::json!({
        "install_id": install_id,
        "platform": current_platform(),
        "app_ver": cur,
        "os_ver": std::env::consts::OS,
    });
    let payload_bytes = serde_json::to_vec(&payload).unwrap_or_default();

    let curl_bin = if cfg!(target_os = "windows") {
        "curl.exe"
    } else {
        "/usr/bin/curl"
    };

    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "--connect-timeout",
        "3",
        "--max-time",
        "6",
        "-H",
        "Content-Type: application/json",
        "-X",
        "POST",
        "--data-binary",
        "@-",
        &endpoint,
    ])
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }

    let result = async {
        let mut child = cmd.spawn().map_err(|e| format!("无法启动 curl: {}", e))?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&payload_bytes).await;
        }
        let out = child
            .wait_with_output()
            .await
            .map_err(|e| format!("请求失败: {}", e))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                "网络请求失败".to_string()
            } else {
                err
            });
        }
        let val: serde_json::Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("响应解析失败: {}", e))?;
        Ok(UpdateCheckResult {
            current_ver: cur.clone(),
            latest_ver: val
                .get("latest_ver")
                .and_then(|v| v.as_str())
                .unwrap_or(&cur)
                .to_string(),
            has_update: val
                .get("has_update")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            force_update: val
                .get("force_update")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
            download_url: val
                .get("download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            release_url: val
                .get("release_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            changelog: val
                .get("changelog")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            checked_at: now_secs(),
            error: None,
        })
    }
    .await;

    let final_res = match result {
        Ok(r) => {
            if telemetry_allowed && cfg.telemetry.last_ping_day != today {
                cfg.telemetry.last_ping_day = today;
                let _ = config::save_config(&cfg);
            }
            r
        }
        Err(msg) => UpdateCheckResult {
            current_ver: cur.clone(),
            latest_ver: cur,
            has_update: false,
            force_update: false,
            download_url: String::new(),
            release_url: String::new(),
            changelog: String::new(),
            checked_at: now_secs(),
            error: Some(msg),
        },
    };

    if let Ok(mut g) = update_cache().write() {
        *g = Some(final_res.clone());
    }
    final_res
}

/// Spawn silent background update + heartbeat check shortly after app startup.
pub fn spawn_startup_check() {
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(6)).await;
        let _ = check_for_updates(false).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_uuid_v4_format() {
        let a = generate_uuid_v4();
        let b = generate_uuid_v4();
        assert_eq!(a.len(), 36);
        assert_ne!(a, b);
        assert_eq!(&a[14..15], "4");
        assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"));
    }

    #[test]
    fn test_resolve_endpoint_override() {
        assert_eq!(
            resolve_endpoint("  https://api.example.com/api/v1/check-update  "),
            Some("https://api.example.com/api/v1/check-update".to_string())
        );
    }
}
