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
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MicActivityState {
    /// "idle" | "dictation" | "meeting"
    pub mode: String,
    pub app: String,
    pub mic_in_use: bool,
    pub camera_in_use: bool,
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ForegroundAppState {
    pub app: String,
    pub bundle: String,
    /// `"normal"` | `"coding"` | `"gaming"` | `"reading"` | `"creative"`
    pub category: String,
    pub is_fullscreen: bool,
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
    pub ts: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PeripheralEvent {
    /// `"headphones"` | `"gamepad"`
    pub kind: String,
    pub name: String,
    pub battery: Option<u8>,
    pub connected: bool,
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
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub install_id: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub last_ping_day: String,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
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
    pub oled_pixel_shift: bool,
    #[serde(default = "default_true")]
    pub oled_night_dim: bool,
}

impl Default for SensingConfig {
    fn default() -> Self {
        Self {
            media_stage: true,
            foreground_props: true,
            power_net: true,
            peripherals: true,
            oled_pixel_shift: true,
            oled_night_dim: true,
        }
    }
}

fn default_preferred_player() -> String {
    "auto".into()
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
}
