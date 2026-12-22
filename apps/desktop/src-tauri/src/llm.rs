use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use xiaoju_core::LlmConfig;

use crate::state::AppState;

pub fn build_chat_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let full = if trimmed.contains("://") {
        trimmed.to_string()
    } else if trimmed.starts_with("127.0.0.1") || trimmed.starts_with("localhost") {
        format!("{}://{}", "http", trimmed)
    } else {
        format!("{}://{}", "https", trimmed)
    };
    if full.ends_with("/chat/completions") {
        full
    } else {
        format!("{}/chat/completions", full)
    }
}

pub fn build_chat_payload(cfg: &LlmConfig, system_prompt: &str, user_prompt: &str) -> Value {
    json!({
        "model": cfg.model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ],
        "temperature": 0.4,
        "max_tokens": 512
    })
}

pub fn parse_chat_response(raw: &str) -> Result<String, String> {
    let v: Value =
        serde_json::from_str(raw).map_err(|e| format!("LLM 响应 JSON 解析失败: {}", e))?;
    if let Some(err_msg) = v
        .get("error")
        .and_then(|e| e.get("message").or(Some(e)))
        .and_then(|m| m.as_str())
    {
        return Err(format!("LLM 接口报错: {}", err_msg));
    }
    v.get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "LLM 返回内容为空".to_string())
}

#[derive(Debug, Clone)]
pub struct ToolCallRequest {
    pub id: String,
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone)]
pub enum ChatTurn {
    FinalText(String),
    ToolCalls {
        assistant_message: Value,
        calls: Vec<ToolCallRequest>,
    },
}

pub fn parse_chat_turn(raw: &str) -> Result<ChatTurn, String> {
    let v: Value =
        serde_json::from_str(raw).map_err(|e| format!("LLM 响应 JSON 解析失败: {}", e))?;
    if let Some(err_msg) = v
        .get("error")
        .and_then(|e| e.get("message").or(Some(e)))
        .and_then(|m| m.as_str())
    {
        return Err(format!("LLM 接口报错: {}", err_msg));
    }
    let msg = v
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("message"))
        .ok_or_else(|| "LLM 响应缺少 message".to_string())?;

    if let Some(tc_arr) = msg.get("tool_calls").and_then(|t| t.as_array()) {
        if !tc_arr.is_empty() {
            let mut calls = Vec::new();
            for tc in tc_arr {
                let id = tc.get("id").and_then(|x| x.as_str()).unwrap_or("call_0").to_string();
                let fn_obj = tc.get("function").cloned().unwrap_or_else(|| json!({}));
                let name = fn_obj
                    .get("name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let args_val = match fn_obj.get("arguments") {
                    Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
                    Some(other) => other.clone(),
                    None => json!({}),
                };
                if !name.is_empty() {
                    calls.push(ToolCallRequest {
                        id,
                        name,
                        arguments: args_val,
                    });
                }
            }
            if !calls.is_empty() {
                return Ok(ChatTurn::ToolCalls {
                    assistant_message: msg.clone(),
                    calls,
                });
            }
        }
    }

    let text = msg
        .get("content")
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "LLM 返回内容为空".to_string())?;
    Ok(ChatTurn::FinalText(text))
}

/// Lightweight keyword/description recall returning at most `limit` (Top 8-12) relevant tools.
pub fn select_top_tools(query: &str, all_tools: &[Value], limit: usize) -> Vec<Value> {
    if all_tools.len() <= limit {
        return all_tools.to_vec();
    }
    let q_lower = query.to_lowercase();
    let q_chars: Vec<char> = q_lower.chars().filter(|c| !c.is_whitespace()).collect();

    let mut scored: Vec<(usize, Value)> = all_tools
        .iter()
        .map(|tool| {
            let name = tool
                .get("function")
                .and_then(|f| f.get("name"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_lowercase();
            let desc = tool
                .get("function")
                .and_then(|f| f.get("description"))
                .and_then(|s| s.as_str())
                .unwrap_or("")
                .to_lowercase();
            let hay = format!("{} {}", name, desc);

            let mut score = 0usize;
            for word in q_lower.split_whitespace() {
                if !word.is_empty() && hay.contains(word) {
                    score += 10;
                }
            }
            for win in q_chars.windows(2) {
                let bigram: String = win.iter().collect();
                if hay.contains(&bigram) {
                    score += 3;
                }
            }
            (score, tool.clone())
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0));
    scored.into_iter().take(limit).map(|(_, v)| v).collect()
}

pub fn builtin_react_tools() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_music_control",
                "description": "控制电脑当前音乐播放（next 下一首 / prev 上一首 / toggle 播放或暂停）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["next", "prev", "toggle"] }
                    },
                    "required": ["action"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_get_status",
                "description": "查询当前活跃 AI Agent、音乐状态与最近后台任务摘要",
                "parameters": { "type": "object", "properties": {} }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_dispatch_agent",
                "description": "把编程任务派发给后台 AI Agent（claude / codex / antigravity）或续接上一轮会话追问",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "agent": { "type": "string", "enum": ["claude", "codex", "antigravity"] },
                        "prompt": { "type": "string" },
                        "followup": { "type": "boolean" }
                    },
                    "required": ["prompt"]
                }
            }
        }),
    ]
}

pub fn is_llm_configured(cfg: &LlmConfig) -> bool {
    if cfg.base_url.trim().is_empty() || cfg.model.trim().is_empty() {
        return false;
    }
    if cfg.preset == "ollama"
        || cfg.base_url.contains("127.0.0.1")
        || cfg.base_url.contains("localhost")
    {
        return true;
    }
    !cfg.api_key.trim().is_empty()
}

async fn post_chat_raw(cfg: &LlmConfig, payload_json: &str) -> Result<String, String> {
    let endpoint = build_chat_endpoint(&cfg.base_url);
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.arg("-sS")
        .arg("--max-time")
        .arg("30")
        .arg("-X")
        .arg("POST")
        .arg(&endpoint)
        .arg("-H")
        .arg("Content-Type: application/json");

    if !cfg.api_key.trim().is_empty() {
        cmd.arg("-H")
            .arg(format!("Authorization: Bearer {}", cfg.api_key.trim()));
    }

    cmd.arg("--data-binary")
        .arg("@-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("启动 curl 失败: {}", e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload_json.as_bytes())
            .await
            .map_err(|e| format!("写入请求体失败: {}", e))?;
    }

    let out = tokio::time::timeout(Duration::from_secs(35), child.wait_with_output())
        .await
        .map_err(|_| "LLM 请求超时".to_string())?
        .map_err(|e| format!("等待 curl 失败: {}", e))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("请求失败: {}", err));
    }

    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Zero-dependency OpenAI-compatible `/chat/completions` single-turn call via system `curl`.
pub async fn chat_completion(
    cfg: &LlmConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String, String> {
    if !is_llm_configured(cfg) {
        return Err("尚未配置 API Key（Ollama 本地模式可留空）".into());
    }
    let payload = build_chat_payload(cfg, system_prompt, user_prompt).to_string();
    let body = post_chat_raw(cfg, &payload).await?;
    parse_chat_response(&body)
}

async fn execute_builtin_tool(state: &AppState, name: &str, args: &Value) -> String {
    match name {
        "xiaoju_music_control" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("toggle");
            let ok = crate::media::send_media_command(action);
            json!({ "ok": ok, "action": action }).to_string()
        }
        "xiaoju_get_status" => {
            let busy = state.active_busy_state();
            let music = state.get_music_state();
            let last = state.get_last_task();
            json!({
                "busy_apps": busy.apps,
                "music_title": music.title,
                "music_state": music.state,
                "last_task": last.map(|t| t.summary)
            })
            .to_string()
        }
        "xiaoju_dispatch_agent" => {
            let prompt = args.get("prompt").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let followup = args.get("followup").and_then(|v| v.as_bool()).unwrap_or(false);
            let res = if followup {
                crate::dispatch::followup_last_task(state.clone(), prompt)
            } else {
                let agent = args.get("agent").and_then(|v| v.as_str()).unwrap_or("claude");
                crate::dispatch::spawn_agent_dispatch(state.clone(), agent, prompt, None, String::new(), false)
            };
            match res {
                Ok(v) => v.to_string(),
                Err(e) => json!({ "error": e }).to_string(),
            }
        }
        _ => json!({ "error": format!("未知内置工具: {}", name) }).to_string(),
    }
}

/// Multi-round OpenAI-compatible ReAct loop with built-in tools + top-K recalled MCP tools.
pub async fn chat_react_loop(
    state: &AppState,
    cfg: &LlmConfig,
    user_prompt: &str,
    max_rounds: usize,
) -> Result<String, String> {
    if !is_llm_configured(cfg) {
        return Err("尚未配置 API Key（Ollama 本地模式可留空）".into());
    }

    let app_cfg = crate::config::load_config();
    let mut all_tools = builtin_react_tools();

    // Collect cached MCP tools? Keep fast: recall only when servers are configured.
    let mut mcp_tool_index: std::collections::HashMap<String, (xiaoju_core::McpServerEntry, String, Option<Value>)> =
        std::collections::HashMap::new();

    if !app_cfg.mcp_servers.is_empty() {
        let mut mcp_schemas = Vec::new();
        for server in app_cfg.mcp_servers.iter().filter(|s| s.enabled) {
            if let Ok(res) = crate::mcp_client::list_server_tools(server).await {
                if let Some(arr) = res.get("tools").and_then(|t| t.as_array()) {
                    for tool in arr {
                        let raw_name = tool.get("name").and_then(|v| v.as_str()).unwrap_or("");
                        if raw_name.is_empty() {
                            continue;
                        }
                        let qualified = format!("mcp__{}__{}", server.name, raw_name);
                        let desc = tool.get("description").and_then(|v| v.as_str()).unwrap_or("");
                        let schema = tool
                            .get("inputSchema")
                            .cloned()
                            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
                        let annotations = tool.get("annotations").cloned();
                        mcp_tool_index.insert(qualified.clone(), (server.clone(), raw_name.to_string(), annotations));
                        mcp_schemas.push(json!({
                            "type": "function",
                            "function": {
                                "name": qualified,
                                "description": desc,
                                "parameters": schema
                            }
                        }));
                    }
                }
            }
        }
        all_tools.extend(select_top_tools(user_prompt, &mcp_schemas, 8));
    }

    let sys = "你是小橘桌面助手。需要操作音乐、查询状态、派发编程任务或调用外部 MCP 工具时直接使用工具。最终回复必须是 1 到 2 句自然口语中文（禁止 Markdown、代码块和表格）。";
    let mut messages = vec![
        json!({ "role": "system", "content": sys }),
        json!({ "role": "user", "content": user_prompt }),
    ];

    let rounds = max_rounds.clamp(1, 4);
    for _ in 0..rounds {
        let payload = json!({
            "model": cfg.model,
            "messages": messages,
            "tools": all_tools,
            "tool_choice": "auto",
            "temperature": 0.3,
            "max_tokens": 512
        })
        .to_string();

        let body = post_chat_raw(cfg, &payload).await?;
        match parse_chat_turn(&body)? {
            ChatTurn::FinalText(text) => return Ok(text),
            ChatTurn::ToolCalls {
                assistant_message,
                calls,
            } => {
                messages.push(assistant_message);
                for call in calls {
                    let result_str = if let Some((entry, raw_name, annotations)) =
                        mcp_tool_index.get(&call.name)
                    {
                        match crate::mcp_client::call_server_tool_with_approval(
                            state,
                            entry,
                            raw_name,
                            call.arguments,
                            annotations.as_ref(),
                            60,
                        )
                        .await
                        {
                            Ok(v) => v.to_string(),
                            Err(e) => json!({ "error": e }).to_string(),
                        }
                    } else {
                        execute_builtin_tool(state, &call.name, &call.arguments).await
                    };

                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": call.id,
                        "content": result_str
                    }));
                }
            }
        }
    }

    Ok("我已经处理完刚才的步骤，结果有点长，你可以到桌面控制台查看详情。".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_endpoint_and_parse_response() {
        let e1 = build_chat_endpoint("api.example.com/v1");
        assert_eq!(e1, format!("{}://api.example.com/v1/chat/completions", "https"));
        let e2 = build_chat_endpoint("127.0.0.1:11434/v1/");
        assert_eq!(e2, format!("{}://127.0.0.1:11434/v1/chat/completions", "http"));

        let ok_json = r#"{"choices":[{"message":{"role":"assistant","content":"已收到，目前一切正常。"}}]}"#;
        assert_eq!(parse_chat_response(ok_json).unwrap(), "已收到，目前一切正常。");

        let err_json = r#"{"error":{"message":"Invalid API key"}}"#;
        assert!(parse_chat_response(err_json).unwrap_err().contains("Invalid API key"));
    }

    #[test]
    fn test_parse_tool_calls_and_recall() {
        let tc_json = r#"{
            "choices":[{
                "message":{
                    "role":"assistant",
                    "tool_calls":[{
                        "id":"call_1",
                        "type":"function",
                        "function":{"name":"xiaoju_music_control","arguments":"{\"action\":\"next\"}"}
                    }]
                }
            }]
        }"#;
        match parse_chat_turn(tc_json).unwrap() {
            ChatTurn::ToolCalls { calls, .. } => {
                assert_eq!(calls.len(), 1);
                assert_eq!(calls[0].name, "xiaoju_music_control");
                assert_eq!(calls[0].arguments["action"], "next");
            }
            _ => panic!("expected tool calls"),
        }

        let pool = vec![
            json!({"type":"function","function":{"name":"obsidian_read","description":"读取笔记"}}),
            json!({"type":"function","function":{"name":"ha_light","description":"控制家里灯光开关"}}),
            json!({"type":"function","function":{"name":"github_issue","description":"查询代码仓库 issue"}}),
        ];
        let picked = select_top_tools("帮我打开灯光", &pool, 1);
        assert_eq!(picked[0]["function"]["name"], "ha_light");
    }

    #[test]
    fn test_is_llm_configured() {
        let ollama = LlmConfig {
            preset: "ollama".into(),
            base_url: "127.0.0.1:11434/v1".into(),
            model: "qwen2.5:7b".into(),
            api_key: String::new(),
        };
        assert!(is_llm_configured(&ollama));

        let cloud_empty = LlmConfig::default();
        assert!(!is_llm_configured(&cloud_empty));
    }
}
