//! Cross-platform native system sensors for XiaoJu Desk.
//!
//! Design principles:
//! - Prefer public OS-native APIs (CoreMediaIO/CoreAudio/Foundation/Win32/dynamic NVML) with zero extra crates.
//! - Never prompt for invasive permissions (TCC / Accessibility) in background loops; fail silently when unavailable.
//! - Version-safe across macOS 12-16+ (Apple Silicon & Intel) and Windows 10/11 (x64/ARM64).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::process::Command;
use xiaoju_core::{
    AmbientNotice, CalendarNextState, ClipboardRelayState, DevContextState, DisplayEnvState,
    ThermalGpuState, UnreadBadgeItem, UnreadBadgesState,
};

use crate::state::{now_secs, AppState};

// ============================================================================
// 1. Thermal Pressure & GPU Telemetry (macOS NSProcessInfo + IOReg / Win NVML)
// ============================================================================

#[cfg(target_os = "macos")]
fn read_macos_thermal_level() -> &'static str {
    use std::ffi::{c_char, c_void};

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *const c_void;
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_msgSend(receiver: *const c_void, sel: *const c_void) -> *const c_void;
    }

    unsafe {
        let cls = objc_getClass(b"NSProcessInfo\0".as_ptr() as *const c_char);
        if cls.is_null() {
            return "nominal";
        }
        let sel_info = sel_registerName(b"processInfo\0".as_ptr() as *const c_char);
        let info = objc_msgSend(cls, sel_info);
        if info.is_null() {
            return "nominal";
        }
        let sel_thermal = sel_registerName(b"thermalState\0".as_ptr() as *const c_char);
        let msg_i64: unsafe extern "C" fn(*const c_void, *const c_void) -> i64 =
            std::mem::transmute(objc_msgSend as *const c_void);
        match msg_i64(info, sel_thermal) {
            1 => "fair",
            2 => "serious",
            3 => "critical",
            _ => "nominal",
        }
    }
}

/// Parse `ioreg -r -d 1 -c IOAccelerator` output for Apple Silicon / Intel GPU utilization & in-use memory.
pub fn parse_macos_ioaccelerator_gpu(raw: &str) -> (Option<u8>, Option<u64>) {
    let mut util: Option<u8> = None;
    let mut mem_mb: Option<u64> = None;
    for line in raw.lines() {
        if !line.contains("PerformanceStatistics") {
            continue;
        }
        if util.is_none() {
            for key in ["\"Device Utilization %\"=", "\"GPU Activity(%)\"="] {
                if let Some(pos) = line.find(key) {
                    let rest = &line[pos + key.len()..];
                    let digits: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    if let Ok(v) = digits.parse::<u16>() {
                        util = Some(v.min(100) as u8);
                        break;
                    }
                }
            }
        }
        if mem_mb.is_none() {
            for key in ["\"In use system memory\"=", "\"vramUsedBytes\"="] {
                if let Some(pos) = line.find(key) {
                    let rest = &line[pos + key.len()..];
                    let digits: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    if let Ok(bytes) = digits.parse::<u64>() {
                        mem_mb = Some(bytes / (1024 * 1024));
                        break;
                    }
                }
            }
        }
        if util.is_some() && mem_mb.is_some() {
            break;
        }
    }
    (util, mem_mb)
}

#[cfg(target_os = "macos")]
async fn sample_thermal_gpu() -> ThermalGpuState {
    let level = read_macos_thermal_level();
    let ioreg_out = run_cmd_timeout("/usr/sbin/ioreg", &["-r", "-d", "1", "-c", "IOAccelerator"], 2)
        .await
        .unwrap_or_default();
    let (gpu_util_pct, gpu_mem_used_mb) = parse_macos_ioaccelerator_gpu(&ioreg_out);
    ThermalGpuState {
        thermal_level: level.into(),
        cpu_temp_c: None,
        gpu_util_pct,
        gpu_mem_used_mb,
        gpu_mem_total_mb: None,
        gpu_temp_c: None,
        ts: now_secs(),
    }
}

#[cfg(target_os = "windows")]
mod win_nvml {
    use std::ffi::{c_char, c_void};
    use std::sync::OnceLock;

    #[repr(C)]
    struct NvmlUtilization {
        gpu: u32,
        memory: u32,
    }

    #[repr(C)]
    struct NvmlMemory {
        total: u64,
        free: u64,
        used: u64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *const c_void;
    }

    struct NvmlApi {
        handle: *mut c_void,
        get_util: unsafe extern "C" fn(*mut c_void, *mut NvmlUtilization) -> i32,
        get_mem: unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> i32,
        get_temp: unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32,
    }
    unsafe impl Send for NvmlApi {}
    unsafe impl Sync for NvmlApi {}

    static NVML: OnceLock<Option<NvmlApi>> = OnceLock::new();

    fn init_nvml() -> Option<NvmlApi> {
        unsafe {
            let candidates = [
                "nvml.dll",
                r"C:\Windows\System32\nvml.dll",
                r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
            ];
            let mut hmod: *mut c_void = std::ptr::null_mut();
            for cand in candidates {
                let wide: Vec<u16> = cand.encode_utf16().chain(std::iter::once(0)).collect();
                hmod = LoadLibraryW(wide.as_ptr());
                if !hmod.is_null() {
                    break;
                }
            }
            if hmod.is_null() {
                return None;
            }
            let p_init = GetProcAddress(hmod, b"nvmlInit_v2\0".as_ptr() as *const c_char);
            let p_dev =
                GetProcAddress(hmod, b"nvmlDeviceGetHandleByIndex_v2\0".as_ptr() as *const c_char);
            let p_util =
                GetProcAddress(hmod, b"nvmlDeviceGetUtilizationRates\0".as_ptr() as *const c_char);
            let p_mem =
                GetProcAddress(hmod, b"nvmlDeviceGetMemoryInfo\0".as_ptr() as *const c_char);
            let p_temp =
                GetProcAddress(hmod, b"nvmlDeviceGetTemperature\0".as_ptr() as *const c_char);
            if p_init.is_null()
                || p_dev.is_null()
                || p_util.is_null()
                || p_mem.is_null()
                || p_temp.is_null()
            {
                return None;
            }
            let nvml_init: unsafe extern "C" fn() -> i32 = std::mem::transmute(p_init);
            if nvml_init() != 0 {
                return None;
            }
            let get_handle: unsafe extern "C" fn(u32, *mut *mut c_void) -> i32 =
                std::mem::transmute(p_dev);
            let mut dev: *mut c_void = std::ptr::null_mut();
            if get_handle(0, &mut dev) != 0 || dev.is_null() {
                return None;
            }
            Some(NvmlApi {
                handle: dev,
                get_util: std::mem::transmute(p_util),
                get_mem: std::mem::transmute(p_mem),
                get_temp: std::mem::transmute(p_temp),
            })
        }
    }

    pub fn sample_gpu() -> Option<(u8, u64, u64, f32)> {
        let api = NVML.get_or_init(init_nvml).as_ref()?;
        unsafe {
            let mut u = NvmlUtilization { gpu: 0, memory: 0 };
            let mut m = NvmlMemory {
                total: 0,
                free: 0,
                used: 0,
            };
            let mut temp: u32 = 0;
            let _ = (api.get_util)(api.handle, &mut u);
            let _ = (api.get_mem)(api.handle, &mut m);
            let _ = (api.get_temp)(api.handle, 0, &mut temp);
            Some((
                u.gpu.min(100) as u8,
                m.used / (1024 * 1024),
                m.total / (1024 * 1024),
                temp as f32,
            ))
        }
    }
}

#[allow(dead_code)]
pub fn map_temp_to_thermal_level(temp_c: f32) -> &'static str {
    if temp_c >= 88.0 {
        "critical"
    } else if temp_c >= 79.0 {
        "serious"
    } else if temp_c >= 68.0 {
        "fair"
    } else {
        "nominal"
    }
}

#[cfg(target_os = "windows")]
async fn sample_thermal_gpu() -> ThermalGpuState {
    let gpu = tokio::task::spawn_blocking(win_nvml::sample_gpu)
        .await
        .ok()
        .flatten();
    if let Some((util, used_mb, total_mb, temp_c)) = gpu {
        ThermalGpuState {
            thermal_level: map_temp_to_thermal_level(temp_c).into(),
            cpu_temp_c: None,
            gpu_util_pct: Some(util),
            gpu_mem_used_mb: Some(used_mb),
            gpu_mem_total_mb: Some(total_mb),
            gpu_temp_c: Some(temp_c),
            ts: now_secs(),
        }
    } else {
        ThermalGpuState {
            thermal_level: "nominal".into(),
            cpu_temp_c: None,
            gpu_util_pct: None,
            gpu_mem_used_mb: None,
            gpu_mem_total_mb: None,
            gpu_temp_c: None,
            ts: now_secs(),
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_thermal_gpu() -> ThermalGpuState {
    ThermalGpuState {
        thermal_level: "nominal".into(),
        ts: now_secs(),
        ..Default::default()
    }
}

// ============================================================================
// 2. Clipboard Change Watcher (Privacy-aware: ignores concealed passwords)
// ============================================================================

/// Classify clipboard text into `Some((kind, preview))` if suitable for OLED relay.
/// Filters out empty/huge blobs, API keys, private keys, and JWTs.
pub fn classify_clipboard_text(raw: &str) -> Option<(&'static str, String)> {
    let trimmed = raw.trim();
    if trimmed.len() < 4 || trimmed.len() > 2048 {
        return None;
    }
    // Privacy guard: never relay private keys, bearer tokens, or common secret prefixes
    let low = trimmed.to_lowercase();
    if low.contains("begin private key")
        || low.contains("begin rsa private")
        || low.starts_with("sk-")
        || low.starts_with("ghp_")
        || low.starts_with("gho_")
        || low.starts_with("xoxb-")
        || low.starts_with("aiza")
        || low.starts_with("eyj") && trimmed.matches('.').count() == 2 && trimmed.len() > 60
    {
        return None;
    }

    // URL detection
    if (low.starts_with("http://") || low.starts_with("https://")) && !trimmed.contains(char::is_whitespace) {
        let preview = trimmed
            .trim_start_matches("https://")
            .trim_start_matches("http://");
        let short: String = preview.chars().take(42).collect();
        return Some(("url", short));
    }

    // OTP / verification code (4-8 digits, or short message containing verification code)
    if trimmed.len() >= 4 && trimmed.len() <= 8 && trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Some(("otp", trimmed.to_string()));
    }

    // Normal single/short text useful for scanning to phone (<= 240 chars)
    if trimmed.chars().count() <= 240 {
        let one_line = trimmed.replace(['\r', '\n'], " ");
        let short: String = one_line.chars().take(36).collect();
        return Some(("text", short));
    }

    None
}

#[cfg(target_os = "macos")]
fn read_macos_clipboard_if_changed(last_change_count: &mut i64) -> Option<String> {
    use std::ffi::{c_char, c_void, CStr};

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}
    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *const c_void;
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_msgSend(receiver: *const c_void, sel: *const c_void) -> *const c_void;
    }

    unsafe {
        let cls = objc_getClass(b"NSPasteboard\0".as_ptr() as *const c_char);
        if cls.is_null() {
            return None;
        }
        let sel_gen = sel_registerName(b"generalPasteboard\0".as_ptr() as *const c_char);
        let pb = objc_msgSend(cls, sel_gen);
        if pb.is_null() {
            return None;
        }
        let sel_cc = sel_registerName(b"changeCount\0".as_ptr() as *const c_char);
        let msg_i64: unsafe extern "C" fn(*const c_void, *const c_void) -> i64 =
            std::mem::transmute(objc_msgSend as *const c_void);
        let cc = msg_i64(pb, sel_cc);
        if *last_change_count == 0 {
            *last_change_count = cc;
            return None; // skip initial clipboard at startup
        }
        if cc == *last_change_count {
            return None;
        }
        *last_change_count = cc;

        // Check pasteboard types to skip 1Password / Bitwarden concealed or auto-generated items
        let ns_str_cls = objc_getClass(b"NSString\0".as_ptr() as *const c_char);
        let sel_str_utf8 = sel_registerName(b"stringWithUTF8String:\0".as_ptr() as *const c_char);
        let msg_str_from_c: unsafe extern "C" fn(
            *const c_void,
            *const c_void,
            *const c_char,
        ) -> *const c_void = std::mem::transmute(objc_msgSend as *const c_void);
        let sel_data_for_type = sel_registerName(b"dataForType:\0".as_ptr() as *const c_char);
        let msg_obj_1: unsafe extern "C" fn(
            *const c_void,
            *const c_void,
            *const c_void,
        ) -> *const c_void = std::mem::transmute(objc_msgSend as *const c_void);

        for secret_type in [
            b"org.nspasteboard.ConcealedType\0".as_ptr() as *const c_char,
            b"org.nspasteboard.AutoGeneratedType\0".as_ptr() as *const c_char,
            b"com.agilebits.onepassword\0".as_ptr() as *const c_char,
        ] {
            let t_ns = msg_str_from_c(ns_str_cls, sel_str_utf8, secret_type);
            if !t_ns.is_null() && !msg_obj_1(pb, sel_data_for_type, t_ns).is_null() {
                return None;
            }
        }

        let sel_str_for_type = sel_registerName(b"stringForType:\0".as_ptr() as *const c_char);
        let uti = msg_str_from_c(
            ns_str_cls,
            sel_str_utf8,
            b"public.utf8-plain-text\0".as_ptr() as *const c_char,
        );
        let ns_val = msg_obj_1(pb, sel_str_for_type, uti);
        if ns_val.is_null() {
            return None;
        }
        let sel_utf8 = sel_registerName(b"UTF8String\0".as_ptr() as *const c_char);
        let msg_cstr: unsafe extern "C" fn(*const c_void, *const c_void) -> *const c_char =
            std::mem::transmute(objc_msgSend as *const c_void);
        let ptr = msg_cstr(ns_val, sel_utf8);
        if ptr.is_null() {
            return None;
        }
        Some(CStr::from_ptr(ptr).to_string_lossy().to_string())
    }
}

#[cfg(target_os = "windows")]
fn read_windows_clipboard_if_changed(last_seq: &mut u32) -> Option<String> {
    #[link(name = "user32")]
    extern "system" {
        fn GetClipboardSequenceNumber() -> u32;
    }
    let seq = unsafe { GetClipboardSequenceNumber() };
    if *last_seq == 0 {
        *last_seq = seq;
        return None;
    }
    if seq == *last_seq {
        return None;
    }
    *last_seq = seq;
    let txt = crate::win_native::read_clipboard_text(2048);
    if txt.trim().is_empty() {
        None
    } else {
        Some(txt)
    }
}

// ============================================================================
// 3. Removable Volume / USB Storage Hotplug (macOS /Volumes, Windows Drives)
// ============================================================================

#[derive(Debug, Clone)]
struct MountedVolume {
    id: String,
    name: String,
    free_gb: u64,
    total_gb: u64,
}

#[cfg(target_os = "macos")]
fn scan_removable_volumes() -> Vec<MountedVolume> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/Volumes") else {
        return out;
    };
    for ent in entries.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.eq_ignore_ascii_case("Macintosh HD") {
            continue;
        }
        let path = ent.path();
        // Skip symlinks pointing to "/" (boot volume alias in /Volumes)
        if let Ok(target) = std::fs::read_link(&path) {
            if target == Path::new("/") {
                continue;
            }
        }
        if let Some((free_gb, total_gb)) = macos_statvfs_gb(&path) {
            if total_gb > 0 {
                out.push(MountedVolume {
                    id: path.to_string_lossy().to_string(),
                    name,
                    free_gb,
                    total_gb,
                });
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
fn macos_statvfs_gb(path: &Path) -> Option<(u64, u64)> {
    use std::ffi::CString;

    #[repr(C)]
    struct Statvfs {
        f_bsize: u64,
        f_frsize: u64,
        f_blocks: u32,
        f_bfree: u32,
        f_bavail: u32,
        f_files: u32,
        f_ffree: u32,
        f_favail: u32,
        f_fsid: u64,
        f_flag: u64,
        f_namemax: u64,
    }
    extern "C" {
        fn statvfs(path: *const std::ffi::c_char, buf: *mut Statvfs) -> i32;
    }

    let cpath = CString::new(path.to_string_lossy().as_bytes()).ok()?;
    let mut st: Statvfs = unsafe { std::mem::zeroed() };
    if unsafe { statvfs(cpath.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let unit = if st.f_frsize > 0 { st.f_frsize } else { st.f_bsize };
    let total_gb = (st.f_blocks as u64).saturating_mul(unit) / (1024 * 1024 * 1024);
    let free_gb = (st.f_bavail as u64).saturating_mul(unit) / (1024 * 1024 * 1024);
    Some((free_gb, total_gb))
}

#[cfg(target_os = "windows")]
fn scan_removable_volumes() -> Vec<MountedVolume> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalDrives() -> u32;
        fn GetDriveTypeW(lp_root_path_name: *const u16) -> u32;
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }
    const DRIVE_REMOVABLE: u32 = 2;

    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if (mask & (1 << i)) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{}:\\", letter);
        let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
        let dtype = unsafe { GetDriveTypeW(wide.as_ptr()) };
        if dtype != DRIVE_REMOVABLE {
            continue;
        }
        let mut avail: u64 = 0;
        let mut total: u64 = 0;
        let mut free: u64 = 0;
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
        if ok != 0 && total > 0 {
            out.push(MountedVolume {
                id: root.clone(),
                name: format!("{} 盘", letter),
                free_gb: avail / (1024 * 1024 * 1024),
                total_gb: total / (1024 * 1024 * 1024),
            });
        }
    }
    out
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn scan_removable_volumes() -> Vec<MountedVolume> {
    Vec::new()
}

pub async fn eject_volume_os(volume_path: &str) -> Result<String, String> {
    let trimmed = volume_path.trim();
    if trimmed.is_empty() {
        return Err("volume path is empty".into());
    }
    #[cfg(target_os = "macos")]
    {
        if !trimmed.starts_with("/Volumes/") {
            return Err("invalid macOS volume path".into());
        }
        let out = run_cmd_timeout("/usr/sbin/diskutil", &["eject", trimmed], 8)
            .await
            .ok_or_else(|| "diskutil eject failed".to_string())?;
        Ok(out.trim().to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("safe eject via API is currently macOS-only".into())
    }
}

// ============================================================================
// 4. Dev Context: Git Branch/Dirty + Docker + Downloads + Long Build Detector
// ============================================================================

/// Read `.git/HEAD` directly with zero subprocess overhead.
pub fn read_git_head_branch(repo_root: &Path) -> Option<String> {
    let head_path = repo_root.join(".git").join("HEAD");
    let raw = std::fs::read_to_string(head_path).ok()?;
    let line = raw.lines().next()?.trim();
    if let Some(ref_part) = line.strip_prefix("ref: refs/heads/") {
        Some(ref_part.trim().to_string())
    } else if line.len() >= 7 {
        Some(line[..7].to_string())
    } else {
        None
    }
}

/// Resolve an active Git repository from `root`:
/// - If `root/.git` exists, return `root`.
/// - Otherwise scan one level of subdirectories and pick the most recently modified `.git/index` (or `.git/HEAD`).
pub fn resolve_active_git_repo(root: &Path) -> Option<PathBuf> {
    if root.join(".git").exists() {
        return Some(root.to_path_buf());
    }
    let entries = std::fs::read_dir(root).ok()?;
    let mut best: Option<(SystemTime, PathBuf)> = None;
    for ent in entries.flatten() {
        let p = ent.path();
        if !p.is_dir() {
            continue;
        }
        let git_dir = p.join(".git");
        if !git_dir.exists() {
            continue;
        }
        let mtime = std::fs::metadata(git_dir.join("index"))
            .or_else(|_| std::fs::metadata(git_dir.join("HEAD")))
            .and_then(|m| m.modified())
            .unwrap_or(UNIX_EPOCH);
        if best.as_ref().map(|(bt, _)| mtime > *bt).unwrap_or(true) {
            best = Some((mtime, p));
        }
    }
    best.map(|(_, p)| p)
}

async fn sample_git_status(root: &Path) -> Option<(String, String, u32)> {
    let repo_root = resolve_active_git_repo(root)?;
    let branch = read_git_head_branch(&repo_root)?;
    let repo_name = repo_root
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let git_bin = if cfg!(target_os = "windows") { "git" } else { "/usr/bin/git" };
    let out = run_cmd_in_dir_timeout(git_bin, &["status", "--porcelain"], &repo_root, 2)
        .await
        .unwrap_or_default();
    let dirty = out.lines().filter(|l| !l.trim().is_empty()).count() as u32;
    Some((repo_name, branch, dirty))
}

async fn sample_docker_running_count() -> u32 {
    #[cfg(target_os = "macos")]
    {
        let sock1 = Path::new("/var/run/docker.sock").exists();
        let sock2 = dirs::home_dir()
            .map(|h| h.join(".docker/run/docker.sock").exists())
            .unwrap_or(false);
        if !sock1 && !sock2 {
            return 0;
        }
    }
    let out = run_cmd_timeout("docker", &["ps", "-q"], 2).await.unwrap_or_default();
    out.lines().filter(|l| !l.trim().is_empty()).count() as u32
}

/// Scan Downloads folder for active partial downloads (`.crdownload`, `.download`, `.part`, `.aria2`).
pub fn scan_active_downloads() -> Vec<(String, u64)> {
    let Some(dl_dir) = dirs::download_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dl_dir) else {
        return Vec::new();
    };
    let now = SystemTime::now();
    let mut out = Vec::new();
    for ent in entries.flatten() {
        let fname = ent.file_name().to_string_lossy().to_string();
        let low = fname.to_lowercase();
        if !(low.ends_with(".crdownload")
            || low.ends_with(".download")
            || low.ends_with(".part")
            || low.ends_with(".aria2"))
        {
            continue;
        }
        let Ok(meta) = ent.metadata() else {
            continue;
        };
        let fresh = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .map(|d| d.as_secs() <= 20)
            .unwrap_or(false);
        if fresh {
            let clean_name = fname
                .trim_end_matches(".crdownload")
                .trim_end_matches(".download")
                .trim_end_matches(".part")
                .trim_end_matches(".aria2")
                .to_string();
            out.push((clean_name, meta.len()));
        }
    }
    out
}

pub fn match_build_tool_name(proc_name: &str) -> Option<&'static str> {
    let low = proc_name.trim().to_lowercase();
    let base = low.rsplit(['/', '\\']).next().unwrap_or(&low);
    let base = base.strip_suffix(".exe").unwrap_or(base);
    match base {
        "cargo" | "rustc" => Some("Rust 构建"),
        "xcodebuild" => Some("Xcode 构建"),
        "swiftc" => Some("Swift 编译"),
        "gradle" | "gradlew" => Some("Gradle 构建"),
        "cmake" | "ninja" => Some("C++ 构建"),
        "webpack" | "vite" | "tsc" | "esbuild" | "next" => Some("前端构建"),
        "docker-buildx" => Some("Docker 镜像构建"),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
async fn sample_active_build_tool() -> Option<String> {
    let out = run_cmd_timeout("/bin/ps", &["-Ao", "comm,pcpu"], 2).await?;
    for line in out.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 2 {
            continue;
        }
        let cpu: f32 = cols.last().and_then(|s| s.parse().ok()).unwrap_or(0.0);
        let comm = cols[..cols.len() - 1].join(" ");
        let base = comm.trim().to_lowercase();
        let base = base.rsplit('/').next().unwrap_or(&base);
        // Orchestrator tools (cargo, xcodebuild, gradle) sit at ~0-2% CPU while driving compilers
        let is_orchestrator = matches!(base, "cargo" | "xcodebuild" | "gradle" | "gradlew" | "docker-buildx");
        if !is_orchestrator && cpu < 5.0 {
            continue;
        }
        if let Some(label) = match_build_tool_name(&comm) {
            return Some(label.to_string());
        }
    }
    None
}

#[cfg(target_os = "windows")]
async fn sample_active_build_tool() -> Option<String> {
    tokio::task::spawn_blocking(|| {
        use std::ffi::c_void;
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        #[repr(C)]
        struct ProcessEntry32W {
            dw_size: u32,
            cnt_usage: u32,
            th32_process_id: u32,
            th32_default_heap_id: usize,
            th32_module_id: u32,
            cnt_threads: u32,
            th32_parent_process_id: u32,
            pc_pri_class_base: i32,
            dw_flags: u32,
            sz_exe_file: [u16; 260],
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut c_void;
            fn Process32FirstW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
            fn Process32NextW(h_snapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
            fn CloseHandle(h_object: *mut c_void) -> i32;
        }
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap.is_null() || snap as isize == -1 {
                return None;
            }
            let mut pe: ProcessEntry32W = std::mem::zeroed();
            pe.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut found = None;
            if Process32FirstW(snap, &mut pe) != 0 {
                loop {
                    let len = pe.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(260);
                    let name = String::from_utf16_lossy(&pe.sz_exe_file[..len]);
                    if let Some(label) = match_build_tool_name(&name) {
                        found = Some(label.to_string());
                        break;
                    }
                    if Process32NextW(snap, &mut pe) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            found
        }
    })
    .await
    .ok()
    .flatten()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_active_build_tool() -> Option<String> {
    None
}

// ============================================================================
// 5. Next Calendar Meeting Countdown (ICS + Optional Read-Only macOS Calendar DB)
// ============================================================================

/// Parse an iCalendar timestamp (`20261227T143000Z` or local `20261227T143000`) to Unix seconds.
pub fn parse_ics_datetime(raw: &str, tz_offset_secs: i64) -> Option<f64> {
    let val = raw.trim();
    let is_utc = val.ends_with('Z');
    let clean = val.trim_end_matches('Z');
    if clean.len() < 15 || !clean.as_bytes().get(8).copied().map(|b| b == b'T').unwrap_or(false) {
        return None;
    }
    let y: i64 = clean[0..4].parse().ok()?;
    let m: i64 = clean[4..6].parse().ok()?;
    let d: i64 = clean[6..8].parse().ok()?;
    let hh: i64 = clean[9..11].parse().ok()?;
    let mm: i64 = clean[11..13].parse().ok()?;
    let ss: i64 = clean[13..15].parse().ok()?;
    let days = days_from_civil(y, m, d);
    let mut unix = days * 86_400 + hh * 3600 + mm * 60 + ss;
    if !is_utc {
        unix -= tz_offset_secs;
    }
    Some(unix as f64)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn local_tz_offset_secs() -> i64 {
    #[cfg(unix)]
    {
        #[repr(C)]
        struct Tm {
            tm_sec: i32,
            tm_min: i32,
            tm_hour: i32,
            tm_mday: i32,
            tm_mon: i32,
            tm_year: i32,
            tm_wday: i32,
            tm_yday: i32,
            tm_isdst: i32,
            tm_gmtoff: isize,
            tm_zone: *const i8,
        }
        extern "C" {
            fn localtime_r(timep: *const isize, result: *mut Tm) -> *mut Tm;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as isize)
            .unwrap_or(0);
        let mut tm: Tm = unsafe { std::mem::zeroed() };
        let ptr = unsafe { localtime_r(&now, &mut tm) };
        if !ptr.is_null() {
            return tm.tm_gmtoff as i64;
        }
    }
    8 * 3600
}

/// Extract the soonest upcoming event within `[now - 60s, now + 24h]` from `.ics` content.
pub fn parse_next_ics_event(ics_raw: &str, now: f64, tz_offset_secs: i64) -> Option<CalendarNextState> {
    let mut in_event = false;
    let mut summary = String::new();
    let mut location = String::new();
    let mut meeting_url = String::new();
    let mut start_ts: Option<f64> = None;
    let mut best: Option<CalendarNextState> = None;

    for raw_line in ics_raw.lines() {
        let line = raw_line.trim();
        if line == "BEGIN:VEVENT" {
            in_event = true;
            summary.clear();
            location.clear();
            meeting_url.clear();
            start_ts = None;
            continue;
        }
        if line == "END:VEVENT" {
            if in_event {
                if let Some(st) = start_ts {
                    let diff = st - now;
                    if (-60.0..=86_400.0).contains(&diff) && !summary.is_empty() {
                        let mins = (diff / 60.0).ceil() as i64;
                        let cand = CalendarNextState {
                            has_next: true,
                            title: summary.clone(),
                            start_ts: st,
                            minutes_until: mins.max(0),
                            location: location.clone(),
                            meeting_url: meeting_url.clone(),
                            ts: now,
                        };
                        if best.as_ref().map(|b| st < b.start_ts).unwrap_or(true) {
                            best = Some(cand);
                        }
                    }
                }
            }
            in_event = false;
            continue;
        }
        if !in_event {
            continue;
        }
        if let Some(v) = line.strip_prefix("SUMMARY:") {
            summary = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("LOCATION:") {
            location = v.trim().to_string();
            if meeting_url.is_empty() && (location.starts_with("http://") || location.starts_with("https://")) {
                meeting_url = location.clone();
            }
        } else if line.starts_with("DTSTART") {
            if let Some((_, val)) = line.split_once(':') {
                start_ts = parse_ics_datetime(val, tz_offset_secs);
            }
        } else if meeting_url.is_empty() && (line.starts_with("URL:") || line.starts_with("DESCRIPTION:")) {
            if let Some(pos) = line.find("https://") {
                let rest = &line[pos..];
                let url: String = rest
                    .chars()
                    .take_while(|c| !c.is_whitespace() && *c != '\\' && *c != '"')
                    .collect();
                if url.len() > 10 {
                    meeting_url = url;
                }
            }
        }
    }
    best
}

async fn sample_next_calendar_meeting() -> CalendarNextState {
    let now = now_secs();
    let tz = local_tz_offset_secs();

    // 1. Cross-platform user ICS file: ~/.xiaoju-desk/calendar.ics
    if let Some(home) = dirs::home_dir() {
        let ics_path = home.join(".xiaoju-desk").join("calendar.ics");
        if let Ok(raw) = std::fs::read_to_string(&ics_path) {
            if let Some(ev) = parse_next_ics_event(&raw, now, tz) {
                return ev;
            }
        }
    }

    // 2. macOS read-only Calendar SQLite probe (gracefully skips if TCC denies access; never prompts)
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = dirs::home_dir() {
            let db_candidates = [
                home.join("Library/Group Containers/group.com.apple.calendar/Calendar.sqlitedb"),
                home.join("Library/Calendars/Calendar Cache"),
            ];
            for db in db_candidates {
                if !db.is_file() {
                    continue;
                }
                // CoreData reference date is 2001-01-01T00:00:00Z (978307200)
                let cd_now = now - 978_307_200.0;
                let sql = format!(
                    "SELECT ci.summary, oc.occurrence_start_date FROM OccurrenceCache oc \
                     JOIN CalendarItem ci ON oc.event_id = ci.ROWID \
                     WHERE oc.occurrence_start_date BETWEEN {} AND {} \
                     ORDER BY oc.occurrence_start_date ASC LIMIT 1;",
                    (cd_now - 60.0) as i64,
                    (cd_now + 86_400.0) as i64
                );
                let db_uri = format!("file:{}?mode=ro&immutable=1", db.to_string_lossy());
                if let Some(out) =
                    run_cmd_timeout("/usr/bin/sqlite3", &["-separator", "\t", &db_uri, &sql], 2).await
                {
                    if let Some(line) = out.lines().next() {
                        let parts: Vec<&str> = line.split('\t').collect();
                        if parts.len() >= 2 {
                            if let Ok(cd_start) = parts[1].trim().parse::<f64>() {
                                let start_ts = cd_start + 978_307_200.0;
                                let mins = ((start_ts - now) / 60.0).ceil() as i64;
                                return CalendarNextState {
                                    has_next: true,
                                    title: parts[0].trim().to_string(),
                                    start_ts,
                                    minutes_until: mins.max(0),
                                    location: String::new(),
                                    meeting_url: String::new(),
                                    ts: now,
                                };
                            }
                        }
                    }
                }
            }
        }
    }

    CalendarNextState {
        has_next: false,
        ts: now,
        ..Default::default()
    }
}

// ============================================================================
// 6. Unread App Badges (macOS lsappinfo StatusLabel — zero Accessibility perm!)
// ============================================================================

/// Parse `lsappinfo info -only StatusLabel <app>` output, e.g. `"StatusLabel"={ "label"="3" }`.
pub fn parse_macos_status_label_count(raw: &str) -> u32 {
    if let Some(pos) = raw.find("\"label\"=") {
        let rest = &raw[pos + 8..];
        let trimmed = rest.trim().trim_start_matches('"');
        let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            return n;
        }
    }
    0
}

#[cfg(target_os = "macos")]
async fn sample_unread_badges() -> UnreadBadgesState {
    // Use Bundle IDs so lsappinfo works identically across Chinese / English macOS locales
    let targets: &[(&str, &str, &str)] = &[
        ("com.tencent.xinWeChat", "微信", "#22c55e"),
        ("com.tencent.qq", "QQ", "#38bdf8"),
        ("com.electron.lark", "飞书", "#38bdf8"),
        ("com.bytedance.lark", "飞书", "#38bdf8"),
        ("com.alibaba.DingTalkMac", "钉钉", "#3b82f6"),
        ("com.tinyspeck.slackmacgap", "Slack", "#e879f9"),
        ("com.tencent.WeWorkMac", "企微", "#60a5fa"),
        ("com.microsoft.teams2", "Teams", "#818cf8"),
        ("com.apple.mail", "邮件", "#60a5fa"),
        ("com.apple.MobileSMS", "信息", "#34d399"),
    ];
    let mut items = Vec::new();
    let mut seen_labels = HashSet::new();
    let mut total = 0u32;

    for &(bundle_id, label, color) in targets {
        if seen_labels.contains(label) {
            continue;
        }
        let Some(out) = run_cmd_timeout(
            "/usr/bin/lsappinfo",
            &["info", "-only", "StatusLabel", bundle_id],
            1,
        )
        .await
        else {
            continue;
        };
        let count = parse_macos_status_label_count(&out);
        if count > 0 {
            seen_labels.insert(label);
            total = total.saturating_add(count);
            items.push(UnreadBadgeItem {
                app: bundle_id.into(),
                label: label.into(),
                count,
                color: color.into(),
            });
        }
    }
    UnreadBadgesState {
        items,
        total,
        ts: now_secs(),
    }
}

/// Extract unread count from a Windows IM window title like `微信 (3)` or `(5) Slack`.
#[allow(dead_code)]
pub fn parse_window_title_unread(title: &str) -> u32 {
    for (open, close) in [('(', ')'), ('[', ']'), ('（', '）')] {
        if let Some(s) = title.find(open) {
            let rest = &title[s + open.len_utf8()..];
            if let Some(e) = rest.find(close) {
                let inner = rest[..e].trim().trim_end_matches('+');
                if !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(n) = inner.parse::<u32>() {
                        if n > 0 && n <= 9999 {
                            return n;
                        }
                    }
                }
            }
        }
    }
    0
}

#[cfg(target_os = "windows")]
async fn sample_unread_badges() -> UnreadBadgesState {
    crate::win_native::spawn_im_unread_thread();
    let items = tokio::task::spawn_blocking(|| {
        use std::ffi::c_void;
        #[link(name = "user32")]
        extern "system" {
            fn EnumWindows(
                lp_enum_func: unsafe extern "system" fn(*mut c_void, isize) -> i32,
                l_param: isize,
            ) -> i32;
            fn GetWindowTextW(hwnd: *mut c_void, lp_string: *mut u16, n_max_count: i32) -> i32;
        }
        unsafe extern "system" fn cb(hwnd: *mut c_void, lparam: isize) -> i32 {
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len > 0 {
                let title = String::from_utf16_lossy(&buf[..len as usize]);
                let vec = &mut *(lparam as *mut Vec<String>);
                vec.push(title);
            }
            1
        }
        let mut titles: Vec<String> = Vec::new();
        unsafe {
            EnumWindows(cb, &mut titles as *mut Vec<String> as isize);
        }
        let rules: &[(&[&str], &str, &str)] = &[
            (&["微信", "wechat"], "微信", "#22c55e"),
            (&["qq"], "QQ", "#38bdf8"),
            (&["企业微信", "wxwork"], "企微", "#60a5fa"),
            (&["飞书", "feishu", "lark"], "飞书", "#38bdf8"),
            (&["钉钉", "dingtalk"], "钉钉", "#3b82f6"),
            (&["slack"], "Slack", "#e879f9"),
            (&["teams"], "Teams", "#818cf8"),
            (&["outlook", "mail"], "邮件", "#60a5fa"),
        ];
        let mut out: Vec<UnreadBadgeItem> = Vec::new();
        let mut seen = HashSet::new();
        // 1. Exact unread counts parsed from window titles (including minimized windows)
        for t in titles {
            let low = t.to_lowercase();
            for &(keys, label, color) in rules {
                if seen.contains(label) {
                    continue;
                }
                if keys.iter().any(|k| low.contains(k)) {
                    let c = parse_window_title_unread(&t);
                    if c > 0 {
                        seen.insert(label);
                        out.push(UnreadBadgeItem {
                            app: label.into(),
                            label: label.into(),
                            count: c,
                            color: color.into(),
                        });
                    }
                }
            }
        }
        // 2. Native WASAPI notification chime counts for WeChat 3.x/4.0, QQ, WeCom, Feishu, DingTalk
        for (label, count, color) in crate::win_native::latest_im_unread_counts() {
            if seen.contains(label) {
                continue;
            }
            seen.insert(label);
            out.push(UnreadBadgeItem {
                app: label.into(),
                label: label.into(),
                count,
                color: color.into(),
            });
        }
        out
    })
    .await
    .unwrap_or_default();
    let total = items.iter().map(|i| i.count).sum();
    UnreadBadgesState {
        items,
        total,
        ts: now_secs(),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_unread_badges() -> UnreadBadgesState {
    UnreadBadgesState {
        ts: now_secs(),
        ..Default::default()
    }
}

// ============================================================================
// 7. System Dark Mode / Display Environment
// ============================================================================

#[cfg(target_os = "macos")]
async fn sample_display_env() -> DisplayEnvState {
    let out = run_cmd_timeout("/usr/bin/defaults", &["read", "-g", "AppleInterfaceStyle"], 1)
        .await
        .unwrap_or_default();
    let dark_mode = out.trim().eq_ignore_ascii_case("dark");
    DisplayEnvState {
        dark_mode,
        brightness_pct: None,
        ts: now_secs(),
    }
}

#[cfg(target_os = "windows")]
async fn sample_display_env() -> DisplayEnvState {
    let dark_mode = tokio::task::spawn_blocking(|| {
        use std::ffi::c_void;
        const HKEY_CURRENT_USER: *mut c_void = 0x8000_0001usize as *mut c_void;
        const KEY_READ: u32 = 0x20019;
        #[link(name = "advapi32")]
        extern "system" {
            fn RegOpenKeyExW(
                h_key: *mut c_void,
                lp_sub_key: *const u16,
                ul_options: u32,
                sam_desired: u32,
                phk_result: *mut *mut c_void,
            ) -> i32;
            fn RegQueryValueExW(
                h_key: *mut c_void,
                lp_value_name: *const u16,
                lp_reserved: *mut u32,
                lp_type: *mut u32,
                lp_data: *mut u8,
                lpcb_data: *mut u32,
            ) -> i32;
            fn RegCloseKey(h_key: *mut c_void) -> i32;
        }
        let sub: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let val_name: Vec<u16> = "AppsUseLightTheme"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let mut hkey: *mut c_void = std::ptr::null_mut();
            if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_READ, &mut hkey) != 0
                || hkey.is_null()
            {
                return true;
            }
            let mut rtype: u32 = 0;
            let mut val: u32 = 1;
            let mut len: u32 = 4;
            let rc = RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                std::ptr::null_mut(),
                &mut rtype,
                &mut val as *mut u32 as *mut u8,
                &mut len,
            );
            RegCloseKey(hkey);
            if rc == 0 {
                val == 0
            } else {
                true
            }
        }
    })
    .await
    .unwrap_or(true);
    DisplayEnvState {
        dark_mode,
        brightness_pct: None,
        ts: now_secs(),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_display_env() -> DisplayEnvState {
    DisplayEnvState {
        dark_mode: true,
        brightness_pct: None,
        ts: now_secs(),
    }
}

// ============================================================================
// Subprocess helper with timeout
// ============================================================================

async fn run_cmd_timeout(bin: &str, args: &[&str], timeout_secs: u64) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

async fn run_cmd_in_dir_timeout(
    bin: &str,
    args: &[&str],
    dir: &Path,
    timeout_secs: u64,
) -> Option<String> {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

// ============================================================================
// Master Watcher Spawner
// ============================================================================

pub fn spawn_ambient_sensors(state: AppState) {
    // A. Thermal pressure & GPU telemetry (every 6s)
    let st_th = state.clone();
    tokio::spawn(async move {
        let mut last_level = String::new();
        let mut interval = tokio::time::interval(Duration::from_secs(6));
        loop {
            interval.tick().await;
            if !st_th.get_sensing().thermal_gpu {
                continue;
            }
            let tg = sample_thermal_gpu().await;
            let level_changed = !last_level.is_empty() && last_level != tg.thermal_level;
            last_level = tg.thermal_level.clone();
            st_th.set_thermal_gpu(tg.clone(), true);
            if level_changed && (tg.thermal_level == "serious" || tg.thermal_level == "critical") {
                st_th.emit_ambient_notice(AmbientNotice {
                    id: format!("thermal-{}", (now_secs() * 1000.0) as u64),
                    kind: "thermal".into(),
                    priority: 1,
                    title: if tg.thermal_level == "critical" {
                        "设备温度过高".into()
                    } else {
                        "设备正在发热".into()
                    },
                    subtitle: tg
                        .gpu_temp_c
                        .map(|t| format!("GPU {:.0}°C", t))
                        .unwrap_or_else(|| "高负载散热中".into()),
                    action_kind: String::new(),
                    action_payload: String::new(),
                    ttl_ms: 4500,
                    cooldown_key: "thermal_hot".into(),
                    cooldown_sec: 300,
                    ts: now_secs(),
                });
            }
        }
    });

    // B. Privacy-aware Clipboard change watcher (every 1.2s)
    let st_cb = state.clone();
    tokio::spawn(async move {
        let mut seq_num: u64 = 0;
        #[cfg(target_os = "macos")]
        let mut last_cc: i64 = 0;
        #[cfg(target_os = "windows")]
        let mut last_seq: u32 = 0;
        let mut interval = tokio::time::interval(Duration::from_millis(1200));
        loop {
            interval.tick().await;
            if !st_cb.get_sensing().clipboard_relay {
                continue;
            }
            #[cfg(target_os = "macos")]
            let maybe_text = {
                let mut cc = last_cc;
                let res = tokio::task::spawn_blocking(move || {
                    let txt = read_macos_clipboard_if_changed(&mut cc);
                    (cc, txt)
                })
                .await
                .ok();
                if let Some((new_cc, txt)) = res {
                    last_cc = new_cc;
                    txt
                } else {
                    None
                }
            };
            #[cfg(target_os = "windows")]
            let maybe_text = {
                let mut sq = last_seq;
                let res = tokio::task::spawn_blocking(move || {
                    let txt = read_windows_clipboard_if_changed(&mut sq);
                    (sq, txt)
                })
                .await
                .ok();
                if let Some((new_sq, txt)) = res {
                    last_seq = new_sq;
                    txt
                } else {
                    None
                }
            };
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let maybe_text: Option<String> = None;

            if let Some(text) = maybe_text {
                if let Some((kind, preview)) = classify_clipboard_text(&text) {
                    seq_num = seq_num.wrapping_add(1);
                    let now = now_secs();
                    st_cb.set_clipboard_relay(ClipboardRelayState {
                        seq: seq_num,
                        kind: kind.into(),
                        preview: preview.clone(),
                        full_text: text.trim().to_string(),
                        ts: now,
                    });
                    let title = match kind {
                        "url" => "剪贴板链接 · 点击扫码",
                        "otp" => "收到验证码 · 点击查看",
                        _ => "剪贴板已更新 · 点击扫码",
                    };
                    st_cb.emit_ambient_notice(AmbientNotice {
                        id: format!("clip-{}", seq_num),
                        kind: "clipboard".into(),
                        priority: 1,
                        title: title.into(),
                        subtitle: preview,
                        action_kind: "clipboard_qr".into(),
                        action_payload: seq_num.to_string(),
                        ttl_ms: 5200,
                        cooldown_key: format!("clip:{}", seq_num),
                        cooldown_sec: 1,
                        ts: now,
                    });
                }
            }
        }
    });

    // C. USB / Removable Volume Hotplug Watcher (every 4s)
    let st_usb = state.clone();
    tokio::spawn(async move {
        let mut prev_vols: Option<HashMap<String, MountedVolume>> = None;
        let mut interval = tokio::time::interval(Duration::from_secs(4));
        loop {
            interval.tick().await;
            let vols = tokio::task::spawn_blocking(scan_removable_volumes)
                .await
                .unwrap_or_default();
            let cur_map: HashMap<String, MountedVolume> =
                vols.into_iter().map(|v| (v.id.clone(), v)).collect();
            if let Some(prev) = &prev_vols {
                if st_usb.get_sensing().peripherals {
                    let now = now_secs();
                    for (id, vol) in &cur_map {
                        if !prev.contains_key(id) {
                            st_usb.emit_ambient_notice(AmbientNotice {
                                id: format!("usb-in-{}", (now * 1000.0) as u64),
                                kind: "usb_mount".into(),
                                priority: 1,
                                title: format!("外接磁盘已接入 · {}", vol.name),
                                subtitle: format!("可用 {} GB / 共 {} GB", vol.free_gb, vol.total_gb),
                                action_kind: if cfg!(target_os = "macos") {
                                    "eject_volume".into()
                                } else {
                                    String::new()
                                },
                                action_payload: vol.id.clone(),
                                ttl_ms: 5200,
                                cooldown_key: format!("usb_in:{}", vol.id),
                                cooldown_sec: 5,
                                ts: now,
                            });
                        }
                    }
                    for (id, vol) in prev {
                        if !cur_map.contains_key(id) {
                            st_usb.emit_ambient_notice(AmbientNotice {
                                id: format!("usb-out-{}", (now * 1000.0) as u64),
                                kind: "usb_eject".into(),
                                priority: 1,
                                title: format!("已弹出 · {}", vol.name),
                                subtitle: "外接存储已安全移除".into(),
                                action_kind: String::new(),
                                action_payload: String::new(),
                                ttl_ms: 3500,
                                cooldown_key: format!("usb_out:{}", vol.id),
                                cooldown_sec: 5,
                                ts: now,
                            });
                        }
                    }
                }
            }
            prev_vols = Some(cur_map);
        }
    });

    // D. Dev Context Watcher: Downloads + Long Build + Git + Docker (every 3s)
    let st_dev = state.clone();
    tokio::spawn(async move {
        let mut ticks: u32 = 0;
        let mut prev_dl: HashMap<String, (u64, f64)> = HashMap::new();
        let mut active_build_since: Option<(String, f64)> = None;
        let mut cached_git: (String, String, u32) = (String::new(), String::new(), 0);
        let mut cached_docker: u32 = 0;
        let mut interval = tokio::time::interval(Duration::from_secs(3));
        loop {
            interval.tick().await;
            if !st_dev.get_sensing().dev_context {
                continue;
            }
            ticks = ticks.wrapping_add(1);
            let now = now_secs();

            // 1. Downloads folder probe (pure fs, zero overhead)
            let dl_list = tokio::task::spawn_blocking(scan_active_downloads)
                .await
                .unwrap_or_default();
            let mut cur_dl_names = HashSet::new();
            let mut download_active = false;
            let mut download_name = String::new();
            let mut download_bps: u64 = 0;
            for (name, bytes) in dl_list {
                cur_dl_names.insert(name.clone());
                download_active = true;
                if let Some((prev_b, prev_t)) = prev_dl.get(&name) {
                    let dt = (now - *prev_t).max(0.5);
                    let bps = (bytes.saturating_sub(*prev_b) as f64 / dt) as u64;
                    if bps >= download_bps {
                        download_bps = bps;
                        download_name = name.clone();
                    }
                } else if download_name.is_empty() {
                    download_name = name.clone();
                }
                prev_dl.insert(name, (bytes, now));
            }
            let finished_dls: Vec<String> = prev_dl
                .keys()
                .filter(|k| !cur_dl_names.contains(*k))
                .cloned()
                .collect();
            for done_name in finished_dls {
                prev_dl.remove(&done_name);
                if let Some(dl_dir) = dirs::download_dir() {
                    if dl_dir.join(&done_name).exists() {
                        st_dev.emit_ambient_notice(AmbientNotice {
                            id: format!("dl-file-{}", (now * 1000.0) as u64),
                            kind: "download_done".into(),
                            priority: 1,
                            title: "文件下载完成".into(),
                            subtitle: done_name.chars().take(36).collect(),
                            action_kind: String::new(),
                            action_payload: String::new(),
                            ttl_ms: 4800,
                            cooldown_key: format!("dl_done:{}", done_name),
                            cooldown_sec: 15,
                            ts: now,
                        });
                    }
                }
            }

            // 2. Long-running build process completion detector
            let cur_build = sample_active_build_tool().await;
            match (&active_build_since, &cur_build) {
                (None, Some(lbl)) => {
                    active_build_since = Some((lbl.clone(), now));
                }
                (Some((prev_lbl, started_at)), None) => {
                    let dur = (now - *started_at).round() as u64;
                    if dur >= 12 {
                        st_dev.emit_ambient_notice(AmbientNotice {
                            id: format!("build-{}", (now * 1000.0) as u64),
                            kind: "build_done".into(),
                            priority: 1,
                            title: format!("{}已完成", prev_lbl),
                            subtitle: format!("耗时 {} 秒", dur),
                            action_kind: String::new(),
                            action_payload: String::new(),
                            ttl_ms: 4600,
                            cooldown_key: format!("build_done:{}", prev_lbl),
                            cooldown_sec: 10,
                            ts: now,
                        });
                    }
                    active_build_since = None;
                }
                _ => {}
            }

            // 3. Git branch/dirty (every 12s) & Docker running count (every 24s)
            if ticks % 4 == 1 {
                let ws_path = st_dev
                    .get_last_task()
                    .map(|t| t.workdir)
                    .filter(|w| !w.trim().is_empty())
                    .or_else(|| {
                        let cfg = crate::config::load_config();
                        if !cfg.workspace_root.trim().is_empty() {
                            Some(cfg.workspace_root)
                        } else {
                            None
                        }
                    });
                if let Some(ws) = ws_path {
                    if let Some(g) = sample_git_status(&PathBuf::from(ws)).await {
                        cached_git = g;
                    }
                }
            }
            if ticks % 8 == 1 {
                cached_docker = sample_docker_running_count().await;
            }

            st_dev.set_dev_context(
                DevContextState {
                    repo_name: cached_git.0.clone(),
                    branch: cached_git.1.clone(),
                    dirty_count: cached_git.2,
                    docker_running: cached_docker,
                    active_build: cur_build,
                    download_active,
                    download_name,
                    download_bps,
                    ts: now,
                },
                true,
            );
        }
    });

    // E. Calendar Next Meeting + Unread App Badges (1.5s) + Display Dark Mode (30s)
    let st_cal = state.clone();
    tokio::spawn(async move {
        let mut ticks: u32 = 0;
        let mut alerted_5m: HashSet<String> = HashSet::new();
        let mut alerted_1m: HashSet<String> = HashSet::new();
        let mut prev_unread: HashMap<String, u32> = HashMap::new();
        let mut last_dark: Option<bool> = None;
        let mut interval = tokio::time::interval(Duration::from_millis(1500));
        loop {
            interval.tick().await;
            ticks = ticks.wrapping_add(1);
            let now = now_secs();
            let sensing = st_cal.get_sensing();

            if sensing.calendar_unread {
                let badges = sample_unread_badges().await;
                let mut cur_map: HashMap<String, u32> = HashMap::new();
                for it in &badges.items {
                    cur_map.insert(it.label.clone(), it.count);
                    let prev_c = prev_unread.get(&it.label).copied().unwrap_or(0);
                    if it.count > prev_c {
                        st_cal.emit_ambient_notice(AmbientNotice {
                            id: format!("im-{}-{}", it.label, now as i64),
                            kind: "im_unread".into(),
                            priority: 1,
                            title: format!("{} · 新消息", it.label),
                            subtitle: format!("{} 条未读", it.count),
                            action_kind: String::new(),
                            action_payload: String::new(),
                            ttl_ms: 6000,
                            cooldown_key: format!("im:{}", it.label),
                            cooldown_sec: 4,
                            ts: now,
                        });
                    }
                }
                prev_unread = cur_map;
                st_cal.set_unread_badges(badges, true);

                if ticks % 20 == 1 {
                    let cal = sample_next_calendar_meeting().await;
                    if cal.has_next {
                        let key = format!("{}@{}", cal.title, cal.start_ts as i64);
                        if cal.minutes_until <= 1 && !alerted_1m.contains(&key) {
                            alerted_1m.insert(key.clone());
                            st_cal.emit_ambient_notice(AmbientNotice {
                                id: format!("cal-now-{}", cal.start_ts as i64),
                                kind: "calendar_now".into(),
                                priority: 0,
                                title: format!("即将开会 · {}", cal.title),
                                subtitle: if cal.minutes_until == 0 {
                                    "会议已开始".into()
                                } else {
                                    "1 分钟后开始".into()
                                },
                                action_kind: if !cal.meeting_url.is_empty() {
                                    "open_url".into()
                                } else {
                                    String::new()
                                },
                                action_payload: cal.meeting_url.clone(),
                                ttl_ms: 8000,
                                cooldown_key: format!("cal1m:{}", key),
                                cooldown_sec: 300,
                                ts: now,
                            });
                        } else if (2..=5).contains(&cal.minutes_until) && !alerted_5m.contains(&key) {
                            alerted_5m.insert(key.clone());
                            st_cal.emit_ambient_notice(AmbientNotice {
                                id: format!("cal-5m-{}", cal.start_ts as i64),
                                kind: "calendar_soon".into(),
                                priority: 1,
                                title: format!("{} 分钟后开会", cal.minutes_until),
                                subtitle: cal.title.clone(),
                                action_kind: String::new(),
                                action_payload: String::new(),
                                ttl_ms: 6000,
                                cooldown_key: format!("cal5m:{}", key),
                                cooldown_sec: 300,
                                ts: now,
                            });
                        }
                    }
                    st_cal.set_calendar_next(cal, true);
                }
            }

            if sensing.auto_brightness_sync && ticks % 20 == 1 {
                let env = sample_display_env().await;
                let changed = last_dark.map(|d| d != env.dark_mode).unwrap_or(true);
                last_dark = Some(env.dark_mode);
                if changed {
                    st_cal.set_display_env(env, true);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classify_clipboard_text_and_privacy_filter() {
        assert_eq!(
            classify_clipboard_text("https://github.com/xiaoju/desk"),
            Some(("url", "github.com/xiaoju/desk".into()))
        );
        assert_eq!(
            classify_clipboard_text("482910"),
            Some(("otp", "482910".into()))
        );
        assert_eq!(classify_clipboard_text("sk-1234567890abcdef"), None);
        assert_eq!(
            classify_clipboard_text("-----BEGIN PRIVATE KEY-----\nABC"),
            None
        );
        assert_eq!(classify_clipboard_text("hi"), None);
    }

    #[test]
    fn test_parse_macos_ioaccelerator_gpu() {
        let sample = r#"
          "PerformanceStatistics" = {"Device Utilization %"=42,"In use system memory"=2147483648}
        "#;
        assert_eq!(parse_macos_ioaccelerator_gpu(sample), (Some(42), Some(2048)));
    }

    #[test]
    fn test_parse_ics_next_event() {
        let ics = "\
BEGIN:VCALENDAR
BEGIN:VEVENT
SUMMARY:产品周会
DTSTART:20261227T140000Z
DESCRIPTION:Join https://meeting.feishu.cn/j/123456
END:VEVENT
END:VCALENDAR";
        let start = parse_ics_datetime("20261227T140000Z", 0).unwrap();
        let ev = parse_next_ics_event(ics, start - 300.0, 0).unwrap();
        assert_eq!(ev.title, "产品周会");
        assert_eq!(ev.minutes_until, 5);
        assert_eq!(ev.meeting_url, "https://meeting.feishu.cn/j/123456");
    }

    #[test]
    fn test_parse_status_label_and_win_unread() {
        assert_eq!(
            parse_macos_status_label_count(r#""StatusLabel"={ "label"="12" }"#),
            12
        );
        assert_eq!(parse_macos_status_label_count(r#""StatusLabel"=[ NULL ]"#), 0);
        assert_eq!(parse_window_title_unread("微信 (7)"), 7);
        assert_eq!(parse_window_title_unread("(99+) Slack"), 99);
        assert_eq!(parse_window_title_unread("Visual Studio Code"), 0);
    }

    #[test]
    fn test_match_build_tool_and_temp_mapping() {
        assert_eq!(match_build_tool_name("/usr/bin/cargo"), Some("Rust 构建"));
        assert_eq!(match_build_tool_name("xcodebuild"), Some("Xcode 构建"));
        assert_eq!(match_build_tool_name("chrome.exe"), None);
        assert_eq!(map_temp_to_thermal_level(60.0), "nominal");
        assert_eq!(map_temp_to_thermal_level(72.0), "fair");
        assert_eq!(map_temp_to_thermal_level(82.0), "serious");
        assert_eq!(map_temp_to_thermal_level(92.0), "critical");
    }
}
