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
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let mut cmd = Command::new(curl_bin);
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
        match action {
            "volume_up" => {
                let _ = Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", "$w = New-Object -ComObject WScript.Shell; 1..4 | ForEach-Object { $w.SendKeys([char]175) }"])
                    .output()
                    .await;
                json!({ "ok": true, "action": "volume_up" }).to_string()
            }
            "volume_down" => {
                let _ = Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", "$w = New-Object -ComObject WScript.Shell; 1..4 | ForEach-Object { $w.SendKeys([char]174) }"])
                    .output()
                    .await;
                json!({ "ok": true, "action": "volume_down" }).to_string()
            }
            "mute" | "unmute" => {
                let _ = Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", "(New-Object -ComObject WScript.Shell).SendKeys([char]173)"])
                    .output()
                    .await;
                json!({ "ok": true, "action": action }).to_string()
            }
            "lock_screen" => {
                let _ = Command::new("rundll32.exe")
                    .arg("user32.dll,LockWorkStation")
                    .output()
                    .await;
                json!({ "ok": true, "action": "lock_screen" }).to_string()
            }
            "open_app" => {
                let app = text.trim();
                if app.is_empty() {
                    return json!({ "ok": false, "error": "缺少应用名称" }).to_string();
                }
                let ok = Command::new("cmd")
                    .args(["/C", "start", "", app])
                    .output()
                    .await
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                json!({ "ok": ok, "app": app }).to_string()
            }
            "read_clipboard" => {
                let content = Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", "Get-Clipboard"])
                    .output()
                    .await
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).chars().take(600).collect::<String>())
                    .unwrap_or_default();
                json!({ "ok": true, "clipboard": content }).to_string()
            }
            "write_clipboard" => {
                let safe = text.replace('\'', "''");
                let _ = Command::new("powershell")
                    .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &format!("Set-Clipboard -Value '{}'", safe)])
                    .output()
                    .await;
                json!({ "ok": true }).to_string()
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

async fn run_web_search(query: &str) -> String {
    let q = query.trim();
    if q.is_empty() {
        return json!({ "ok": false, "error": "搜索关键词为空" }).to_string();
    }
    let url = format!("https://cn.bing.com/search?format=rss&q={}", url_encode_query(q));
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let out = Command::new(curl_bin)
        .args(["-fsSL", "--max-time", "8", "-A", "Mozilla/5.0", &url])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await;

    let Ok(out) = out else {
        return json!({ "ok": false, "error": "联网搜索请求失败" }).to_string();
    };
    if !out.status.success() {
        return json!({ "ok": false, "error": "搜索引擎暂不可用" }).to_string();
    }
    let xml = String::from_utf8_lossy(&out.stdout);
    let mut results = Vec::new();
    for item in xml.split("<item>").skip(1).take(5) {
        let title = extract_xml_tag(item, "title");
        let desc = extract_xml_tag(item, "description");
        if !title.is_empty() {
            results.push(json!({ "title": title, "snippet": desc }));
        }
    }
    json!({ "ok": true, "query": q, "results": results }).to_string()
}

async fn run_play_song(query: &str) -> String {
    let q = query.trim();
    if q.is_empty() {
        return json!({ "ok": false, "error": "请告诉我歌名或歌手" }).to_string();
    }
    #[cfg(target_os = "macos")]
    {
        // Try playing matching track directly in Apple Music library first
        let safe_q = q.replace('"', "").replace('\\', "");
        let script = format!(
            "tell application \"Music\"\n\
               set foundTracks to (every track of library playlist 1 whose name contains \"{q}\" or artist contains \"{q}\")\n\
               if (count of foundTracks) > 0 then\n\
                 play (item 1 of foundTracks)\n\
                 return name of (item 1 of foundTracks)\n\
               else\n\
                 return \"\"\n\
               end if\n\
             end tell",
            q = safe_q
        );
        if let Ok(out) = Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .output()
            .await
        {
            let matched = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.status.success() && !matched.is_empty() {
                return json!({ "ok": true, "source": "Apple Music", "track": matched }).to_string();
            }
        }
        // Fallback: open YouTube Music / NetEase search in default browser or app
        let search_url = format!("https://music.youtube.com/search?q={}", url_encode_query(q));
        let _ = Command::new("/usr/bin/open").arg(&search_url).output().await;
        json!({ "ok": true, "source": "YouTube Music", "query": q, "message": "已为你打开搜索页" }).to_string()
    }
    #[cfg(target_os = "windows")]
    {
        let search_url = format!("https://music.youtube.com/search?q={}", url_encode_query(q));
        let _ = Command::new("cmd")
            .args(["/C", "start", "", &search_url])
            .output()
            .await;
        json!({ "ok": true, "source": "YouTube Music", "query": q, "message": "已为你打开搜索页" }).to_string()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        json!({ "ok": false, "query": q }).to_string()
    }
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
                        let msg = format!("{} {} 分钟番茄钟结束啦，起来休息一下吧。", lbl_bg, mins);
                        st_bg.push_task_flash("antigravity", "番茄钟完成", true, &msg);
                        let cfg = crate::config::load_config().voice;
                        let voice = if cfg.tts_voice.trim().is_empty() || !cfg.tts_voice.contains('-') {
                            "zh-CN-XiaoxiaoNeural".to_string()
                        } else {
                            cfg.tts_voice.trim().to_string()
                        };
                        let _ = crate::voice::edge_tts::speak_edge_tts(&msg, &voice).await;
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
                st_bg.push_task_flash("antigravity", "定时提醒", true, &msg);
                let cfg = crate::config::load_config().voice;
                let voice = if cfg.tts_voice.trim().is_empty() || !cfg.tts_voice.contains('-') {
                    "zh-CN-XiaoxiaoNeural".to_string()
                } else {
                    cfg.tts_voice.trim().to_string()
                };
                let _ = crate::voice::edge_tts::speak_edge_tts(&msg, &voice).await;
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
            let pending_id = state
                .inner
                .read()
                .ok()
                .and_then(|g| g.pending_approval.as_ref().map(|p| (p.id.clone(), p.tool.clone())));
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
            state.request_camera_frame(&req_id, question);
            let waited = tokio::time::timeout(
                std::time::Duration::from_secs(8),
                state.camera_notify.notified(),
            )
            .await;
            let img_b64 = if waited.is_ok() {
                state.inner.read().ok().and_then(|g| g.camera_snapshot_b64.clone())
            } else {
                None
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
        _ => json!({ "error": format!("未知内置工具: {}", name) }).to_string(),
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
        all_tools.extend(select_top_tools(user_prompt, &mcp_schemas, 24));
    }

    let mem_ctx = crate::memory::prompt_context();
    let sys = format!(
        "你是小橘桌面助手。需要控制音乐/点歌、开启番茄钟或倒计时、调节系统音量/打开应用/剪贴板、联网搜索实时信息、查询状态、记住/回忆用户偏好、派发编程任务或调用外部 MCP 工具时直接使用工具。控制智能家居/外部 MCP 设备前若不确定完整设备名，先调用 GetLiveContext 或列表工具获取精确名称再操作。最终回复必须是 1 到 2 句自然口语中文（禁止 Markdown、代码块和表格）。{}",
        mem_ctx
    );
    let mut messages = vec![
        json!({ "role": "system", "content": sys }),
        json!({ "role": "user", "content": user_prompt }),
    ];

    let rounds = max_rounds.clamp(1, 5);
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
