use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn configured_port() -> u16 {
    let port = dirs::home_dir()
        .and_then(|h| std::fs::read_to_string(h.join(".xiaoju-desk").join("config.json")).ok())
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("server_port").and_then(|p| p.as_u64()))
        .and_then(|p| u16::try_from(p).ok())
        .unwrap_or(xiaoju_core::default_server_port());
    if port >= 1024 {
        port
    } else {
        xiaoju_core::default_server_port()
    }
}

fn http_request(method: &str, path: &str, body: Option<&str>, timeout_sec: u64) -> Option<String> {
    let port = configured_port();
    let addr = format!("127.0.0.1:{}", port);
    let mut stream = TcpStream::connect(&addr).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(timeout_sec)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    // Use HTTP/1.0 so Axum/Hyper never emits Transfer-Encoding: chunked framing
    let req = match body {
        Some(b) => format!(
            "{} {} HTTP/1.0\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            method,
            path,
            addr,
            b.len(),
            b
        ),
        None => format!(
            "{} {} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n",
            method, path, addr
        ),
    };
    stream.write_all(req.as_bytes()).ok()?;

    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    resp.split_once("\r\n\r\n").map(|(_, b)| b.trim().to_string())
}

fn post_busy(app: &str, active: bool) {
    let payload = json!({ "app": app, "active": active, "ttl": 180 }).to_string();
    let _ = http_request("POST", "/api/agent_busy", Some(&payload), 2);
}

fn handle_claude_permission() {
    let mut stdin_buf = String::new();
    let _ = std::io::stdin().read_to_string(&mut stdin_buf);
    let parsed: Value = serde_json::from_str(&stdin_buf).unwrap_or_else(|_| json!({}));

    let tool = parsed
        .get("tool_name")
        .and_then(|v| v.as_str())
        .unwrap_or("Tool")
        .to_string();

    let summary = parsed
        .pointer("/tool_input/command")
        .or_else(|| parsed.pointer("/tool_input/file_path"))
        .or_else(|| parsed.pointer("/tool_input/path"))
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(120).collect::<String>())
        .unwrap_or_else(|| tool.clone());

    let req_body = json!({
        "app": "claude",
        "tool": tool,
        "summary": summary
    })
    .to_string();

    let Some(resp_text) = http_request("POST", "/api/approval/request", Some(&req_body), 3) else {
        println!("{{}}");
        return;
    };
    let req_json: Value = serde_json::from_str(&resp_text).unwrap_or_else(|_| json!({}));
    let Some(id) = req_json.get("id").and_then(|v| v.as_str()) else {
        println!("{{}}");
        return;
    };

    let wait_path = format!("/api/approval/wait?id={}&wait=60", id);
    let Some(wait_text) = http_request("GET", &wait_path, None, 65) else {
        println!("{{}}");
        return;
    };
    let wait_json: Value = serde_json::from_str(&wait_text).unwrap_or_else(|_| json!({}));
    let decision = wait_json
        .get("decision")
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if decision == "allow" || decision == "deny" {
        let out = json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": {
                    "behavior": decision
                }
            }
        });
        println!("{}", out);
    } else {
        println!("{{}}");
    }
}

/// Returns `true` if the CLI handled an `emit` or `hook` subcommand.
pub fn run_if_cli_subcommand(args: &[String]) -> bool {
    match args.get(1).map(|s| s.as_str()) {
        Some("emit") => {
            let app = args.get(2).map(|s| s.as_str()).unwrap_or("");
            let active = args.get(3).map(|s| s.as_str()).unwrap_or("busy") == "busy";
            post_busy(app, active);
            true
        }
        Some("hook") => {
            match args.get(2).map(|s| s.as_str()) {
                Some("claude-pre") => post_busy("claude", true),
                Some("claude-stop") => post_busy("claude", false),
                Some("claude-notify") => post_busy("claude", false),
                Some("claude-permission") => handle_claude_permission(),
                Some("agy-pre") => post_busy("antigravity", true),
                Some("agy-stop") => post_busy("antigravity", false),
                Some("codex-done") => post_busy("codex", false),
                _ => {}
            }
            true
        }
        _ => false,
    }
}
