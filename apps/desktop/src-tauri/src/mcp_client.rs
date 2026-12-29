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
            "clientInfo": { "name": "xiaoju-desk", "version": env!("CARGO_PKG_VERSION") }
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

fn validate_reply(request: &Value, reply: &Value) -> Result<(), String> {
    if let Some(err) = reply.get("error") {
        let method = request["method"].as_str().unwrap_or("RPC");
        return Err(format!("MCP {} 报错: {}", method, err));
    }
    // Notifications may be acknowledged with an empty HTTP 202.
    if let Some(id) = request.get("id") {
        if reply.get("id") != Some(id) {
            return Err("MCP 响应编号不匹配".into());
        }
        if !reply["result"].is_object() {
            return Err("MCP 未返回有效结果".into());
        }
    }
    Ok(())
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
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            .find(|v| rpc.get("id").is_none() || v.get("id") == rpc.get("id"))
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
    let init_rpc = build_initialize_rpc();
    let (init, session_id) = post_jsonrpc_http_once(url, headers, None, &init_rpc).await?;
    validate_reply(&init_rpc, &init)?;
    // Session IDs are optional. The initialization notification is mandatory.
    let notif = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let (ack, _) = post_jsonrpc_http_once(url, headers, session_id.as_deref(), &notif).await?;
    validate_reply(&notif, &ack)?;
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

    let init_rpc = build_initialize_rpc();
    let init_line = format!("{}\n", init_rpc);
    stdin
        .write_all(init_line.as_bytes())
        .await
        .map_err(|e| format!("发送 initialize 失败: {}", e))?;
    stdin.flush().await.ok();

    match tokio::time::timeout(Duration::from_secs(10), lines.next_line()).await {
        Ok(Ok(Some(line))) => {
            let reply = serde_json::from_str(&line)
                .map_err(|_| "MCP 子进程 initialize 响应无效".to_string())?;
            validate_reply(&init_rpc, &reply)?;
        }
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
        .map_err(|e| format!("发送 initialized 通知失败: {}", e))?;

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

fn require_enabled(entry: &McpServerEntry) -> Result<(), String> {
    if !entry.enabled {
        return Err(format!("MCP 服务 {} 已停用", entry.name));
    }
    Ok(())
}

pub async fn list_server_tools(entry: &McpServerEntry) -> Result<Value, String> {
    require_enabled(entry)?;
    let rpc = build_tools_list_rpc();
    let resp = if entry.transport == "http" {
        let url = entry.url.as_deref().ok_or("http MCP Server 缺少 url")?;
        post_jsonrpc_http(url, &entry.headers, &rpc).await?
    } else {
        send_jsonrpc_stdio(entry, &rpc).await?
    };
    validate_reply(&rpc, &resp)?;
    Ok(resp["result"].clone())
}

pub async fn call_server_tool(
    entry: &McpServerEntry,
    tool_name: &str,
    arguments: Value,
) -> Result<Value, String> {
    require_enabled(entry)?;
    let rpc = build_tools_call_rpc(tool_name, arguments);
    let resp = if entry.transport == "http" {
        let url = entry.url.as_deref().ok_or("http MCP Server 缺少 url")?;
        post_jsonrpc_http(url, &entry.headers, &rpc).await?
    } else {
        send_jsonrpc_stdio(entry, &rpc).await?
    };
    validate_reply(&rpc, &resp)?;
    Ok(resp["result"].clone())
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
    require_enabled(entry)?;
    if is_write_operation(tool_name, annotations) {
        let ap_id = crate::mcp::approval_id("mcpw");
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

        let allowed = state
            .wait_for_approval(&ap_id, Duration::from_secs(timeout_sec.clamp(5, 90)))
            .await
            .is_some_and(|dec| dec.decision == "allow");
        if !allowed {
            return Err("主人已在 OLED 副屏拒绝或审批超时，已取消写操作".into());
        }
    }

    // The model's cached entry may have been disabled or removed while awaiting approval.
    let cfg = crate::config::load_config();
    if !cfg.mcp_servers.iter().any(|current| {
        current.enabled && current.name == entry.name && current.transport == entry.transport
            && current.command == entry.command && current.args == entry.args
            && current.url == entry.url && current.headers == entry.headers
    }) {
        return Err("MCP 服务已停用或配置发生变化，请重新发起请求".into());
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
    fn initialization_rejects_errors_and_unrelated_replies() {
        let init = build_initialize_rpc();
        assert!(validate_reply(&init, &json!({"id": 1, "error": {"code": -1}})).is_err());
        assert!(validate_reply(&init, &json!({"id": 2, "result": {}})).is_err());
        assert!(validate_reply(&init, &json!({"id": 1, "result": null})).is_err());
        assert!(validate_reply(&init, &json!({"id": 1, "result": {}})).is_ok());
    }

    #[tokio::test]
    async fn disabled_servers_do_not_start_transport_or_request_approval() {
        let state = AppState::new(8088, "127.0.0.1".into());
        for transport in ["http", "stdio"] {
            let entry: McpServerEntry = serde_json::from_value(json!({
                "name": "disabled", "transport": transport, "args": [], "enabled": false
            })).unwrap();
            assert!(list_server_tools(&entry).await.unwrap_err().contains("已停用"));
            assert!(call_server_tool(&entry, "read", json!({})).await.unwrap_err().contains("已停用"));
            let result = call_server_tool_with_approval(
                &state, &entry, "delete_note", json!({}), None, 5,
            ).await;
            assert!(result.unwrap_err().contains("已停用"));
            assert!(state.current_approval().is_none());
        }
    }

    #[tokio::test]
    async fn http_handshake_notifies_even_without_session_id() {
        use axum::{http::StatusCode, response::IntoResponse, routing::post, Json, Router};
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Router::new().route("/", post(move |Json(req): Json<Value>| {
            let tx = tx.clone();
            async move {
                tx.send(req.clone()).unwrap();
                if req["method"] == "notifications/initialized" {
                    return StatusCode::ACCEPTED.into_response();
                }
                Json(json!({"jsonrpc":"2.0", "id":req["id"], "result":{}})).into_response()
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        for rpc in [build_tools_list_rpc(), build_tools_call_rpc("read", json!({}))] {
            post_jsonrpc_http(&url, &Default::default(), &rpc).await.unwrap();
            let init = rx.try_recv().unwrap();
            assert_eq!(init["method"], "initialize");
            assert_eq!(init["params"]["clientInfo"]["version"], env!("CARGO_PKG_VERSION"));
            assert_eq!(rx.try_recv().unwrap(), json!({
                "jsonrpc": "2.0", "method": "notifications/initialized"
            }));
            assert_eq!(rx.try_recv().unwrap(), rpc);
        }
        server.abort();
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
