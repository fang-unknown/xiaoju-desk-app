#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write;
use std::net::TcpStream;

fn send_local_post(path: &str, body: &str) -> bool {
    let mut stream = match TcpStream::connect("127.0.0.1:8088") {
        Ok(s) => s,
        Err(_) => return false,
    };
    let req = format!(
        "POST {} HTTP/1.1\r\nHost: 127.0.0.1:8088\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        path,
        body.len(),
        body
    );
    stream.write_all(req.as_bytes()).is_ok()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("emit") {
        let app = args.get(2).map(|s| s.as_str()).unwrap_or("");
        let active = args.get(3).map(|s| s.as_str()).unwrap_or("busy") == "busy";
        let payload = serde_json::json!({ "app": app, "active": active, "ttl": 180 }).to_string();
        let _ = send_local_post("/api/agent_busy", &payload);
        return;
    }
    xiaoju_desk_app_lib::run();
}
