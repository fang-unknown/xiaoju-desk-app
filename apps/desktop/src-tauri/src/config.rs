use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use xiaoju_core::{AppConfig, LlmConfig, McpServerEntry};

pub fn config_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".xiaoju-desk").join("config.json"))
}

pub fn load_config() -> AppConfig {
    let mut cfg = config_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
        .unwrap_or_default();

    if cfg.workspace_root.trim().is_empty() {
        if let Some(h) = dirs::home_dir() {
            let ws = h.join("workspace");
            cfg.workspace_root = if ws.is_dir() {
                ws.display().to_string()
            } else {
                h.display().to_string()
            };
        }
    }
    cfg
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_path().ok_or("无法定位用户主目录")?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let body = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(&path, body).map_err(|e| e.to_string())
}

pub fn apply_llm_preset(preset: &str, current: &LlmConfig) -> LlmConfig {
    let mut next = current.clone();
    next.preset = preset.to_string();
    match preset {
        "openai" => {
            next.base_url = "api.openai.com/v1".into();
            next.model = "gpt-4.1-mini".into();
        }
        "gemini" => {
            next.base_url = "generativelanguage.googleapis.com/v1beta/openai".into();
            next.model = "gemini-2.5-flash".into();
        }
        "deepseek" => {
            next.base_url = "api.deepseek.com/v1".into();
            next.model = "deepseek-chat".into();
        }
        "qwen" => {
            next.base_url = "dashscope.aliyuncs.com/compatible-mode/v1".into();
            next.model = "qwen-plus".into();
        }
        "ollama" => {
            next.base_url = "127.0.0.1:11434/v1".into();
            next.model = "qwen2.5:7b".into();
        }
        _ => {}
    }
    next
}

/// Parse standard Claude Desktop / Cursor `mcp.json` (`{"mcpServers": {...}}`) into `McpServerEntry` list.
pub fn parse_mcp_json(raw: &str) -> Result<Vec<McpServerEntry>, String> {
    let root: Value = serde_json::from_str(raw).map_err(|e| format!("JSON 解析失败: {}", e))?;
    let map = root
        .get("mcpServers")
        .or_else(|| root.get("servers"))
        .and_then(|v| v.as_object())
        .ok_or("未找到 mcpServers 对象")?;

    let mut out = Vec::new();
    for (name, val) in map {
        let Some(obj) = val.as_object() else {
            continue;
        };
        if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
            let headers = obj
                .get("headers")
                .and_then(|v| v.as_object())
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                        .collect()
                })
                .unwrap_or_default();
            out.push(McpServerEntry {
                name: name.clone(),
                transport: "http".into(),
                command: None,
                args: Vec::new(),
                url: Some(url.to_string()),
                headers,
                enabled: true,
            });
        } else if let Some(cmd) = obj.get("command").and_then(|v| v.as_str()) {
            let args = obj
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();
            out.push(McpServerEntry {
                name: name.clone(),
                transport: "stdio".into(),
                command: Some(cmd.to_string()),
                args,
                url: None,
                headers: Default::default(),
                enabled: true,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_mcp_json_stdio_and_http() {
        let sample = r#"{
  "mcpServers": {
    "obsidian": { "command": "npx", "args": ["-y", "mcp-obsidian", "/vault"] },
    "ha": { "url": "192.168.2.20:8123/mcp" }
  }
}"#;
        let list = parse_mcp_json(sample).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|e| e.name == "obsidian" && e.transport == "stdio" && e.args.len() == 3));
        assert!(list.iter().any(|e| e.name == "ha" && e.transport == "http"));
    }
}
