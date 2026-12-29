use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentBusyEntry {
    pub ts: f64,
    pub ttl: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentBusyState {
    pub active: bool,
    pub app: String,
    pub apps: Vec<String>,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApprovalRequest {
    pub id: String,
    pub app: String,
    pub tool: String,
    pub summary: String,
    pub ts: f64,
    /// Optional custom choice buttons (e.g. ["方案 A", "方案 B", "方案 C"]).
    /// Empty means classic binary ["deny", "allow"] approval.
    #[serde(default)]
    pub options: Vec<String>,
    /// Risk level: "low" | "medium" | "high"
    #[serde(default)]
    pub risk: String,
    /// Total pending approvals in FIFO queue including this one.
    #[serde(default)]
    pub queue_len: usize,
}

/// Pure risk classifier for approval requests based on tool name and command/summary.
pub fn classify_approval_risk(tool: &str, summary: &str) -> String {
    let hay = format!("{} {}", tool, summary).to_lowercase();
    let high_markers = [
        "rm -rf", "rm -r ", "rm -fr", "git push --force", "git push -f",
        "git reset --hard", "drop table", "drop database", "truncate ",
        "chmod 777", "sudo ", ".env", "id_rsa", "credentials", "secret",
        "mkfs", "dd if=", "shutdown", "reboot", "kill -9", "pkill ",
        "delete", "destroy", "wipe", "format ", "deploy", "prod",
    ];
    if high_markers.iter().any(|m| hay.contains(m)) {
        return "high".into();
    }
    let low_markers = [
        "git status", "git diff", "git log", "cargo check", "cargo test",
        "npm test", "pytest", "ls ", "cat ", "head ", "tail ", "pwd",
        "rg ", "grep ", "find ", "read_file", "glob", "list_", "get_",
    ];
    let t_low = tool.trim().to_lowercase();
    if matches!(t_low.as_str(), "read" | "glob" | "grep" | "ls" | "webfetch" | "websearch")
        || low_markers.iter().any(|m| hay.contains(m))
    {
        return "low".into();
    }
    "medium".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DashboardCard {
    pub id: String,
    pub title: String,
    pub body: String,
    /// "info" | "success" | "warn" | "error"
    #[serde(default)]
    pub level: String,
    /// Optional 0..=100 progress bar
    #[serde(default)]
    pub progress: Option<u8>,
    #[serde(default)]
    pub app: String,
    pub ts: f64,
    pub ttl: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApprovalDecision {
    pub status: String,
    pub decision: String,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FollowupHint {
    pub active: bool,
    pub app: String,
    pub summary: String,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ActiveDispatchTask {
    pub id: String,
    pub agent: String,
    pub app: String,
    pub prompt: String,
    pub progress: String,
    pub started_at: f64,
    pub updated_at: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PetEvent {
    pub event: String,
    pub count: u32,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicState {
    pub state: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
    pub elapsed: f64,
    pub index: u32,
    pub queue_len: u32,
    pub lyrics: Vec<(f64, String)>,
    pub has_cover: bool,
    pub cover_id: String,
    pub ts: f64,
    pub client_name: String,
    #[serde(default)]
    pub media_kind: String,
    #[serde(default)]
    pub video_platform: String,
}

impl Default for MusicState {
    fn default() -> Self {
        Self {
            state: "stopped".into(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            duration: 0.0,
            elapsed: 0.0,
            index: 0,
            queue_len: 0,
            lyrics: Vec::new(),
            has_cover: false,
            cover_id: String::new(),
            ts: 0.0,
            client_name: String::new(),
            media_kind: String::new(),
            video_platform: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LiveBeat {
    pub energy: f64,
    pub beat: f64,
    pub bands: Vec<f64>,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SystemVolumeState {
    pub volume: u8,
    pub muted: bool,
    #[serde(default)]
    pub output_device: String,
    #[serde(default)]
    pub output_kind: String,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DesktopInteractionState {
    /// Normalized cursor X on main display: -1.0 (left) .. 1.0 (right)
    pub cursor_x: f32,
    /// Normalized cursor Y on main display: -1.0 (top) .. 1.0 (bottom)
    pub cursor_y: f32,
    /// Whether cursor moved recently
    pub cursor_active: bool,
    /// Typing cadence intensity: 0.0 (idle) .. 1.0 (rapid flow)
    pub typing_intensity: f32,
    /// Monotonic counter incremented when fresh typing bursts are detected
    pub typing_pulse: u32,
    /// True briefly when user pauses right after active typing ("thinking pause")
    pub thinking_pause: bool,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MicActivityState {
    /// "idle" | "dictation" | "meeting"
    pub mode: String,
    pub app: String,
    pub mic_in_use: bool,
    pub camera_in_use: bool,
    #[serde(default)]
    pub mic_muted: bool,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ForegroundAppState {
    pub app: String,
    pub bundle: String,
    /// `"normal"` | `"coding"` | `"gaming"` | `"reading"` | `"creative"`
    pub category: String,
    pub is_fullscreen: bool,
    #[serde(default)]
    pub icon_key: String,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FocusModeState {
    pub active: bool,
    /// `"off"` | `"dnd"` | `"work"` | `"sleep"` | `"personal"` | `"priority"` | `"alarms"`
    pub mode: String,
    pub label: String,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PowerNetState {
    pub rx_bps: u64,
    pub tx_bps: u64,
    pub has_battery: bool,
    pub battery_pct: u8,
    pub charging: bool,
    pub plugged_in: bool,
    #[serde(default)]
    pub battery_rem_min: Option<u32>,
    #[serde(default)]
    pub battery_watts: Option<f32>,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PeripheralEvent {
    /// `"headphones"` | `"gamepad"` | `"mouse"` | `"keyboard"`
    pub kind: String,
    pub name: String,
    pub battery: Option<u8>,
    pub connected: bool,
    pub ts: f64,
}

/// Unified transient ambient notice for OLED NoticeQueue (L2) and P0/P1 alerts.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AmbientNotice {
    pub id: String,
    /// `"bt_low"` | `"usb_mount"` | `"usb_eject"` | `"clipboard"` | `"build_done"`
    /// | `"download_done"` | `"calendar_soon"` | `"calendar_now"` | `"audio_switch"` | `"thermal"`
    pub kind: String,
    /// 0 = P0 strong interrupt, 1 = P1 gentle toast, 2 = P2 silent status
    pub priority: u8,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    /// Optional interactive action: `""` | `"clipboard_qr"` | `"eject_volume"` | `"open_url"`
    #[serde(default)]
    pub action_kind: String,
    #[serde(default)]
    pub action_payload: String,
    pub ttl_ms: u32,
    #[serde(default)]
    pub cooldown_key: String,
    #[serde(default)]
    pub cooldown_sec: u32,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ThermalGpuState {
    /// `"nominal"` | `"fair"` | `"serious"` | `"critical"`
    pub thermal_level: String,
    #[serde(default)]
    pub cpu_temp_c: Option<f32>,
    #[serde(default)]
    pub gpu_util_pct: Option<u8>,
    #[serde(default)]
    pub gpu_mem_used_mb: Option<u64>,
    #[serde(default)]
    pub gpu_mem_total_mb: Option<u64>,
    #[serde(default)]
    pub gpu_temp_c: Option<f32>,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnreadBadgeItem {
    pub app: String,
    pub label: String,
    pub count: u32,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnreadBadgesState {
    pub items: Vec<UnreadBadgeItem>,
    pub total: u32,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CalendarNextState {
    pub has_next: bool,
    pub title: String,
    pub start_ts: f64,
    pub minutes_until: i64,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub meeting_url: String,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DevContextState {
    #[serde(default)]
    pub repo_name: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub dirty_count: u32,
    #[serde(default)]
    pub docker_running: u32,
    #[serde(default)]
    pub active_build: Option<String>,
    #[serde(default)]
    pub download_active: bool,
    #[serde(default)]
    pub download_name: String,
    #[serde(default)]
    pub download_bps: u64,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClipboardRelayState {
    pub seq: u64,
    /// `"url"` | `"otp"` | `"text"`
    pub kind: String,
    pub preview: String,
    pub full_text: String,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DisplayEnvState {
    pub dark_mode: bool,
    #[serde(default)]
    pub brightness_pct: Option<u8>,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LastAgentTask {
    pub agent: String,
    pub app: String,
    pub workdir: String,
    pub session_id: String,
    pub prompt: String,
    pub summary: String,
    pub raw_tail: String,
    pub ok: bool,
    pub finished_at: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    pub preset: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            preset: "gemini".into(),
            base_url: "generativelanguage.googleapis.com/v1beta/openai".into(),
            model: "gemini-2.5-flash".into(),
            api_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpServerEntry {
    pub name: String,
    pub transport: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
    #[serde(default)]
    pub headers: std::collections::HashMap<String, String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceModelInfo {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub size_mb: u32,
    pub artifact: String,
    pub local_dir: String,
    pub required_files: Vec<String>,
    pub installed: bool,
    pub downloading: bool,
    pub progress_pct: u8,
    pub error: Option<String>,
}

fn default_asr_mode() -> String {
    "local".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceConfig {
    pub enabled: bool,
    pub wake_word: String,
    pub tts_engine: String,
    pub tts_voice: String,
    pub followup_window_sec: u64,
    pub use_cn_mirror: bool,
    #[serde(default)]
    pub custom_mirror_base: String,
    #[serde(default = "default_asr_mode")]
    pub asr_mode: String,
    #[serde(default = "default_true")]
    pub asr_reuse_llm: bool,
    #[serde(default)]
    pub asr_base_url: String,
    #[serde(default)]
    pub asr_api_key: String,
    #[serde(default)]
    pub asr_model: String,
    #[serde(default = "default_true")]
    pub tts_reuse_llm: bool,
    #[serde(default)]
    pub tts_base_url: String,
    #[serde(default)]
    pub tts_api_key: String,
    #[serde(default)]
    pub tts_model: String,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            wake_word: "小橘".into(),
            tts_engine: "edge_tts".into(),
            tts_voice: "zh-CN-XiaoxiaoNeural".into(),
            followup_window_sec: 6,
            use_cn_mirror: true,
            custom_mirror_base: String::new(),
            asr_mode: "local".into(),
            asr_reuse_llm: true,
            asr_base_url: String::new(),
            asr_api_key: String::new(),
            asr_model: String::new(),
            tts_reuse_llm: true,
            tts_base_url: String::new(),
            tts_api_key: String::new(),
            tts_model: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoicePipelineState {
    pub status: String,
    pub last_transcript: String,
    pub last_reply: String,
    pub followup_remaining_sec: u64,
    pub models_ready: bool,
    #[serde(default)]
    pub mic_level: f32,
    pub ts: f64,
}

impl Default for VoicePipelineState {
    fn default() -> Self {
        Self {
            status: "idle".into(),
            last_transcript: String::new(),
            last_reply: String::new(),
            followup_remaining_sec: 0,
            models_ready: false,
            mic_level: 0.0,
            ts: 0.0,
        }
    }
}

pub fn default_server_port() -> u16 {
    8089
}

pub fn default_theme_color() -> String {
    "#29e3ff".into()
}

pub fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TelemetryConfig {
    #[serde(default)]
    pub statistics: Option<bool>,
    #[serde(default = "default_update_check")]
    pub enabled: bool,
    #[serde(default)]
    pub install_id: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub last_ping_day: String,
}

fn default_update_check() -> bool {
    option_env!("XIAOJU_UPDATE_ENDPOINT").is_some_and(|s| !s.trim().is_empty())
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: default_update_check(),
            statistics: None,
            install_id: String::new(),
            endpoint: String::new(),
            last_ping_day: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateCheckResult {
    pub current_ver: String,
    pub latest_ver: String,
    pub has_update: bool,
    pub force_update: bool,
    pub download_url: String,
    pub release_url: String,
    pub changelog: String,
    pub checked_at: f64,
    pub error: Option<String>,
}

fn default_clock_style() -> String {
    "analog".into()
}

fn default_night_start() -> u8 {
    23
}

fn default_night_end() -> u8 {
    7
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SensingConfig {
    #[serde(default = "default_true")]
    pub media_stage: bool,
    #[serde(default = "default_true")]
    pub foreground_props: bool,
    #[serde(default = "default_true")]
    pub power_net: bool,
    #[serde(default = "default_true")]
    pub peripherals: bool,
    #[serde(default = "default_true")]
    pub cursor_gaze: bool,
    #[serde(default = "default_true")]
    pub oled_pixel_shift: bool,
    #[serde(default = "default_true")]
    pub oled_night_dim: bool,
    #[serde(default)]
    pub standby_clock: bool,
    #[serde(default = "default_clock_style")]
    pub clock_style: String,
    #[serde(default)]
    pub auto_night_clock: bool,
    #[serde(default = "default_night_start")]
    pub night_start_hour: u8,
    #[serde(default = "default_night_end")]
    pub night_end_hour: u8,
    #[serde(default = "default_true")]
    pub thermal_gpu: bool,
    #[serde(default = "default_true")]
    pub calendar_unread: bool,
    #[serde(default = "default_true")]
    pub dev_context: bool,
    #[serde(default = "default_true")]
    pub clipboard_relay: bool,
    #[serde(default = "default_true")]
    pub auto_brightness_sync: bool,
}

impl Default for SensingConfig {
    fn default() -> Self {
        Self {
            media_stage: true,
            foreground_props: true,
            power_net: true,
            peripherals: true,
            cursor_gaze: true,
            oled_pixel_shift: true,
            oled_night_dim: true,
            standby_clock: false,
            clock_style: default_clock_style(),
            auto_night_clock: false,
            night_start_hour: default_night_start(),
            night_end_hour: default_night_end(),
            thermal_gpu: true,
            calendar_unread: true,
            dev_context: true,
            clipboard_relay: true,
            auto_brightness_sync: true,
        }
    }
}

fn default_preferred_player() -> String {
    "auto".into()
}

fn default_node_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CampNodeConfig {
    pub id: String,
    pub name: String,
    /// "probe" | "pve" | "glances" | "netdata"
    pub kind: String,
    pub url: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub node: String,
    #[serde(default = "default_node_enabled")]
    pub enabled: bool,
}

fn default_alert_cpu() -> u8 {
    90
}

fn default_alert_mem() -> u8 {
    90
}

fn default_alert_disk() -> u8 {
    92
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NodeAlertConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_alert_cpu")]
    pub cpu_threshold: u8,
    #[serde(default = "default_alert_mem")]
    pub mem_threshold: u8,
    #[serde(default = "default_alert_disk")]
    pub disk_threshold: u8,
    #[serde(default = "default_true")]
    pub alert_on_offline: bool,
    #[serde(default)]
    pub speak_on_alert: bool,
}

impl Default for NodeAlertConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            cpu_threshold: default_alert_cpu(),
            mem_threshold: default_alert_mem(),
            disk_threshold: default_alert_disk(),
            alert_on_offline: true,
            speak_on_alert: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub llm: LlmConfig,
    pub mcp_servers: Vec<McpServerEntry>,
    pub workspace_root: String,
    #[serde(default)]
    pub voice: VoiceConfig,
    #[serde(default = "default_server_port")]
    pub server_port: u16,
    #[serde(default = "default_theme_color")]
    pub theme_color: String,
    #[serde(default)]
    pub telemetry: TelemetryConfig,
    #[serde(default)]
    pub sensing: SensingConfig,
    #[serde(default = "default_preferred_player")]
    pub preferred_music_player: String,
    #[serde(default)]
    pub camp_nodes: Vec<CampNodeConfig>,
    #[serde(default)]
    pub node_alerts: NodeAlertConfig,
    #[serde(default = "default_true")]
    pub lan_auth_enabled: bool,
    #[serde(default)]
    pub lan_pair_token: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            llm: LlmConfig::default(),
            mcp_servers: Vec::new(),
            workspace_root: String::new(),
            voice: VoiceConfig::default(),
            server_port: default_server_port(),
            theme_color: default_theme_color(),
            telemetry: TelemetryConfig::default(),
            sensing: SensingConfig::default(),
            preferred_music_player: default_preferred_player(),
            camp_nodes: Vec::new(),
            node_alerts: NodeAlertConfig::default(),
            lan_auth_enabled: true,
            lan_pair_token: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QuotaEntry {
    pub rem_5h: Option<f64>,
    pub reset_5h: Option<String>,
    pub rem_7d: Option<f64>,
    pub detail: Option<String>,
    pub extra: HashMap<String, serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopSummary {
    pub lan_url: String,
    pub mcp_endpoint: String,
    pub qr_svg: String,
    pub active_apps: Vec<String>,
    pub ai_quotas: serde_json::Value,
    pub pending_approval: Option<ApprovalRequest>,
    pub music: MusicState,
    pub last_task: Option<LastAgentTask>,
    pub voice_state: VoicePipelineState,
    pub port: u16,
    #[serde(default)]
    pub connected_clients: usize,
}
