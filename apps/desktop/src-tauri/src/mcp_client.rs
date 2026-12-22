use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use xiaoju_core::McpServerEntry;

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

async fn post_jsonrpc_http(url: &str, rpc: &Value) -> Result<Value, String> {
    let target = normalize_http_url(url);
    let body = rpc.to_string();

    let mut cmd = Command::new("/usr/bin/curl");
    cmd.args([
        "-sS",
        "--max-time",
        "20",
        "-X",
        "POST",
        &target,
        "-H",
        "Content-Type: application/json",
        "--data-binary",
        "@-",
    ])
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
    serde_json::from_str(&text).map_err(|e| format!("MCP 响应 JSON 解析失败: {}", e))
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
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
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
            Err(_) => break Err("等待 MCP 响应超时".to_string()),
        }
    };

    let _ = child.kill().await;
    result
}

pub async fn list_server_tools(entry: &McpServerEntry) -> Result<Value, String> {
    let rpc = build_tools_list_rpc();
    let resp = if entry.transport == "http" {
        let url = entry.url.as_deref().ok_or("http MCP Server 缺少 url")?;
        post_jsonrpc_http(url, &rpc).await?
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
        post_jsonrpc_http(url, &rpc).await?
    } else {
        send_jsonrpc_stdio(entry, &rpc).await?
    };
    if let Some(err) = resp.get("error") {
        return Err(format!("MCP tools/call 报错: {}", err));
    }
    Ok(resp.get("result").cloned().unwrap_or(Value::Null))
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
}
