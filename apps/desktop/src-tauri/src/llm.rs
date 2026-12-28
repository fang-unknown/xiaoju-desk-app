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
fn tool_family_prefix(qualified_name: &str) -> Option<String> {
    let raw = qualified_name.rsplit("__").next().unwrap_or(qualified_name);
    let parts: Vec<&str> = raw.split('_').filter(|s| !s.is_empty()).collect();
    if parts.len() >= 2 {
        Some(format!("{}_{}", parts[0], parts[1]))
    } else {
        None
    }
}

/// Lightweight keyword/description recall returning at most `limit` relevant tools,
/// always preserving `GetLiveContext` and keeping sibling-prefix tool families together.
pub fn select_top_tools(query: &str, all_tools: &[Value], limit: usize) -> Vec<Value> {
    if all_tools.len() <= limit {
        return all_tools.to_vec();
    }
    let q_lower = query.to_lowercase();
    let q_chars: Vec<char> = q_lower.chars().filter(|c| !c.is_whitespace()).collect();

    let mut items: Vec<(usize, String, Value)> = all_tools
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
            if name.ends_with("getlivecontext") || name.ends_with("get_live_context") {
                score += 1000;
            }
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
            (score, name, tool.clone())
        })
        .collect();

    // Boost sibling tools sharing the same 2-token prefix as any matched tool
    // (e.g. `electric_blanket_off` matched -> boost `electric_blanket_level_1..6`).
    let matched_families: std::collections::HashSet<String> = items
        .iter()
        .filter(|(s, _, _)| *s > 0 && *s < 1000)
        .filter_map(|(_, n, _)| tool_family_prefix(n))
        .collect();
    if !matched_families.is_empty() {
        for (score, name, _) in &mut items {
            if *score == 0 {
                if let Some(pref) = tool_family_prefix(name) {
                    if matched_families.contains(&pref) {
                        *score += 8;
                    }
                }
            }
        }
    }

    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.into_iter().take(limit).map(|(_, _, v)| v).collect()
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
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_remember",
                "description": "记住用户的偏好、习惯或重要事实到本地长期记忆",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "key": { "type": "string", "description": "简短主题词，如 喜欢的音乐 / 咖啡习惯" },
                        "content": { "type": "string", "description": "要记住的具体内容" }
                    },
                    "required": ["content"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_recall",
                "description": "从本地长期记忆中检索之前记住的用户偏好或信息",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "检索关键词，留空返回最近记忆" }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_pomodoro",
                "description": "开启或停止桌面番茄钟专注模式（在 OLED 副屏显示倒计时，到期自动语音提醒）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ["start", "stop"] },
                        "minutes": { "type": "integer", "description": "专注分钟数，默认 25" },
                        "label": { "type": "string", "description": "专注主题，默认 专注" }
                    },
                    "required": ["action"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_timer",
                "description": "设置一个倒计时提醒，到点后语音播报提醒用户",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "seconds": { "type": "integer", "description": "倒计时总秒数（例如 5 分钟填 300）" },
                        "label": { "type": "string", "description": "提醒事项内容" }
                    },
                    "required": ["seconds"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_mac_control",
                "description": "控制本机系统音量、静音、锁屏、打开应用程序或读写剪贴板",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "action": {
                            "type": "string",
                            "enum": ["volume_up", "volume_down", "volume_set", "mute", "unmute", "lock_screen", "open_app", "read_clipboard", "write_clipboard"]
                        },
                        "value": { "type": "integer", "description": "音量百分比 0-100（仅 volume_set 需要）" },
                        "text": { "type": "string", "description": "应用名称或要写入剪贴板的文本" }
                    },
                    "required": ["action"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_web_search",
                "description": "联网搜索实时新闻、天气、百科或技术资料",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "搜索关键词" }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_play_song",
                "description": "按歌名、歌手或专辑名搜索并调用首选音乐播放器播放（支持单曲或整张专辑）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "歌曲名、歌手或专辑名，如 周杰伦 晴天 或 王菲 专辑" },
                        "album": { "type": "boolean", "description": "是否播放整张专辑，默认 false" }
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_favorite_music",
                "description": "收藏或红心喜欢当前正在播放的歌曲（兼容所有播放器，并同步写入小橘本地红心歌单）",
                "parameters": {
                    "type": "object",
                    "properties": {}
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_set_theme",
                "description": "调整小橘的眼睛颜色和配套 UI 主题色（支持蓝色、冰蓝、橘色、粉色、绿色、紫色或 HEX 色值）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "color": { "type": "string", "description": "颜色名称或 #RRGGBB 色值，如 橘色 / 蓝色 / #ff9f0a" }
                    },
                    "required": ["color"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_respond_approval",
                "description": "语音审批当前等待确认的 Claude Code / Vibe Coding Agent 权限弹窗（放行或拒绝）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "decision": { "type": "string", "enum": ["allow", "deny"], "description": "allow 表示放行/同意，deny 表示拒绝/拦截" }
                    },
                    "required": ["decision"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_look_at_camera",
                "description": "唤醒已配对手机的前置摄像头拍一张照片并识别画面内容（当用户问桌子上有什么、看看我手里拿的什么等视觉问题时调用）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "question": { "type": "string", "description": "需要识别的问题，如：看看我手里拿的是什么" }
                    },
                    "required": ["question"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "xiaoju_look_screen",
                "description": "按需截取当前电脑主屏幕单帧画面并识别内容（当用户问屏幕上这个报错什么意思、帮我看看屏幕上这段代码或英文、现在屏幕上显示什么时调用；仅单次截屏，不后台录屏）",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "question": { "type": "string", "description": "需要看屏幕解答的问题，如：解释屏幕上终端里的报错" }
                    },
                    "required": ["question"]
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
    let mut rb = crate::http_client::client()
        .post(&endpoint)
        .timeout(Duration::from_secs(30))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(payload_json.to_string());

    if !cfg.api_key.trim().is_empty() {
        rb = rb.bearer_auth(cfg.api_key.trim());
    }

    let resp = rb
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "LLM 请求超时".to_string()
            } else {
                format!("请求失败: {}", e)
            }
        })?;
    resp.text()
        .await
        .map_err(|e| format!("读取响应失败: {}", e))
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

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn extract_xml_tag(chunk: &str, tag: &str) -> String {
    let open = format!("<{}>", tag);
    let close = format!("</{}>", tag);
    let Some(s) = chunk.find(&open) else {
        return String::new();
    };
    let rest = &chunk[s + open.len()..];
    let Some(e) = rest.find(&close) else {
        return String::new();
    };
    rest[..e]
        .replace("<![CDATA[", "")
        .replace("]]>", "")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .trim()
        .to_string()
}

async fn run_mac_control(action: &str, value: u64, text: &str) -> String {
    #[cfg(target_os = "macos")]
    {
        match action {
            "volume_up" => {
                let _ = Command::new("/usr/bin/osascript")
                    .args(["-e", "set volume output volume ((output volume of (get volume settings)) + 12)"])
                    .output()
                    .await;
                json!({ "ok": true, "action": "volume_up" }).to_string()
            }
            "volume_down" => {
                let _ = Command::new("/usr/bin/osascript")
                    .args(["-e", "set volume output volume ((output volume of (get volume settings)) - 12)"])
                    .output()
                    .await;
                json!({ "ok": true, "action": "volume_down" }).to_string()
            }
            "volume_set" => {
                let script = format!("set volume output volume {}", value.min(100));
                let _ = Command::new("/usr/bin/osascript")
                    .args(["-e", &script])
                    .output()
                    .await;
                json!({ "ok": true, "volume": value.min(100) }).to_string()
            }
            "mute" => {
                let _ = Command::new("/usr/bin/osascript")
                    .args(["-e", "set volume with output muted"])
                    .output()
                    .await;
                json!({ "ok": true, "muted": true }).to_string()
            }
            "unmute" => {
                let _ = Command::new("/usr/bin/osascript")
                    .args(["-e", "set volume without output muted"])
                    .output()
                    .await;
                json!({ "ok": true, "muted": false }).to_string()
            }
            "lock_screen" => {
                let _ = Command::new("/usr/bin/pmset")
                    .arg("displaysleepnow")
                    .output()
                    .await;
                json!({ "ok": true, "action": "lock_screen" }).to_string()
            }
            "open_app" => {
                let app = text.trim();
                if app.is_empty() {
                    return json!({ "ok": false, "error": "缺少应用名称" }).to_string();
                }
                let ok = Command::new("/usr/bin/open")
                    .args(["-a", app])
                    .output()
                    .await
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                json!({ "ok": ok, "app": app }).to_string()
            }
            "read_clipboard" => {
                let content = Command::new("/usr/bin/pbpaste")
                    .output()
                    .await
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).chars().take(600).collect::<String>())
                    .unwrap_or_default();
                json!({ "ok": true, "clipboard": content }).to_string()
            }
            "write_clipboard" => {
                let mut child = match Command::new("/usr/bin/pbcopy")
                    .stdin(Stdio::piped())
                    .spawn()
                {
                    Ok(c) => c,
                    Err(e) => return json!({ "ok": false, "error": e.to_string() }).to_string(),
                };
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes()).await;
                }
                let _ = child.wait().await;
                json!({ "ok": true }).to_string()
            }
            _ => json!({ "ok": false, "error": format!("不支持的操作: {}", action) }).to_string(),
        }
    }
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        match action {
            "volume_up" => {
                let res = tokio::task::spawn_blocking(|| {
                    crate::media::set_system_volume_os(None, Some(12), None, false)
                })
                .await
                .ok()
                .flatten();
                json!({ "ok": res.is_some(), "action": "volume_up", "volume": res.map(|(v, _)| v) }).to_string()
            }
            "volume_down" => {
                let res = tokio::task::spawn_blocking(|| {
                    crate::media::set_system_volume_os(None, Some(-12), None, false)
                })
                .await
                .ok()
                .flatten();
                json!({ "ok": res.is_some(), "action": "volume_down", "volume": res.map(|(v, _)| v) }).to_string()
            }
            "volume_set" => {
                let v = value.min(100) as u8;
                let res = tokio::task::spawn_blocking(move || {
                    crate::media::set_system_volume_os(Some(v), None, None, false)
                })
                .await
                .ok()
                .flatten();
                json!({ "ok": res.is_some(), "volume": res.map(|(vol, _)| vol).unwrap_or(v) }).to_string()
            }
            "mute" => {
                let res = tokio::task::spawn_blocking(|| {
                    crate::media::set_system_volume_os(None, None, Some(true), false)
                })
                .await
                .ok()
                .flatten();
                json!({ "ok": res.is_some(), "muted": true }).to_string()
            }
            "unmute" => {
                let res = tokio::task::spawn_blocking(|| {
                    crate::media::set_system_volume_os(None, None, Some(false), false)
                })
                .await
                .ok()
                .flatten();
                json!({ "ok": res.is_some(), "muted": false }).to_string()
            }
            "lock_screen" => {
                let mut cmd = Command::new("rundll32.exe");
                cmd.arg("user32.dll,LockWorkStation")
                    .creation_flags(CREATE_NO_WINDOW);
                let _ = cmd.output().await;
                json!({ "ok": true, "action": "lock_screen" }).to_string()
            }
            "open_app" => {
                let app = text.trim().to_string();
                if app.is_empty() || app.chars().any(|c| matches!(c, '&' | '|' | '^' | '%' | '>' | '<' | '\r' | '\n' | '"' | '\'')) {
                    return json!({ "ok": false, "error": "应用名称为空或包含非法字符" }).to_string();
                }
                let app_clone = app.clone();
                let ok = tokio::task::spawn_blocking(move || {
                    crate::win_native::open_shell_target(&app_clone)
                })
                .await
                .unwrap_or(false);
                json!({ "ok": ok, "app": app }).to_string()
            }
            "read_clipboard" => {
                let content = tokio::task::spawn_blocking(|| {
                    crate::win_native::read_clipboard_text(600)
                })
                .await
                .unwrap_or_default();
                json!({ "ok": true, "clipboard": content }).to_string()
            }
            "write_clipboard" => {
                let content = text.to_string();
                let ok = tokio::task::spawn_blocking(move || {
                    crate::win_native::write_clipboard_text(&content)
                })
                .await
                .unwrap_or(false);
                json!({ "ok": ok }).to_string()
            }
            _ => json!({ "ok": false, "error": format!("不支持的操作: {}", action) }).to_string(),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (action, value, text);
        json!({ "ok": false, "error": "当前系统暂不支持该控制" }).to_string()
    }
}

async fn fetch_baidu_hot_news() -> Vec<Value> {
    let url = "https://top.baidu.com/api/board?platform=wise&tab=realtime";
    let Ok(resp) = crate::http_client::client()
        .get(url)
        .timeout(Duration::from_secs(6))
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0")
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(root) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let Some(items) = root
        .pointer("/data/cards/0/content/0/content")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(6) {
        let title = item.get("word").and_then(|v| v.as_str()).unwrap_or("").trim();
        let desc = item.get("desc").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !title.is_empty() {
            let snippet: String = desc.chars().take(140).collect();
            out.push(json!({ "title": title, "snippet": snippet }));
        }
    }
    out
}

async fn fetch_toutiao_hot_news() -> Vec<Value> {
    let url = "https://www.toutiao.com/hot-event/hot-board/?origin=toutiao_pc";
    let Ok(resp) = crate::http_client::client()
        .get(url)
        .timeout(Duration::from_secs(6))
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0")
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(root) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let Some(items) = root.get("data").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(6) {
        let title = item.get("Title").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !title.is_empty() {
            out.push(json!({ "title": title, "snippet": "" }));
        }
    }
    out
}

async fn fetch_wikipedia_zh(query: &str) -> Vec<Value> {
    let url = format!(
        "https://zh.wikipedia.org/w/api.php?action=query&list=search&srlimit=4&format=json&utf8=1&srsearch={}",
        url_encode_query(query)
    );
    let Ok(resp) = crate::http_client::client()
        .get(&url)
        .timeout(Duration::from_secs(6))
        .header(reqwest::header::USER_AGENT, "XiaoJuDesk/1.0")
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(root) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let Some(items) = root.pointer("/query/search").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(4) {
        let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
        let raw_snip = item.get("snippet").and_then(|v| v.as_str()).unwrap_or("");
        let mut clean = String::with_capacity(raw_snip.len());
        let mut in_tag = false;
        for ch in raw_snip.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => clean.push(ch),
                _ => {}
            }
        }
        let snippet: String = clean
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
            .trim()
            .chars()
            .take(160)
            .collect();
        if !title.is_empty() {
            out.push(json!({ "title": title, "snippet": snippet }));
        }
    }
    out
}

async fn fetch_bing_rss(query: &str) -> Vec<Value> {
    let url = format!("https://cn.bing.com/search?format=rss&q={}", url_encode_query(query));
    let Ok(resp) = crate::http_client::client()
        .get(&url)
        .timeout(Duration::from_secs(6))
        .header(
            reqwest::header::USER_AGENT,
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        )
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let xml = resp.text().await.unwrap_or_default();
    let mut results = Vec::new();
    for item in xml.split("<item>").skip(1).take(5) {
        let title = extract_xml_tag(item, "title");
        let desc = extract_xml_tag(item, "description");
        if !title.is_empty() {
            results.push(json!({ "title": title, "snippet": desc }));
        }
    }
    results
}

fn strip_html_tags(raw: &str) -> String {
    let mut clean = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => clean.push(ch),
            _ => {}
        }
    }
    clean
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .trim()
        .to_string()
}

/// Strip generic "today's news" filler words to see if the user asked about a specific topic/story.
fn extract_specific_search_topic(query: &str) -> String {
    let mut s = query.trim().to_string();
    for filler in [
        "帮我查一下", "帮我查", "查一下", "搜索一下", "查一查", "了解一下", "告诉我",
        "具体内容", "详细内容", "怎么回事", "什么情况", "最新消息", "今日新闻", "今天新闻",
        "最新新闻", "实时新闻", "热点新闻", "头条新闻", "新闻内容", "新闻详情",
        "今天", "今日", "最新", "实时", "热点", "热搜", "头条", "新闻", "资讯", "大事", "时事",
        "有什么", "有哪些", "展开讲讲", "说说", "讲讲", "具体", "详情", "内容", "一下", "的",
        "news", "headline", "headlines", "today", "latest",
    ] {
        s = s.replace(filler, " ");
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn fetch_thepaper_news(query: &str) -> Vec<Value> {
    let url = "https://api.thepaper.cn/search/web/news";
    let body = json!({
        "word": query,
        "pageNum": 1,
        "pageSize": 5,
        "orderType": 3
    });
    let Ok(resp) = crate::http_client::client()
        .post(url)
        .timeout(Duration::from_secs(6))
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0")
        .json(&body)
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(root) = resp.json::<Value>().await else {
        return Vec::new();
    };
    let Some(items) = root.pointer("/data/list").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items.iter().take(5) {
        let title = strip_html_tags(item.get("name").and_then(|v| v.as_str()).unwrap_or(""));
        let summary = strip_html_tags(item.get("summary").and_then(|v| v.as_str()).unwrap_or(""));
        let pub_time = item.get("pubTime").and_then(|v| v.as_str()).unwrap_or("").trim();
        if !title.is_empty() {
            let mut snippet = summary;
            if !pub_time.is_empty() {
                snippet = if snippet.is_empty() {
                    format!("发布时间: {}", pub_time)
                } else {
                    format!("[{}] {}", pub_time, snippet)
                };
            }
            let snippet: String = snippet.chars().take(220).collect();
            out.push(json!({ "title": title, "snippet": snippet }));
        }
    }
    out
}

async fn fetch_google_news_rss(query: &str) -> Vec<Value> {
    let url = format!(
        "https://news.google.com/rss/search?q={}&hl=zh-CN&gl=CN&ceid=CN:zh-Hans",
        url_encode_query(query)
    );
    let Ok(resp) = crate::http_client::client()
        .get(&url)
        .timeout(Duration::from_secs(5))
        .header(reqwest::header::USER_AGENT, "Mozilla/5.0")
        .send()
        .await
    else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let xml = resp.text().await.unwrap_or_default();
    let mut results = Vec::new();
    for item in xml.split("<item>").skip(1).take(5) {
        let title = strip_html_tags(&extract_xml_tag(item, "title"));
        let desc = strip_html_tags(&extract_xml_tag(item, "description"));
        let pub_date = extract_xml_tag(item, "pubDate");
        if !title.is_empty() {
            let snippet: String = if !pub_date.is_empty() && !desc.is_empty() {
                format!("[{}] {}", pub_date, desc)
            } else if !desc.is_empty() {
                desc
            } else {
                pub_date
            }
            .chars()
            .take(220)
            .collect();
            results.push(json!({ "title": title, "snippet": snippet }));
        }
    }
    results
}

async fn run_web_search(query: &str) -> String {
    let q = query.trim();
    if q.is_empty() {
        return json!({ "ok": false, "error": "搜索关键词为空" }).to_string();
    }
    let q_lower = q.to_lowercase();
    let is_news = ["新闻", "头条", "热点", "热搜", "资讯", "大事", "时事", "今日", "今天", "最新", "news", "headline"]
        .iter()
        .any(|k| q_lower.contains(k));
    let topic = extract_specific_search_topic(q);

    // 1. Generic "what's in the news today" -> realtime hot boards
    if is_news && topic.chars().count() < 2 {
        let mut results = fetch_baidu_hot_news().await;
        if results.is_empty() {
            results = fetch_toutiao_hot_news().await;
        }
        if !results.is_empty() {
            return json!({ "ok": true, "query": q, "source": "实时热榜", "results": results }).to_string();
        }
    }

    let search_q = if !topic.is_empty() { topic.as_str() } else { q };

    // 2. Specific news / topic query -> Google News RSS + ThePaper (domestic direct)
    let (gnews, thepaper) = tokio::join!(
        fetch_google_news_rss(search_q),
        fetch_thepaper_news(search_q)
    );
    let mut combined = Vec::new();
    for item in gnews.into_iter().take(3) {
        combined.push(item);
    }
    for item in thepaper.into_iter().take(3) {
        combined.push(item);
    }
    if !combined.is_empty() {
        return json!({ "ok": true, "query": q, "source": "实时新闻搜索", "results": combined }).to_string();
    }

    // 3. Fallback to Bing RSS & Zh-Wikipedia
    let bing_res = fetch_bing_rss(search_q).await;
    if !bing_res.is_empty() {
        return json!({ "ok": true, "query": q, "source": "必应搜索", "results": bing_res }).to_string();
    }

    let wiki_res = fetch_wikipedia_zh(search_q).await;
    if !wiki_res.is_empty() {
        return json!({ "ok": true, "query": q, "source": "维基百科", "results": wiki_res }).to_string();
    }

    // 4. Last resort: hot news board when user asked for news
    if is_news {
        let mut hot_fallback = fetch_baidu_hot_news().await;
        if hot_fallback.is_empty() {
            hot_fallback = fetch_toutiao_hot_news().await;
        }
        if !hot_fallback.is_empty() {
            return json!({ "ok": true, "query": q, "source": "实时热榜", "results": hot_fallback }).to_string();
        }
    }

    json!({ "ok": false, "error": "暂未查到相关实时结果" }).to_string()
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
            let active = state.get_active_dispatch();
            json!({
                "busy_apps": busy.apps,
                "music_title": music.title,
                "music_state": music.state,
                "active_dispatch": active.map(|a| json!({
                    "agent": a.agent,
                    "prompt": a.prompt,
                    "progress": a.progress
                })),
                "last_task": last.as_ref().map(|t| t.summary.clone()),
                "last_task_detail": last.map(|t| json!({
                    "agent": t.agent,
                    "ok": t.ok,
                    "prompt": t.prompt,
                    "summary": t.summary,
                    "raw_tail": t.raw_tail.chars().take(800).collect::<String>()
                }))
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
        "xiaoju_remember" => {
            let key = args.get("key").and_then(|v| v.as_str()).unwrap_or("");
            let content = args.get("content").and_then(|v| v.as_str()).unwrap_or("");
            match crate::memory::remember(key, content) {
                Ok(msg) => json!({ "ok": true, "message": msg }).to_string(),
                Err(e) => json!({ "ok": false, "error": e }).to_string(),
            }
        }
        "xiaoju_recall" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let items = crate::memory::recall(query, 6);
            json!({ "ok": true, "items": items }).to_string()
        }
        "xiaoju_pomodoro" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("start");
            if action == "stop" {
                state.set_pomodoro(false, "", 0);
                json!({ "ok": true, "message": "已停止番茄钟" }).to_string()
            } else {
                let mins = args.get("minutes").and_then(|v| v.as_u64()).unwrap_or(25).clamp(1, 180);
                let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("专注").to_string();
                let secs = mins * 60;
                state.set_pomodoro(true, &label, secs);
                let st_bg = state.clone();
                let lbl_bg = label.clone();
                let started_ts = crate::state::now_secs();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(secs)).await;
                    let cur = st_bg.get_pomodoro();
                    let still_same = cur.get("active").and_then(|v| v.as_bool()).unwrap_or(false)
                        && (cur.get("started_at").and_then(|v| v.as_f64()).unwrap_or(0.0) - started_ts).abs() < 5.0;
                    if still_same {
                        st_bg.set_pomodoro(false, "", 0);
                        crate::daily_report::record_pomodoro(mins);
                        let msg = format!("{} {} 分钟番茄钟结束啦，起来休息一下吧。", lbl_bg, mins);
                        st_bg.push_task_flash("timer", "番茄钟完成", true, &msg);
                        let cfg = crate::config::load_config().voice;
                        crate::voice::pipeline::speak_with_stage(&st_bg, &msg, &cfg).await;
                    }
                });
                json!({ "ok": true, "minutes": mins, "label": label }).to_string()
            }
        }
        "xiaoju_timer" => {
            let secs = args.get("seconds").and_then(|v| v.as_u64()).unwrap_or(60).clamp(5, 86400);
            let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("时间到了").to_string();
            let st_bg = state.clone();
            let lbl_bg = label.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_secs(secs)).await;
                let msg = format!("提醒时间到啦：{}", lbl_bg);
                st_bg.push_task_flash("timer", "定时提醒", true, &msg);
                let cfg = crate::config::load_config().voice;
                crate::voice::pipeline::speak_with_stage(&st_bg, &msg, &cfg).await;
            });
            json!({ "ok": true, "seconds": secs, "label": label }).to_string()
        }
        "xiaoju_mac_control" => {
            let action = args.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let val = args.get("value").and_then(|v| v.as_u64()).unwrap_or(50).min(100);
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            run_mac_control(action, val, text).await
        }
        "xiaoju_web_search" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            run_web_search(query).await
        }
        "xiaoju_play_song" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let is_album = args.get("album").and_then(|v| v.as_bool()).unwrap_or(false);
            let pref = crate::config::load_config().preferred_music_player;
            crate::music_adapter::play_music_query(&pref, query, is_album).await.to_string()
        }
        "xiaoju_favorite_music" => {
            crate::music_adapter::favorite_current_track(state).await.to_string()
        }
        "xiaoju_set_theme" => {
            let color = args.get("color").and_then(|v| v.as_str()).unwrap_or("#29e3ff");
            let norm = state.set_theme_color(color);
            let mut cfg = crate::config::load_config();
            cfg.theme_color = norm.clone();
            let _ = crate::config::save_config(&cfg);
            json!({ "ok": true, "color": norm }).to_string()
        }
        "xiaoju_respond_approval" => {
            let decision = args.get("decision").and_then(|v| v.as_str()).unwrap_or("deny");
            let pending_id = state.current_approval().map(|p| (p.id, p.tool));
            if let Some((id, tool)) = pending_id {
                state.decide_approval(&id, decision);
                json!({ "ok": true, "decision": decision, "tool": tool }).to_string()
            } else {
                json!({ "ok": false, "error": "当前没有待审批的权限弹窗" }).to_string()
            }
        }
        "xiaoju_look_at_camera" => {
            let question = args.get("question").and_then(|v| v.as_str()).unwrap_or("描述画面里的内容");
            let req_id = format!("cam_{}", crate::state::now_secs() as u64);
            let notified = state.camera_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            state.request_camera_frame(&req_id, question);
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(8);
            let img_b64 = loop {
                if let Ok(mut guard) = state.inner.write() {
                    if let Some(img) = guard.camera_snapshot_b64.take() {
                        break Some(img);
                    }
                }
                if tokio::time::timeout_at(deadline, notified.as_mut()).await.is_err() {
                    break None;
                }
                notified.set(state.camera_notify.notified());
                notified.as_mut().enable();
            };
            let Some(b64) = img_b64.filter(|s| !s.trim().is_empty()) else {
                return json!({ "ok": false, "error": "未收到手机摄像头回传画面（请确认手机 App 已在线配对）" }).to_string();
            };
            let cfg = crate::config::load_config().llm;
            match describe_camera_image(&cfg, &b64, question).await {
                Ok(desc) => json!({ "ok": true, "description": desc }).to_string(),
                Err(e) => json!({ "ok": false, "error": e }).to_string(),
            }
        }
        "xiaoju_look_screen" => {
            let question = args.get("question").and_then(|v| v.as_str()).unwrap_or("简要说明当前电脑屏幕上的重点内容");
            match capture_desktop_screen_b64().await {
                Ok(b64) => {
                    let cfg = crate::config::load_config().llm;
                    match describe_camera_image(&cfg, &b64, question).await {
                        Ok(desc) => json!({ "ok": true, "description": desc }).to_string(),
                        Err(e) => json!({ "ok": false, "error": e }).to_string(),
                    }
                }
                Err(e) => json!({ "ok": false, "error": e }).to_string(),
            }
        }
        _ => json!({ "error": format!("未知内置工具: {}", name) }).to_string(),
    }
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

/// On-demand single-frame desktop screenshot (resized JPEG -> base64, zero background recording, temp file deleted immediately).
pub async fn capture_desktop_screen_b64() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        use tokio::process::Command;
        let ts = (crate::state::now_secs() * 1000.0) as u64;
        let path = std::env::temp_dir().join(format!("xiaoju_screen_{}_{}.jpg", std::process::id(), ts));
        let path_str = path.to_string_lossy().to_string();
        let status = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-m", "-t", "jpg", &path_str])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| format!("无法调用截屏命令: {}", e))?;
        if !status.status.success() || !path.exists() {
            let _ = std::fs::remove_file(&path);
            return Err("截屏失败，请在 macOS 系统设置 -> 隐私与安全性 -> 录屏与系统音频录制 中授权 XiaoJu Desk".into());
        }
        // Shrink Retina screenshot to max 1280px & JPEG quality 72 for fast vision inference
        let _ = Command::new("/usr/bin/sips")
            .args(["-Z", "1280", "--setProperty", "formatOptions", "72", &path_str])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
        let bytes = std::fs::read(&path).map_err(|e| format!("读取截屏失败: {}", e));
        let _ = std::fs::remove_file(&path);
        let bytes = bytes?;
        if bytes.is_empty() {
            return Err("截屏结果为空，请检查 macOS 录屏权限".into());
        }
        return Ok(encode_base64(&bytes));
    }
    #[cfg(target_os = "windows")]
    {
        let bytes = tokio::task::spawn_blocking(|| {
            crate::win_native::capture_primary_screen_jpeg(1280)
        })
        .await
        .map_err(|e| format!("截屏任务异常: {}", e))??;
        return Ok(encode_base64(&bytes));
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Err("当前系统暂不支持按需看屏".into())
    }
}

async fn describe_camera_image(
    cfg: &LlmConfig,
    image_b64: &str,
    question: &str,
) -> Result<String, String> {
    if !is_llm_configured(cfg) {
        return Err("大模型未配置".into());
    }
    let data_url = if image_b64.starts_with("data:image/") {
        image_b64.to_string()
    } else {
        format!("data:image/jpeg;base64,{}", image_b64.trim())
    };
    let payload = json!({
        "model": cfg.model,
        "messages": [{
            "role": "user",
            "content": [
                { "type": "text", "text": format!("请用1-2句简短自然的中文回答用户问题：{}", question) },
                { "type": "image_url", "image_url": { "url": data_url } }
            ]
        }],
        "max_tokens": 180
    })
    .to_string();
    let body = post_chat_raw(cfg, &payload).await?;
    parse_chat_response(&body)
}

fn mcp_tools_cache() -> &'static tokio::sync::RwLock<
    std::collections::HashMap<String, (std::time::Instant, Vec<Value>)>,
> {
    static CACHE: std::sync::OnceLock<
        tokio::sync::RwLock<std::collections::HashMap<String, (std::time::Instant, Vec<Value>)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| tokio::sync::RwLock::new(std::collections::HashMap::new()))
}

fn mcp_server_cache_key(s: &xiaoju_core::McpServerEntry) -> String {
    serde_json::to_string(&(
        &s.name,
        &s.transport,
        &s.command,
        &s.args,
        &s.url,
        &s.headers,
    ))
    .unwrap_or_else(|_| s.name.clone())
}

async fn get_cached_server_tools(server: &xiaoju_core::McpServerEntry) -> Vec<Value> {
    const TTL_SECS: u64 = 300;
    let key = mcp_server_cache_key(server);
    {
        let cache = mcp_tools_cache().read().await;
        if let Some((ts, tools)) = cache.get(&key) {
            if ts.elapsed().as_secs() < TTL_SECS {
                return tools.clone();
            }
        }
    }
    let tools = match crate::mcp_client::list_server_tools(server).await {
        Ok(res) => res
            .get("tools")
            .and_then(|t| t.as_array())
            .cloned()
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    if !tools.is_empty() {
        let mut cache = mcp_tools_cache().write().await;
        cache.insert(key, (std::time::Instant::now(), tools.clone()));
    }
    tools
}

/// Multi-round OpenAI-compatible ReAct loop with built-in tools + top-K recalled MCP tools.
fn build_live_agent_context(state: &AppState) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(active) = state.get_active_dispatch() {
        parts.push(format!(
            "当前正在后台运行任务：agent={}，指令「{}」，最新进度「{}」。",
            active.agent, active.prompt, active.progress
        ));
    }
    if let Some(last) = state.get_last_task() {
        let tail: String = last.raw_tail.chars().take(900).collect();
        parts.push(format!(
            "最近一次已完成的后台任务：agent={}，状态={}，原指令「{}」，摘要「{}」，详细输出节选：\n{}",
            last.agent,
            if last.ok { "成功" } else { "异常" },
            last.prompt,
            last.summary,
            tail
        ));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("\n\n【本机最新 Agent 状态】\n{}", parts.join("\n"))
    }
}

/// Detect when the model returns a stalling "let me check / I'll go look" promise
/// without actually calling any tool, so the ReAct loop can intercept and force tool execution.
fn looks_like_empty_promise(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > 55 {
        return false;
    }
    // If the text already reports concrete numbers/percentages or asks for clarification, do not intercept.
    if t.contains('？') || t.contains('?') || t.contains('%') {
        return false;
    }
    let promise_markers = [
        "我帮你查",
        "我给你查",
        "我来查",
        "我去查",
        "我去找",
        "我帮你找",
        "我给你找",
        "我去看看",
        "我帮你看",
        "马上帮你",
        "立刻帮你",
        "稍等一下",
        "请稍等",
        "正在帮你查",
        "正在为你查",
        "这就去查",
        "这就去找",
        "我先查一下",
        "我先找一下",
    ];
    promise_markers.iter().any(|m| t.contains(m))
}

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

    let mut mcp_tool_index: std::collections::HashMap<String, (xiaoju_core::McpServerEntry, String, Option<Value>)> =
        std::collections::HashMap::new();

    let enabled_servers: Vec<xiaoju_core::McpServerEntry> = app_cfg
        .mcp_servers
        .into_iter()
        .filter(|s| s.enabled)
        .collect();
    if !enabled_servers.is_empty() {
        let futs = enabled_servers.iter().map(|s| async move {
            let tools = get_cached_server_tools(s).await;
            (s.clone(), tools)
        });
        let fetched = futures_util::future::join_all(futs).await;
        let mut mcp_schemas = Vec::new();
        for (server, arr) in fetched {
            let safe_srv: String = server
                .name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
                .take(20)
                .collect();
            let safe_srv = if safe_srv.trim_matches('_').is_empty() { "srv".to_string() } else { safe_srv };
            for tool in arr {
                let raw_name = tool.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if raw_name.is_empty() {
                    continue;
                }
                let safe_raw: String = raw_name
                    .chars()
                    .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
                    .collect();
                let base_name: String = format!("mcp__{}__{}", safe_srv, safe_raw)
                    .chars()
                    .take(60)
                    .collect();
                let mut qualified = base_name.clone();
                let mut suffix = 2u32;
                while mcp_tool_index.contains_key(&qualified) {
                    qualified = format!("{}_{}", &base_name[..base_name.len().min(56)], suffix);
                    suffix += 1;
                }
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
        all_tools.extend(select_top_tools(user_prompt, &mcp_schemas, 64));
    }

    let mem_ctx = crate::memory::prompt_context();
    let live_agent_ctx = build_live_agent_context(state);
    let sys = format!(
        "你是小橘桌面助手。需要控制音乐/点歌、开启番茄钟或倒计时、调节系统音量/打开应用/剪贴板、联网搜索实时信息、查询状态、记住/回忆用户偏好、派发编程任务或调用外部 MCP 工具时，必须在当前回合直接调用工具并拿到结果后再开口，严禁只口头回复“我帮你查/我去找找”而把球踢回给用户。控制智能家居/外部 MCP 设备前若不确定完整精确设备名，必须先调用 GetLiveContext 或列表工具获取完整名称再操作；派发编程任务前如果用户指令不完整、没说清具体要做什么，先反问确认，不要把空泛的半句话派发给 Agent；只有工具明确返回成功时才能回复已完成，若工具返回失败或未匹配到设备必须如实告知或重试，严禁假装已经执行成功。最终回复必须是 1 到 2 句自然口语中文（禁止 Markdown、代码块和表格）。{}{}",
        mem_ctx, live_agent_ctx
    );
    let mut messages = vec![json!({ "role": "system", "content": sys })];
    for (role, content) in state.recent_voice_history() {
        messages.push(json!({ "role": role, "content": content }));
    }
    messages.push(json!({ "role": "user", "content": user_prompt }));

    let rounds = max_rounds.clamp(1, 5);
    let mut called_any_tool = false;
    let mut retried_empty_promise = false;
    let mut force_tool_next = false;
    for round in 0..rounds {
        let tool_choice = if force_tool_next { "required" } else { "auto" };
        force_tool_next = false;
        let payload = json!({
            "model": cfg.model,
            "messages": messages,
            "tools": all_tools,
            "tool_choice": tool_choice,
            "temperature": 0.3,
            "max_tokens": 512
        })
        .to_string();

        let body = match post_chat_raw(cfg, &payload).await {
            Ok(b) => b,
            Err(_) if tool_choice == "required" => {
                // Fallback to "auto" for providers that don't support tool_choice="required"
                let fallback_payload = json!({
                    "model": cfg.model,
                    "messages": messages,
                    "tools": all_tools,
                    "tool_choice": "auto",
                    "temperature": 0.3,
                    "max_tokens": 512
                })
                .to_string();
                post_chat_raw(cfg, &fallback_payload).await?
            }
            Err(e) => return Err(e),
        };
        match parse_chat_turn(&body)? {
            ChatTurn::FinalText(text) => {
                if !called_any_tool
                    && !retried_empty_promise
                    && round + 1 < rounds
                    && looks_like_empty_promise(&text)
                {
                    retried_empty_promise = true;
                    force_tool_next = true;
                    messages.push(json!({ "role": "assistant", "content": text }));
                    messages.push(json!({
                        "role": "user",
                        "content": "不要只口头答应，请立刻调用相应工具执行或查询，拿到真实结果后再回答。"
                    }));
                    continue;
                }
                state.push_voice_turn(user_prompt, &text);
                return Ok(text);
            }
            ChatTurn::ToolCalls {
                assistant_message,
                calls,
            } => {
                called_any_tool = true;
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

    #[test]
    fn test_empty_promise_detection_and_live_context() {
        assert!(looks_like_empty_promise("好的，我帮你查一下。"));
        assert!(looks_like_empty_promise("稍等一下，我去找找之前的记录。"));
        assert!(!looks_like_empty_promise("本机磁盘还剩 16 GB，使用率 93%。"));
        assert!(!looks_like_empty_promise("需要我重新让它帮你查一遍吗？"));

        let st = AppState::new(8089, "127.0.0.1".into());
        st.set_last_task(xiaoju_core::LastAgentTask {
            agent: "agy".into(),
            app: "antigravity".into(),
            workdir: "/tmp".into(),
            session_id: String::new(),
            prompt: "检查磁盘空间".into(),
            summary: "主磁盘剩余 16 GB".into(),
            raw_tail: "主磁盘剩余 16 GB，使用率 93%".into(),
            ok: true,
            finished_at: 100.0,
        });
        let ctx = build_live_agent_context(&st);
        assert!(ctx.contains("主磁盘剩余 16 GB"));
        assert!(ctx.contains("检查磁盘空间"));
    }
}
