use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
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

const GITHUB_RELEASES_LATEST_API: &str =
    "https://api.github.com/repos/fang-unknown/xiaoju-desk-app/releases/latest";
const GH_MIRROR_PREFIXES: &[&str] = &[
    "https://gh-proxy.com/",
    "https://ghproxy.net/",
    "https://wget.la/",
];

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse::<u32>().unwrap_or(0))
            .collect()
    };
    let a = parse(latest);
    let b = parse(current);
    let n = a.len().max(b.len());
    for i in 0..n {
        let va = *a.get(i).unwrap_or(&0);
        let vb = *b.get(i).unwrap_or(&0);
        if va != vb {
            return va > vb;
        }
    }
    false
}

fn pick_github_desktop_asset(assets: &[serde_json::Value]) -> Option<String> {
    let urls: Vec<(String, String)> = assets
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?.to_ascii_lowercase();
            let url = a.get("browser_download_url")?.as_str()?.to_string();
            Some((name, url))
        })
        .collect();

    #[cfg(target_os = "macos")]
    {
        let arch = std::env::consts::ARCH;
        let is_arm = arch == "aarch64";
        if let Some((_, u)) = urls.iter().find(|(n, _)| {
            n.ends_with(".dmg")
                && if is_arm {
                    n.contains("aarch64") || n.contains("arm64")
                } else {
                    n.contains("x64") || n.contains("x86_64")
                }
        }) {
            return Some(u.clone());
        }
        return urls
            .iter()
            .find(|(n, _)| n.ends_with(".dmg"))
            .map(|(_, u)| u.clone());
    }

    #[cfg(target_os = "windows")]
    {
        if let Some((_, u)) = urls
            .iter()
            .find(|(n, _)| n.ends_with("setup.exe") || n.ends_with(".exe"))
        {
            return Some(u.clone());
        }
        return urls
            .iter()
            .find(|(n, _)| n.ends_with(".msi"))
            .map(|(_, u)| u.clone());
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = urls;
        None
    }
}

async fn check_github_latest_release(cur: &str) -> Result<UpdateCheckResult, String> {
    let resp = crate::http_client::client()
        .get(GITHUB_RELEASES_LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "xiaoju-desk-updater")
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| format!("GitHub 更新检查失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub 更新检查返回 HTTP {}", resp.status()));
    }
    let val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("GitHub 响应解析失败: {}", e))?;
    let tag = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or(cur)
        .trim();
    let latest_ver = tag.trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(&latest_ver, cur);
    let assets = val
        .get("assets")
        .and_then(|v| v.as_array())
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let download_url = pick_github_desktop_asset(assets).unwrap_or_default();
    let release_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("https://github.com/fang-unknown/xiaoju-desk-app/releases")
        .to_string();
    let changelog = val
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .chars()
        .take(400)
        .collect::<String>();
    Ok(UpdateCheckResult {
        current_ver: cur.to_string(),
        latest_ver,
        has_update,
        force_update: false,
        download_url,
        release_url,
        changelog,
        checked_at: now_secs(),
        error: None,
    })
}

/// Perform update check (and optional anonymous install heartbeat if enabled).
/// - `manual == false`: background auto-check (heartbeat capped to once per UTC day; GitHub release check runs once per launch).
/// - `manual == true`: user clicked "检查更新" (always checks; omits `install_id` if telemetry disabled).
/// Falls back to GitHub Releases when no custom endpoint is configured or when the custom
/// endpoint has not yet synced the latest GitHub release.
pub async fn check_for_updates(manual: bool) -> UpdateCheckResult {
    let cur = current_app_version().to_string();
    let cfg = config::load_config();
    let telemetry_allowed = cfg.telemetry.enabled && !is_do_not_track();
    let endpoint_opt = resolve_endpoint(&cfg.telemetry.endpoint);
    let today = utc_day_stamp();

    let mut endpoint_res: Option<Result<UpdateCheckResult, String>> = None;
    if let Some(endpoint) = endpoint_opt {
        let should_ping = manual || (telemetry_allowed && cfg.telemetry.last_ping_day != today);
        if should_ping {
            let install_id = if telemetry_allowed {
                ensure_install_id()
            } else {
                String::new()
            };
            let payload = serde_json::json!({
                "install_id": install_id,
                "platform": current_platform(),
                "arch": std::env::consts::ARCH,
                "app_ver": cur,
                "os_ver": std::env::consts::OS,
            });
            let r = async {
                let resp = crate::http_client::client()
                    .post(&endpoint)
                    .timeout(Duration::from_secs(6))
                    .json(&payload)
                    .send()
                    .await
                    .map_err(|e| format!("网络请求失败: {}", e))?;
                if !resp.status().is_success() {
                    return Err(format!("更新检查返回 HTTP {}", resp.status()));
                }
                let val: serde_json::Value = resp
                    .json()
                    .await
                    .map_err(|e| format!("响应解析失败: {}", e))?;
                let latest_ver = val
                    .get("latest_ver")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&cur)
                    .trim_start_matches(['v', 'V'])
                    .to_string();
                let has_update = val
                    .get("has_update")
                    .and_then(|v| v.as_bool())
                    .unwrap_or_else(|| is_newer_version(&latest_ver, &cur));
                Ok(UpdateCheckResult {
                    current_ver: cur.clone(),
                    latest_ver,
                    has_update,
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

            if r.is_ok() && telemetry_allowed {
                let mut latest_cfg = config::load_config();
                if latest_cfg.telemetry.last_ping_day != today {
                    latest_cfg.telemetry.last_ping_day = today;
                    let _ = config::save_config(&latest_cfg);
                }
            }
            endpoint_res = Some(r);
        }
    }

    let final_res = match endpoint_res {
        Some(Ok(r)) if r.has_update && !r.download_url.is_empty() => r,
        other => match check_github_latest_release(&cur).await {
            Ok(gh) => gh,
            Err(gh_err) => match other {
                Some(Ok(r)) => r,
                Some(Err(ep_err)) => UpdateCheckResult {
                    current_ver: cur.clone(),
                    latest_ver: cur,
                    has_update: false,
                    force_update: false,
                    download_url: String::new(),
                    release_url: String::new(),
                    changelog: String::new(),
                    checked_at: now_secs(),
                    error: if manual { Some(format!("{}；{}", ep_err, gh_err)) } else { None },
                },
                None => UpdateCheckResult {
                    current_ver: cur.clone(),
                    latest_ver: cur,
                    has_update: false,
                    force_update: false,
                    download_url: String::new(),
                    release_url: String::new(),
                    changelog: String::new(),
                    checked_at: now_secs(),
                    error: if manual { Some(gh_err) } else { None },
                },
            },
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

fn extract_host_with_scheme<'a>(url: &'a str, scheme: &str) -> Option<&'a str> {
    let rest = url.trim().strip_prefix(scheme)?;
    let host_port = rest.split('/').next()?.split('?').next()?;
    let host = host_port.split(':').next()?.trim();
    if host.is_empty() { None } else { Some(host) }
}

pub fn is_allowed_update_url(url: &str, cfg_endpoint: &str) -> bool {
    if let Some(host) = extract_host_with_scheme(url, "https://") {
        let host_lc = host.to_ascii_lowercase();
        if matches!(
            host_lc.as_str(),
            "github.com"
                | "objects.githubusercontent.com"
                | "release-assets.githubusercontent.com"
                | "github-releases.githubusercontent.com"
        ) {
            return true;
        }
        if matches!(host_lc.as_str(), "gh-proxy.com" | "ghproxy.net" | "wget.la")
            && url.contains("/https://github.com/fang-unknown/xiaoju-desk-app/")
        {
            return true;
        }
        if let Some(ep) = resolve_endpoint(cfg_endpoint) {
            if let Some(ep_host) = extract_host_with_scheme(&ep, "https://") {
                if host_lc == ep_host.to_ascii_lowercase() {
                    return true;
                }
            }
        }
        return false;
    }
    // Allow local loopback http:// ONLY when the user explicitly configured a loopback endpoint for local testing.
    if let Some(host) = extract_host_with_scheme(url, "http://") {
        let host_lc = host.to_ascii_lowercase();
        if host_lc == "127.0.0.1" || host_lc == "localhost" {
            if let Some(ep_host) = extract_host_with_scheme(cfg_endpoint, "http://") {
                return ep_host.eq_ignore_ascii_case(&host_lc);
            }
        }
    }
    false
}

pub fn infer_installer_ext(url: &str) -> Option<&'static str> {
    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if path.ends_with(".dmg") {
        Some("dmg")
    } else if path.ends_with(".msi") {
        Some("msi")
    } else if path.ends_with(".exe") {
        Some("exe")
    } else {
        None
    }
}

/// Download installer directly via Rust HTTP client (no browser quarantine / Mark-of-the-Web)
/// and install/replace the application on macOS & Windows.
pub async fn download_and_install_update(
    app: tauri::AppHandle,
    download_url: String,
) -> Result<String, String> {
    let url = download_url.trim().to_string();
    let cfg = config::load_config();
    if !is_allowed_update_url(&url, &cfg.telemetry.endpoint) {
        return Err("更新下载地址不在允许的 HTTPS 来源范围内".into());
    }
    let ext = infer_installer_ext(&url)
        .ok_or_else(|| "当前更新链接不是直链安装包，请点击右侧“手动下载”".to_string())?;

    #[cfg(target_os = "macos")]
    if ext != "dmg" {
        return Err("macOS 自动更新仅支持 .dmg 安装包，请点击“手动下载”".into());
    }
    #[cfg(target_os = "windows")]
    if ext != "msi" && ext != "exe" {
        return Err("Windows 自动更新仅支持 .msi / .exe 安装包，请点击“手动下载”".into());
    }

    let tmp_dir = std::env::temp_dir().join(format!("xiaoju-update-{}", now_secs()));
    std::fs::create_dir_all(&tmp_dir).map_err(|e| format!("创建临时目录失败: {}", e))?;
    let installer_path = tmp_dir.join(format!("XiaoJuDesk-update.{}", ext));

    // For GitHub release URLs, try CN-accessible mirrors in order, then direct GitHub
    let candidate_urls: Vec<String> =
        if url.starts_with("https://github.com/fang-unknown/xiaoju-desk-app/") {
            let mut list: Vec<String> = GH_MIRROR_PREFIXES
                .iter()
                .map(|p| format!("{}{}", p, url))
                .collect();
            list.push(url.clone());
            list
        } else {
            vec![url.clone()]
        };

    let mut last_err = String::new();
    let mut resp_opt = None;
    for cand in &candidate_urls {
        match crate::http_client::client()
            .get(cand)
            .header("User-Agent", "xiaoju-desk-updater")
            .timeout(Duration::from_secs(300))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => {
                resp_opt = Some(r);
                break;
            }
            Ok(r) => {
                last_err = format!("下载返回 HTTP {}", r.status());
            }
            Err(e) => {
                last_err = format!("下载安装包失败: {}", e);
            }
        }
    }
    let Some(mut resp) = resp_opt else {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(if last_err.is_empty() {
            "下载安装包失败".into()
        } else {
            last_err
        });
    };

    {
        use std::io::Write;
        let mut file = std::fs::File::create(&installer_path)
            .map_err(|e| format!("写入临时文件失败: {}", e))?;
        let mut total: u64 = 0;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("下载中断: {}", e))?
        {
            file.write_all(&chunk)
                .map_err(|e| format!("写入磁盘失败: {}", e))?;
            total += chunk.len() as u64;
        }
        if total < 1024 * 100 {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return Err("下载的安装包体积异常，请改用“手动下载”".into());
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mount_dir = tmp_dir.join("mount");
        std::fs::create_dir_all(&mount_dir).map_err(|e| format!("创建挂载点失败: {}", e))?;
        let attach = std::process::Command::new("hdiutil")
            .args([
                "attach",
                &installer_path.to_string_lossy(),
                "-nobrowse",
                "-readonly",
                "-quiet",
                "-mountpoint",
                &mount_dir.to_string_lossy(),
            ])
            .status()
            .map_err(|e| format!("挂载镜像失败: {}", e))?;
        if !attach.success() {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return Err("无法挂载下载的 .dmg 镜像".into());
        }

        let src_app = std::fs::read_dir(&mount_dir)
            .ok()
            .and_then(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .find(|p| p.extension().and_then(|s| s.to_str()) == Some("app"))
            });

        let Some(src_app) = src_app else {
            let _ = std::process::Command::new("hdiutil")
                .args(["detach", &mount_dir.to_string_lossy(), "-quiet"])
                .status();
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return Err("镜像内未找到 .app 应用包".into());
        };

        let target_app = std::path::PathBuf::from("/Applications/XiaoJu Desk.app");
        let staged_app = std::path::PathBuf::from("/Applications/XiaoJu Desk.app.new");
        let _ = std::fs::remove_dir_all(&staged_app);

        let ditto_status = std::process::Command::new("ditto")
            .args([src_app.as_os_str(), staged_app.as_os_str()])
            .status();

        let _ = std::process::Command::new("hdiutil")
            .args(["detach", &mount_dir.to_string_lossy(), "-quiet"])
            .status();
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let ok = ditto_status.map(|s| s.success()).unwrap_or(false);
        if !ok {
            let _ = std::fs::remove_dir_all(&staged_app);
            return Err("复制到 /Applications 失败（请确认当前账号有权限写入应用程序目录）".into());
        }

        let _ = std::fs::remove_dir_all(&target_app);
        if let Err(e) = std::fs::rename(&staged_app, &target_app) {
            return Err(format!("替换旧版本失败: {}", e));
        }
        let _ = std::process::Command::new("xattr")
            .args(["-cr", "/Applications/XiaoJu Desk.app"])
            .status();

        let _ = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 1; open '/Applications/XiaoJu Desk.app'"])
            .spawn();

        let app_exit = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(350)).await;
            app_exit.exit(0);
        });
        return Ok("更新完成，正在重启 XiaoJu Desk…".into());
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let path_str = installer_path.to_string_lossy().to_string();
        let spawn_res = if ext == "msi" {
            std::process::Command::new("msiexec.exe")
                .args(["/i", &path_str, "/passive"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
        } else {
            std::process::Command::new(&path_str)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
        };
        if let Err(e) = spawn_res {
            return Err(format!("启动安装程序失败: {}", e));
        }
        let app_exit = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_millis(450)).await;
            app_exit.exit(0);
        });
        return Ok("已下载新版，正在启动安装向导并退出当前进程…".into());
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = app;
        Ok(format!("已下载到 {}", installer_path.display()))
    }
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

    #[test]
    fn test_allowed_update_url_validates_https_hosts() {
        assert!(is_allowed_update_url(
            "https://github.com/fang-unknown/xiaoju-desk-app/releases/download/v0.2.0/app.dmg",
            ""
        ));
        assert!(is_allowed_update_url(
            "https://objects.githubusercontent.com/some/file.msi",
            ""
        ));
        assert!(!is_allowed_update_url("http://github.com/a/b.dmg", ""));
        assert!(!is_allowed_update_url("https://evil.example.com/app.dmg", ""));
        assert!(is_allowed_update_url(
            "https://mirror.example.com/app.dmg",
            "https://mirror.example.com/api/v1/check-update"
        ));
    }

    #[test]
    fn test_infer_installer_ext_detects_known_packages() {
        assert_eq!(
            infer_installer_ext("https://github.com/x/y/XiaoJu.dmg?token=1"),
            Some("dmg")
        );
        assert_eq!(
            infer_installer_ext("https://github.com/x/y/XiaoJu.msi"),
            Some("msi")
        );
        assert_eq!(
            infer_installer_ext("https://github.com/x/y/releases/tag/v0.1.0"),
            None
        );
    }
}
