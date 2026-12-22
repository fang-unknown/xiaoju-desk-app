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
    pub port: u16,
}
