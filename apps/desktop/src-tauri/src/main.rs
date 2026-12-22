#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

fn http_request(method: &str, path: &str, body: Option<&str>, timeout_sec: u64) -> Option<String> {
    let mut stream = TcpStream::connect("127.0.0.1:8088").ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(timeout_sec)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));

    let req = match body {
        Some(b) => format!(
            "{} {} HTTP/1.1\r\nHost: 127.0.0.1:8088\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            method,
            path,
            b.len(),
            b
        ),
        None => format!(
            "{} {} HTTP/1.1\r\nHost: 127.0.0.1:8088\r\nConnection: close\r\n\r\n",
            method, path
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("emit") => {
            let app = args.get(2).map(|s| s.as_str()).unwrap_or("");
            let active = args.get(3).map(|s| s.as_str()).unwrap_or("busy") == "busy";
            post_busy(app, active);
            return;
        }
        Some("hook") => {
            match args.get(2).map(|s| s.as_str()) {
                Some("claude-pre") => post_busy("claude", true),
                Some("claude-stop") => post_busy("claude", false),
                Some("claude-permission") => handle_claude_permission(),
                Some("agy-pre") => post_busy("antigravity", true),
                Some("agy-stop") => post_busy("antigravity", false),
                Some("codex-done") => post_busy("codex", false),
                _ => {}
            }
            return;
        }
        _ => {}
    }
    xiaoju_desk_app_lib::run();
}
