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

async fn post_jsonrpc_http(
    url: &str,
    headers: &std::collections::HashMap<String, String>,
    rpc: &Value,
) -> Result<Value, String> {
    let target = normalize_http_url(url);
    let body = rpc.to_string();

    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-sS",
        "--max-time",
        "20",
        "-X",
        "POST",
        &target,
        "-H",
        "Content-Type: application/json",
        "-H",
        "Accept: application/json, text/event-stream",
    ]);
    for (k, v) in headers {
        let key = k.trim();
        if !key.is_empty() && !key.contains('\n') && !v.contains('\n') {
            cmd.args(["-H", &format!("{}: {}", key, v)]);
        }
    }
    cmd.args(["--data-binary", "@-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("启动 curl 失败: {}", e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(body.as_bytes())
            .await
            .map_err(|e| format!("写入 MCP 请求失败: {}", e))?;
    }

    let out = tokio::time::timeout(Duration::from_secs(25), child.wait_with_output())
        .await
        .map_err(|_| "MCP HTTP 请求超时".to_string())?
        .map_err(|e| format!("MCP HTTP 执行失败: {}", e))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("MCP HTTP 失败: {}", err));
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if let Ok(val) = serde_json::from_str::<Value>(&text) {
        return Ok(val);
    }
    // Fallback for Streamable HTTP servers that respond with SSE `data: {...}`
    if let Some(last_data) = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("data:"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "[DONE]")
        .last()
    {
        if let Ok(val) = serde_json::from_str::<Value>(last_data) {
            return Ok(val);
        }
    }
    Err(format!(
        "MCP 响应 JSON 解析失败: {}",
        text.chars().take(180).collect::<String>()
    ))
}

async fn send_jsonrpc_stdio(entry: &McpServerEntry, request: &Value) -> Result<Value, String> {
    let cmd_name = entry
        .command
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or("stdio MCP Server 缺少 command")?;

    let mut child = Command::new(cmd_name)
        .args(&entry.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("启动 MCP 子进程失败 ({}): {}", cmd_name, e))?;

    let mut stdin = child.stdin.take().ok_or("无法获取 MCP 子进程 stdin")?;
    let stdout = child.stdout.take().ok_or("无法获取 MCP 子进程 stdout")?;
    let mut lines = BufReader::new(stdout).lines();

    let init_line = format!("{}\n", build_initialize_rpc());
    stdin
        .write_all(init_line.as_bytes())
        .await
        .map_err(|e| format!("发送 initialize 失败: {}", e))?;
    stdin.flush().await.ok();

    let _ = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
        .await
        .map_err(|_| "等待 MCP initialize 响应超时".to_string())?;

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
        });

        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_sec.clamp(5, 90));
        let allowed = loop {
            if let Ok(guard) = state.inner.read() {
                if let Some(dec) = guard.approval_decisions.get(&ap_id) {
                    break dec.decision == "allow";
                }
            }
            if tokio::time::timeout_at(deadline, state.approval_notify.notified())
                .await
                .is_err()
            {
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
