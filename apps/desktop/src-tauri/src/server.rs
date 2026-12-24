use axum::{
    extract::{Path, Query, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures_util::stream::{self, Stream};
use rust_embed::RustEmbed;
use serde::Deserialize;
use std::convert::Infallible;
use std::time::Duration;
use xiaoju_core::{ApprovalRequest, FollowupHint, LiveBeat, MusicState, PetEvent};

use crate::state::{now_secs, AppState};

#[derive(RustEmbed)]
#[folder = "../../oled-display"]
struct OledAssets;

fn static_resp(path: &str, content_type: &'static str) -> Response {
    match OledAssets::get(path) {
        Some(f) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, "no-store, no-cache, must-revalidate"),
            ],
            f.data.into_owned(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn index_html() -> Response {
    static_resp("index.html", "text/html; charset=utf-8")
}
async fn bridge_js() -> Response {
    static_resp("bridge.js", "application/javascript; charset=utf-8")
}
async fn standalone_js() -> Response {
    static_resp("standalone.js", "application/javascript; charset=utf-8")
}
async fn manifest_json() -> Response {
    static_resp("manifest.json", "application/manifest+json; charset=utf-8")
}
async fn sw_js() -> Response {
    static_resp("sw.js", "application/javascript; charset=utf-8")
}
async fn icon_192() -> Response {
    static_resp("icon-192.png", "image/png")
}
async fn icon_512() -> Response {
    static_resp("icon-512.png", "image/png")
}

async fn app_icon(Path(name): Path<String>) -> Response {
    let key = name.split('.').next().unwrap_or("").trim().to_lowercase();
    let asset_path = format!("assets/app_icons/{}.png", key);
    static_resp(&asset_path, "image/png")
}

async fn get_data(State(st): State<AppState>) -> Json<serde_json::Value> {
    let mut snap = st.get_sys_snapshot();
    snap["pomodoro"] = st.get_pomodoro();
    snap["theme_color"] = serde_json::Value::String(st.get_theme_color());
    snap["sensing"] = serde_json::to_value(st.get_sensing()).unwrap_or_default();
    Json(snap)
}

#[derive(Deserialize)]
struct ThemePayload {
    color: String,
    persist: Option<bool>,
}

async fn post_theme_color(
    State(st): State<AppState>,
    Json(body): Json<ThemePayload>,
) -> Json<serde_json::Value> {
    let color = st.set_theme_color(&body.color);
    if body.persist.unwrap_or(true) {
        let mut cfg = crate::config::load_config();
        cfg.theme_color = color.clone();
        let _ = crate::config::save_config(&cfg);
    }
    Json(serde_json::json!({ "ok": true, "color": color }))
}

async fn get_presence(State(st): State<AppState>) -> Json<serde_json::Value> {
    let busy = st.active_busy_state();
    let now = now_secs();
    let (present, idle_sec, sit_sec, seated_min, deep_sleep, screen_locked, hydrate_ts, return_ts, quotas, approval, fh) =
        if let Ok(mut guard) = st.inner.write() {
            if let Some(ref ap) = guard.pending_approval {
                if (now - ap.ts) > 90.0 {
                    guard.pending_approval = None;
                }
            }
            let mut f = guard.followup_hint.clone();
            if f.active && (now - f.ts) > 25.0 {
                f.active = false;
            }
            (
                guard.present,
                guard.idle_sec.round() as u64,
                guard.sit_sec.round() as u64,
                guard.seated_min,
                guard.deep_sleep,
                guard.screen_locked,
                guard.hydrate_ts,
                guard.return_ts,
                guard.ai_quotas.clone(),
                guard.pending_approval.clone(),
                f,
            )
        } else {
            (
                true,
                0,
                0,
                0,
                false,
                false,
                0.0,
                0.0,
                serde_json::json!({}),
                None,
                FollowupHint::default(),
            )
        };

    let logs = st.recent_agent_logs();
    let task_flash = st.get_task_flash();
    Json(serde_json::json!({
        "present": present,
        "idle_sec": idle_sec,
        "sit_sec": sit_sec,
        "seated_min": seated_min,
        "deep_sleep": deep_sleep,
        "screen_locked": screen_locked,
        "hydrate_ts": hydrate_ts,
        "return_ts": return_ts,
        "agent_busy": busy,
        "agent_logs": logs,
        "ai_quotas": quotas,
        "approval": approval,
        "followup_hint": fh,
        "task_flash": task_flash
    }))
}

async fn get_music_state(State(st): State<AppState>) -> Json<MusicState> {
    Json(st.get_music_state())
}

async fn get_music_cover(State(st): State<AppState>) -> Response {
    let bytes = st.get_music_cover();
    if bytes.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let ct = if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else {
        "image/jpeg"
    };
    (StatusCode::OK, [(header::CONTENT_TYPE, ct)], bytes).into_response()
}

#[derive(Deserialize)]
struct MusicCmdPayload {
    action: String,
}

async fn post_music_cmd(Json(body): Json<MusicCmdPayload>) -> Json<serde_json::Value> {
    let ok = crate::media::send_media_command(&body.action);
    Json(serde_json::json!({ "ok": ok, "action": body.action }))
}

#[derive(Deserialize)]
struct SystemVolumePayload {
    volume: Option<u8>,
    delta: Option<i16>,
    muted: Option<bool>,
    #[serde(default)]
    toggle_mute: bool,
}

async fn get_system_volume(State(st): State<AppState>) -> Json<xiaoju_core::SystemVolumeState> {
    Json(st.get_system_volume())
}

async fn get_mic_activity(State(st): State<AppState>) -> Json<xiaoju_core::MicActivityState> {
    Json(st.get_mic_activity())
}

async fn get_foreground_app(State(st): State<AppState>) -> Json<xiaoju_core::ForegroundAppState> {
    Json(st.get_foreground_app())
}

#[derive(Debug, Deserialize)]
struct PomodoroPayload {
    #[serde(default = "default_pomo_action")]
    action: String,
    #[serde(default)]
    minutes: Option<u64>,
    #[serde(default)]
    duration_sec: Option<u64>,
    #[serde(default)]
    label: Option<String>,
}

fn default_pomo_action() -> String {
    "start".into()
}

async fn get_pomodoro(State(st): State<AppState>) -> Json<serde_json::Value> {
    let cur = st.get_pomodoro();
    if cur.get("active").and_then(|v| v.as_bool()).unwrap_or(false) {
        let ends = cur.get("ends_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if ends > 0.0 && ends <= now_secs() {
            st.set_pomodoro(false, "", 0);
            return Json(serde_json::json!({ "active": false }));
        }
    }
    Json(cur)
}

async fn post_pomodoro(
    State(st): State<AppState>,
    Json(body): Json<PomodoroPayload>,
) -> Json<serde_json::Value> {
    let act = body.action.trim().to_lowercase();
    if act == "stop" || act == "cancel" || act == "off" {
        st.set_pomodoro(false, "", 0);
        return Json(st.get_pomodoro());
    }
    let duration_sec = body
        .duration_sec
        .unwrap_or_else(|| body.minutes.unwrap_or(25).clamp(1, 180) * 60)
        .clamp(10, 10800);
    let label = body
        .label
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("专注")
        .to_string();
    st.set_pomodoro(true, &label, duration_sec);
    let started_at = st
        .get_pomodoro()
        .get("started_at")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);

    let st_bg = st.clone();
    let lbl_bg = label.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(duration_sec)).await;
        let cur = st_bg.get_pomodoro();
        let still_same = cur.get("active").and_then(|v| v.as_bool()).unwrap_or(false)
            && (cur.get("started_at").and_then(|v| v.as_f64()).unwrap_or(-1.0) - started_at).abs()
                < 0.5;
        if still_same {
            st_bg.set_pomodoro(false, "", 0);
            st_bg.push_task_flash(
                "pomodoro",
                "番茄钟完成",
                true,
                &format!("{} · 休息一下吧", lbl_bg),
            );
        }
    });

    Json(st.get_pomodoro())
}

async fn get_focus_mode(State(st): State<AppState>) -> Json<xiaoju_core::FocusModeState> {
    Json(st.get_focus_mode())
}

async fn get_power_net(State(st): State<AppState>) -> Json<xiaoju_core::PowerNetState> {
    Json(st.get_power_net())
}

async fn get_peripherals(State(st): State<AppState>) -> Json<Vec<xiaoju_core::PeripheralEvent>> {
    Json(st.get_peripherals())
}

async fn post_system_volume(
    State(st): State<AppState>,
    Json(body): Json<SystemVolumePayload>,
) -> Json<xiaoju_core::SystemVolumeState> {
    let updated = tokio::task::spawn_blocking(move || {
        crate::media::set_system_volume_os(body.volume, body.delta, body.muted, body.toggle_mute)
    })
    .await
    .ok()
    .flatten();
    if let Some((volume, muted)) = updated {
        let sv = xiaoju_core::SystemVolumeState {
            volume,
            muted,
            ts: now_secs(),
        };
        st.set_system_volume(sv.clone(), true);
        return Json(sv);
    }
    Json(st.get_system_volume())
}

async fn get_live_beat(State(st): State<AppState>) -> Json<LiveBeat> {
    Json(st.get_live_beat())
}

async fn post_live_beat(State(st): State<AppState>, Json(body): Json<LiveBeat>) -> &'static str {
    st.set_live_beat(body);
    "ok"
}

#[derive(Deserialize)]
struct BusyPayload {
    active: Option<bool>,
    app: Option<String>,
    apps: Option<Vec<String>>,
    ttl: Option<f64>,
}

async fn post_agent_busy(
    State(st): State<AppState>,
    Json(body): Json<BusyPayload>,
) -> &'static str {
    let ttl = body.ttl.unwrap_or(180.0);
    if let Some(apps) = body.apps {
        st.set_app_busy("", false, ttl);
        for a in apps {
            st.set_app_busy(&a, true, ttl);
        }
    } else {
        let app = body.app.unwrap_or_default();
        let active = body.active.unwrap_or(false);
        st.set_app_busy(&app, active, ttl);
    }
    "ok"
}

async fn post_ai_quotas(
    State(st): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> &'static str {
    if let Ok(mut guard) = st.inner.write() {
        guard.ai_quotas = body;
    }
    "ok"
}

async fn post_followup_hint(
    State(st): State<AppState>,
    Json(body): Json<FollowupHint>,
) -> &'static str {
    st.set_followup_hint(body);
    "ok"
}

async fn post_mcp(
    State(st): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Json<serde_json::Value> {
    Json(crate::mcp::handle_mcp_rpc(&st, body).await)
}

#[derive(Deserialize)]
struct DispatchPayload {
    agent: Option<String>,
    prompt: String,
    workdir: Option<String>,
}

async fn post_dispatch(
    State(st): State<AppState>,
    Json(body): Json<DispatchPayload>,
) -> Json<serde_json::Value> {
    let agent = body.agent.unwrap_or_else(|| "claude".into());
    match crate::dispatch::spawn_agent_dispatch(st, &agent, body.prompt, body.workdir, String::new(), false) {
        Ok(v) => Json(v),
        Err(e) => Json(serde_json::json!({ "error": e })),
    }
}

#[derive(Deserialize)]
struct FollowupPayload {
    prompt: String,
}

async fn post_dispatch_followup(
    State(st): State<AppState>,
    Json(body): Json<FollowupPayload>,
) -> Json<serde_json::Value> {
    match crate::dispatch::followup_last_task(st, body.prompt) {
        Ok(v) => Json(v),
        Err(e) => Json(serde_json::json!({ "error": e })),
    }
}

async fn get_dispatch_last(State(st): State<AppState>) -> Json<serde_json::Value> {
    match st.get_last_task() {
        Some(t) => Json(serde_json::to_value(t).unwrap_or(serde_json::Value::Null)),
        None => Json(serde_json::Value::Null),
    }
}

#[derive(Deserialize)]
struct ApprovalReqPayload {
    id: Option<String>,
    app: Option<String>,
    tool: Option<String>,
    summary: Option<String>,
}

async fn post_approval_request(
    State(st): State<AppState>,
    Json(body): Json<ApprovalReqPayload>,
) -> Json<serde_json::Value> {
    let id = body
        .id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("ap-{}", (now_secs() * 1000.0) as u64));
    st.push_approval(ApprovalRequest {
        id: id.clone(),
        app: body.app.unwrap_or_else(|| "claude".into()),
        tool: body.tool.unwrap_or_else(|| "Bash".into()),
        summary: body.summary.unwrap_or_default(),
        ts: now_secs(),
    });
    Json(serde_json::json!({ "ok": true, "id": id }))
}

#[derive(Deserialize)]
struct ApprovalWaitQuery {
    id: String,
    wait: Option<u64>,
}

async fn get_approval_wait(
    State(st): State<AppState>,
    Query(q): Query<ApprovalWaitQuery>,
) -> Json<serde_json::Value> {
    let wait_sec = q.wait.unwrap_or(60).clamp(1, 90);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_sec);
    loop {
        if let Ok(guard) = st.inner.read() {
            if let Some(dec) = guard.approval_decisions.get(&q.id) {
                return Json(serde_json::to_value(dec).unwrap_or_default());
            }
        }
        let notified = st.approval_notify.notified();
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return Json(serde_json::json!({ "status": "timeout", "decision": "" }));
        }
    }
}

#[derive(Deserialize)]
struct ApprovalDecidePayload {
    id: Option<String>,
    decision: String,
}

async fn post_approval_decide(
    State(st): State<AppState>,
    Json(body): Json<ApprovalDecidePayload>,
) -> Json<serde_json::Value> {
    let target_id = body.id.or_else(|| {
        st.inner
            .read()
            .ok()
            .and_then(|g| g.pending_approval.as_ref().map(|p| p.id.clone()))
    });
    if let Some(id) = target_id {
        st.decide_approval(&id, &body.decision);
        Json(serde_json::json!({ "ok": true, "id": id, "decision": body.decision }))
    } else {
        Json(serde_json::json!({ "ok": false, "error": "no pending approval" }))
    }
}

#[derive(Deserialize)]
struct PetEventPayload {
    event: String,
    count: Option<u32>,
}

async fn post_pet_event(
    State(st): State<AppState>,
    Json(body): Json<PetEventPayload>,
) -> &'static str {
    let ev_name = body.event.clone();
    let count = body.count.unwrap_or(1);
    if let Ok(mut guard) = st.inner.write() {
        guard.latest_pet_event = Some(PetEvent {
            event: body.event,
            count,
            ts: now_secs(),
        });
    }
    st.pet_notify.notify_waiters();
    crate::voice::pet_voice::trigger_pet_voice(ev_name, count);
    "ok"
}

#[derive(Deserialize)]
struct PetNextQuery {
    wait: Option<u64>,
}

async fn get_pet_event_next(
    State(st): State<AppState>,
    Query(q): Query<PetNextQuery>,
) -> Json<Option<PetEvent>> {
    let wait_sec = q.wait.unwrap_or(15).clamp(1, 30);
    if let Ok(mut guard) = st.inner.write() {
        if let Some(ev) = guard.latest_pet_event.take() {
            return Json(Some(ev));
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(wait_sec), st.pet_notify.notified()).await;
    let ev = st
        .inner
        .write()
        .ok()
        .and_then(|mut g| g.latest_pet_event.take());
    Json(ev)
}

async fn get_event_stream(
    State(st): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = st.events_tx.subscribe();
    let stream = stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(msg) => return Some((Ok(Event::default().data(msg)), rx)),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

async fn get_voice_models_api() -> Json<serde_json::Value> {
    Json(serde_json::to_value(crate::voice::model_manager::list_models()).unwrap_or_default())
}

#[derive(Deserialize)]
struct VoiceModelActionPayload {
    model_id: String,
    use_cn_mirror: Option<bool>,
}

async fn post_voice_model_download(
    State(st): State<AppState>,
    Json(body): Json<VoiceModelActionPayload>,
) -> Json<serde_json::Value> {
    let cn = body
        .use_cn_mirror
        .unwrap_or_else(|| crate::config::load_config().voice.use_cn_mirror);
    match crate::voice::model_manager::spawn_download_model(st, body.model_id, cn) {
        Ok(v) => Json(v),
        Err(e) => Json(serde_json::json!({ "error": e })),
    }
}

async fn post_voice_model_delete(
    Json(body): Json<VoiceModelActionPayload>,
) -> Json<serde_json::Value> {
    match crate::voice::model_manager::delete_model(&body.model_id) {
        Ok(msg) => Json(serde_json::json!({ "ok": true, "message": msg })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn get_voice_state_api(State(st): State<AppState>) -> Json<serde_json::Value> {
    Json(serde_json::to_value(st.get_voice_state()).unwrap_or_default())
}

async fn get_oled_voice_state(State(st): State<AppState>) -> Json<serde_json::Value> {
    let vs = st.get_voice_state();
    let (phase, text) = match vs.status.as_str() {
        "listening" => (
            "listening",
            if vs.last_transcript.is_empty() {
                "我在听，请说…".to_string()
            } else {
                vs.last_transcript.clone()
            },
        ),
        "followup_window" => (
            "listening",
            if vs.last_transcript.is_empty() {
                "继续说，我在听…".to_string()
            } else {
                vs.last_transcript.clone()
            },
        ),
        "thinking" => ("thinking", vs.last_transcript.clone()),
        "speaking" => ("speaking", vs.last_reply.clone()),
        _ => ("idle", String::new()),
    };
    let utterance_id = (vs.ts * 1000.0) as u64;
    Json(serde_json::json!({
        "phase": phase,
        "text": text,
        "utterance_id": utterance_id,
        "ts": vs.ts,
    }))
}

#[derive(Deserialize)]
struct VoicePhasePayload {
    status: String,
    text: Option<String>,
    last_reply: Option<String>,
}

async fn post_voice_phase(
    State(st): State<AppState>,
    Json(body): Json<VoicePhasePayload>,
) -> &'static str {
    let mut vs = st.get_voice_state();
    vs.status = body.status;
    if let Some(txt) = body.text {
        vs.last_transcript = txt;
    }
    if let Some(rep) = body.last_reply {
        vs.last_reply = rep;
    }
    vs.models_ready = crate::voice::model_manager::are_core_models_ready();
    vs.ts = now_secs();
    st.set_voice_state(vs);
    "ok"
}

#[derive(Deserialize)]
struct VoiceUtterancePayload {
    text: String,
    speak: Option<bool>,
    sync_speak: Option<bool>,
}

async fn post_voice_utterance(
    State(st): State<AppState>,
    Json(body): Json<VoiceUtterancePayload>,
) -> Json<serde_json::Value> {
    let vs = crate::voice::pipeline::handle_voice_utterance_ex(
        st,
        body.text,
        body.speak.unwrap_or(false),
        body.sync_speak.unwrap_or(false),
    )
    .await;
    Json(serde_json::to_value(vs).unwrap_or_default())
}

#[derive(Deserialize)]
struct LlmChatPayload {
    prompt: String,
    system: Option<String>,
}

async fn post_llm_chat(Json(body): Json<LlmChatPayload>) -> Json<serde_json::Value> {
    let cfg = crate::config::load_config().llm;
    let sys = body
        .system
        .unwrap_or_else(|| "你是小橘桌面助手，用简短自然的中文回复。".into());
    match crate::llm::chat_completion(&cfg, &sys, &body.prompt).await {
        Ok(reply) => Json(serde_json::json!({ "ok": true, "reply": reply })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn post_llm_react(
    State(st): State<AppState>,
    Json(body): Json<LlmChatPayload>,
) -> Json<serde_json::Value> {
    let cfg = crate::config::load_config().llm;
    match crate::llm::chat_react_loop(&st, &cfg, &body.prompt, 4).await {
        Ok(reply) => Json(serde_json::json!({ "ok": true, "reply": reply })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
struct CameraUploadPayload {
    image_b64: String,
}

async fn post_camera_upload(
    State(st): State<AppState>,
    Json(body): Json<CameraUploadPayload>,
) -> Json<serde_json::Value> {
    let len = body.image_b64.len();
    st.submit_camera_frame(body.image_b64);
    Json(serde_json::json!({ "ok": true, "bytes_len": len }))
}

async fn post_audio_chunk(
    State(st): State<AppState>,
    body: axum::body::Bytes,
) -> Json<serde_json::Value> {
    Json(crate::voice::audio_stream::ingest_pcm_chunk(st, &body))
}

#[derive(Deserialize)]
struct McpClientListPayload {
    server_name: String,
}

async fn post_mcp_client_list(Json(body): Json<McpClientListPayload>) -> Json<serde_json::Value> {
    let cfg = crate::config::load_config();
    let Some(entry) = cfg.mcp_servers.iter().find(|e| e.name == body.server_name) else {
        return Json(serde_json::json!({ "ok": false, "error": "未找到该 MCP Server" }));
    };
    match crate::mcp_client::list_server_tools(entry).await {
        Ok(res) => Json(serde_json::json!({ "ok": true, "result": res })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
struct McpClientCallPayload {
    server_name: String,
    tool_name: String,
    arguments: Option<serde_json::Value>,
}

async fn post_mcp_client_call(Json(body): Json<McpClientCallPayload>) -> Json<serde_json::Value> {
    let cfg = crate::config::load_config();
    let Some(entry) = cfg.mcp_servers.iter().find(|e| e.name == body.server_name) else {
        return Json(serde_json::json!({ "ok": false, "error": "未找到该 MCP Server" }));
    };
    let args = body.arguments.unwrap_or_else(|| serde_json::json!({}));
    match crate::mcp_client::call_server_tool(entry, &body.tool_name, args).await {
        Ok(res) => Json(serde_json::json!({ "ok": true, "result": res })),
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

async fn cors_middleware(req: Request, next: Next) -> Response {
    if req.method() == Method::OPTIONS {
        return (
            StatusCode::NO_CONTENT,
            [
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*")),
                (header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, OPTIONS")),
                (header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("Content-Type")),
            ],
        )
            .into_response();
    }
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
    resp
}

pub async fn run_server(state: AppState) {
    let port = state.port;
    let app = Router::new()
        .route("/", get(index_html))
        .route("/bridge.js", get(bridge_js))
        .route("/standalone.js", get(standalone_js))
        .route("/manifest.json", get(manifest_json))
        .route("/sw.js", get(sw_js))
        .route("/icon-192.png", get(icon_192))
        .route("/icon-512.png", get(icon_512))
        .route("/api/app_icon/:name", get(app_icon))
        .route("/assets/app_icons/:name", get(app_icon))
        .route("/api/data", get(get_data))
        .route("/api/status", get(get_data))
        .route("/api/theme", post(post_theme_color))
        .route("/api/presence", get(get_presence))
        .route("/api/stream", get(get_event_stream))
        .route("/api/music_state", get(get_music_state))
        .route("/api/music_cover", get(get_music_cover))
        .route("/api/music_cmd", post(post_music_cmd))
        .route("/api/system_volume", get(get_system_volume).post(post_system_volume))
        .route("/api/mic_activity", get(get_mic_activity))
        .route("/api/foreground_app", get(get_foreground_app))
        .route("/api/focus_mode", get(get_focus_mode))
        .route("/api/power_net", get(get_power_net))
        .route("/api/peripherals", get(get_peripherals))
        .route("/api/pomodoro", get(get_pomodoro).post(post_pomodoro))
        .route("/api/live_beat", get(get_live_beat).post(post_live_beat))
        .route("/api/agent_busy", post(post_agent_busy))
        .route("/api/ai_quotas", post(post_ai_quotas))
        .route("/api/agent_followup_hint", post(post_followup_hint))
        .route("/api/approval/request", post(post_approval_request))
        .route("/api/approval/wait", get(get_approval_wait))
        .route("/api/approval/decide", post(post_approval_decide))
        .route("/api/pet_event", post(post_pet_event))
        .route("/api/pet_event/next", get(get_pet_event_next))
        .route("/mcp", post(post_mcp))
        .route("/api/dispatch", post(post_dispatch))
        .route("/api/dispatch/followup", post(post_dispatch_followup))
        .route("/api/dispatch/last", get(get_dispatch_last))
        .route("/api/voice/models", get(get_voice_models_api))
        .route("/api/voice/models/download", post(post_voice_model_download))
        .route("/api/voice/models/delete", post(post_voice_model_delete))
        .route("/api/voice/state", get(get_voice_state_api))
        .route("/api/voice_state", get(get_oled_voice_state))
        .route("/api/voice/phase", post(post_voice_phase))
        .route("/api/voice/utterance", post(post_voice_utterance))
        .route("/api/llm/chat", post(post_llm_chat))
        .route("/api/llm/react", post(post_llm_react))
        .route("/api/camera/upload", post(post_camera_upload))
        .route("/api/audio/chunk", post(post_audio_chunk))
        .route("/api/mcp/client/list", post(post_mcp_client_list))
        .route("/api/mcp/client/call", post(post_mcp_client_call))
        .layer(middleware::from_fn(cors_middleware))
        .with_state(state);

    let addr = format!("0.0.0.0:{}", port);
    if let Ok(listener) = tokio::net::TcpListener::bind(&addr).await {
        let _ = axum::serve(listener, app).await;
    }
}
