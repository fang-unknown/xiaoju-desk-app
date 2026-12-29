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
    #[cfg(unix)]
    let filled = {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut b))
            .is_ok()
    };
    #[cfg(not(unix))]
    let filled = false;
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

static HEARTBEAT: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn request_heartbeat() {
    HEARTBEAT.notify_one();
}

pub fn official_statistics() -> bool {
    option_env!("XIAOJU_OFFICIAL_BUILD") == Some("1")
        && option_env!("XIAOJU_UPDATE_ENDPOINT").is_some_and(|s| s.starts_with("https://"))
}

fn due(prefs: &xiaoju_core::TelemetryConfig, today: &str, dnt: bool) -> bool {
    !dnt && prefs.statistics == Some(true) && prefs.last_ping_day != today
}

async fn heartbeat() {
    let today = utc_day_stamp();
    let prefs = config::load_config().telemetry;
    if !due(&prefs, &today, is_do_not_track()) {
        return;
    }
    let Some(endpoint) = resolve_endpoint(&prefs.endpoint).filter(|ep| ep.starts_with("https://"))
    else {
        return;
    };
    if prefs.install_id.is_empty()
        && config::edit_telemetry(|p| {
            if p.statistics == Some(true) && p.install_id.is_empty() {
                p.install_id = generate_uuid_v4();
            }
        })
        .is_err()
    {
        return;
    }
    let current = config::load_config().telemetry;
    if !due(&current, &today, is_do_not_track()) || current.install_id.is_empty() {
        return;
    }
    let payload = serde_json::json!({
        "install_id": current.install_id,
        "platform":current_platform(),
        "arch":std::env::consts::ARCH,
        "app_ver":current_app_version(),
        "os_ver":std::env::consts::OS,
    });
    if crate::http_client::client()
        .post(endpoint)
        .timeout(Duration::from_secs(8))
        .json(&payload)
        .send()
        .await
        .is_ok_and(|r| r.status().is_success())
    {
        let _ = config::edit_telemetry(|p| {
            if p.install_id == current.install_id {
                p.last_ping_day = today;
            }
        });
    }
}

const GITHUB_RELEASES_LATEST_API: &str =
    "https://api.github.com/repos/fang-unknown/xiaoju-desk-app/releases/latest";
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

fn select_package(release: &serde_json::Value, os: &str, arch: &str) -> Option<(String, String)> {
    let tag = release["tag_name"].as_str()?;
    let ver = tag.strip_prefix('v')?;
    if ver.split('.').count() != 3 || !ver.split('.').all(|p| p.parse::<u32>().is_ok()) {
        return None;
    }
    let suffix = match (os, arch) {
        ("macos", "aarch64") => "aarch64.dmg",
        ("macos", "x86_64") => "x64.dmg",
        ("windows", "x86_64") => "x64-setup.exe",
        _ => return None,
    };
    let url=format!("https://github.com/fang-unknown/xiaoju-desk-app/releases/download/{tag}/XiaoJu.Desk_{ver}_{suffix}");
    let asset = release["assets"]
        .as_array()?
        .iter()
        .find(|a| a["browser_download_url"] == url)?;
    let hash = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    (hash.len() == 64 && hash.bytes().all(|v| v.is_ascii_hexdigit()))
        .then(|| (url, hash.to_ascii_lowercase()))
}

fn signed_entry(manifest: &[u8], signature: &[u8], filename: &str, hash: &str) -> bool {
    let key = ring::signature::UnparsedPublicKey::new(
        &ring::signature::RSA_PKCS1_2048_8192_SHA256,
        include_bytes!("../../../../scripts/release-key.der"),
    );
    if key.verify(manifest, signature).is_err() {
        return false;
    }
    let entry = format!("{hash}  {filename}");
    std::str::from_utf8(manifest).is_ok_and(|s| s.lines().any(|line| line == entry))
}

async fn release_file(url: &str) -> Result<Vec<u8>, String> {
    let mut resp = crate::http_client::client()
        .get(url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| "获取发行签名失败，已取消更新")?;
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| "签名下载中断")? {
        if data.len() + chunk.len() > 16384 {
            return Err("发行签名文件异常".into());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

async fn github_release() -> Result<serde_json::Value, String> {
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
    Ok(val)
}

async fn check_github_latest_release(cur: &str) -> Result<UpdateCheckResult, String> {
    let val = github_release().await?;
    let latest_ver = val["tag_name"]
        .as_str()
        .ok_or("发行版本号缺失")?
        .trim_start_matches('v')
        .to_owned();
    let has_update = is_newer_version(&latest_ver, cur);
    let package = select_package(&val, std::env::consts::OS, std::env::consts::ARCH);
    if has_update && package.is_none() {
        return Err("新版本缺少对应架构的安装包或 SHA-256，已停止更新".into());
    }
    let download_url = package.map(|p| p.0).unwrap_or_default();
    let release_url = "https://github.com/fang-unknown/xiaoju-desk-app/releases/latest".to_owned();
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

fn should_check(manual: bool, enabled: bool, dnt: bool) -> bool {
    manual || (enabled && !dnt)
}

pub async fn check_for_updates(manual: bool) -> UpdateCheckResult {
    let cur = current_app_version().to_string();
    let cfg = config::load_config();
    let dnt = is_do_not_track();
    if !should_check(manual, cfg.telemetry.enabled, dnt) {
        return UpdateCheckResult {
            current_ver: cur.clone(),
            latest_ver: cur,
            ..Default::default()
        };
    }
    let final_res = check_github_latest_release(&cur)
        .await
        .unwrap_or_else(|e| UpdateCheckResult {
            current_ver: cur.clone(),
            latest_ver: cur,
            error: Some(e),
            ..Default::default()
        });
    if let Ok(mut g) = update_cache().write() {
        *g = Some(final_res.clone());
    }
    final_res
}

/// Spawn silent background update + heartbeat check shortly after app startup.
pub fn spawn_startup_check() {
    tauri::async_runtime::spawn(async {
        loop {
            heartbeat().await;
            tokio::select! {
                _ = HEARTBEAT.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(900)) => {},
            }
        }
    });
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(6)).await;
        let _ = check_for_updates(false).await;
    });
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
    let release = github_release().await?;
    let (trusted, expected) =
        select_package(&release, std::env::consts::OS, std::env::consts::ARCH)
            .ok_or("缺少适配本机的可信安装包")?;
    if trusted != url
        || !is_newer_version(
            release["tag_name"].as_str().unwrap_or_default(),
            current_app_version(),
        )
    {
        return Err("发行版本或下载地址已变化，请重新检查更新".into());
    }
    let (base, filename) = trusted.rsplit_once('/').ok_or("发行地址错误")?;
    let manifest = release_file(&format!("{base}/SHA256SUMS")).await?;
    let signature = release_file(&format!("{base}/SHA256SUMS.sig")).await?;
    if !signed_entry(&manifest, &signature, filename, &expected) {
        return Err("发行签名校验失败，已取消更新".into());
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

    let temp = tempfile::Builder::new()
        .prefix("xiaoju-update-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let tmp_dir = temp.path();
    let installer_path = tmp_dir.join(format!("XiaoJuDesk-update.{ext}"));
    let mut resp = crate::http_client::client()
        .get(&url)
        .timeout(Duration::from_secs(300))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("下载失败: {e}"))?;
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&installer_path)
            .map_err(|e| format!("写入临时文件失败: {}", e))?;
        let mut total: u64 = 0;
        while let Some(chunk) = resp.chunk().await.map_err(|e| format!("下载中断: {}", e))? {
            digest.update(&chunk);
            file.write_all(&chunk)
                .map_err(|e| format!("写入磁盘失败: {}", e))?;
            total += chunk.len() as u64;
        }
        if digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
            != expected
        {
            return Err("安装包 SHA-256 不匹配，已取消安装".into());
        }
        if total < 1024 * 100 {
            return Err("下载的安装包体积异常，请改用“手动下载”".into());
        }
    }

    #[cfg(target_os = "macos")]
    {
        let stage = tempfile::Builder::new()
            .prefix(".xiaoju-")
            .tempdir_in("/Applications")
            .map_err(|e| e.to_string())?;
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
            return Err("无法挂载下载的 .dmg 镜像".into());
        }

        let src_app = std::fs::read_dir(&mount_dir).ok().and_then(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .find(|p| p.extension().and_then(|s| s.to_str()) == Some("app"))
        });

        let Some(src_app) = src_app else {
            let _ = std::process::Command::new("hdiutil")
                .args(["detach", &mount_dir.to_string_lossy(), "-quiet"])
                .status();

            return Err("镜像内未找到 .app 应用包".into());
        };

        let staged_app = stage.path().join("XiaoJu Desk.app");
        let arch = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x86_64"
        };
        let ditto_status = std::process::Command::new("ditto")
            .args([src_app.as_os_str(), staged_app.as_os_str()])
            .status();

        let _ = std::process::Command::new("hdiutil")
            .args(["detach", &mount_dir.to_string_lossy(), "-quiet"])
            .status();

        let ok = ditto_status.map(|s| s.success()).unwrap_or(false);
        if !ok {
            let _ = std::fs::remove_dir_all(&staged_app);
            return Err("复制到 /Applications 失败（请确认当前账号有权限写入应用程序目录）".into());
        }

        if !std::process::Command::new("/usr/bin/lipo")
            .arg(staged_app.join("Contents/MacOS/xiaoju-desk-app"))
            .args(["-verify_arch", arch])
            .status()
            .is_ok_and(|s| s.success())
        {
            return Err("安装包架构不匹配，已保留原版本".into());
        }
        // Let the old process release its listener before starting the new app.
        std::process::Command::new("/bin/bash")
            .args([
                "-c",
                include_str!("../../../../scripts/finish-macos-update.sh"),
                "xiaoju-updater",
            ])
            .arg(std::process::id().to_string())
            .arg(stage.path())
            .spawn()
            .map_err(|e| format!("无法启动更新助手: {e}"))?;
        let _ = stage.keep();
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
        let _ = temp.keep(); // Windows installer continues after this process exits.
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
    fn verify_release_manifest_and_reject_substitution() {
        let signature = include_bytes!("../../../../scripts/fixtures/test-manifest.sig");
        let hash = "65e8d468c2b5cd37e23838d30ea4e34cacd74f114b962a070b5c36144860efa1";
        let name = "signature-test.txt";
        let manifest = format!("{hash}  {name}\n");
        assert!(signed_entry(manifest.as_bytes(), signature, name, hash));
        assert!(!signed_entry(
            manifest.as_bytes(),
            signature,
            "other.exe",
            hash
        ));
        assert!(!signed_entry(
            manifest.as_bytes(),
            signature,
            name,
            "changed"
        ));
        assert!(!signed_entry(
            manifest.trim().as_bytes(),
            signature,
            name,
            hash
        ));
        assert!(!signed_entry(
            manifest.as_bytes(),
            &signature[1..],
            name,
            hash
        ));
    }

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
    fn legacy_settings_never_opt_in() {
        let old: xiaoju_core::TelemetryConfig =
            serde_json::from_str(r#"{"enabled":false,"install_id":"previous-id"}"#).unwrap();
        assert!(!old.enabled && !due(&old, "day-1", false));
        let mut prefs = old;
        prefs.statistics = Some(true);
        assert!(due(&prefs, "day-1", false));
        assert!(!due(&prefs, "day-1", true));
        prefs.last_ping_day = "day-1".to_string();
        assert!(!due(&prefs, "day-1", false));
        assert!(due(&prefs, "day-2", false));
        prefs.enabled = true;
        prefs.statistics = Some(false);
        assert!(!due(&prefs, "day-2", false));
    }

    #[test]
    fn intel_and_windows_require_matching_tag_and_repository() {
        for (os, suffix) in [("windows", "x64-setup.exe"), ("macos", "x64.dmg")] {
            let url = format!("https://github.com/fang-unknown/xiaoju-desk-app/releases/download/v0.1.3/XiaoJu.Desk_0.1.3_{suffix}");
            let mut r = serde_json::json!({"tag_name":"v0.1.3","assets":[{"browser_download_url":url,"digest":format!("sha256:{}","a".repeat(64))}]});
            assert!(select_package(&r, os, "x86_64").is_some());
            assert!(select_package(&r, os, "aarch64").is_none());
            r["assets"][0]["browser_download_url"] = url.replace("fang-unknown", "other").into();
            assert!(select_package(&r, os, "x86_64").is_none());
            r["assets"][0]["browser_download_url"] = url.into();
            r["tag_name"] = "v0.1.4".into();
            assert!(select_package(&r, os, "x86_64").is_none());
        }
    }

    #[test]
    fn platform_digest_and_consent() {
        let url="https://github.com/fang-unknown/xiaoju-desk-app/releases/download/v0.1.2/XiaoJu.Desk_0.1.2_aarch64.dmg";
        let mut release = serde_json::json!({"tag_name":"v0.1.2","assets":[{"browser_download_url":url,"digest":format!("sha256:{}","a".repeat(64))}]});
        assert!(select_package(&release, "macos", "aarch64").is_some());
        assert!(select_package(&release, "macos", "x86_64").is_none());
        assert!(select_package(&release, "windows", "x86_64").is_none());
        release["assets"][0]["digest"] = "sha256:bad".into();
        assert!(select_package(&release, "macos", "aarch64").is_none());
        assert!(!should_check(false, false, false));
        assert!(!should_check(false, true, true));
        assert!(should_check(true, false, true));
        assert!(should_check(false, true, false));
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
