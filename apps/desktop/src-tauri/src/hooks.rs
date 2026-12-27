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
    let codex_installed = contains_xiaoju_marker(&codex_content);
    let codex_has_custom_notify = has_top_level_custom_codex_notify(&codex_content);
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

fn has_top_level_custom_codex_notify(raw: &str) -> bool {
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t.starts_with('[') {
            break;
        }
        if let Some((key, _)) = t.split_once('=') {
            if key.trim() == "notify" && !contains_xiaoju_marker(t) {
                return true;
            }
        }
    }
    false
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
        "codex" => {
            let dir = home.join(".codex");
            let cfg = dir.join("config.toml");
            if !cfg.exists() {
                return Err("未找到 ~/.codex/config.toml".into());
            }
            let raw = fs::read_to_string(&cfg).map_err(|e| e.to_string())?;
            if contains_xiaoju_marker(&raw) {
                return Ok("Codex 已接入".into());
            }
            if has_top_level_custom_codex_notify(&raw) {
                return Ok("已启用无侵入监听（保留现有 notify 配置）".into());
            }
            backup_once(&cfg);
            // Must be placed at root level BEFORE the first [table] header,
            // and JSON-escaped so Windows backslashes remain valid TOML.
            let exe_lit = serde_json::to_string(&exe).unwrap_or_else(|_| format!("\"{}\"", exe));
            let notify_line = format!("notify = [{}, \"hook\", \"codex-done\"]", exe_lit);
            let mut out_lines: Vec<String> = Vec::new();
            let mut inserted = false;
            for l in raw.lines() {
                if !inserted && l.trim_start().starts_with('[') {
                    out_lines.push(notify_line.clone());
                    out_lines.push(String::new());
                    inserted = true;
                }
                out_lines.push(l.to_string());
            }
            if !inserted {
                out_lines.push(notify_line);
            }
            let updated = format!("{}\n", out_lines.join("\n").trim_end());
            fs::write(&cfg, updated).map_err(|e| e.to_string())?;
            Ok("已无损接入 Codex（原配置已备份）".into())
        }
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
        "codex" => {
            let cfg = home.join(".codex").join("config.toml");
            if !cfg.exists() {
                return Ok("无需还原".into());
            }
            let raw = fs::read_to_string(&cfg).map_err(|e| e.to_string())?;
            let filtered: Vec<&str> = raw
                .lines()
                .filter(|l| !(l.trim().starts_with("notify") && contains_xiaoju_marker(l)))
                .collect();
            fs::write(&cfg, format!("{}\n", filtered.join("\n"))).map_err(|e| e.to_string())?;
            Ok("已移除 XiaoJu 的 Codex notify 配置".into())
        }
        _ => Ok("无需操作".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
