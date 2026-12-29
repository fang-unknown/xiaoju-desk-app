use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::state::AppState;

/// Replace local user home directory prefixes with `~` so usernames never leak in GitHub Issues.
pub fn redact_home_path(raw: &str) -> String {
    let mut out = raw.to_string();
    if let Some(home) = dirs::home_dir() {
        let h_str = home.display().to_string();
        if !h_str.is_empty() {
            out = out.replace(&h_str, "~");
            let slash_h = h_str.replace('\\', "/");
            if slash_h != h_str {
                out = out.replace(&slash_h, "~");
            }
        }
    }
    out
}

fn os_version_string() -> String {
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("/usr/bin/sw_vers")
            .arg("-productVersion")
            .output()
        {
            if out.status.success() {
                let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !v.is_empty() {
                    return format!("macOS {}", v);
                }
            }
        }
        "macOS".into()
    }
    #[cfg(target_os = "windows")]
    {
        // Zero PowerShell / zero CMD popup: read OS build from Windows environment/constants
        "Windows".into()
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        std::env::consts::OS.to_string()
    }
}

fn utc_timestamp_compact() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Civil date from Unix days (Howard Hinnant algorithm)
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        year, m, d, hour, min, sec
    )
}

/// Build a privacy-redacted, GitHub-Issue-ready Markdown diagnostics report.
pub fn build_diagnostics_markdown(state: &AppState) -> String {
    let cfg = crate::config::load_config();
    let busy = state.active_busy_state();
    let hooks = crate::hooks::get_all_hook_statuses();
    let discovered = crate::agent_registry::get_discovered_agents_cached();
    let voice_models = crate::voice::model_manager::list_models();

    let (
        connected_clients,
        lan_auth_enabled,
        voice_status,
        voice_models_ready,
        music_state_str,
        music_client,
        sys_vol,
        sys_muted,
        mic_active,
        mic_app,
        fg_app,
        focus_active,
        pushed_node_count,
    ) = state
        .inner
        .read()
        .map(|g| {
            let now = crate::state::now_secs();
            let active_clients = g
                .active_display_clients
                .values()
                .filter(|&&ts| now - ts <= 90.0)
                .count();
            (
                active_clients,
                g.lan_auth_enabled,
                g.voice_state.status.clone(),
                g.voice_state.models_ready,
                g.music_state.state.clone(),
                g.music_state.client_name.clone(),
                g.system_volume.volume,
                g.system_volume.muted,
                g.mic_activity.mic_in_use,
                g.mic_activity.app.clone(),
                g.foreground_app.app.clone(),
                g.focus_mode.active,
                g.pushed_nodes.len(),
            )
        })
        .unwrap_or_else(|_| {
            (
                0,
                false,
                String::new(),
                false,
                String::new(),
                String::new(),
                0,
                false,
                false,
                String::new(),
                String::new(),
                false,
                0,
            )
        });

    let llm_configured = !cfg.llm.api_key.trim().is_empty() && !cfg.llm.base_url.trim().is_empty();
    let llm_model = if cfg.llm.model.trim().is_empty() {
        "(unset)".to_string()
    } else {
        cfg.llm.model.clone()
    };

    let mut md = String::with_capacity(2048);
    md.push_str("<details>\n");
    md.push_str("<summary>XiaoJu Desk 诊断报告（已自动脱敏，可直接粘贴到 GitHub Issue）</summary>\n\n");

    md.push_str("### 1. 基础环境\n");
    md.push_str(&format!("- **版本**: `v{}`\n", env!("CARGO_PKG_VERSION")));
    md.push_str(&format!(
        "- **系统**: `{}` (`{}` / `{}`)\n",
        os_version_string(),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let listener = match &*state.listener_status.read().unwrap() {
        crate::server::ListenerStatus::Starting => "正在启动".to_string(),
        crate::server::ListenerStatus::Running => "运行中".to_string(),
        crate::server::ListenerStatus::Failed(reason) => format!("启动失败，{reason}"),
    };
    md.push_str(&format!("- **副屏服务**: {}\n", listener));
    md.push_str(&format!("- **本地服务端口**: `{}`\n", state.port));
    md.push_str(&format!("- **活跃副屏连接数**: `{}`\n", connected_clients));
    md.push_str(&format!(
        "- **局域网配对鉴权**: `{}`\n",
        if lan_auth_enabled { "开启" } else { "关闭" }
    ));
    md.push_str(&format!("- **已接入外部监控节点数**: `{}`\n\n", pushed_node_count));

    md.push_str("### 2. AI Agent 自动发现与监控状态\n");
    md.push_str(&format!(
        "- **当前活跃（AR 眼镜）**: `{}`\n",
        if busy.apps.is_empty() {
            "无".to_string()
        } else {
            busy.apps.join(", ")
        }
    ));
    md.push_str(&format!("- **已发现本机 Agent 数量**: `{}`\n", discovered.len()));
    for a in &discovered {
        md.push_str(&format!(
            "  - `{}` ({}, {}/{}): watch_dirs={}, has_app={}, has_cli={}, has_icon={}\n",
            a.key,
            a.label,
            a.category,
            a.kind,
            a.watch_paths.len(),
            a.app_bundle.is_some(),
            a.cli_path.is_some(),
            a.has_icon
        ));
    }
    md.push_str("- **核心 Hook 状态**:\n");
    for h in hooks.iter().take(4) {
        md.push_str(&format!(
            "  - `{}`: mode=`{}`, detected=`{}`, installed=`{}` ({})\n",
            h.tool, h.mode, h.detected, h.installed, h.detail
        ));
    }
    md.push('\n');

    md.push_str("### 3. 语音、大模型与 MCP 概览（已脱敏）\n");
    md.push_str(&format!("- **语音引擎状态**: `{}` (models_ready=`{}`)\n", voice_status, voice_models_ready));
    md.push_str(&format!(
        "- **语音开关**: enabled=`{}`, asr_mode=`{}`, tts_engine=`{}`\n",
        cfg.voice.enabled, cfg.voice.asr_mode, cfg.voice.tts_engine
    ));
    md.push_str(&format!(
        "- **LLM 配置**: configured=`{}`, model=`{}`\n",
        llm_configured, llm_model
    ));
    md.push_str("- **离线语音模型**:\n");
    for m in &voice_models {
        md.push_str(&format!(
            "  - `{}`: installed=`{}` ({} MB)\n",
            m.id, m.installed, m.size_mb
        ));
    }
    md.push_str(&format!(
        "- **外部 MCP Server 数量**: `{}`\n",
        cfg.mcp_servers.len()
    ));
    for s in &cfg.mcp_servers {
        md.push_str(&format!(
            "  - `{}`: transport=`{}`, enabled=`{}`\n",
            s.name, s.transport, s.enabled
        ));
    }
    md.push('\n');

    md.push_str("### 4. 音频、媒体与桌面感知\n");
    md.push_str(&format!(
        "- **媒体状态**: state=`{}`, client=`{}`\n",
        if music_state_str.is_empty() { "stopped" } else { &music_state_str },
        if music_client.is_empty() { "none" } else { &music_client }
    ));
    md.push_str(&format!(
        "- **系统音量**: `{}%` (muted=`{}`)\n",
        sys_vol, sys_muted
    ));
    md.push_str(&format!(
        "- **麦克风占用**: active=`{}`, app=`{}`\n",
        mic_active,
        if mic_app.is_empty() { "none" } else { &mic_app }
    ));
    md.push_str(&format!(
        "- **当前前台应用 / 专注模式**: app=`{}`, focus=`{}`\n",
        if fg_app.is_empty() { "unknown" } else { &fg_app },
        focus_active
    ));

    md.push_str("\n</details>\n");
    redact_home_path(&md)
}

/// Write text directly to the native OS clipboard (bypasses WKWebView async user-gesture restriction).
pub fn copy_text_native(text: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        let mut child = std::process::Command::new("/usr/bin/pbcopy")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("启动 pbcopy 失败: {}", e))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .map_err(|e| format!("写入剪贴板失败: {}", e))?;
        }
        let status = child
            .wait()
            .map_err(|e| format!("等待 pbcopy 失败: {}", e))?;
        if status.success() {
            Ok(())
        } else {
            Err("写入 macOS 剪贴板失败".into())
        }
    }
    #[cfg(target_os = "windows")]
    {
        if crate::win_native::write_clipboard_text(text) {
            Ok(())
        } else {
            Err("写入 Windows 剪贴板失败".into())
        }
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = text;
        Err("当前平台暂不支持原生剪贴板写入".into())
    }
}

/// Build and copy diagnostics markdown directly to the native OS clipboard.
pub fn copy_diagnostics_to_clipboard(state: &AppState) -> Result<(), String> {
    let md = build_diagnostics_markdown(state);
    copy_text_native(&md)
}

/// Export diagnostics markdown to Downloads (fallback Desktop or ~/.xiaoju-desk/diagnostics)
/// and return the saved file path.
pub fn export_diagnostics_file(state: &AppState) -> Result<String, String> {
    let md = build_diagnostics_markdown(state);
    let fname = format!("xiaoju-desk-diagnostics-{}.md", utc_timestamp_compact());
    let target_dir: PathBuf = dirs::download_dir()
        .filter(|p| p.is_dir())
        .or_else(|| dirs::desktop_dir().filter(|p| p.is_dir()))
        .or_else(|| dirs::home_dir().map(|h| h.join(".xiaoju-desk").join("diagnostics")))
        .ok_or_else(|| "无法定位导出目录".to_string())?;
    fs::create_dir_all(&target_dir).map_err(|e| format!("创建导出目录失败: {}", e))?;
    let full = target_dir.join(fname);
    fs::write(&full, md).map_err(|e| format!("写入诊断文件失败: {}", e))?;
    Ok(full.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_diagnostics_report_structure_and_privacy_redaction() {
        let state = AppState::new(8089, "127.0.0.1".into());
        if let Ok(mut g) = state.inner.write() {
            g.lan_pair_token = "SUPER_SECRET_PAIR_TOKEN_999".into();
        }
        let report = build_diagnostics_markdown(&state);
        assert!(report.contains("<details>"));
        assert!(report.contains("### 1. 基础环境"));
        assert!(report.contains("### 2. AI Agent 自动发现与监控状态"));
        assert!(report.contains("### 3. 语音、大模型与 MCP 概览（已脱敏）"));
        assert!(
            !report.contains("SUPER_SECRET_PAIR_TOKEN_999"),
            "lan_pair_token must NEVER appear in diagnostics report"
        );
        if let Some(home) = dirs::home_dir() {
            let h = home.display().to_string();
            if h.len() > 3 {
                assert!(
                    !report.contains(&h),
                    "Home directory path `{}` must be redacted from diagnostics report",
                    h
                );
            }
        }
    }
}
