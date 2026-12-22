mod agents;
mod config;
mod discovery;
mod dispatch;
mod hooks;
mod llm;
mod mcp;
mod mcp_client;
mod media;
mod presence;
mod server;
mod state;
mod voice;

use qrcode::render::svg;
use qrcode::QrCode;
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder,
};
use xiaoju_core::{
    AppConfig, ApprovalRequest, DesktopSummary, LlmConfig, McpServerEntry, VoiceConfig,
    VoiceModelInfo, VoicePipelineState,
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
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html".into()))
        .title("XiaoJu Desk 控制台")
        .inner_size(920.0, 760.0)
        .resizable(true)
        .build();
}

#[tauri::command]
fn get_desktop_summary(state: State<AppState>) -> DesktopSummary {
    let lan_url = state.lan_url();
    let mcp_endpoint = format!("{}/mcp", state.local_url());
    let busy = state.active_busy_state();
    let (ai_quotas, pending_approval, music, last_task, mut voice_state) = state
        .inner
        .read()
        .map(|g| {
            (
                g.ai_quotas.clone(),
                g.pending_approval.clone(),
                g.music_state.clone(),
                g.last_task.clone(),
                g.voice_state.clone(),
            )
        })
        .unwrap_or_else(|_| {
            (
                serde_json::json!({}),
                None,
                Default::default(),
                None,
                Default::default(),
            )
        });
    voice_state.models_ready = voice::model_manager::are_core_models_ready();
    DesktopSummary {
        qr_svg: make_qr_svg(&lan_url),
        lan_url,
        mcp_endpoint,
        active_apps: busy.apps,
        ai_quotas,
        pending_approval,
        music,
        last_task,
        voice_state,
        port: state.port,
    }
}

#[tauri::command]
fn get_app_config() -> AppConfig {
    config::load_config()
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
fn open_mini_oled_window(app: AppHandle, state: State<AppState>) {
    if let Some(win) = app.get_webview_window("mini-oled") {
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    if let Ok(parsed) = state.local_url().parse() {
        let _ = WebviewWindowBuilder::new(&app, "mini-oled", WebviewUrl::External(parsed))
            .title("XiaoJu OLED")
            .inner_size(460.0, 220.0)
            .always_on_top(true)
            .resizable(true)
            .build();
    }
}

#[tauri::command]
fn test_vr_icons(state: State<AppState>) {
    state.set_app_busy("antigravity", true, 60.0);
    state.set_app_busy("codex", true, 60.0);
    state.set_app_busy("gemini", true, 60.0);
}

#[tauri::command]
fn test_approval_popup(state: State<AppState>) {
    state.push_approval(ApprovalRequest {
        id: format!("demo-{}", now_secs() as u64),
        app: "claude".into(),
        tool: "Bash".into(),
        summary: "git push origin main".into(),
        ts: now_secs(),
    });
}

#[tauri::command]
fn clear_test_state(state: State<AppState>) {
    state.set_app_busy("", false, 60.0);
    if let Ok(mut guard) = state.inner.write() {
        guard.pending_approval = None;
    }
}

pub fn run() {
    let lan_ip = local_ip_address::local_ip()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| "127.0.0.1".to_string());
    let app_state = AppState::new(8088, lan_ip);
    let srv_state = app_state.clone();
    let busy_state = app_state.clone();
    let quota_state = app_state.clone();
    let presence_state = app_state.clone();
    let media_state = app_state.clone();
    let voice_state = app_state.clone();

    tauri::Builder::default()
        .manage(app_state)
        .setup(move |app| {
            tauri::async_runtime::spawn(async move {
                server::run_server(srv_state).await;
            });
            tauri::async_runtime::spawn(async move {
                agents::spawn_busy_watcher(busy_state);
                agents::spawn_quota_watcher(quota_state);
                presence::spawn_presence_watcher(presence_state);
                media::spawn_media_watchers(media_state);
                discovery::spawn_mdns_advertiser(8088);
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
                voice::daemon::restart_voice_daemon(voice_state);
            });

            let open_item =
                MenuItem::with_id(app, "open_settings", "打开控制台与二维码", true, None::<&str>)?;
            let mini_item =
                MenuItem::with_id(app, "open_mini", "打开桌面迷你 OLED 小窗", true, None::<&str>)?;
            let quit_item =
                MenuItem::with_id(app, "quit", "退出 XiaoJu Desk", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open_item, &mini_item, &quit_item])?;

            let mut tray = TrayIconBuilder::new().menu(&menu);
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.on_menu_event(|app_handle, event| match event.id.as_ref() {
                "open_settings" => open_or_focus_settings(app_handle),
                "open_mini" => {
                    let st = app_handle.state::<AppState>();
                    open_mini_oled_window(app_handle.clone(), st);
                }
                "quit" => {
                    voice::daemon::stop_voice_daemon();
                    app_handle.exit(0);
                }
                _ => {}
            })
            .build(app)?;

            open_or_focus_settings(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_desktop_summary,
            get_app_config,
            save_llm_config,
            apply_llm_preset_cmd,
            import_mcp_servers,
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
            install_tool_hook,
            uninstall_tool_hook,
            music_control,
            open_mini_oled_window,
            test_vr_icons,
            test_approval_popup,
            clear_test_state
        ])
        .run(tauri::generate_context!())
        .expect("error while running XiaoJu Desk");
}
