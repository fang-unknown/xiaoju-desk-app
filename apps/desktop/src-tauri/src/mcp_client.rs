use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use xiaoju_core::{ApprovalRequest, McpServerEntry};

use crate::state::{now_secs, AppState};

pub fn build_initialize_rpc() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "xiaoju-desk", "version": "0.1.0" }
        }
    })
}

pub fn build_tools_list_rpc() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    })
}

pub fn build_tools_call_rpc(tool_name: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": arguments
        }
    })
}

/// Determine whether an MCP tool performs a mutating / high-risk write operation
/// that should trigger an OLED physical confirmation popup before execution.
pub fn is_write_operation(tool_name: &str, annotations: Option<&Value>) -> bool {
    if let Some(ann) = annotations {
        if let Some(ro) = ann.get("readOnlyHint").and_then(|v| v.as_bool()) {
            return !ro;
        }
        if ann.get("destructiveHint").and_then(|v| v.as_bool()) == Some(true) {
            return true;
        }
    }
    let lower = tool_name.to_lowercase();
    let write_markers = [
        "delete", "remove", "drop", "write", "update", "create", "send", "post", "push", "exec",
        "run", "set_", "toggle", "turn_", "kill", "modify", "edit",
    ];
    write_markers.iter().any(|m| lower.contains(m))
}

pub fn normalize_http_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        trimmed.to_string()
    } else if trimmed.starts_with("127.0.0.1")
        || trimmed.starts_with("localhost")
        || trimmed.starts_with("192.168.")
        || trimmed.starts_with("10.")
    {
        format!("{}://{}", "http", trimmed)
    } else {
        format!("{}://{}", "https", trimmed)
    }
}

async fn post_jsonrpc_http_once(
    url: &str,
    headers: &std::collections::HashMap<String, String>,
    session_id: Option<&str>,
    rpc: &Value,
) -> Result<(Value, Option<String>), String> {
    let target = normalize_http_url(url);
    let body = rpc.to_string();

    let mut rb = crate::http_client::client()
        .post(&target)
        .timeout(Duration::from_secs(20))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::ACCEPT, "application/json, text/event-stream")
        .body(body);

    if let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) {
        rb = rb.header("Mcp-Session-Id", sid.trim());
    }

    for (k, v) in headers {
        let key = k.trim();
        let val = v.trim();
        if !key.is_empty()
            && !key.contains('\n')
            && !key.contains('\r')
            && !val.contains('\n')
            && !val.contains('\r')
        {
            rb = rb.header(key, val);
        }
    }

    let resp = rb
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "MCP HTTP 请求超时".to_string()
            } else {
                format!("MCP HTTP 失败: {}", e)
            }
        })?;
    let status = resp.status();
    let resp_session = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let text = resp
        .text()
        .await
        .map_err(|e| format!("读取 MCP 响应失败: {}", e))?;

    let parsed = serde_json::from_str::<Value>(&text).ok().or_else(|| {
        // Fallback for Streamable HTTP servers that respond with SSE `data: {...}`
        text.lines()
            .filter_map(|l| l.trim().strip_prefix("data:"))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && *s != "[DONE]")
            .last()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
    });

    if !status.is_success() {
        if let Some(val) = parsed {
            if val.get("error").is_some() {
                return Ok((val, resp_session));
            }
        }
        let snippet: String = text.trim().chars().take(180).collect();
        return Err(if snippet.is_empty() {
            format!("MCP HTTP 失败: {}", status)
        } else {
            format!("MCP HTTP {} : {}", status, snippet)
        });
    }

    if let Some(val) = parsed {
        return Ok((val, resp_session));
    }
    if text.trim().is_empty() {
        return Ok((Value::Null, resp_session));
    }
    Err(format!(
        "MCP 响应 JSON 解析失败: {}",
        text.chars().take(180).collect::<String>()
    ))
}

async fn post_jsonrpc_http(
    url: &str,
    headers: &std::collections::HashMap<String, String>,
    rpc: &Value,
) -> Result<Value, String> {
    let mut session_id: Option<String> = None;
    if let Ok((_, sid)) = post_jsonrpc_http_once(url, headers, None, &build_initialize_rpc()).await {
        session_id = sid;
        if session_id.is_some() {
            let notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
            let _ = post_jsonrpc_http_once(url, headers, session_id.as_deref(), &notif).await;
        }
    }
    let (val, _) = post_jsonrpc_http_once(url, headers, session_id.as_deref(), rpc).await?;
    Ok(val)
}

async fn send_jsonrpc_stdio(entry: &McpServerEntry, request: &Value) -> Result<Value, String> {
    let cmd_name = entry
        .command
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or("stdio MCP Server 缺少 command")?;

    let spawn_stdio = |prog: &str, args: &[String]| {
        let mut cmd = Command::new(prog);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(0x08000000);
        }
        cmd.spawn()
    };

    let mut child = match spawn_stdio(cmd_name, &entry.args) {
        Ok(c) => c,
        Err(e) => {
            #[cfg(target_os = "windows")]
            if e.kind() == std::io::ErrorKind::NotFound {
                let mut cmd_args = Vec::with_capacity(entry.args.len() + 2);
                cmd_args.push("/C".to_string());
                cmd_args.push(cmd_name.to_string());
                cmd_args.extend(entry.args.iter().cloned());
                spawn_stdio("cmd", &cmd_args)
                    .map_err(|e2| format!("启动 MCP 子进程失败 ({}): {}", cmd_name, e2))?
            } else {
                return Err(format!("启动 MCP 子进程失败 ({}): {}", cmd_name, e));
            }
            #[cfg(not(target_os = "windows"))]
            {
                return Err(format!("启动 MCP 子进程失败 ({}): {}", cmd_name, e));
            }
        }
    };

    let mut stdin = child.stdin.take().ok_or("无法获取 MCP 子进程 stdin")?;
    let stdout = child.stdout.take().ok_or("无法获取 MCP 子进程 stdout")?;
    let mut lines = BufReader::new(stdout).lines();

    let init_line = format!("{}\n", build_initialize_rpc());
    stdin
        .write_all(init_line.as_bytes())
        .await
        .map_err(|e| format!("发送 initialize 失败: {}", e))?;
    stdin.flush().await.ok();

    match tokio::time::timeout(Duration::from_secs(10), lines.next_line()).await {
        Ok(Ok(Some(_))) => {}
        Ok(Ok(None)) => {
            let _ = child.kill().await;
            return Err("MCP 子进程在 initialize 阶段提前退出".to_string());
        }
        Ok(Err(e)) => {
            let _ = child.kill().await;
            return Err(format!("读取 MCP initialize 响应失败: {}", e));
        }
        Err(_) => {
            let _ = child.kill().await;
            return Err("等待 MCP initialize 响应超时".to_string());
        }
    }

    let notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    stdin
        .write_all(format!("{}\n", notif).as_bytes())
        .await
        .ok();

    stdin
        .write_all(format!("{}\n", request).as_bytes())
        .await
        .map_err(|e| format!("发送 MCP 请求失败: {}", e))?;
    stdin.flush().await.ok();

    let target_id = request.get("id").and_then(|v| v.as_i64());
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let result = loop {
        match tokio::time::timeout_at(deadline, lines.next_line()).await {
            Ok(Ok(Some(line))) => {
                if let Ok(val) = serde_json::from_str::<Value>(&line) {
                    if target_id.is_none() || val.get("id").and_then(|v| v.as_i64()) == target_id {
                        break Ok(val);
                    }
                }
            }
            Ok(Ok(None)) => break Err("MCP 子进程提前退出".to_string()),
            Ok(Err(e)) => break Err(format!("读取 MCP stdout 失败: {}", e)),
            Err(_) => break Err("等待 MCP 响应超时（10s 熔断）".to_string()),
        }
    };

    let _ = child.kill().await;
    result
}

pub async fn list_server_tools(entry: &McpServerEntry) -> Result<Value, String> {
    let rpc = build_tools_list_rpc();
    let resp = if entry.transport == "http" {
        let url = entry.url.as_deref().ok_or("http MCP Server 缺少 url")?;
        post_jsonrpc_http(url, &entry.headers, &rpc).await?
    } else {
        send_jsonrpc_stdio(entry, &rpc).await?
    };
    if let Some(err) = resp.get("error") {
        return Err(format!("MCP tools/list 报错: {}", err));
    }
    Ok(resp.get("result").cloned().unwrap_or_else(|| json!({ "tools": [] })))
}

pub async fn call_server_tool(
    entry: &McpServerEntry,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, String> {
    let rpc = build_tools_call_rpc(tool_name, arguments);
    let resp = if entry.transport == "http" {
        let url = entry.url.as_deref().ok_or("http MCP Server 缺少 url")?;
        post_jsonrpc_http(url, &entry.headers, &rpc).await?
    } else {
        send_jsonrpc_stdio(entry, &rpc).await?
    };
    if let Some(err) = resp.get("error") {
        return Err(format!("MCP tools/call 报错: {}", err));
    }
    Ok(resp.get("result").cloned().unwrap_or(Value::Null))
}

/// Calls an external MCP tool, automatically requesting OLED confirmation for write operations.
pub async fn call_server_tool_with_approval(
    state: &AppState,
    entry: &McpServerEntry,
    tool_name: &str,
    arguments: Value,
    annotations: Option<&Value>,
    timeout_sec: u64,
) -> Result<Value, String> {
    if is_write_operation(tool_name, annotations) {
        let ap_id = format!("mcpw-{}", (now_secs() * 1000.0) as u64);
        let summary = format!("{} → {} ({})", entry.name, tool_name, arguments);
        state.push_approval(ApprovalRequest {
            id: ap_id.clone(),
            app: "mcp".into(),
            tool: tool_name.into(),
            summary: summary.chars().take(120).collect(),
            ts: now_secs(),
            options: Vec::new(),
            risk: String::new(),
            queue_len: 0,
        });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_sec.clamp(5, 90));
        let allowed = loop {
            let notified = state.approval_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Ok(guard) = state.inner.read() {
                if let Some(dec) = guard.approval_decisions.get(&ap_id) {
                    break dec.decision == "allow";
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                break false;
            }
        };
        if !allowed {
            return Err("主人已在 OLED 副屏拒绝或审批超时，已取消写操作".into());
        }
    }

    call_server_tool(entry, tool_name, arguments).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mcp_client_rpc_builders_and_url_norm() {
        let list = build_tools_list_rpc();
        assert_eq!(list["method"], "tools/list");
        let call = build_tools_call_rpc("read_note", json!({"path": "a.md"}));
        assert_eq!(call["method"], "tools/call");
        assert_eq!(call["params"]["name"], "read_note");

        assert!(normalize_http_url("192.168.2.20:8123/mcp").starts_with("http://"));
        assert!(normalize_http_url("mcp.example.com/rpc").starts_with("https://"));
    }

    #[test]
    fn test_write_operation_classification() {
        assert!(is_write_operation("delete_note", None));
        assert!(is_write_operation("send_message", None));
        assert!(!is_write_operation("read_note", None));
        assert!(!is_write_operation("delete_note", Some(&json!({"readOnlyHint": true}))));
        assert!(is_write_operation("custom_op", Some(&json!({"readOnlyHint": false}))));
    }
}
