use serde_json::{json, Value};
use std::time::Duration;
use xiaoju_core::{ApprovalRequest, FollowupHint};

use crate::state::{now_secs, AppState};

/// Handle JSON-RPC 2.0 MCP Server requests (`POST /mcp`) exposing XiaoJu Desk's
/// native hardware tools to external coding agents (Claude Code / Codex / Cursor / Antigravity).
pub async fn handle_mcp_rpc(state: &AppState, req: Value) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");

    match method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "xiaoju-desk",
                    "version": "0.1.0"
                }
            }
        }),
        "notifications/initialized" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": [
                    {
                        "name": "xiaoju_speak",
                        "description": "在桌面 OLED 副屏展示汇报提示并触发语音/追问胶囊通知主人",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "text": { "type": "string", "description": "要汇报给主人的简短口语中文" },
                                "app": { "type": "string", "description": "来源应用名，如 claude / codex / cursor" }
                            },
                            "required": ["text"]
                        }
                    },
                    {
                        "name": "xiaoju_ask_approval",
                        "description": "在手机 OLED 副屏弹出实体「拒绝 / 放行」确认弹窗并等待主人点击结果",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "summary": { "type": "string", "description": "需要主人拍板的操作摘要" },
                                "tool": { "type": "string", "description": "工具名，如 Bash / Deploy" },
                                "app": { "type": "string", "description": "来源应用名" },
                                "timeout_sec": { "type": "integer", "description": "等待超时秒数（默认 60）" }
                            },
                            "required": ["summary"]
                        }
                    },
                    {
                        "name": "xiaoju_set_status",
                        "description": "点亮或熄灭手机 OLED VR 镜片上的 AI 应用图标",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "app": { "type": "string", "description": "应用键名：claude / codex / gemini / antigravity / cursor / doubao" },
                                "active": { "type": "boolean", "description": "true 点亮，false 熄灭" },
                                "ttl": { "type": "number", "description": "自动过期秒数（默认 180）" }
                            },
                            "required": ["app", "active"]
                        }
                    },
                    {
                        "name": "xiaoju_dispatch_agent",
                        "description": "派发后台编程任务或基于最近一次任务继续原会话追问",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "agent": { "type": "string", "description": "claude / codex / antigravity" },
                                "prompt": { "type": "string", "description": "任务指令" },
                                "followup": { "type": "boolean", "description": "是否续接最近一次任务会话" }
                            },
                            "required": ["prompt"]
                        }
                    },
                    {
                        "name": "xiaoju_look_camera",
                        "description": "调用已配对手机原生摄像头抓拍当前画面（免证书），返回 base64 JPEG 供外部 Agent 识物或查看报错屏幕",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "question": { "type": "string", "description": "想看的内容描述" },
                                "timeout_sec": { "type": "integer", "description": "等待超时秒数（默认 15）" }
                            },
                            "required": ["question"]
                        }
                    }
                ]
            }
        }),
        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or_else(|| json!({}));
            let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let res_text = execute_mcp_tool(state, tool_name, &args).await;
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": res_text }]
                }
            })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {}", method) }
        }),
    }
}

async fn execute_mcp_tool(state: &AppState, name: &str, args: &Value) -> String {
    match name {
        "xiaoju_speak" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let app = args.get("app").and_then(|v| v.as_str()).unwrap_or("agent");
            state.set_followup_hint(FollowupHint {
                active: true,
                app: app.into(),
                summary: text.chars().take(52).collect(),
                ts: now_secs(),
            });
            format!("已推送到副屏汇报：{}", text)
        }
        "xiaoju_set_status" => {
            let app = args.get("app").and_then(|v| v.as_str()).unwrap_or("");
            let active = args.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
            let ttl = args.get("ttl").and_then(|v| v.as_f64()).unwrap_or(180.0);
            state.set_app_busy(app, active, ttl);
            format!("已更新 {} VR 状态为 {}", app, if active { "忙碌" } else { "空闲" })
        }
        "xiaoju_ask_approval" => {
            let summary = args.get("summary").and_then(|v| v.as_str()).unwrap_or("确认操作");
            let tool = args.get("tool").and_then(|v| v.as_str()).unwrap_or("MCP");
            let app = args.get("app").and_then(|v| v.as_str()).unwrap_or("claude");
            let timeout_sec = args
                .get("timeout_sec")
                .and_then(|v| v.as_u64())
                .unwrap_or(60)
                .clamp(5, 90);
            let ap_id = format!("mcp-{}", (now_secs() * 1000.0) as u64);
            state.push_approval(ApprovalRequest {
                id: ap_id.clone(),
                app: app.into(),
                tool: tool.into(),
                summary: summary.into(),
                ts: now_secs(),
            });
            let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_sec);
            loop {
                if let Ok(guard) = state.inner.read() {
                    if let Some(dec) = guard.approval_decisions.get(&ap_id) {
                        return json!({ "status": "decided", "decision": dec.decision }).to_string();
                    }
                }
                if tokio::time::timeout_at(deadline, state.approval_notify.notified())
                    .await
                    .is_err()
                {
                    return json!({ "status": "timeout", "decision": "deny" }).to_string();
                }
            }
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
        "xiaoju_look_camera" => {
            let question = args.get("question").and_then(|v| v.as_str()).unwrap_or("查看当前画面");
            let timeout_sec = args
                .get("timeout_sec")
                .and_then(|v| v.as_u64())
                .unwrap_or(15)
                .clamp(3, 30);
            let req_id = format!("cam-{}", (now_secs() * 1000.0) as u64);
            state.request_camera_frame(&req_id, question);
            let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_sec);
            loop {
                if let Ok(mut guard) = state.inner.write() {
                    if let Some(img) = guard.camera_snapshot_b64.take() {
                        return json!({
                            "status": "ok",
                            "question": question,
                            "mime": "image/jpeg",
                            "bytes_len": img.len(),
                            "image_b64": img
                        })
                        .to_string();
                    }
                }
                if tokio::time::timeout_at(deadline, state.camera_notify.notified())
                    .await
                    .is_err()
                {
                    return json!({
                        "status": "timeout",
                        "error": "未收到手机原生相机抓帧（请确认手机 App 已合体并授予相机权限）"
                    })
                    .to_string();
                }
            }
        }
        _ => format!("未知工具: {}", name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_mcp_server_initialize_list_and_call() {
        let st = AppState::new(8088, "127.0.0.1".into());
        let init = handle_mcp_rpc(&st, json!({"jsonrpc":"2.0","id":1,"method":"initialize"})).await;
        assert_eq!(init["result"]["serverInfo"]["name"], "xiaoju-desk");

        let list = handle_mcp_rpc(&st, json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).await;
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 5);

        let call = handle_mcp_rpc(
            &st,
            json!({
                "jsonrpc":"2.0",
                "id":3,
                "method":"tools/call",
                "params": {
                    "name": "xiaoju_set_status",
                    "arguments": { "app": "codex", "active": true, "ttl": 60 }
                }
            }),
        )
        .await;
        assert!(call["result"]["content"][0]["text"].as_str().unwrap().contains("codex"));
        assert!(st.active_busy_state().apps.contains(&"codex".to_string()));
    }
}
