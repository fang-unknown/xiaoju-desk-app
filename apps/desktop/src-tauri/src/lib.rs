mod agent_registry;
mod agents;
mod config;
mod daily_report;
mod diagnostics;
mod discovery;
mod dispatch;
mod hooks;
mod http_client;
mod lifecycle;
mod llm;
mod mcp;
mod mcp_client;
mod media;
mod memory;
mod music_adapter;
mod presence;
mod sensors;
mod server;
mod state;
mod sysmon;
mod telemetry;
mod voice;
#[cfg(target_os = "windows")]
mod win_native;

use qrcode::render::svg;
use qrcode::QrCode;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder,
};
use xiaoju_core::{
    AppConfig, ApprovalRequest, DashboardCard, DesktopSummary, LlmConfig, McpServerEntry,
    NodeAlertConfig, SensingConfig, UpdateCheckResult, VoiceConfig, VoiceModelInfo,
    VoicePipelineState,
};

use crate::hooks::HookStatus;
use crate::state::{now_secs, AppState};

fn make_qr_svg(url: &str) -> String {
    match QrCode::new(url.as_bytes()) {
        Ok(code) => code
            .render::<svg::Color>()
            .min_dimensions(180, 180)
            .dark_color(svg::Color("#111111"))
            .light_color(svg::Color("#ffffff"))
            .build(),
        Err(_) => String::new(),
    }
}

fn open_or_focus_settings(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(win) = app.get_webview_window("settings") {
        #[cfg(target_os = "windows")]
        let _ = win.set_skip_taskbar(false);
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    let builder = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html".into()))
        .title("XiaoJu Desk")
        .inner_size(880.0, 680.0)
        .min_inner_size(760.0, 560.0)
        .resizable(true);
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    let _ = builder.build();
}

#[derive(serde::Serialize)]
struct DesktopSnapshot {
    #[serde(flatten)]
    summary: DesktopSummary,
    listener: server::ListenerStatus,
}

#[tauri::command]
fn retry_listener(state: State<AppState>) {
    let mut status = state.listener_status.write().unwrap();
    if matches!(*status, server::ListenerStatus::Failed(_)) {
        *status = server::ListenerStatus::Starting;
        tauri::async_runtime::spawn(server::run_server(state.inner().clone()));
    }
}

#[tauri::command]
fn get_desktop_summary(state: State<AppState>, pairing_for_clients: Option<usize>) -> DesktopSnapshot {
    let listener = state.listener_status.read().unwrap().clone();
    let running = matches!(listener, server::ListenerStatus::Running);
    let connected_clients = state.active_display_client_count();
    // Only a deliberate reveal for this connection state may request pairing material.
    let (lan_url, qr_svg) = pairing_material(&state, running, connected_clients, pairing_for_clients);
    let mcp_endpoint = if running { format!("{}/mcp", state.local_url()) } else { String::new() };
    let busy = state.active_busy_state();
    let pending_approval = state.current_approval();
    let (ai_quotas, music, last_task, mut voice_state) = state
        .inner
        .read()
        .map(|g| {
            (
                g.ai_quotas.clone(),
                g.music_state.clone(),
                g.last_task.clone(),
                g.voice_state.clone(),
            )
        })
        .unwrap_or_else(|_| {
            (
                serde_json::json!({}),
                Default::default(),
                None,
                Default::default(),
            )
        });
    voice_state.models_ready = voice::model_manager::are_core_models_ready();
    voice_state.mic_level = state.get_mic_level();
    let summary = DesktopSummary {
        qr_svg,
        lan_url,
        mcp_endpoint,
        active_apps: busy.apps,
        ai_quotas,
        pending_approval,
        music,
        last_task,
        voice_state,
        port: state.port,
        connected_clients,
    };
    DesktopSnapshot { summary, listener }
}

fn pairing_material(
    state: &AppState,
    running: bool,
    connected: usize,
    requested: Option<usize>,
) -> (String, String) {
    if !running || requested != Some(connected) {
        return Default::default();
    }
    let url = state.lan_url();
    let qr = make_qr_svg(&url);
    (url, qr)
}

#[cfg(test)]
#[test]
fn pairing_material_requires_explicit_reveal_for_current_connection() {
    let state = AppState::new(8089, "127.0.0.1".into());
    state.set_lan_auth(true, "123456".into());
    for (running, connected, requested) in [
        (true, 0, None),
        (true, 1, None),
        (false, 0, Some(0)),
        (true, 0, Some(1)),
        (true, 1, Some(0)),
        (true, 1, Some(2)),
    ] {
        assert_eq!(pairing_material(&state, running, connected, requested), Default::default());
    }
    let (url, svg) = pairing_material(&state, true, 0, Some(0));
    assert!(url.ends_with("?token=123456"));
    assert!(svg.contains("<svg"));
}

#[tauri::command]
fn get_app_config() -> AppConfig {
    let mut cfg = config::load_config();
    cfg.lan_pair_token.clear();
    cfg
}

#[tauri::command]
fn statistics_available() -> (bool, bool) {
    let prefs = config::load_config().telemetry;
    let available = telemetry::resolve_endpoint(&prefs.endpoint)
        .is_some_and(|s| s.starts_with("https://")) && !telemetry::is_do_not_track();
    (available, available && telemetry::official_statistics() && prefs.statistics.is_none() && prefs.endpoint.is_empty())
}

#[tauri::command]
fn save_telemetry_enabled(enabled: Option<bool>, statistics: Option<bool>) -> Result<(), String> {
    config::edit_telemetry(|prefs| {
        if let Some(value) = enabled { prefs.enabled = value; }
        if let Some(value) = statistics { prefs.statistics = Some(value); }
    })?;
    if statistics == Some(true) { telemetry::request_heartbeat(); }
    Ok(())
}

#[tauri::command]
async fn check_for_updates() -> UpdateCheckResult {
    telemetry::check_for_updates(true).await
}

#[tauri::command]
fn get_update_status() -> UpdateCheckResult {
    telemetry::get_cached_update().unwrap_or_else(|| {
        let cur = telemetry::current_app_version().to_string();
        UpdateCheckResult {
            current_ver: cur.clone(),
            latest_ver: cur,
            ..Default::default()
        }
    })
}

#[tauri::command]
async fn install_downloaded_update(
    app: tauri::AppHandle,
    download_url: String,
) -> Result<String, String> {
    telemetry::download_and_install_update(app, download_url).await
}

#[tauri::command]
fn save_theme_color(state: State<AppState>, color: String, persist: Option<bool>) -> Result<String, String> {
    let norm = state.set_theme_color(&color);
    if persist.unwrap_or(true) {
        let mut cfg = config::load_config();
        cfg.theme_color = norm.clone();
        config::save_config(&cfg)?;
    }
    Ok(norm)
}

#[tauri::command]
fn save_sensing_config(state: State<AppState>, sensing: SensingConfig) -> Result<AppConfig, String> {
    let mut cfg = config::load_config();
    cfg.sensing = sensing.clone();
    config::save_config(&cfg)?;
    state.set_sensing(sensing);
    Ok(cfg)
}

#[tauri::command]
fn get_mic_level(state: State<AppState>) -> f32 {
    state.get_mic_level()
}

#[tauri::command]
async fn preview_tts_voice(
    engine: String,
    voice: String,
    text: Option<String>,
    reuse_llm: Option<bool>,
    base_url: Option<String>,
    api_key: Option<String>,
    model: Option<String>,
) -> Result<(), String> {
    let full = config::load_config();
    let mut cfg = full.voice;
    cfg.tts_engine = engine.clone();
    cfg.tts_voice = voice.clone();
    if let Some(r) = reuse_llm {
        cfg.tts_reuse_llm = r;
    }
    if let Some(u) = base_url {
        cfg.tts_base_url = u;
    }
    if let Some(k) = api_key {
        cfg.tts_api_key = k;
    }
    if let Some(m) = model {
        cfg.tts_model = m;
    }
    let sample = text
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("你好呀，我是小橘，随时为你待命。");
    if cfg.tts_engine.trim() == "custom_api" {
        let (eff_base, eff_key) = if cfg.tts_reuse_llm {
            (full.llm.base_url.as_str(), full.llm.api_key.as_str())
        } else {
            (cfg.tts_base_url.as_str(), cfg.tts_api_key.as_str())
        };
        voice::edge_tts::speak_custom_tts(
            sample,
            eff_base,
            eff_key,
            &cfg.tts_model,
            &cfg.tts_voice,
        )
        .await?;
        return Ok(());
    }
    voice::pipeline::speak_with_system_tts(sample, &cfg).await;
    Ok(())
}

#[tauri::command]
fn save_server_port(port: u16) -> Result<AppConfig, String> {
    if port < 1024 {
        return Err("端口范围需在 1024 ~ 65535 之间".into());
    }
    let mut cfg = config::load_config();
    cfg.server_port = port;
    config::save_config(&cfg)?;
    Ok(cfg)
}

#[tauri::command]
fn save_llm_config(llm: LlmConfig, workspace_root: Option<String>) -> Result<AppConfig, String> {
    let mut cfg = config::load_config();
    cfg.llm = llm;
    if let Some(ws) = workspace_root {
        if !ws.trim().is_empty() {
            cfg.workspace_root = ws.trim().to_string();
        }
    }
    config::save_config(&cfg)?;
    Ok(cfg)
}

#[tauri::command]
fn apply_llm_preset_cmd(preset: String) -> Result<LlmConfig, String> {
    let mut cfg = config::load_config();
    cfg.llm = config::apply_llm_preset(&preset, &cfg.llm);
    config::save_config(&cfg)?;
    Ok(cfg.llm)
}

#[tauri::command]
fn import_mcp_servers(raw_json: String) -> Result<Vec<McpServerEntry>, String> {
    let parsed = config::parse_mcp_json(&raw_json)?;
    let mut cfg = config::load_config();
    for entry in parsed {
        if let Some(existing) = cfg.mcp_servers.iter_mut().find(|e| e.name == entry.name) {
            *existing = entry;
        } else {
            cfg.mcp_servers.push(entry);
        }
    }
    config::save_config(&cfg)?;
    Ok(cfg.mcp_servers)
}

#[tauri::command]
fn get_pet_bond() -> daily_report::PetBondState {
    daily_report::get_pet_bond()
}

#[tauri::command]
fn set_pet_accessory(
    state: State<'_, AppState>,
    accessory: String,
) -> Result<daily_report::PetBondState, String> {
    let bond = daily_report::set_pet_accessory(&accessory)?;
    if let Ok(v) = serde_json::to_value(&bond) {
        state.broadcast("pet_bond", v);
    }
    Ok(bond)
}

#[tauri::command]
fn add_mcp_server_form(
    name: String,
    transport: String,
    url: Option<String>,
    token: Option<String>,
    command: Option<String>,
    args_str: Option<String>,
) -> Result<Vec<McpServerEntry>, String> {
    let clean_name = name.trim().to_string();
    if clean_name.is_empty() {
        return Err("请填写服务名称（如 home_assistant）".into());
    }
    let clean_transport = if transport.trim().eq_ignore_ascii_case("stdio") {
        "stdio".to_string()
    } else {
        "http".to_string()
    };
    let entry = if clean_transport == "http" {
        let u = url.unwrap_or_default().trim().to_string();
        if u.is_empty() || (!u.starts_with("http://") && !u.starts_with("https://")) {
            return Err("请填写完整的 http:// 或 https:// 服务地址".into());
        }
        let mut headers = std::collections::HashMap::new();
        let tok = token.unwrap_or_default().trim().to_string();
        if !tok.is_empty() {
            let auth_val = if tok.to_lowercase().starts_with("bearer ") {
                tok
            } else {
                format!("Bearer {}", tok)
            };
            headers.insert("Authorization".into(), auth_val);
        }
        McpServerEntry {
            name: clean_name,
            transport: "http".into(),
            command: None,
            args: Vec::new(),
            url: Some(u),
            headers,
            enabled: true,
        }
    } else {
        let cmd = command.unwrap_or_default().trim().to_string();
        if cmd.is_empty() {
            return Err("请填写本地启动命令（如 npx / uvx）".into());
        }
        let args: Vec<String> = args_str
            .unwrap_or_default()
            .split_whitespace()
            .map(|s| s.to_string())
            .collect();
        McpServerEntry {
            name: clean_name,
            transport: "stdio".into(),
            command: Some(cmd),
            args,
            url: None,
            headers: std::collections::HashMap::new(),
            enabled: true,
        }
    };

    let mut cfg = config::load_config();
    if let Some(existing) = cfg.mcp_servers.iter_mut().find(|e| e.name == entry.name) {
        *existing = entry;
    } else {
        cfg.mcp_servers.push(entry);
    }
    config::save_config(&cfg)?;
    Ok(cfg.mcp_servers)
}

#[tauri::command]
fn import_local_agent_mcps() -> Result<serde_json::Value, String> {
    let Some(home) = dirs::home_dir() else {
        return Err("无法定位用户目录".into());
    };
    let mut candidates: Vec<(&'static str, std::path::PathBuf)> = vec![
        ("Cursor", home.join(".cursor").join("mcp.json")),
        ("Claude Code", home.join(".claude.json")),
        ("Windsurf", home.join(".codeium").join("windsurf").join("mcp_config.json")),
        ("Antigravity", home.join(".gemini").join("antigravity").join("mcp_config.json")),
    ];
    #[cfg(target_os = "macos")]
    candidates.push((
        "Claude Desktop",
        home.join("Library")
            .join("Application Support")
            .join("Claude")
            .join("claude_desktop_config.json"),
    ));
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("APPDATA") {
        candidates.push((
            "Claude Desktop",
            std::path::PathBuf::from(appdata)
                .join("Claude")
                .join("claude_desktop_config.json"),
        ));
    }

    let mut cfg = config::load_config();
    let mut imported_count: usize = 0;
    let mut sources: Vec<String> = Vec::new();

    for (label, path) in candidates {
        let Ok(raw) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(entries) = config::parse_mcp_json(&raw) else {
            continue;
        };
        let mut added_from_src = 0usize;
        for entry in entries {
            // Skip XiaoJu Desk's own loopback MCP endpoint to avoid self-recursion
            let is_self_name = entry.name.to_lowercase().contains("xiaoju");
            let is_self_url = entry
                .url
                .as_deref()
                .map(|u| u.contains("127.0.0.1") && u.ends_with("/mcp"))
                .unwrap_or(false);
            if is_self_name || is_self_url {
                continue;
            }
            if let Some(existing) = cfg.mcp_servers.iter_mut().find(|e| e.name == entry.name) {
                *existing = entry;
            } else {
                cfg.mcp_servers.push(entry);
            }
            added_from_src += 1;
            imported_count += 1;
        }
        if added_from_src > 0 {
            sources.push(format!("{}({})", label, added_from_src));
        }
    }

    if imported_count > 0 {
        config::save_config(&cfg)?;
    }
    Ok(serde_json::json!({
        "imported_count": imported_count,
        "sources": sources,
        "servers": cfg.mcp_servers
    }))
}

#[tauri::command]
fn delete_mcp_server(name: String) -> Result<Vec<McpServerEntry>, String> {
    let target = name.trim();
    if target.is_empty() {
        return Err("服务名称不能为空".into());
    }
    let mut cfg = config::load_config();
    let before = cfg.mcp_servers.len();
    cfg.mcp_servers.retain(|e| e.name != target);
    if cfg.mcp_servers.len() == before {
        return Err(format!("未找到 MCP 服务: {}", target));
    }
    config::save_config(&cfg)?;
    Ok(cfg.mcp_servers)
}

#[tauri::command]
async fn dispatch_agent_task(
    state: State<'_, AppState>,
    agent: String,
    prompt: String,
    workdir: Option<String>,
) -> Result<serde_json::Value, String> {
    dispatch::spawn_agent_dispatch(
        state.inner().clone(),
        &agent,
        prompt,
        workdir,
        String::new(),
        false,
    )
}

#[tauri::command]
async fn followup_agent_task(
    state: State<'_, AppState>,
    prompt: String,
) -> Result<serde_json::Value, String> {
    dispatch::followup_last_task(state.inner().clone(), prompt)
}

#[tauri::command]
fn get_voice_models() -> Vec<VoiceModelInfo> {
    voice::model_manager::list_models()
}

#[tauri::command]
async fn download_voice_model(
    state: State<'_, AppState>,
    model_id: String,
    use_cn_mirror: Option<bool>,
) -> Result<serde_json::Value, String> {
    let cn = use_cn_mirror.unwrap_or_else(|| config::load_config().voice.use_cn_mirror);
    voice::model_manager::spawn_download_model(state.inner().clone(), model_id, cn)
}

#[tauri::command]
fn delete_voice_model(model_id: String) -> Result<String, String> {
    voice::model_manager::delete_model(&model_id)
}

#[tauri::command]
fn save_voice_config(state: State<AppState>, voice: VoiceConfig) -> Result<AppConfig, String> {
    let mut cfg = config::load_config();
    cfg.voice = voice;
    config::save_config(&cfg)?;
    voice::daemon::restart_voice_daemon(state.inner().clone());
    Ok(cfg)
}

#[tauri::command]
async fn simulate_voice_utterance(
    state: State<'_, AppState>,
    text: String,
    speak: Option<bool>,
) -> Result<VoicePipelineState, String> {
    Ok(voice::pipeline::handle_voice_utterance(
        state.inner().clone(),
        text,
        speak.unwrap_or(false),
    )
    .await)
}

#[tauri::command]
async fn ask_llm(prompt: String, system: Option<String>) -> Result<String, String> {
    let cfg = config::load_config().llm;
    let sys = system.unwrap_or_else(|| "你是小橘桌面助手，用简短自然的中文回复。".into());
    llm::chat_completion(&cfg, &sys, &prompt).await
}

#[tauri::command]
async fn list_mcp_client_tools(server_name: String) -> Result<serde_json::Value, String> {
    let cfg = config::load_config();
    let entry = cfg
        .mcp_servers
        .iter()
        .find(|e| e.name == server_name)
        .ok_or("未找到该 MCP Server")?;
    mcp_client::list_server_tools(entry).await
}

#[tauri::command]
async fn call_mcp_client_tool(
    server_name: String,
    tool_name: String,
    arguments: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let cfg = config::load_config();
    let entry = cfg
        .mcp_servers
        .iter()
        .find(|e| e.name == server_name)
        .ok_or("未找到该 MCP Server")?;
    mcp_client::call_server_tool(entry, &tool_name, arguments).await
}

#[tauri::command]
fn get_hook_statuses() -> Vec<HookStatus> {
    hooks::get_all_hook_statuses()
}

#[tauri::command]
fn get_discovered_agents() -> Vec<agent_registry::DiscoveredAgent> {
    agent_registry::discover_local_agents()
}

#[tauri::command]
fn get_diagnostics_report(state: State<AppState>) -> String {
    diagnostics::build_diagnostics_markdown(state.inner())
}

#[tauri::command]
fn copy_diagnostics_report(state: State<AppState>) -> Result<(), String> {
    diagnostics::copy_diagnostics_to_clipboard(state.inner())
}

#[tauri::command]
fn export_diagnostics_report(state: State<AppState>) -> Result<String, String> {
    diagnostics::export_diagnostics_file(state.inner())
}

#[tauri::command]
fn install_tool_hook(tool: String) -> Result<String, String> {
    hooks::install_hook(&tool)
}

#[tauri::command]
fn uninstall_tool_hook(tool: String) -> Result<String, String> {
    hooks::uninstall_hook(&tool)
}

#[tauri::command]
fn music_control(action: String) -> bool {
    media::send_media_command(&action)
}

#[tauri::command]
fn test_vr_icons(state: State<AppState>) {
    state.set_app_busy("antigravity", true, 60.0);
    state.set_app_busy("codex", true, 60.0);
    state.set_app_busy("gemini", true, 60.0);
    let st = state.inner().clone();
    tauri::async_runtime::spawn(async move {
        let samples = [
            ("antigravity", "tool", "› read apps/oled-display/index.html"),
            ("antigravity", "tool", "› edit drawEyesLockscreen HUD"),
            ("codex", "tool", "› run cargo tauri build --bundles app"),
            ("antigravity", "reply", "✓ 编译通过，正在同步到 OLED 副屏…"),
        ];
        for (app, kind, msg) in samples {
            st.push_agent_log(app, kind, msg);
            tokio::time::sleep(std::time::Duration::from_millis(650)).await;
        }
    });
}

#[tauri::command]
fn test_approval_popup(state: State<AppState>) {
    state.push_approval(ApprovalRequest {
        id: format!("demo-{}", now_secs() as u64),
        app: "claude".into(),
        tool: "Bash".into(),
        summary: "rm -rf dist/ && git push --force origin main".into(),
        ts: now_secs(),
        options: Vec::new(),
        risk: "high".into(),
        queue_len: 0,
    });
}

#[tauri::command]
fn test_multi_option_approval(state: State<AppState>) {
    state.push_approval(ApprovalRequest {
        id: format!("demo-opt-{}", now_secs() as u64),
        app: "claude".into(),
        tool: "方案拍板".into(),
        summary: "缓存层重构：请选择本次落地方案".into(),
        ts: now_secs(),
        options: vec![
            "方案A：保留兼容渐进迁移".into(),
            "方案B：彻底重写轻量化".into(),
            "暂缓，先补单元测试".into(),
        ],
        risk: "medium".into(),
        queue_len: 0,
    });
}

#[tauri::command]
fn test_dashboard_card(state: State<AppState>) {
    state.set_dashboard_card(Some(DashboardCard {
        id: format!("card-demo-{}", now_secs() as u64),
        title: "CI 构建与测试".into(),
        body: "cargo test · 18 passed · 正在打包 Release".into(),
        level: "success".into(),
        progress: Some(78),
        app: "mcp".into(),
        ts: now_secs(),
        ttl: 30.0,
    }));
}

#[tauri::command]
fn test_node_alert(state: State<AppState>) {
    let now = now_secs();
    let alerts = vec!["PVE-Home CPU 96%".to_string(), "NAS 磁盘 94%".to_string()];
    let mut snap = state.get_sys_snapshot();
    snap["alerts"] = serde_json::json!(alerts);
    state.set_sys_snapshot(snap);
    state.broadcast(
        "node_alert",
        serde_json::json!({
            "alerts": alerts,
            "newly_triggered": ["PVE-Home CPU 96%"],
            "ts": now
        }),
    );
    let cfg = config::load_config();
    if cfg.node_alerts.speak_on_alert {
        let msg = "注意，节点告警测试：PVE-Home CPU 96%，NAS 磁盘 94%".to_string();
        let vcfg = cfg.voice.clone();
        let st_bg = state.inner().clone();
        tauri::async_runtime::spawn(async move {
            voice::pipeline::speak_with_stage(&st_bg, &msg, &vcfg).await;
        });
    }
}

#[tauri::command]
fn get_daily_report() -> serde_json::Value {
    daily_report::get_report_json()
}

#[tauri::command]
fn save_lan_auth_enabled(state: State<AppState>, enabled: bool) -> Result<AppConfig, String> {
    let mut cfg = config::load_config();
    cfg.lan_auth_enabled = enabled;
    if cfg.lan_pair_token.trim().is_empty() {
        cfg.lan_pair_token = config::generate_lan_token();
    }
    config::save_config(&cfg)?;
    state.set_lan_auth(cfg.lan_auth_enabled, std::mem::take(&mut cfg.lan_pair_token));
    Ok(cfg)
}

#[tauri::command]
fn rotate_lan_pair_token(state: State<AppState>) -> Result<AppConfig, String> {
    let mut cfg = config::load_config();
    cfg.lan_pair_token = config::generate_lan_token();
    config::save_config(&cfg)?;
    state.set_lan_auth(cfg.lan_auth_enabled, std::mem::take(&mut cfg.lan_pair_token));
    Ok(cfg)
}

#[tauri::command]
fn save_node_alert_config(node_alerts: NodeAlertConfig) -> Result<AppConfig, String> {
    let mut cfg = config::load_config();
    cfg.node_alerts = node_alerts;
    config::save_config(&cfg)?;
    Ok(cfg)
}

#[tauri::command]
fn clear_test_state(state: State<AppState>) {
    state.set_app_busy("", false, 60.0);
    state.clear_all_approvals();
    state.set_dashboard_card(None);
    let mut snap = state.get_sys_snapshot();
    snap["alerts"] = serde_json::json!([]);
    state.set_sys_snapshot(snap);
    state.broadcast(
        "node_alert",
        serde_json::json!({
            "alerts": [],
            "newly_triggered": [],
            "cleared": true,
            "ts": now_secs()
        }),
    );
}

pub fn run() {
    let lan_ip = local_ip_address::local_ip()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let cfg_port = config::load_config().server_port;
    let port = if cfg_port >= 1024 {
        cfg_port
    } else {
        xiaoju_core::default_server_port()
    };
    let app_state = AppState::new(port, lan_ip);
    let srv_state = app_state.clone();
    let busy_state = app_state.clone();
    let quota_state = app_state.clone();
    let notify_state = app_state.clone();
    let presence_state = app_state.clone();
    let media_state = app_state.clone();
    let sysmon_state = app_state.clone();
    let sensor_state = app_state.clone();
    let voice_state = app_state.clone();

    let app = tauri::Builder::default()
        .manage(app_state)
        .setup(move |app| {
            tauri::async_runtime::spawn(async move {
                server::run_server(srv_state).await;
            });
            tauri::async_runtime::spawn(async move {
                agents::spawn_busy_watcher(busy_state);
                agents::spawn_quota_watcher(quota_state);
                agents::spawn_mac_notify_watcher(notify_state);
                presence::spawn_presence_watcher(presence_state.clone());
                presence::spawn_desktop_interaction_watcher(presence_state);
                media::spawn_media_watchers(media_state);
                sysmon::spawn_sysmon_watcher(sysmon_state);
                sensors::spawn_ambient_sensors(sensor_state);
                telemetry::spawn_startup_check();
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                voice::daemon::restart_voice_daemon(voice_state);
            });

            let open_item =
                MenuItem::with_id(app, "open_settings", "打开控制台与二维码", true, None::<&str>)?;
            let quit_item =
                MenuItem::with_id(app, "quit", "退出 XiaoJu Desk", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &quit_item])?;

            let mut tray = TrayIconBuilder::new()
                .menu(&menu)
                .show_menu_on_left_click(cfg!(target_os = "macos"));
            #[cfg(target_os = "macos")]
            {
                if let Ok(icon) =
                    tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))
                {
                    tray = tray.icon_templated(icon);
                }
            }
            #[cfg(not(target_os = "macos"))]
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.on_tray_icon_event(|tray, event| {
                #[cfg(target_os = "macos")]
                let _ = (tray, event);
                #[cfg(not(target_os = "macos"))]
                if let tauri::tray::TrayIconEvent::Click {
                    button: tauri::tray::MouseButton::Left,
                    button_state: tauri::tray::MouseButtonState::Up,
                    ..
                } = event
                {
                    open_or_focus_settings(tray.app_handle());
                }
            })
            .on_menu_event(|app_handle, event| match event.id.as_ref() {
                "open_settings" => open_or_focus_settings(app_handle),
                "quit" => {
                    daily_report::flush_now();
                    voice::daemon::stop_voice_daemon();
                    lifecycle::kill_all_managed_children();
                    app_handle.exit(0);
                }
                _ => {}
            })
            .build(app)?;

            open_or_focus_settings(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "settings" {
                if let tauri::WindowEvent::CloseRequested { .. } = event {
                    // Destroy the WebView window on close to free WebView2 / WebKit RAM (~100-200 MB);
                    // RunEvent::ExitRequested keeps the tray app alive and open_or_focus_settings recreates it.
                    #[cfg(target_os = "macos")]
                    let _ = window
                        .app_handle()
                        .set_activation_policy(tauri::ActivationPolicy::Accessory);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_desktop_summary,
            retry_listener,
            get_app_config,
            get_autostart_enabled,
            set_autostart_enabled,
            get_installed_music_players,
            save_preferred_music_player,
            statistics_available,
            save_telemetry_enabled,
            check_for_updates,
            get_update_status,
            install_downloaded_update,
            save_theme_color,
            save_sensing_config,
            get_mic_level,
            preview_tts_voice,
            save_server_port,
            save_llm_config,
            apply_llm_preset_cmd,
            import_mcp_servers,
            add_mcp_server_form,
            import_local_agent_mcps,
            delete_mcp_server,
            get_pet_bond,
            set_pet_accessory,
            dispatch_agent_task,
            followup_agent_task,
            get_voice_models,
            download_voice_model,
            delete_voice_model,
            save_voice_config,
            simulate_voice_utterance,
            ask_llm,
            list_mcp_client_tools,
            call_mcp_client_tool,
            get_hook_statuses,
            get_discovered_agents,
            get_diagnostics_report,
            copy_diagnostics_report,
            export_diagnostics_report,
            install_tool_hook,
            uninstall_tool_hook,
            music_control,
            test_vr_icons,
            test_approval_popup,
            test_multi_option_approval,
            test_dashboard_card,
            test_node_alert,
            get_daily_report,
            save_lan_auth_enabled,
            rotate_lan_pair_token,
            save_node_alert_config,
            clear_test_state
        ])
        .build(tauri::generate_context!())
        .expect("error while building XiaoJu Desk");

    app.run(|_app_handle, event| match event {
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen { .. } => {
            open_or_focus_settings(_app_handle);
        }
        tauri::RunEvent::ExitRequested { api, code, .. } => {
            // Closing the settings window destroys WebView to save RAM, but keeps the tray app alive.
            if code.is_none() {
                api.prevent_exit();
            } else {
                daily_report::flush_now();
                voice::daemon::stop_voice_daemon();
                lifecycle::kill_all_managed_children();
            }
        }
        tauri::RunEvent::Exit => {
            daily_report::flush_now();
            voice::daemon::stop_voice_daemon();
            lifecycle::kill_all_managed_children();
        }
        _ => {}
    });
}

#[tauri::command]
fn get_autostart_enabled() -> bool {
    lifecycle::is_autostart_enabled()
}

#[tauri::command]
fn set_autostart_enabled(enabled: bool) -> Result<bool, String> {
    lifecycle::set_autostart_enabled(enabled)
}

#[tauri::command]
fn get_installed_music_players() -> Vec<music_adapter::DetectedMusicPlayer> {
    music_adapter::detect_installed_music_players()
}

#[tauri::command]
fn save_preferred_music_player(player: String) -> Result<String, String> {
    let norm = match player.trim().to_lowercase().as_str() {
        "netease" | "qqmusic" | "spotify" | "apple_music" | "metrolist" | "youtube_music" => {
            player.trim().to_lowercase()
        }
        _ => "auto".to_string(),
    };
    let mut cfg = config::load_config();
    cfg.preferred_music_player = norm.clone();
    config::save_config(&cfg)?;
    Ok(norm)
}
