use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

static MANAGED_PIDS: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

pub fn register_child_pid(pid: u32) {
    if pid == 0 {
        return;
    }
    if let Ok(mut set) = MANAGED_PIDS.lock() {
        set.insert(pid);
    }
}

pub fn unregister_child_pid(pid: u32) {
    if let Ok(mut set) = MANAGED_PIDS.lock() {
        set.remove(&pid);
    }
}

/// Register a spawned `std::process::Child` and reap it on a background thread
/// so exited helpers never linger as `<defunct>` zombies.
#[cfg(target_os = "macos")]
pub fn track_and_reap_child(mut child: std::process::Child) {
    let pid = child.id();
    register_child_pid(pid);
    std::thread::spawn(move || {
        let _ = child.wait();
        unregister_child_pid(pid);
    });
}

/// Terminate every tracked helper process (`dns-sd`, Swift media/beat helpers, `log stream`)
/// when XiaoJu Desk exits so no zombie helpers remain.
pub fn kill_all_managed_children() {
    let pids: Vec<u32> = match MANAGED_PIDS.lock() {
        Ok(mut set) => set.drain().collect(),
        Err(_) => return,
    };
    for pid in pids {
        terminate_pid(pid);
    }
}

#[cfg(unix)]
fn terminate_pid(pid: u32) {
    let _ = std::process::Command::new("/bin/kill")
        .args(["-TERM", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(windows)]
fn terminate_pid(pid: u32) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F", "/T"])
        .creation_flags(0x08000000)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(target_os = "macos")]
fn launch_agent_plist_path() -> Option<std::path::PathBuf> {
    dirs::home_dir().map(|h| {
        h.join("Library")
            .join("LaunchAgents")
            .join("com.xiaoju.desk.plist")
    })
}

#[cfg(target_os = "macos")]
pub fn is_autostart_enabled() -> bool {
    launch_agent_plist_path()
        .map(|p| p.is_file())
        .unwrap_or(false)
}

#[cfg(target_os = "macos")]
pub fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    let plist_path = launch_agent_plist_path().ok_or_else(|| "无法定位用户主目录".to_string())?;
    if !enabled {
        if plist_path.exists() {
            std::fs::remove_file(&plist_path).map_err(|e| format!("删除自启配置失败: {}", e))?;
        }
        return Ok(false);
    }

    let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径: {}", e))?;
    let exe_str = exe.to_string_lossy();
    if let Some(parent) = plist_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>com.xiaoju.desk</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <false/>
</dict>
</plist>
"#,
        exe_str
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    );
    std::fs::write(&plist_path, plist).map_err(|e| format!("写入自启配置失败: {}", e))?;
    Ok(true)
}

#[cfg(target_os = "windows")]
pub fn is_autostart_enabled() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "XiaoJuDesk",
        ])
        .creation_flags(0x08000000)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
pub fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    use std::os::windows::process::CommandExt;
    if !enabled {
        let _ = std::process::Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "XiaoJuDesk",
                "/f",
            ])
            .creation_flags(0x08000000)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        return Ok(false);
    }
    let exe = std::env::current_exe().map_err(|e| format!("无法获取程序路径: {}", e))?;
    let val = format!("\"{}\"", exe.to_string_lossy());
    let ok = std::process::Command::new("reg")
        .args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "XiaoJuDesk",
            "/t",
            "REG_SZ",
            "/d",
            &val,
            "/f",
        ])
        .creation_flags(0x08000000)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        Ok(true)
    } else {
        Err("写入注册表自启项失败".into())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn is_autostart_enabled() -> bool {
    false
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn set_autostart_enabled(_enabled: bool) -> Result<bool, String> {
    Err("当前平台暂不支持自动配置开机自启".into())
}
