use serde::Serialize;
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const MARKER: &str = "xiaoju-desk-app";
const HOOK_BIN_MARKER: &str = "xiaoju-desk-hook";

fn contains_xiaoju_marker(s: &str) -> bool {
    s.contains(MARKER) || s.contains(HOOK_BIN_MARKER)
}

#[derive(Debug, Clone, Serialize)]
pub struct HookStatus {
    pub tool: String,
    pub label: String,
    pub detected: bool,
    pub installed: bool,
    /// "hook" | "passive" | "uninstalled" | "missing"
    pub mode: String,
    pub config_path: String,
    pub detail: String,
}

fn current_exe_str() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let hook_name = if cfg!(target_os = "windows") {
                "xiaoju-desk-hook.exe"
            } else {
                "xiaoju-desk-hook"
            };
            let sibling = dir.join(hook_name);
            if sibling.is_file() {
                if let Some(s) = sibling.to_str() {
                    return s.to_string();
                }
            }
        }
        if let Some(s) = exe.to_str() {
            return s.to_string();
        }
    }
    "xiaoju-desk-app".to_string()
}

fn backup_once(path: &Path) {
    if !path.exists() {
        return;
    }
    let bak = PathBuf::from(format!("{}.xiaoju.bak", path.display()));
    if !bak.exists() {
        let _ = fs::copy(path, bak);
    }
}

fn hook_entry_contains_marker(val: &Value) -> bool {
    contains_xiaoju_marker(&val.to_string())
}

pub fn merge_claude_settings(raw: &str, exe_path: &str) -> Result<String, String> {
    let mut root: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(raw).map_err(|e| format!("Claude settings.json 解析失败: {}", e))?
    };

    if !root.is_object() {
        return Err("Claude settings.json 根节点不是 JSON 对象".into());
    }

    let hooks_obj = root
        .as_object_mut()
        .unwrap()
        .entry("hooks")
        .or_insert_with(|| json!({}));
    if !hooks_obj.is_object() {
        *hooks_obj = json!({});
    }
    let hooks_map = hooks_obj.as_object_mut().unwrap();

    let events = [
        ("UserPromptSubmit", "claude-pre"),
        ("PreToolUse", "claude-pre"),
        ("Stop", "claude-stop"),
        ("Notification", "claude-notify"),
        ("PermissionRequest", "claude-permission"),
    ];

    for (ev_name, subcmd) in events {
        let cmd = format!("\"{}\" hook {}", exe_path, subcmd);
        let arr_val = hooks_map.entry(ev_name).or_insert_with(|| json!([]));
        if !arr_val.is_array() {
            *arr_val = json!([]);
        }
        let arr = arr_val.as_array_mut().unwrap();
        arr.retain(|item| !hook_entry_contains_marker(item));
        let hook_obj = if ev_name == "PermissionRequest" {
            json!({
                "type": "command",
                "command": cmd,
                "timeout": 65
            })
        } else {
            json!({
                "type": "command",
                "command": cmd
            })
        };
        arr.push(json!({
            "hooks": [hook_obj]
        }));
    }

    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
}

pub fn strip_claude_settings(raw: &str) -> Result<String, String> {
    let mut root: Value =
        serde_json::from_str(raw).map_err(|e| format!("Claude settings.json 解析失败: {}", e))?;
    if let Some(hooks_map) = root.get_mut("hooks").and_then(|v| v.as_object_mut()) {
        for (_, arr_val) in hooks_map.iter_mut() {
            if let Some(arr) = arr_val.as_array_mut() {
                arr.retain(|item| !hook_entry_contains_marker(item));
            }
        }
    }
    serde_json::to_string_pretty(&root).map_err(|e| e.to_string())
}

pub fn get_all_hook_statuses() -> Vec<HookStatus> {
    let home = match dirs::home_dir() {
        Some(h) => h,
        None => return vec![],
    };

    // 1. Claude Code
    let claude_dir = home.join(".claude");
    let claude_cfg = claude_dir.join("settings.json");
    let claude_content = fs::read_to_string(&claude_cfg).unwrap_or_default();
    let claude_installed = contains_xiaoju_marker(&claude_content);
    let claude_status = HookStatus {
        tool: "claude".into(),
        label: "Claude Code".into(),
        detected: claude_dir.is_dir(),
        installed: claude_installed,
        mode: if claude_installed {
            "hook".into()
        } else if claude_dir.is_dir() {
            "uninstalled".into()
        } else {
            "missing".into()
        },
        config_path: claude_cfg.display().to_string(),
        detail: if claude_installed {
            "已接入忙碌状态与权限审批".into()
        } else if claude_dir.is_dir() {
            "检测到本机配置，可无损接入".into()
        } else {
            "未检测到 ~/.claude 目录".into()
        },
    };

    // 2. Codex
    let codex_dir = home.join(".codex");
    let codex_cfg = codex_dir.join("config.toml");
    let codex_content = fs::read_to_string(&codex_cfg).unwrap_or_default();
    let notify = codex_notify(&codex_content);
    let codex_installed = notify.is_some_and(is_codex_hook);
    let codex_has_custom_notify = notify.is_some() && !codex_installed;
    let codex_status = HookStatus {
        tool: "codex".into(),
        label: "Codex".into(),
        detected: codex_dir.is_dir(),
        installed: codex_installed || codex_has_custom_notify,
        mode: if codex_installed {
            "hook".into()
        } else if codex_has_custom_notify {
            "passive".into()
        } else if codex_dir.is_dir() {
            "uninstalled".into()
        } else {
            "missing".into()
        },
        config_path: codex_cfg.display().to_string(),
        detail: if codex_installed {
            "已接入 notify 回调与会话监听".into()
        } else if codex_has_custom_notify {
            "无侵入会话监听（保留现有 notify 配置）".into()
        } else if codex_dir.is_dir() {
            "检测到本机配置，可无损接入".into()
        } else {
            "未检测到 ~/.codex 目录".into()
        },
    };

    // 3. Antigravity
    let agy_dir = home.join(".gemini").join("antigravity");
    let agy_detected = agy_dir.is_dir() || home.join(".gemini").is_dir();
    let agy_status = HookStatus {
        tool: "antigravity".into(),
        label: "Antigravity".into(),
        detected: agy_detected,
        installed: agy_detected,
        mode: if agy_detected {
            "passive".into()
        } else {
            "missing".into()
        },
        config_path: agy_dir.display().to_string(),
        detail: if agy_detected {
            "无侵入会话文件监听".into()
        } else {
            "未检测到 ~/.gemini/antigravity 目录".into()
        },
    };

    // 4. Gemini (Gemini CLI / Gemini Desktop App)
    let gemini_tmp = home.join(".gemini").join("tmp");
    let gemini_app = cfg!(target_os = "macos") && std::path::Path::new("/Applications/Gemini.app").exists();
    let gemini_detected = gemini_tmp.is_dir() || gemini_app || home.join(".gemini").is_dir();
    let gemini_status = HookStatus {
        tool: "gemini".into(),
        label: "Gemini".into(),
        detected: gemini_detected,
        installed: gemini_detected,
        mode: if gemini_detected {
            "passive".into()
        } else {
            "missing".into()
        },
        config_path: gemini_tmp.display().to_string(),
        detail: if gemini_detected {
            "无侵入 CLI 会话 + 桌面通知监听".into()
        } else {
            "未检测到 Gemini CLI 或 Gemini.app".into()
        },
    };

    let mut list = vec![claude_status, codex_status, agy_status, gemini_status];

    // Append all other auto-discovered local agents (domestic & global IDE/desktop/CLI)
    for ag in crate::agent_registry::get_discovered_agents_cached() {
        if matches!(
            ag.key.as_str(),
            "claude" | "codex" | "antigravity" | "gemini"
        ) {
            continue;
        }
        let cfg_path = ag
            .app_bundle
            .clone()
            .or_else(|| ag.watch_paths.first().map(|w| w.path.display().to_string()))
            .or_else(|| ag.cli_path.clone())
            .unwrap_or_default();
        let detail = if !ag.watch_paths.is_empty() {
            "自动发现 · 无侵入活跃监听（AR 眼镜同步）".into()
        } else if ag.app_bundle.is_some() {
            "自动发现 · 桌面应用通知监听（AR 眼镜同步）".into()
        } else {
            "自动发现 · 支持 MCP / 通用事件上报".into()
        };
        list.push(HookStatus {
            tool: ag.key,
            label: ag.label,
            detected: true,
            installed: true,
            mode: "passive".into(),
            config_path: cfg_path,
            detail,
        });
    }

    list
}

const CODEX_CREATED: &str = "# XiaoJu Desk created this Codex configuration\n";

fn codex_notify_line(exe: &str) -> String {
    let command = json!([exe, "hook", "codex-done"]);
    format!("notify = {command}\n")
}

fn codex_notify(raw: &str) -> Option<&str> {
    raw.strip_prefix('\u{feff}').unwrap_or(raw)
        .split_inclusive('\n')
        .take_while(|line| !line.trim_start().starts_with('['))
        .find(|line| {
            line.split_once('=').is_some_and(|(key, _)| {
                matches!(key.trim(), "notify" | "\"notify\"" | "'notify'")
            })
        })
}

fn is_codex_hook(line: &str) -> bool {
    let Some((_, value)) = line.split_once('=') else { return false };
    let Ok([exe, command, event]) = serde_json::from_str::<[String; 3]>(value.trim()) else {
        return false;
    };
    contains_xiaoju_marker(&exe) && command == "hook" && event == "codex-done"
}

fn install_codex_hook(dir: &Path, exe: &str) -> Result<String, String> {
    use std::io::Write;
    if !dir.is_dir() {
        return Err("未找到 ~/.codex 目录".into());
    }
    let cfg = dir.join("config.toml");
    let notify = codex_notify_line(exe);
    if !cfg.try_exists().map_err(|e| e.to_string())? {
        // A parallel first launch may create the file before we publish it.
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        write!(tmp, "{CODEX_CREATED}{notify}").map_err(|e| e.to_string())?;
        tmp.persist_noclobber(&cfg).map_err(|e| e.error.to_string())?;
        return Ok("已创建 Codex 配置并接入完成通知".into());
    }
    let raw = fs::read_to_string(&cfg).map_err(|e| e.to_string())?;
    if let Some(line) = codex_notify(&raw) {
        return Ok(if is_codex_hook(line) {
            "Codex 已接入"
        } else {
            "已启用无侵入监听（保留现有 notify 配置）"
        }.into());
    }
    let bak = dir.join("config.toml.xiaoju.bak");
    if !bak.try_exists().map_err(|e| e.to_string())? {
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        tmp.write_all(raw.as_bytes()).map_err(|e| e.to_string())?;
        tmp.persist_noclobber(&bak).map_err(|e| e.error.to_string())?;
    } else if !bak.is_file() {
        return Err("无法备份 Codex 配置".into());
    }
    // Insert at the root without reformatting user data (including CRLF and BOM).
    let mut updated = raw;
    updated.insert_str(if updated.starts_with('\u{feff}') { 3 } else { 0 }, &notify);
    fs::write(&cfg, updated).map_err(|e| e.to_string())?;
    Ok("已无损接入 Codex（原配置已备份）".into())
}

fn uninstall_codex_hook(dir: &Path) -> Result<String, String> {
    let cfg = dir.join("config.toml");
    if !cfg.try_exists().map_err(|e| e.to_string())? {
        return Ok("无需还原".into());
    }
    let raw = fs::read_to_string(&cfg).map_err(|e| e.to_string())?;
    let Some(line) = codex_notify(&raw).filter(|line| is_codex_hook(line)) else {
        return Ok("无需还原".into());
    };
    if raw.strip_prefix(CODEX_CREATED) == Some(line) {
        fs::remove_file(&cfg).map_err(|e| e.to_string())?;
    } else {
        let start = raw.len() - raw.strip_prefix('\u{feff}').unwrap_or(&raw).len();
        let mut offset = start;
        for part in raw[start..].split_inclusive('\n') {
            if part == line {
                break;
            }
            offset += part.len();
        }
        let end = offset + line.len();
        let mut updated = raw;
        updated.replace_range(offset..end, "");
        let restored = updated.strip_prefix(CODEX_CREATED).unwrap_or(&updated);
        fs::write(&cfg, restored).map_err(|e| e.to_string())?;
    }
    Ok("已移除 XiaoJu 的 Codex notify 配置".into())
}

pub fn install_hook(tool: &str) -> Result<String, String> {
    let home = dirs::home_dir().ok_or("无法获取用户主目录")?;
    let exe = current_exe_str();
    match tool {
        "claude" => {
            let dir = home.join(".claude");
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let cfg = dir.join("settings.json");
            backup_once(&cfg);
            let raw = fs::read_to_string(&cfg).unwrap_or_default();
            let updated = merge_claude_settings(&raw, &exe)?;
            fs::write(&cfg, updated).map_err(|e| e.to_string())?;
            Ok("已无损接入 Claude Code（原配置已备份）".into())
        }
        "codex" => install_codex_hook(&home.join(".codex"), &exe),
        _ => Ok("该工具已通过无侵入文件监听自动支持".into()),
    }
}

pub fn uninstall_hook(tool: &str) -> Result<String, String> {
    let home = dirs::home_dir().ok_or("无法获取用户主目录")?;
    match tool {
        "claude" => {
            let cfg = home.join(".claude").join("settings.json");
            if !cfg.exists() {
                return Ok("无需还原".into());
            }
            let raw = fs::read_to_string(&cfg).map_err(|e| e.to_string())?;
            let stripped = strip_claude_settings(&raw)?;
            fs::write(&cfg, stripped).map_err(|e| e.to_string())?;
            Ok("已移除 XiaoJu 的 Claude Code Hooks".into())
        }
        "codex" => uninstall_codex_hook(&home.join(".codex")),
        _ => Ok("无需操作".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_first_config_and_repeated_install_restore_absence() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".codex");
        let exe = r"C:\Program Files\XiaoJu Desk\xiaoju-desk-hook.exe";
        assert!(install_codex_hook(&dir, exe).is_err());
        fs::create_dir(&dir).unwrap();
        let cfg = dir.join("config.toml");
        install_codex_hook(&dir, exe).unwrap();
        install_codex_hook(&dir, exe).unwrap();
        let raw = fs::read_to_string(&cfg).unwrap();
        assert_eq!(raw, format!("{CODEX_CREATED}{}", codex_notify_line(exe)));
        assert!(raw.contains(r"C:\\Program Files\\XiaoJu Desk\\xiaoju-desk-hook.exe"));
        assert!(!dir.join("config.toml.xiaoju.bak").exists());
        uninstall_codex_hook(&dir).unwrap();
        assert!(!cfg.exists());
    }

    #[test]
    fn codex_preserves_edits_and_custom_notify() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let cfg = dir.join("config.toml");
        let exe = "/Applications/XiaoJu Desk.app/xiaoju-desk-hook";
        install_codex_hook(dir, exe).unwrap();
        let edits = "# notes\r\n[profile]\r\nnotify = ['custom']";
        fs::write(&cfg, format!("{}{edits}", fs::read_to_string(&cfg).unwrap())).unwrap();
        uninstall_codex_hook(dir).unwrap();
        assert_eq!(fs::read_to_string(&cfg).unwrap(), edits);
        let custom = "notify = ['custom']\n# xiaoju-desk-hook";
        fs::write(&cfg, custom).unwrap();
        install_codex_hook(dir, exe).unwrap();
        uninstall_codex_hook(dir).unwrap();
        assert_eq!(fs::read_to_string(cfg).unwrap(), custom);
    }

    #[test]
    fn codex_preserves_first_backup_and_existing_file_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let cfg = dir.join("config.toml");
        let backup = dir.join("config.toml.xiaoju.bak");
        let first = "\u{feff}# notes\r\n[profile]\r\nname = 'test'  ";
        for content in [first, "", "# newer contents"] {
            fs::write(&cfg, content).unwrap();
            install_codex_hook(dir, "xiaoju-desk-hook").unwrap();
            assert_eq!(fs::read_to_string(&backup).unwrap(), first);
            uninstall_codex_hook(dir).unwrap();
            assert_eq!(fs::read_to_string(&cfg).unwrap(), content);
        }
    }

    #[test]
    fn test_claude_lossless_merge_and_strip() {
        let original = r#"{
  "model": "sonnet",
  "hooks": {
    "Stop": [
      { "hooks": [{ "type": "command", "command": "echo existing-hook" }] }
    ]
  }
}"#;
        let merged = merge_claude_settings(original, "/Applications/XiaoJu Desk.app/Contents/MacOS/xiaoju-desk-app").unwrap();
        assert!(merged.contains("existing-hook"));
        assert!(merged.contains("hook claude-permission"));
        assert!(merged.contains("hook claude-notify"));
        assert!(merged.contains("hook claude-pre"));
        assert!(merged.contains("hook claude-stop"));

        let merged2 = merge_claude_settings(&merged, "/Applications/XiaoJu Desk.app/Contents/MacOS/xiaoju-desk-app").unwrap();
        assert_eq!(merged2.matches("hook claude-permission").count(), 1);

        let stripped = strip_claude_settings(&merged2).unwrap();
        assert!(stripped.contains("existing-hook"));
        assert!(stripped.contains("\"model\": \"sonnet\""));
        assert!(!stripped.contains(MARKER));
    }
}
