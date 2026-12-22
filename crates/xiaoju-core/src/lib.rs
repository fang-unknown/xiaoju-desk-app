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
    pub qr_svg: String,
    pub active_apps: Vec<String>,
    pub ai_quotas: serde_json::Value,
    pub pending_approval: Option<ApprovalRequest>,
    pub music: MusicState,
    pub port: u16,
}
