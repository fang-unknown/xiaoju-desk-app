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
            tts_engine: "macos_say".into(),
            tts_voice: "Tingting".into(),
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
            ts: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    pub llm: LlmConfig,
    pub mcp_servers: Vec<McpServerEntry>,
    pub workspace_root: String,
    #[serde(default)]
    pub voice: VoiceConfig,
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
