use axum::{
    extract::{ConnectInfo, Path, Query, Request, State},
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
use std::net::SocketAddr;
use std::time::Duration;
use xiaoju_core::{
    ApprovalRequest, CampNodeConfig, DashboardCard, FollowupHint, LiveBeat, MusicState, PetEvent,
};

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
    if let Some(f) = OledAssets::get(&asset_path) {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=3600"),
            ],
            f.data.into_owned(),
        )
            .into_response();
    }
    if let Some(bytes) = crate::agent_registry::get_dynamic_icon_bytes(&key) {
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "image/png"),
                (header::CACHE_CONTROL, "public, max-age=3600"),
            ],
            bytes,
        )
            .into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn get_discovered_agents_api() -> Json<Vec<crate::agent_registry::DiscoveredAgent>> {
    Json(crate::agent_registry::get_discovered_agents_cached())
}

async fn get_diagnostics_api(State(st): State<AppState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "markdown": crate::diagnostics::build_diagnostics_markdown(&st)
    }))
}

async fn get_data(State(st): State<AppState>) -> Json<serde_json::Value> {
    let mut snap = st.get_sys_snapshot();
    snap["pomodoro"] = st.get_pomodoro();
    snap["theme_color"] = serde_json::Value::String(st.get_theme_color());
    snap["sensing"] = serde_json::to_value(st.get_sensing()).unwrap_or_default();
    snap["daily_report"] = crate::daily_report::get_report_json();
    snap["pet_bond"] = serde_json::to_value(crate::daily_report::get_pet_bond()).unwrap_or_default();
    Json(snap)
}

async fn get_daily_report_api() -> Json<serde_json::Value> {
    Json(crate::daily_report::get_report_json())
}

async fn get_pet_bond_api() -> Json<crate::daily_report::PetBondState> {
    Json(crate::daily_report::get_pet_bond())
}

#[derive(Deserialize)]
struct PetAccessoryPayload {
    accessory: String,
}

async fn post_pet_accessory_api(
    State(st): State<AppState>,
    Json(body): Json<PetAccessoryPayload>,
) -> Json<serde_json::Value> {
    match crate::daily_report::set_pet_accessory(&body.accessory) {
        Ok(bond) => {
            if let Ok(v) = serde_json::to_value(&bond) {
                st.broadcast("pet_bond", v);
            }
            Json(serde_json::json!({ "ok": true, "pet_bond": bond }))
        }
        Err(e) => Json(serde_json::json!({ "ok": false, "error": e })),
    }
}

#[derive(Deserialize)]
struct DashboardCardPayload {
    title: String,
    body: Option<String>,
    level: Option<String>,
    progress: Option<u8>,
    ttl_sec: Option<f64>,
    app: Option<String>,
}

async fn get_dashboard_card_api(State(st): State<AppState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "card": st.get_dashboard_card() }))
}

async fn post_dashboard_card_api(
    State(st): State<AppState>,
    Json(body): Json<DashboardCardPayload>,
) -> Json<serde_json::Value> {
    let level = match body.level.as_deref().unwrap_or("info") {
        "success" | "warn" | "error" => body.level.as_deref().unwrap_or("info"),
        _ => "info",
    };
    let card = DashboardCard {
        id: format!("card-{}", (now_secs() * 1000.0) as u64),
        title: body.title.chars().take(48).collect(),
        body: body.body.unwrap_or_default().chars().take(160).collect(),
        level: level.into(),
        progress: body.progress.map(|p| p.min(100)),
        app: body.app.unwrap_or_else(|| "api".into()),
        ts: now_secs(),
        ttl: body.ttl_sec.unwrap_or(30.0).clamp(5.0, 300.0),
    };
    st.set_dashboard_card(Some(card.clone()));
    Json(serde_json::json!({ "ok": true, "card": card }))
}

async fn delete_dashboard_card_api(State(st): State<AppState>) -> Json<serde_json::Value> {
    st.set_dashboard_card(None);
    Json(serde_json::json!({ "ok": true }))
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
    let approval = st.current_approval();
    let dashboard_card = st.get_dashboard_card();
    let (present, idle_sec, sit_sec, seated_min, deep_sleep, screen_locked, hydrate_ts, return_ts, quotas, fh) =
        if let Ok(guard) = st.inner.read() {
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
                FollowupHint::default(),
            )
        };

    let logs = st.recent_agent_logs();
    let task_flash = st.get_task_flash();
    let active_dispatch = st.get_active_dispatch();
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
        "dashboard_card": dashboard_card,
        "followup_hint": fh,
        "active_dispatch": active_dispatch,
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
            crate::daily_report::record_pomodoro(duration_sec / 60);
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

async fn get_thermal_gpu(State(st): State<AppState>) -> Json<xiaoju_core::ThermalGpuState> {
    Json(st.get_thermal_gpu())
}

async fn get_unread_badges(State(st): State<AppState>) -> Json<xiaoju_core::UnreadBadgesState> {
    Json(st.get_unread_badges())
}

async fn get_calendar_next(State(st): State<AppState>) -> Json<xiaoju_core::CalendarNextState> {
    Json(st.get_calendar_next())
}

async fn get_dev_context(State(st): State<AppState>) -> Json<xiaoju_core::DevContextState> {
    Json(st.get_dev_context())
}

async fn get_display_env(State(st): State<AppState>) -> Json<xiaoju_core::DisplayEnvState> {
    Json(st.get_display_env())
}

async fn get_fg_stats() -> Json<serde_json::Value> {
    Json(crate::daily_report::get_today_fg_stats())
}

async fn get_clipboard_relay(State(st): State<AppState>) -> Json<serde_json::Value> {
    if let Some(cb) = st.get_clipboard_relay() {
        let qr_svg = qrcode::QrCode::new(cb.full_text.as_bytes())
            .ok()
            .map(|code| {
                code.render::<qrcode::render::svg::Color>()
                    .min_dimensions(200, 200)
                    .dark_color(qrcode::render::svg::Color("#000000"))
                    .light_color(qrcode::render::svg::Color("#ffffff"))
                    .build()
            })
            .unwrap_or_default();
        return Json(serde_json::json!({
            "has_item": true,
            "seq": cb.seq,
            "kind": cb.kind,
            "preview": cb.preview,
            "full_text": cb.full_text,
            "qr_svg": qr_svg,
            "ts": cb.ts,
        }));
    }
    Json(serde_json::json!({ "has_item": false }))
}

#[derive(Deserialize)]
struct EjectVolumePayload {
    path: String,
}

async fn post_eject_volume(Json(body): Json<EjectVolumePayload>) -> Json<serde_json::Value> {
    match crate::sensors::eject_volume_os(&body.path).await {
        Ok(msg) => Json(serde_json::json!({ "ok": true, "message": msg })),
        Err(err) => Json(serde_json::json!({ "ok": false, "error": err })),
    }
}

#[derive(Deserialize)]
struct MicMutePayload {
    muted: Option<bool>,
    #[serde(default)]
    toggle: bool,
}

async fn post_mic_mute(
    State(st): State<AppState>,
    Json(body): Json<MicMutePayload>,
) -> Json<xiaoju_core::MicActivityState> {
    let updated = tokio::task::spawn_blocking(move || {
        crate::media::set_system_mic_mute_os(body.muted, body.toggle)
    })
    .await
    .ok()
    .flatten();
    if let Some(muted) = updated {
        return Json(st.set_mic_muted(muted, true));
    }
    Json(st.get_mic_activity())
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
        let prev = st.get_system_volume();
        let sv = xiaoju_core::SystemVolumeState {
            volume,
            muted,
            output_device: prev.output_device,
            output_kind: prev.output_kind,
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

#[derive(Deserialize, Default)]
struct DispatchCancelPayload {
    id: Option<String>,
}

async fn post_dispatch_cancel(
    State(st): State<AppState>,
    body: Option<Json<DispatchCancelPayload>>,
) -> Json<serde_json::Value> {
    let id = body.and_then(|Json(b)| b.id);
    let cancelled = st.cancel_active_dispatch(id.as_deref());
    Json(serde_json::json!({ "ok": true, "cancelled": cancelled }))
}

#[derive(Deserialize)]
struct ApprovalReqPayload {
    id: Option<String>,
    app: Option<String>,
    tool: Option<String>,
    summary: Option<String>,
    options: Option<Vec<String>>,
    risk: Option<String>,
}

async fn post_approval_request(
    State(st): State<AppState>,
    Json(body): Json<ApprovalReqPayload>,
) -> Json<serde_json::Value> {
    let id = body
        .id
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("ap-{}", (now_secs() * 1000.0) as u64));
    let options: Vec<String> = body
        .options
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(4)
        .collect();
    st.push_approval(ApprovalRequest {
        id: id.clone(),
        app: body.app.unwrap_or_else(|| "claude".into()),
        tool: body.tool.unwrap_or_else(|| "Bash".into()),
        summary: body.summary.unwrap_or_default(),
        ts: now_secs(),
        options,
        risk: body.risk.unwrap_or_default(),
        queue_len: 0,
    });
    Json(serde_json::json!({ "ok": true, "id": id }))
}

#[derive(Deserialize)]
struct ApprovalWaitQuery {
    id: String,
    wait: Option<u64>,
}

struct ApprovalWaitGuard {
    st: AppState,
    id: String,
    resolved: bool,
}

impl Drop for ApprovalWaitGuard {
    fn drop(&mut self) {
        if !self.resolved {
            self.st.dismiss_approval(&self.id);
        }
    }
}

async fn get_approval_wait(
    State(st): State<AppState>,
    Query(q): Query<ApprovalWaitQuery>,
) -> Json<serde_json::Value> {
    let wait_sec = q.wait.unwrap_or(60).clamp(1, 90);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(wait_sec);
    let mut guard = ApprovalWaitGuard {
        st: st.clone(),
        id: q.id.clone(),
        resolved: false,
    };
    loop {
        let notified = st.approval_notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if let Ok(inner) = st.inner.read() {
            if let Some(dec) = inner.approval_decisions.get(&q.id) {
                guard.resolved = true;
                return Json(serde_json::to_value(dec).unwrap_or_default());
            }
        }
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
    let target_id = body.id.or_else(|| st.current_approval().map(|p| p.id));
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
    let hydrate_ts = st.inner.read().map(|g| g.hydrate_ts).unwrap_or(0.0);
    let bond_update = match ev_name.as_str() {
        "pat_head" | "pat_cat" => Some(crate::daily_report::record_bond_action("pat", 0, 0.0)),
        "poke_eye" | "poke_cat" => Some(crate::daily_report::record_bond_action("poke", 0, 0.0)),
        "hydrate_done" => Some(crate::daily_report::record_bond_action("hydrate", 0, hydrate_ts)),
        "desk_knock" => Some(crate::daily_report::record_bond_action("knock", 0, 0.0)),
        "catch_firefly" => Some(crate::daily_report::record_bond_action("firefly", 0, 0.0)),
        _ => None,
    };
    if let Some((bond, leveled_up, gained)) = bond_update {
        if let Ok(mut v) = serde_json::to_value(&bond) {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("leveled_up".into(), serde_json::Value::Bool(leveled_up));
                obj.insert("xp_gained".into(), serde_json::Value::from(gained));
            }
            st.broadcast("pet_bond", v);
        }
    }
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
    let notified = st.pet_notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    if let Ok(mut guard) = st.inner.write() {
        if let Some(ev) = guard.latest_pet_event.take() {
            return Json(Some(ev));
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(wait_sec), notified).await;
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
    let mut initial: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let push_snap = |q: &mut std::collections::VecDeque<String>, kind: &str, val: serde_json::Value| {
        q.push_back(serde_json::json!({ "type": kind, "data": val, "snapshot": true }).to_string());
    };
    if let Ok(v) = serde_json::to_value(st.get_sensing()) {
        push_snap(&mut initial, "sensing", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_mic_activity()) {
        push_snap(&mut initial, "mic_activity", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_focus_mode()) {
        push_snap(&mut initial, "focus_mode", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_foreground_app()) {
        push_snap(&mut initial, "foreground_app", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_system_volume()) {
        push_snap(&mut initial, "system_volume", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_power_net()) {
        push_snap(&mut initial, "power_net", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_thermal_gpu()) {
        push_snap(&mut initial, "thermal_gpu", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_unread_badges()) {
        push_snap(&mut initial, "unread_badges", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_calendar_next()) {
        push_snap(&mut initial, "calendar_next", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_dev_context()) {
        push_snap(&mut initial, "dev_context", v);
    }
    if let Ok(v) = serde_json::to_value(st.get_display_env()) {
        push_snap(&mut initial, "display_env", v);
    }

    let stream = stream::unfold((initial, rx), |(mut initial, mut rx)| async move {
        if let Some(msg) = initial.pop_front() {
            return Some((Ok(Event::default().data(msg)), (initial, rx)));
        }
        loop {
            match rx.recv().await {
                Ok(msg) => return Some((Ok(Event::default().data(msg)), (initial, rx))),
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

fn is_trusted_origin(origin: &str, st: &AppState) -> bool {
    let o = origin.trim().trim_end_matches('/');
    if o.is_empty() {
        return false;
    }
    if matches!(
        o,
        "https://appassets.androidplatform.net"
            | "xiaoju://oled"
            | "tauri://localhost"
            | "http://tauri.localhost"
            | "https://tauri.localhost"
    ) {
        return true;
    }
    let port_suffix = format!(":{}", st.port);
    if o == format!("http://127.0.0.1{}", port_suffix)
        || o == format!("http://localhost{}", port_suffix)
        || o == format!("http://{}{}", st.current_lan_ip(), port_suffix)
    {
        return true;
    }
    // Also allow same-port private LAN IPv4 origins (e.g. secondary NIC / changed Wi-Fi IP)
    if let Some(host_port) = o.strip_prefix("http://") {
        if let Some(host) = host_port.strip_suffix(&port_suffix) {
            if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
                if ip.is_private() || ip.is_loopback() || ip.is_link_local() {
                    return true;
                }
            }
        }
    }
    false
}

async fn cors_middleware(
    State(st): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let allowed_origin = origin
        .as_deref()
        .filter(|o| is_trusted_origin(o, &st))
        .and_then(|o| HeaderValue::from_str(o).ok());

    if req.method() == Method::OPTIONS {
        if origin.is_some() && allowed_origin.is_none() {
            return StatusCode::FORBIDDEN.into_response();
        }
        let mut resp = StatusCode::NO_CONTENT.into_response();
        let headers = resp.headers_mut();
        if let Some(ao) = allowed_origin {
            headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, ao);
            headers.insert(header::VARY, HeaderValue::from_static("Origin"));
        }
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Content-Type, X-XiaoJu-Token, X-XiaoJu-Client-Id, Authorization"),
        );
        return resp;
    }

    let mut resp = next.run(req).await;
    if let Some(ao) = allowed_origin {
        let headers = resp.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, ao);
        headers.insert(header::VARY, HeaderValue::from_static("Origin"));
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, DELETE, OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Content-Type, X-XiaoJu-Token, X-XiaoJu-Client-Id, Authorization"),
        );
    }
    resp
}

fn percent_decode_simple(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_query_token(query: Option<&str>) -> Option<String> {
    let q = query?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "token" && !v.is_empty() {
                return Some(percent_decode_simple(v));
            }
        }
    }
    None
}

async fn get_ping(State(st): State<AppState>) -> Json<serde_json::Value> {
    let (enabled, token) = st.get_lan_auth();
    let local_name = st
        .get_sys_snapshot()
        .get("local")
        .and_then(|v| v.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("XiaoJu Desk")
        .to_string();
    Json(serde_json::json!({
        "ok": true,
        "app": "xiaoju-desk",
        "auth_required": enabled && !token.trim().is_empty(),
        "lan_ip": st.current_lan_ip(),
        "port": st.port,
        "local": { "name": local_name }
    }))
}

fn auth_fail_tracker() -> &'static std::sync::Mutex<std::collections::HashMap<std::net::IpAddr, (u32, std::time::Instant)>> {
    static TRACKER: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<std::net::IpAddr, (u32, std::time::Instant)>>,
    > = std::sync::OnceLock::new();
    TRACKER.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

async fn lan_auth_middleware(
    State(st): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }
    let path = req.uri().path();
    let protected = (path.starts_with("/api/")
        && path != "/api/ping"
        && !path.starts_with("/api/app_icon/")
        && path != "/api/node_push")
        || path == "/mcp";

    // Block cross-origin browser requests from untrusted websites even to 127.0.0.1
    if protected {
        if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
            if !is_trusted_origin(origin, &st) {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({
                        "ok": false,
                        "error": "forbidden_origin"
                    })),
                )
                    .into_response();
            }
        }
    }

    let peer_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip());

    let is_oled_heartbeat = matches!(
        path,
        "/api/music_state"
            | "/api/presence"
            | "/api/data"
            | "/api/status"
            | "/api/stream"
            | "/api/live_beat"
            | "/api/audio/chunk"
            | "/api/pet_event/next"
    );
    let display_client_key = if is_oled_heartbeat {
        match peer_ip {
            // Group all requests from the same LAN device (WebView fetch + SSE + native mic stream) as 1 device
            Some(ip) if !ip.is_loopback() => Some(ip.to_string()),
            _ => req
                .headers()
                .get("x-xiaoju-client-id")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && s.len() <= 64),
        }
    } else {
        None
    };

    // Always trust loopback (local Tauri mini-window, CLI hooks, local MCP clients)
    if let Some(ip) = peer_ip {
        if ip.is_loopback() {
            if let Some(key) = display_client_key {
                st.touch_display_client(key);
            }
            return next.run(req).await;
        }
    }
    if !protected {
        if let Some(key) = display_client_key {
            st.touch_display_client(key);
        }
        return next.run(req).await;
    }

    let (enabled, token) = st.get_lan_auth();
    let expected = token.trim();
    if !enabled || expected.is_empty() {
        if let Some(key) = display_client_key {
            st.touch_display_client(key);
        }
        return next.run(req).await;
    }

    // Simple per-IP brute-force protection for 6-digit PIN (max 8 failures / 60s)
    if let Some(ip) = peer_ip {
        if let Ok(mut map) = auth_fail_tracker().lock() {
            if let Some((fails, since)) = map.get(&ip).copied() {
                if since.elapsed().as_secs() < 60 {
                    if fails >= 8 {
                        return (
                            StatusCode::TOO_MANY_REQUESTS,
                            Json(serde_json::json!({
                                "ok": false,
                                "error": "too_many_attempts",
                                "auth_required": true
                            })),
                        )
                            .into_response();
                    }
                } else {
                    map.remove(&ip);
                }
            }
        }
    }

    let header_tok = req
        .headers()
        .get("x-xiaoju-token")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string());
    let bearer_tok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer ").or_else(|| s.strip_prefix("bearer ")))
        .map(|s| s.trim().to_string());
    let query_tok = extract_query_token(req.uri().query());

    let provided: String = header_tok
        .or(bearer_tok)
        .or(query_tok)
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect();
    if provided == expected {
        if let Some(ip) = peer_ip {
            if let Ok(mut map) = auth_fail_tracker().lock() {
                map.remove(&ip);
            }
        }
        if let Some(key) = display_client_key {
            st.touch_display_client(key);
        }
        return next.run(req).await;
    }

    // Only count wrong non-empty guesses toward brute-force throttling
    if !provided.is_empty() {
        if let Some(ip) = peer_ip {
            if let Ok(mut map) = auth_fail_tracker().lock() {
                if map.len() > 64 {
                    map.retain(|_, (_, since)| since.elapsed().as_secs() < 60);
                }
                let entry = map.entry(ip).or_insert((0, std::time::Instant::now()));
                if entry.1.elapsed().as_secs() >= 60 {
                    *entry = (1, std::time::Instant::now());
                } else {
                    entry.0 = entry.0.saturating_add(1);
                }
            }
        }
    }

    (
        StatusCode::UNAUTHORIZED,
        Json(serde_json::json!({
            "ok": false,
            "error": "unauthorized",
            "auth_required": true
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct CampNodesPayload {
    nodes: Vec<CampNodeConfig>,
}

async fn get_camp_nodes(State(st): State<AppState>) -> Json<serde_json::Value> {
    let cfg = crate::config::load_config();
    let local = st
        .get_sys_snapshot()
        .get("local")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    Json(serde_json::json!({
        "ok": true,
        "local": local,
        "nodes": cfg.camp_nodes,
        "pushed_nodes": st.get_pushed_nodes(),
        "lan_ip": st.current_lan_ip(),
        "port": st.port
    }))
}

async fn post_camp_nodes(
    State(st): State<AppState>,
    Json(body): Json<CampNodesPayload>,
) -> Json<serde_json::Value> {
    let mut cfg = crate::config::load_config();
    cfg.camp_nodes = body.nodes;
    if let Err(e) = crate::config::save_config(&cfg) {
        return Json(serde_json::json!({ "ok": false, "error": e }));
    }
    tokio::spawn(async move {
        let snap = crate::sysmon::build_sys_snapshot(&st, None).await;
        st.set_sys_snapshot(snap);
    });
    Json(serde_json::json!({ "ok": true, "nodes": cfg.camp_nodes }))
}

async fn post_camp_node_test(Json(body): Json<CampNodeConfig>) -> Json<serde_json::Value> {
    let res = crate::sysmon::probe_camp_node(&body).await;
    Json(res)
}

async fn post_camp_discover(State(st): State<AppState>) -> Json<serde_json::Value> {
    let found = crate::sysmon::discover_lan_services(&st.current_lan_ip()).await;
    Json(serde_json::json!({ "ok": true, "found": found }))
}

#[derive(Deserialize)]
struct NodePushPayload {
    id: Option<String>,
    name: String,
    cpu: u64,
    mem: u64,
    mem_used: Option<f64>,
    mem_tot: Option<u64>,
    disk_pct: Option<u64>,
    free_gb: Option<u64>,
    cpu_temp: Option<i64>,
    net_rx_bps: Option<u64>,
    net_tx_bps: Option<u64>,
}

async fn post_node_push(
    State(st): State<AppState>,
    Json(body): Json<NodePushPayload>,
) -> Json<serde_json::Value> {
    let clean_name = body.name.trim().to_string();
    let name = if clean_name.is_empty() { "远端节点".to_string() } else { clean_name };
    let id = body
        .id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("push_{}", name));
    st.upsert_pushed_node(crate::state::PushedNodeSample {
        id,
        name,
        cpu: body.cpu.min(100),
        mem: body.mem.min(100),
        mem_used: body.mem_used,
        mem_tot: body.mem_tot,
        disk_pct: body.disk_pct,
        free_gb: body.free_gb,
        cpu_temp: body.cpu_temp,
        net_rx_bps: body.net_rx_bps,
        net_tx_bps: body.net_tx_bps,
        updated_at: now_secs(),
    });
    Json(serde_json::json!({ "ok": true }))
}

#[derive(Deserialize)]
struct DeletePushedPayload {
    id: String,
}

async fn post_delete_pushed_node(
    State(st): State<AppState>,
    Json(body): Json<DeletePushedPayload>,
) -> Json<serde_json::Value> {
    let removed = st.remove_pushed_node(body.id.trim());
    let snap = crate::sysmon::build_sys_snapshot(&st, None).await;
    st.set_sys_snapshot(snap);
    Json(serde_json::json!({ "ok": true, "removed": removed }))
}

async fn get_agent_py(headers: axum::http::HeaderMap, State(st): State<AppState>) -> Response {
    let host = sanitize_host_header(&headers, &st);
    let push_url = format!("http://{}/api/node_push", host);
    let script = format!(
        r#"import json, os, re, shutil, socket, subprocess, sys, time, urllib.request

URL = {push_url:?}
NAME = socket.gethostname()
if "--name" in sys.argv:
    idx = sys.argv.index("--name")
    if idx + 1 < len(sys.argv) and sys.argv[idx + 1].strip():
        NAME = sys.argv[idx + 1].strip()

_prev_win_cpu = None

def read_mem_pct():
    try:
        if sys.platform == "win32":
            import ctypes
            class MEMORYSTATUSEX(ctypes.Structure):
                _fields_ = [
                    ("dwLength", ctypes.c_ulong),
                    ("dwMemoryLoad", ctypes.c_ulong),
                    ("ullTotalPhys", ctypes.c_ulonglong),
                    ("ullAvailPhys", ctypes.c_ulonglong),
                    ("ullTotalPageFile", ctypes.c_ulonglong),
                    ("ullAvailPageFile", ctypes.c_ulonglong),
                    ("ullTotalVirtual", ctypes.c_ulonglong),
                    ("ullAvailVirtual", ctypes.c_ulonglong),
                    ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
                ]
            st = MEMORYSTATUSEX()
            st.dwLength = ctypes.sizeof(MEMORYSTATUSEX)
            if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(st)):
                return int(st.dwMemoryLoad)
            return 0
        if sys.platform == "darwin":
            tot = int(subprocess.check_output(["sysctl", "-n", "hw.memsize"], text=True).strip())
            vm = subprocess.check_output(["vm_stat"], text=True)
            m = re.search(r"page size of (\d+) bytes", vm)
            ps = int(m.group(1)) if m else 4096
            def pg(label):
                mm = re.search(rf"{{label}}:\s+(\d+)\.", vm)
                return int(mm.group(1)) if mm else 0
            used = (pg("Pages active") + pg("Pages wired down") + pg("Pages occupied by compressor")) * ps
            if tot > 0:
                return min(100, max(0, round(used * 100 / tot)))
            return 0
        if os.path.exists("/proc/meminfo"):
            info = {{}}
            with open("/proc/meminfo") as f:
                for line in f:
                    k, v = line.split(":", 1)
                    info[k.strip()] = int(v.strip().split()[0])
            tot = info.get("MemTotal", 0)
            avail = info.get("MemAvailable", info.get("MemFree", 0))
            if tot > 0:
                return round((tot - avail) * 100 / tot)
    except Exception:
        pass
    return 0

def read_cpu_pct():
    global _prev_win_cpu
    try:
        if sys.platform == "win32":
            import ctypes
            class FILETIME(ctypes.Structure):
                _fields_ = [("lo", ctypes.c_ulong), ("hi", ctypes.c_ulong)]
            def ft_val(ft):
                return (ft.hi << 32) | ft.lo
            idle, kernel, user = FILETIME(), FILETIME(), FILETIME()
            if ctypes.windll.kernel32.GetSystemTimes(ctypes.byref(idle), ctypes.byref(kernel), ctypes.byref(user)):
                cur = (ft_val(idle), ft_val(kernel) + ft_val(user))
                if _prev_win_cpu is not None:
                    d_idle = cur[0] - _prev_win_cpu[0]
                    d_tot = cur[1] - _prev_win_cpu[1]
                    _prev_win_cpu = cur
                    if d_tot > 0:
                        return min(100, max(0, round((d_tot - d_idle) * 100 / d_tot)))
                _prev_win_cpu = cur
            return 0
        load1 = os.getloadavg()[0] if hasattr(os, "getloadavg") else 0.0
        return min(100, max(0, round(load1 * 100 / (os.cpu_count() or 1))))
    except Exception:
        return 0

def disk_root():
    if sys.platform == "win32":
        return os.environ.get("SystemDrive", "C:") + "\\\\"
    return "/"

def read_cpu_temp():
    try:
        if sys.platform.startswith("linux"):
            import glob
            for pat in ("/sys/class/thermal/thermal_zone*/temp", "/sys/class/hwmon/hwmon*/temp*_input"):
                for p in sorted(glob.glob(pat)):
                    try:
                        raw = int(open(p).read().strip())
                        c = round(raw / 1000.0) if raw > 200 else raw
                        if 10 <= c <= 120:
                            return c
                    except Exception:
                        pass
        elif sys.platform == "darwin":
            for cmd in (["smctemp", "-c"], ["osx-cpu-temp"]):
                if shutil.which(cmd[0]):
                    out = subprocess.check_output(cmd, text=True, stderr=subprocess.DEVNULL).strip()
                    m = re.search(r"(\d+(?:\.\d+)?)", out)
                    if m:
                        c = round(float(m.group(1)))
                        if 10 <= c <= 120:
                            return c
        elif sys.platform == "win32":
            out = subprocess.check_output(
                ["powershell", "-NoProfile", "-Command",
                 "(Get-CimInstance -Namespace root/WMI -ClassName MSAcpi_ThermalZoneTemperature -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty CurrentTemperature)"],
                text=True, stderr=subprocess.DEVNULL, timeout=2
            ).strip()
            if out.isdigit():
                c = round(int(out) / 10.0 - 273.15)
                if 10 <= c <= 120:
                    return c
    except Exception:
        pass
    return None

print(f"[XiaoJu Agent] reporting '{{NAME}}' ({{sys.platform}}) -> {{URL}}")
while True:
    try:
        du = shutil.disk_usage(disk_root())
        body_obj = {{
            "name": NAME,
            "cpu": read_cpu_pct(),
            "mem": read_mem_pct(),
            "disk_pct": round(du.used * 100 / du.total),
            "free_gb": round(du.free / 1073741824),
        }}
        ct = read_cpu_temp()
        if ct is not None:
            body_obj["cpu_temp"] = ct
        payload = json.dumps(body_obj).encode()
        req = urllib.request.Request(URL, payload, {{"Content-Type": "application/json"}})
        urllib.request.urlopen(req, timeout=3)
    except Exception:
        pass
    time.sleep(5)
"#
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/x-python; charset=utf-8")],
        script,
    )
        .into_response()
}

fn sanitize_host_header(headers: &axum::http::HeaderMap, st: &AppState) -> String {
    let fallback = format!("{}:{}", st.current_lan_ip(), st.port);
    let Some(raw) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return fallback;
    };
    let trimmed = raw.trim();
    if !trimmed.is_empty()
        && trimmed.len() <= 128
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b':' | b'-' | b'[' | b']'))
    {
        trimmed.to_string()
    } else {
        fallback
    }
}

async fn get_agent_sh(headers: axum::http::HeaderMap, State(st): State<AppState>) -> Response {
    let host = sanitize_host_header(&headers, &st);
    let push_url = format!("http://{}/api/node_push", host);
    let script = format!(
        r#"#!/bin/sh
URL="{push_url}"
NAME=$(hostname 2>/dev/null || echo "node")
FG=0
while [ $# -gt 0 ]; do
  case "$1" in
    --name)
      shift
      [ -n "$1" ] && NAME="$1"
      ;;
    --fg)
      FG=1
      ;;
  esac
  shift
done
NAME_ESC=$(printf '%s' "$NAME" | sed 's/\\/\\\\/g; s/"/\\"/g')
OS=$(uname -s 2>/dev/null || echo "Linux")

if [ "$FG" = "0" ]; then
  AGENT_FILE="$HOME/.xiaoju-agent.sh"
  PID_FILE="$HOME/.xiaoju-agent.pid"
  LOG_FILE="/tmp/xiaoju-agent.log"
  if [ -f "$PID_FILE" ]; then
    OLD_PID=$(cat "$PID_FILE" 2>/dev/null)
    [ -n "$OLD_PID" ] && kill "$OLD_PID" 2>/dev/null || true
  fi
  curl -fsSL "http://{host}/agent.sh" -o "$AGENT_FILE" 2>/dev/null || exit 1
  chmod +x "$AGENT_FILE" 2>/dev/null || true

  if [ "$OS" = "Darwin" ]; then
    PLIST="$HOME/Library/LaunchAgents/com.xiaoju.agent.plist"
    mkdir -p "$HOME/Library/LaunchAgents"
    NAME_XML=$(printf '%s' "$NAME" | sed 's/&/\&amp;/g; s/</\&lt;/g; s/>/\&gt;/g')
    cat > "$PLIST" <<PLIST_EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.xiaoju.agent</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/sh</string>
    <string>$AGENT_FILE</string>
    <string>--fg</string>
    <string>--name</string>
    <string>$NAME_XML</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>$LOG_FILE</string>
  <key>StandardErrorPath</key><string>$LOG_FILE</string>
</dict>
</plist>
PLIST_EOF
    launchctl unload "$PLIST" >/dev/null 2>&1 || true
    launchctl load -w "$PLIST" >/dev/null 2>&1 || true
    echo "[XiaoJu Agent] 已在后台启动并配置开机自启 (macOS LaunchAgent)，上报 '$NAME' -> $URL"
    echo "可以安全关闭此终端。卸载命令: launchctl unload $PLIST && rm -f $PLIST $AGENT_FILE"
    exit 0
  fi

  if command -v nohup >/dev/null 2>&1; then
    nohup sh "$AGENT_FILE" --fg --name "$NAME" >"$LOG_FILE" 2>&1 </dev/null &
  else
    sh "$AGENT_FILE" --fg --name "$NAME" >"$LOG_FILE" 2>&1 </dev/null &
  fi
  NEW_PID=$!
  echo "$NEW_PID" > "$PID_FILE"
  AUTO_MSG="未检测到 crontab，重启后需重新执行"
  if command -v crontab >/dev/null 2>&1; then
    CRON_NAME=$(printf '%s' "$NAME" | sed "s/'/'\\\\''/g")
    CRON_LINE="@reboot sh '$AGENT_FILE' --fg --name '$CRON_NAME' >'$LOG_FILE' 2>&1"
    (crontab -l 2>/dev/null | grep -v 'xiaoju-agent\.sh'; echo "$CRON_LINE") | crontab - 2>/dev/null && AUTO_MSG="已配置开机自启 (crontab @reboot)"
  fi
  echo "[XiaoJu Agent] 已在后台启动 (PID=$NEW_PID)，$AUTO_MSG，上报 '$NAME' -> $URL"
  echo "可以安全关闭此终端。停止/卸载: kill \$(cat $PID_FILE 2>/dev/null) 2>/dev/null; crontab -l 2>/dev/null | grep -v xiaoju-agent.sh | crontab -; rm -f $AGENT_FILE $PID_FILE"
  exit 0
fi

echo "[XiaoJu Agent] reporting '$NAME' ($OS) -> $URL"
PREV_RX=""
PREV_TX=""
PREV_CTOT=""
PREV_CIDLE=""
while true; do
  CPU=0
  if [ -r /proc/stat ]; then
    STAT_NOW=$(awk '/^cpu /{{tot=$2+$3+$4+$5+$6+$7+$8; idle=$5+$6; printf "%.0f %.0f", tot, idle}}' /proc/stat)
    CUR_CTOT=$(echo "$STAT_NOW" | awk '{{print $1}}')
    CUR_CIDLE=$(echo "$STAT_NOW" | awk '{{print $2}}')
    if [ -n "$PREV_CTOT" ] && [ -n "$CUR_CTOT" ]; then
      CPU=$(awk -v t1="$PREV_CTOT" -v i1="$PREV_CIDLE" -v t2="$CUR_CTOT" -v i2="$CUR_CIDLE" 'BEGIN{{dt=t2-t1; di=i2-i1; if(dt>0){{v=int((dt-di)*100/dt+0.5); if(v<0)v=0; if(v>100)v=100; print v}} else print 0}}')
    fi
    PREV_CTOT="$CUR_CTOT"
    PREV_CIDLE="$CUR_CIDLE"
  else
    if command -v nproc >/dev/null 2>&1; then
      CORES=$(nproc)
    else
      CORES=$(sysctl -n hw.ncpu 2>/dev/null || echo 1)
    fi
    [ -z "$CORES" ] || [ "$CORES" -lt 1 ] 2>/dev/null && CORES=1
    LOAD1="0"
    if command -v sysctl >/dev/null 2>&1; then
      LOAD1=$(sysctl -n vm.loadavg 2>/dev/null | awk '{{print $2}}')
    fi
    CPU=$(awk -v l="$LOAD1" -v c="$CORES" 'BEGIN{{v=int(l*100/c+0.5); if(v<0)v=0; if(v>100)v=100; print v}}')
  fi

  MEM=0
  if [ -r /proc/meminfo ]; then
    MEM=$(awk '/MemTotal:/{{t=$2}} /MemAvailable:/{{a=$2}} /MemFree:/{{f=$2}} END{{if(a==0)a=f; if(t>0) print int((t-a)*100/t+0.5); else print 0}}' /proc/meminfo)
  elif [ "$OS" = "Darwin" ]; then
    TOT=$(sysctl -n hw.memsize 2>/dev/null || echo 0)
    MEM=$(vm_stat 2>/dev/null | awk -v tot="$TOT" '
      /page size of/{{for(i=1;i<=NF;i++) if($i~/^[0-9]+$/) ps=$i}}
      /Pages active:/{{a=$NF+0}}
      /Pages wired down:/{{w=$NF+0}}
      /Pages occupied by compressor:/{{c=$NF+0}}
      END{{if(tot>0 && ps>0){{v=int((a+w+c)*ps*100/tot+0.5); if(v>100)v=100; if(v<0)v=0; print v}} else print 0}}')
  fi

  DISK_INFO=$(df -Pk / 2>/dev/null | awk 'NR==2{{tot=$2; used=$3; avail=$4; if(tot>0) printf "%d %d", int(used*100/tot+0.5), int(avail/1048576+0.5); else print "0 0"}}')
  DISK_PCT=$(echo "$DISK_INFO" | awk '{{print $1}}')
  FREE_GB=$(echo "$DISK_INFO" | awk '{{print $2}}')
  [ -z "$DISK_PCT" ] && DISK_PCT=0
  [ -z "$FREE_GB" ] && FREE_GB=0

  RX_BPS=0
  TX_BPS=0
  if [ -r /proc/net/dev ]; then
    NET_NOW=$(awk 'NR>2 && $1!~/^lo:/ {{gsub(/:/," "); rx+=$2; tx+=$10}} END{{printf "%.0f %.0f", rx, tx}}' /proc/net/dev)
    CUR_RX=$(echo "$NET_NOW" | awk '{{print $1}}')
    CUR_TX=$(echo "$NET_NOW" | awk '{{print $2}}')
    if [ -n "$PREV_RX" ] && [ -n "$CUR_RX" ]; then
      RX_BPS=$(awk -v a="$CUR_RX" -v b="$PREV_RX" 'BEGIN{{d=int((a-b)/5); if(d<0)d=0; print d}}')
      TX_BPS=$(awk -v a="$CUR_TX" -v b="$PREV_TX" 'BEGIN{{d=int((a-b)/5); if(d<0)d=0; print d}}')
    fi
    PREV_RX="$CUR_RX"
    PREV_TX="$CUR_TX"
  fi

  TEMP_JSON=""
  CPU_TEMP=""
  if [ "$OS" = "Linux" ]; then
    for tf in /sys/class/thermal/thermal_zone*/temp /sys/class/hwmon/hwmon*/temp*_input; do
      if [ -r "$tf" ]; then
        RAW_T=$(cat "$tf" 2>/dev/null | tr -dc '0-9')
        if [ -n "$RAW_T" ]; then
          if [ "$RAW_T" -gt 200 ] 2>/dev/null; then
            C_T=$(( (RAW_T + 500) / 1000 ))
          else
            C_T="$RAW_T"
          fi
          if [ "$C_T" -ge 10 ] && [ "$C_T" -le 120 ] 2>/dev/null; then
            CPU_TEMP="$C_T"
            break
          fi
        fi
      fi
    done
  elif [ "$OS" = "Darwin" ]; then
    if command -v smctemp >/dev/null 2>&1; then
      CPU_TEMP=$(smctemp -c 2>/dev/null | awk '{{printf "%d", $1+0.5}}')
    elif command -v osx-cpu-temp >/dev/null 2>&1; then
      CPU_TEMP=$(osx-cpu-temp 2>/dev/null | sed 's/[^0-9.]//g' | awk '{{printf "%d", $1+0.5}}')
    fi
    if [ -n "$CPU_TEMP" ] && ! [ "$CPU_TEMP" -ge 10 -a "$CPU_TEMP" -le 120 ] 2>/dev/null; then
      CPU_TEMP=""
    fi
  fi
  [ -n "$CPU_TEMP" ] && TEMP_JSON=",\"cpu_temp\":$CPU_TEMP"

  curl -fsS -m 3 -X POST -H "Content-Type: application/json" \
    -d "{{\"name\":\"$NAME_ESC\",\"cpu\":$CPU,\"mem\":$MEM,\"disk_pct\":$DISK_PCT,\"free_gb\":$FREE_GB,\"net_rx_bps\":$RX_BPS,\"net_tx_bps\":$TX_BPS$TEMP_JSON}}" \
    "$URL" >/dev/null 2>&1 || true

  sleep 5
done
"#
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8")],
        script,
    )
        .into_response()
}

async fn get_agent_ps1(headers: axum::http::HeaderMap, State(st): State<AppState>) -> Response {
    let host = sanitize_host_header(&headers, &st);
    let push_url = format!("http://{}/api/node_push", host);
    let ps_url = format!("http://{}/agent.ps1", host);
    let script = format!(
        r#"$url = "{push_url}"
$name = if ($env:XIAOJU_NAME -and $env:XIAOJU_NAME.Trim()) {{ $env:XIAOJU_NAME.Trim() }} else {{ $env:COMPUTERNAME }}
if ($env:XIAOJU_FG -ne "1") {{
  $path = Join-Path $env:LOCALAPPDATA "xiaoju-agent.ps1"
  $startup = [Environment]::GetFolderPath("Startup")
  $vbsPath = Join-Path $startup "xiaoju-agent.vbs"
  Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" -ErrorAction SilentlyContinue | Where-Object {{ $_.CommandLine -like '*xiaoju-agent.ps1*' -and $_.ProcessId -ne $PID }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}
  Invoke-RestMethod -Uri "{ps_url}" -OutFile $path -UseBasicParsing
  $safeName = $name.Replace('"', '""')
  $vbs = "Set sh = CreateObject(""WScript.Shell"")`r`nsh.Environment(""Process"")(""XIAOJU_NAME"") = ""$safeName""`r`nsh.Environment(""Process"")(""XIAOJU_FG"") = ""1""`r`nsh.Run ""powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File """"$path"""""", 0, False"
  Set-Content -Path $vbsPath -Value $vbs -Encoding ASCII
  $env:XIAOJU_NAME = $name
  $env:XIAOJU_FG = "1"
  $p = Start-Process powershell -WindowStyle Hidden -PassThru -ArgumentList "-NoProfile -ExecutionPolicy Bypass -File `"$path`""
  Write-Host "[XiaoJu Agent] 已在后台启动 (PID=$($p.Id)) 并配置开机自启 (Windows Startup)，上报 '$name' -> $url"
  Write-Host "可以安全关闭此窗口。卸载: Stop-Process -Id $($p.Id); Remove-Item '$vbsPath','$path' -Force"
  exit 0
}}
$prevRx = $null
$prevTx = $null
$prevNetTs = $null
while ($true) {{
  try {{
    # 1. CPU: 与任务管理器一致的 % Processor Time（避免 Win32_Processor 瞬时毛刺）
    $cpu = 0
    try {{
      $c = Get-Counter '\Processor(_Total)\% Processor Time' -SampleInterval 1 -MaxSamples 1 -ErrorAction Stop
      $cpu = [int][math]::Round([double]$c.CounterSamples[0].CookedValue)
    }} catch {{
      $perf = Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -Filter "Name='_Total'" -ErrorAction SilentlyContinue
      if ($perf -and $null -ne $perf.PercentProcessorTime) {{
        $cpu = [int]$perf.PercentProcessorTime
      }}
    }}
    if ($cpu -lt 0) {{ $cpu = 0 }}
    if ($cpu -gt 100) {{ $cpu = 100 }}

    # 2. 内存（含已用/总量 GB）
    $os = Get-CimInstance Win32_OperatingSystem -ErrorAction SilentlyContinue
    $mem = 0; $memUsed = $null; $memTot = $null
    if ($os -and $os.TotalVisibleMemorySize -gt 0) {{
      $totKb = [double]$os.TotalVisibleMemorySize
      $freeKb = [double]$os.FreePhysicalMemory
      $mem = [int][math]::Round(($totKb - $freeKb) * 100 / $totKb)
      $memUsed = [math]::Round(($totKb - $freeKb) / 1048576, 1)
      $memTot = [int][math]::Round($totKb / 1048576)
    }}

    # 3. 磁盘：汇总全部本地固定盘（DriveType=3），避免只看单盘误差
    $disks = Get-CimInstance Win32_LogicalDisk -Filter "DriveType=3" -ErrorAction SilentlyContinue
    $totSize = 0.0; $totFree = 0.0
    foreach ($d in $disks) {{
      if ($d.Size -gt 0) {{ $totSize += [double]$d.Size; $totFree += [double]$d.FreeSpace }}
    }}
    $diskPct = if ($totSize -gt 0) {{ [int][math]::Round(($totSize - $totFree) * 100 / $totSize) }} else {{ 0 }}
    $freeGb = [int][math]::Round($totFree / 1GB)

    # 4. 实时网速
    $rxBps = 0; $txBps = 0
    try {{
      $nowTs = [DateTime]::UtcNow
      $stats = Get-NetAdapterStatistics -ErrorAction Stop | Where-Object {{ $_.InterfaceAlias -notmatch 'Loopback' }}
      $curRx = 0.0; $curTx = 0.0
      foreach ($s in $stats) {{ $curRx += [double]$s.ReceivedBytes; $curTx += [double]$s.SentBytes }}
      if ($null -ne $prevRx -and $null -ne $prevNetTs) {{
        $dt = ($nowTs - $prevNetTs).TotalSeconds
        if ($dt -gt 0.5) {{
          $rxBps = [int][math]::Max(0, [math]::Round(($curRx - $prevRx) / $dt))
          $txBps = [int][math]::Max(0, [math]::Round(($curTx - $prevTx) / $dt))
        }}
      }}
      $prevRx = $curRx; $prevTx = $curTx; $prevNetTs = $nowTs
    }} catch {{}}

    # 5. 尽力采集 CPU 温度（需管理员权限且主板支持 ACPI 温度区；不支持则静默忽略）
    $cpuTemp = $null
    try {{
      $tz = Get-CimInstance -Namespace root/WMI -ClassName MSAcpi_ThermalZoneTemperature -ErrorAction Stop | Select-Object -First 1
      if ($tz -and $tz.CurrentTemperature -gt 0) {{
        $c = [int][math]::Round(($tz.CurrentTemperature / 10.0) - 273.15)
        if ($c -ge 10 -and $c -le 120) {{ $cpuTemp = $c }}
      }}
    }} catch {{}}

    $payload = @{{ name = $name; cpu = $cpu; mem = $mem; disk_pct = $diskPct; free_gb = $freeGb; net_rx_bps = $rxBps; net_tx_bps = $txBps }}
    if ($null -ne $memUsed) {{ $payload.mem_used = $memUsed }}
    if ($null -ne $memTot) {{ $payload.mem_tot = $memTot }}
    if ($null -ne $cpuTemp) {{ $payload.cpu_temp = $cpuTemp }}
    $body = $payload | ConvertTo-Json -Compress
    Invoke-RestMethod -Uri $url -Method Post -ContentType "application/json" -Body $body -TimeoutSec 3 | Out-Null
  }} catch {{}}
  Start-Sleep -Seconds 4
}}
"#
    );
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        script,
    )
        .into_response()
}

async fn get_voice_asr_file(Path(name): Path<String>) -> impl IntoResponse {
    if name != "tokens.txt" && name != "model.int8.onnx" {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let root = crate::voice::model_manager::models_root_dir().join("asr-sense-voice-int8");
    let direct = root.join(&name);
    let nested = root
        .join("sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17")
        .join(&name);
    let target = if direct.is_file() {
        direct
    } else if nested.is_file() {
        nested
    } else {
        return (StatusCode::NOT_FOUND, "model file not installed on desktop").into_response();
    };
    let Ok(file) = tokio::fs::File::open(&target).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "open failed").into_response();
    };
    let len = file.metadata().await.map(|m| m.len()).ok();
    let stream = futures_util::stream::unfold(file, |mut f| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0u8; 64 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<Vec<u8>, std::io::Error>(buf), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    });
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/octet-stream"),
    );
    if let Some(n) = len {
        if let Ok(v) = header::HeaderValue::from_str(&n.to_string()) {
            headers.insert(header::CONTENT_LENGTH, v);
        }
    }
    (StatusCode::OK, headers, axum::body::Body::from_stream(stream)).into_response()
}

async fn get_mobile_sync_config() -> impl IntoResponse {
    let cfg = crate::config::load_config();
    let camp_probes: Vec<serde_json::Value> = cfg
        .camp_nodes
        .iter()
        .filter(|n| n.enabled && !n.url.trim().is_empty())
        .filter_map(|n| {
            let trimmed = n.url.trim();
            let no_scheme = trimmed
                .strip_prefix("https://")
                .or_else(|| trimmed.strip_prefix("http://"))
                .unwrap_or(trimmed);
            let host_port = no_scheme.split('/').next().unwrap_or("").trim();
            if host_port.is_empty() {
                None
            } else {
                Some(serde_json::json!({
                    "name": n.name.trim(),
                    "hostPort": host_port,
                }))
            }
        })
        .collect();

    let mcp_servers: Vec<serde_json::Value> = cfg
        .mcp_servers
        .iter()
        .filter(|m| {
            m.enabled
                && !m.transport.eq_ignore_ascii_case("stdio")
                && m.url.as_deref().map(|u| !u.trim().is_empty()).unwrap_or(false)
        })
        .map(|m| {
            serde_json::json!({
                "name": m.name,
                "transport": m.transport,
                "url": m.url.as_deref().unwrap_or("").trim(),
                "headers": m.headers,
                "enabled": m.enabled,
            })
        })
        .collect();

    let v = &cfg.voice;
    let tts_mode = if v.tts_engine == "custom_api" {
        "custom_api"
    } else {
        "builtin"
    };

    Json(serde_json::json!({
        "ok": true,
        "llm": {
            "base_url": cfg.llm.base_url,
            "api_key": cfg.llm.api_key,
            "model": cfg.llm.model,
        },
        "voice": {
            "enabled": v.enabled,
            "wake_word": v.wake_word,
            "asr_mode": v.asr_mode,
            "use_cn_mirror": v.use_cn_mirror,
            "asr_reuse_llm": v.asr_reuse_llm,
            "asr_base_url": v.asr_base_url,
            "asr_api_key": v.asr_api_key,
            "asr_model": v.asr_model,
            "tts_mode": tts_mode,
            "tts_engine": v.tts_engine,
            "tts_voice": v.tts_voice,
            "tts_reuse_llm": v.tts_reuse_llm,
            "tts_base_url": v.tts_base_url,
            "tts_api_key": v.tts_api_key,
            "tts_model": v.tts_model,
        },
        "appearance": {
            "theme_color": cfg.theme_color,
            "oled_pixel_shift": cfg.sensing.oled_pixel_shift,
            "oled_night_dim": cfg.sensing.oled_night_dim,
        },
        "camp_probes": camp_probes,
        "mcp_servers": mcp_servers,
    }))
}

#[derive(Clone, serde::Serialize)]
#[serde(tag = "state", content = "message", rename_all = "lowercase")]
pub enum ListenerStatus {
    Starting,
    Running,
    Failed(String),
}

async fn bind_listener(port: u16) -> Result<tokio::net::TcpListener, String> {
    tokio::net::TcpListener::bind(SocketAddr::from(([0, 0, 0, 0], port)))
        .await
        .map_err(|err| match err.kind() {
            std::io::ErrorKind::AddrInUse => format!("端口 {port} 已被占用。请关闭占用端口的程序后重试，或修改端口并重新打开小橘。"),
            _ => format!("无法监听端口 {port}，请检查网络权限后重试（{err}）"),
        })
}

pub async fn run_server(state: AppState) {
    let listener = match bind_listener(state.port).await {
        Ok(listener) => listener,
        Err(message) => {
            *state.listener_status.write().unwrap() = ListenerStatus::Failed(message);
            return;
        }
    };
    let status = state.listener_status.clone();
    #[cfg(not(test))]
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
        .route("/api/daily_report", get(get_daily_report_api))
        .route("/api/pet_bond", get(get_pet_bond_api))
        .route("/api/pet_bond/accessory", post(post_pet_accessory_api))
        .route(
            "/api/dashboard_card",
            get(get_dashboard_card_api)
                .post(post_dashboard_card_api)
                .delete(delete_dashboard_card_api),
        )
        .route("/api/theme", post(post_theme_color))
        .route("/api/presence", get(get_presence))
        .route("/api/stream", get(get_event_stream))
        .route("/api/music_state", get(get_music_state))
        .route("/api/music_cover", get(get_music_cover))
        .route("/api/music_cmd", post(post_music_cmd))
        .route("/api/system_volume", get(get_system_volume).post(post_system_volume))
        .route("/api/mic_activity", get(get_mic_activity))
        .route("/api/mic_mute", post(post_mic_mute))
        .route("/api/foreground_app", get(get_foreground_app))
        .route("/api/focus_mode", get(get_focus_mode))
        .route("/api/power_net", get(get_power_net))
        .route("/api/peripherals", get(get_peripherals))
        .route("/api/thermal_gpu", get(get_thermal_gpu))
        .route("/api/unread_badges", get(get_unread_badges))
        .route("/api/calendar_next", get(get_calendar_next))
        .route("/api/dev_context", get(get_dev_context))
        .route("/api/display_env", get(get_display_env))
        .route("/api/fg_stats", get(get_fg_stats))
        .route("/api/clipboard_relay", get(get_clipboard_relay))
        .route("/api/eject_volume", post(post_eject_volume))
        .route("/api/pomodoro", get(get_pomodoro).post(post_pomodoro))
        .route("/api/live_beat", get(get_live_beat).post(post_live_beat))
        .route("/api/agent_busy", post(post_agent_busy))
        .route("/api/agents/discovered", get(get_discovered_agents_api))
        .route("/api/diagnostics", get(get_diagnostics_api))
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
        .route("/api/dispatch/cancel", post(post_dispatch_cancel))
        .route("/api/voice/models", get(get_voice_models_api))
        .route("/api/voice/models/download", post(post_voice_model_download))
        .route("/api/voice/models/delete", post(post_voice_model_delete))
        .route("/api/voice/asr_file/:name", get(get_voice_asr_file))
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
        .route("/api/camp_nodes", get(get_camp_nodes).post(post_camp_nodes))
        .route("/api/camp_nodes/test", post(post_camp_node_test))
        .route("/api/camp_nodes/discover", post(post_camp_discover))
        .route("/api/camp_nodes/delete_pushed", post(post_delete_pushed_node))
        .route("/api/node_push", post(post_node_push))
        .route("/api/ping", get(get_ping))
        .route("/api/mobile_sync_config", get(get_mobile_sync_config))
        .route("/agent.py", get(get_agent_py))
        .route("/agent.sh", get(get_agent_sh))
        .route("/agent.ps1", get(get_agent_ps1))
        .layer(middleware::from_fn_with_state(state.clone(), lan_auth_middleware))
        .layer(middleware::from_fn_with_state(state.clone(), cors_middleware))
        .with_state(state);

    *status.write().unwrap() = ListenerStatus::Running;
    #[cfg(not(test))]
    crate::discovery::spawn_mdns_advertiser(port);
    let result = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await;
    let message = result.err().map(|e| e.to_string()).unwrap_or_default();
    *status.write().unwrap() = ListenerStatus::Failed(format!("副屏服务已停止，请重试。{message}"));
}

#[cfg(test)]
#[tokio::test]
async fn occupied_port_reports_error_then_recovers() {
    let first = bind_listener(0).await.unwrap();
    let port = first.local_addr().unwrap().port();
    let state = AppState::new(port, "127.0.0.1".into());
    run_server(state.clone()).await;
    assert!(matches!(&*state.listener_status.read().unwrap(),
        ListenerStatus::Failed(reason) if reason.contains(&port.to_string())));
    drop(first);
    let task = tokio::spawn(run_server(state.clone()));
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if matches!(*state.listener_status.read().unwrap(), ListenerStatus::Running) {
                break;
            }
            tokio::task::yield_now().await;
        }
    }).await.unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let ping = client.get(format!("http://127.0.0.1:{port}/api/ping"))
        .send().await.unwrap().json::<serde_json::Value>().await.unwrap();
    assert_eq!(ping["app"], "xiaoju-desk");
    task.abort();
}
