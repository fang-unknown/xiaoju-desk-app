use serde_json::{json, Value};
use std::time::Duration;
use xiaoju_core::{ApprovalRequest, DashboardCard, FollowupHint};

use crate::state::{now_secs, AppState};

// Several agents can ask during the same millisecond. Keep IDs distinct so
// one caller cannot replace another caller's card or consume its decision.
pub(crate) fn approval_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    format!("{prefix}-{}-{}", (now_secs() * 1000.0) as u64, SEQ.fetch_add(1, Ordering::Relaxed))
}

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
                    "version": env!("CARGO_PKG_VERSION")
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
                        "description": "在手机 OLED 副屏弹出实体「拒绝 / 放行」确认弹窗或自定义多选项方案拍板卡片，等待主人点击或语音拍板结果",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "summary": { "type": "string", "description": "需要主人拍板的操作摘要或问题" },
                                "tool": { "type": "string", "description": "工具名或标题，如 Bash / Deploy / 方案选择" },
                                "app": { "type": "string", "description": "来源应用名" },
                                "options": {
                                    "type": "array",
                                    "items": { "type": "string" },
                                    "description": "可选：2-4 个自定义方案选项（如 [\"方案A：保守重构\", \"方案B：彻底重写\"]）；留空则为标准拒绝/放行"
                                },
                                "risk": {
                                    "type": "string",
                                    "enum": ["low", "medium", "high"],
                                    "description": "可选风险等级（不传则自动根据命令内容分级）"
                                },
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
                    },
                    {
                        "name": "xiaoju_look_screen",
                        "description": "按需截取当前电脑主屏幕单帧压缩 JPEG（不持续录屏、用完即删），返回 base64 供外部 Agent 查看 UI 布局、弹窗或报错信息",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "question": { "type": "string", "description": "想查看屏幕的内容说明" }
                            }
                        }
                    },
                    {
                        "name": "xiaoju_show_card",
                        "description": "把 OLED 副屏当可编程仪表盘：展示一张纯黑悬浮信息/进度/告警卡片（如 CI 构建进度、部署状态、测试结果），支持轻点关闭或自动消失",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string", "description": "卡片标题（简短，如 Deploy v0.2 / 单元测试）" },
                                "body": { "type": "string", "description": "卡片正文或状态详情（1-2 行）" },
                                "level": {
                                    "type": "string",
                                    "enum": ["info", "success", "warn", "error"],
                                    "description": "视觉色阶，默认 info"
                                },
                                "progress": { "type": "integer", "description": "可选 0-100 进度条百分比" },
                                "ttl_sec": { "type": "number", "description": "自动消失秒数（默认 30，范围 5-300）" },
                                "app": { "type": "string", "description": "来源应用名，如 ci / claude / codex" }
                            },
                            "required": ["title"]
                        }
                    },
                    {
                        "name": "xiaoju_clear_card",
                        "description": "主动关闭当前 OLED 副屏上的可编程仪表盘卡片",
                        "inputSchema": {
                            "type": "object",
                            "properties": {}
                        }
                    },
                    {
                        "name": "xiaoju_start_pomodoro",
                        "description": "在 OLED 副屏开启或停止机械表盘番茄钟专注计时",
                        "inputSchema": {
                            "type": "object",
                            "properties": {
                                "minutes": { "type": "integer", "description": "专注分钟数（默认 25，范围 1-180）" },
                                "label": { "type": "string", "description": "专注标签，如 深度编码 / 阅读" },
                                "stop": { "type": "boolean", "description": "true 表示停止当前番茄钟" }
                            }
                        }
                    },
                    {
                        "name": "xiaoju_get_daily_report",
                        "description": "获取今日纯本地 AI 打工战报（各 Agent 活跃时长、工具调用、审批统计、番茄钟与近 7 日趋势）",
                        "inputSchema": {
                            "type": "object",
                            "properties": {}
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
            let risk = args
                .get("risk")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let options: Vec<String> = args
                .get("options")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.trim().to_string()))
                        .filter(|s| !s.is_empty())
                        .take(4)
                        .collect()
                })
                .unwrap_or_default();
            let timeout_sec = args
                .get("timeout_sec")
                .and_then(|v| v.as_u64())
                .unwrap_or(60)
                .clamp(5, 90);
            let ap_id = approval_id("mcp");
            state.push_approval(ApprovalRequest {
                id: ap_id.clone(),
                app: app.into(),
                tool: tool.into(),
                summary: summary.into(),
                ts: now_secs(),
                options,
                risk,
                queue_len: 0,
            });
            match state.wait_for_approval(&ap_id, Duration::from_secs(timeout_sec)).await {
                Some(dec) => json!({ "status": "decided", "decision": dec.decision }).to_string(),
                None => json!({ "status": "timeout", "decision": "deny" }).to_string(),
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
                let notified = state.camera_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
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
                if tokio::time::timeout_at(deadline, notified).await.is_err() {
                    return json!({
                        "status": "timeout",
                        "error": "未收到手机原生相机抓帧（请确认手机 App 已合体并授予相机权限）"
                    })
                    .to_string();
                }
            }
        }
        "xiaoju_look_screen" => {
            let question = args.get("question").and_then(|v| v.as_str()).unwrap_or("查看当前电脑屏幕");
            match crate::llm::capture_desktop_screen_b64().await {
                Ok(img) => json!({
                    "status": "ok",
                    "question": question,
                    "mime": "image/jpeg",
                    "bytes_len": img.len(),
                    "image_b64": img
                })
                .to_string(),
                Err(e) => json!({
                    "status": "error",
                    "error": e
                })
                .to_string(),
            }
        }
        "xiaoju_show_card" => {
            let title = args.get("title").and_then(|v| v.as_str()).unwrap_or("仪表盘通知");
            let body = args.get("body").and_then(|v| v.as_str()).unwrap_or("");
            let level = match args.get("level").and_then(|v| v.as_str()).unwrap_or("info") {
                "success" | "warn" | "error" => args.get("level").and_then(|v| v.as_str()).unwrap_or("info"),
                _ => "info",
            };
            let progress = args
                .get("progress")
                .and_then(|v| v.as_u64())
                .map(|p| p.min(100) as u8);
            let ttl = args
                .get("ttl_sec")
                .and_then(|v| v.as_f64())
                .unwrap_or(30.0)
                .clamp(5.0, 300.0);
            let app = args.get("app").and_then(|v| v.as_str()).unwrap_or("mcp");
            let card = DashboardCard {
                id: format!("card-{}", (now_secs() * 1000.0) as u64),
                title: title.chars().take(48).collect(),
                body: body.chars().take(160).collect(),
                level: level.into(),
                progress,
                app: app.into(),
                ts: now_secs(),
                ttl,
            };
            state.set_dashboard_card(Some(card));
            format!("已在副屏展示卡片：{}", title)
        }
        "xiaoju_clear_card" => {
            state.set_dashboard_card(None);
            "已清除副屏仪表盘卡片".into()
        }
        "xiaoju_start_pomodoro" => {
            let stop = args.get("stop").and_then(|v| v.as_bool()).unwrap_or(false);
            if stop {
                state.set_pomodoro(false, "", 0);
                "已停止番茄钟".into()
            } else {
                let mins = args
                    .get("minutes")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(25)
                    .clamp(1, 180);
                let label = args.get("label").and_then(|v| v.as_str()).unwrap_or("专注");
                state.set_pomodoro(true, label, mins * 60);
                let st_bg = state.clone();
                let dur_sec = mins * 60;
                let lbl = label.to_string();
                let started_at = state
                    .get_pomodoro()
                    .get("started_at")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(0.0);
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(dur_sec)).await;
                    let cur = st_bg.get_pomodoro();
                    let cur_active = cur.get("active").and_then(|x| x.as_bool()).unwrap_or(false);
                    let cur_start = cur.get("started_at").and_then(|x| x.as_f64()).unwrap_or(-1.0);
                    if cur_active && (cur_start - started_at).abs() < 0.5 {
                        st_bg.set_pomodoro(false, "", 0);
                        crate::daily_report::record_pomodoro(mins);
                        st_bg.broadcast(
                            "pomodoro",
                            json!({ "active": false, "completed": true, "label": lbl }),
                        );
                    }
                });
                format!("已开启 {} 分钟番茄钟（{}）", mins, label)
            }
        }
        "xiaoju_get_daily_report" => crate::daily_report::get_report_json().to_string(),
        _ => format!("未知工具: {}", name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn timed_out_and_cancelled_approvals_release_only_their_cards() {
        let st = AppState::new(8088, "127.0.0.1".into());
        let first = approval_id("mcp");
        let second = approval_id("mcp");
        assert_ne!(first, second);
        for id in [&first, &second] {
            st.push_approval(ApprovalRequest { id: id.clone(), ..Default::default() });
        }
        let mut events = st.events_tx.subscribe();
        assert!(st.wait_for_approval(&first, Duration::ZERO).await.is_none());
        let next: Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(next["type"], "approval");
        assert_eq!(next["data"]["id"], second);
        assert_eq!(next["data"]["queue_len"], 1);
        assert!(!st.decide_approval(&first, "allow"));
        assert_eq!(st.current_approval().unwrap().id, second);

        {
            let wait = st.wait_for_approval(&second, Duration::from_secs(60));
            tokio::pin!(wait);
            assert!(futures_util::poll!(wait).is_pending());
        }
        let clear: Value = serde_json::from_str(&events.try_recv().unwrap()).unwrap();
        assert_eq!(clear, json!({"type":"approval","data":null}));
        assert!(st.current_approval().is_none());
        assert!(!st.decide_approval(&second, "allow"));
        assert!(st.inner.read().unwrap().approval_decisions.is_empty());
    }

    #[tokio::test]
    async fn expired_and_duplicate_decisions_are_ignored() {
        let st = AppState::new(8088, "127.0.0.1".into());
        st.push_approval(ApprovalRequest {
            id: "expired".into(),
            ts: now_secs() - 96.0,
            ..Default::default()
        });
        assert!(!st.decide_approval("expired", "allow"));
        st.inner.write().unwrap().approval_decisions.insert(
            "done".into(),
            xiaoju_core::ApprovalDecision { decision: "deny".into(), ..Default::default() },
        );
        assert!(!st.decide_approval("done", "allow"));
        let result = st.wait_for_approval("done", Duration::ZERO).await.unwrap();
        assert_eq!(result.decision, "deny");
    }

    #[tokio::test]
    async fn test_mcp_server_initialize_list_and_call() {
        let st = AppState::new(8088, "127.0.0.1".into());
        let init = handle_mcp_rpc(&st, json!({"jsonrpc":"2.0","id":1,"method":"initialize"})).await;
        assert_eq!(init["result"]["serverInfo"]["name"], "xiaoju-desk");
        assert_eq!(init["result"]["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));

        let list = handle_mcp_rpc(&st, json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).await;
        let tools = list["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 10);
        assert!(tools.iter().any(|t| t["name"] == "xiaoju_look_screen"));

        let card_call = handle_mcp_rpc(
            &st,
            json!({
                "jsonrpc":"2.0",
                "id":4,
                "method":"tools/call",
                "params": {
                    "name": "xiaoju_show_card",
                    "arguments": { "title": "Build", "body": "Passing", "level": "success", "progress": 80 }
                }
            }),
        )
        .await;
        assert!(card_call["result"]["content"][0]["text"].as_str().unwrap().contains("Build"));
        assert_eq!(st.get_dashboard_card().unwrap().progress, Some(80));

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
