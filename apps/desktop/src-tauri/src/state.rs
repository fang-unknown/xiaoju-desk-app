use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::Notify;
use xiaoju_core::{
    AgentBusyEntry, AgentBusyState, ApprovalDecision, ApprovalRequest, FollowupHint, PetEvent,
};

pub fn now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub struct InnerState {
    pub present: bool,
    pub idle_sec: f64,
    pub sit_sec: f64,
    pub agent_busy_apps: HashMap<String, AgentBusyEntry>,
    pub ai_quotas: serde_json::Value,
    pub pending_approval: Option<ApprovalRequest>,
    pub approval_decisions: HashMap<String, ApprovalDecision>,
    pub followup_hint: FollowupHint,
    pub latest_pet_event: Option<PetEvent>,
}

impl Default for InnerState {
    fn default() -> Self {
        Self {
            present: true,
            idle_sec: 0.0,
            sit_sec: 0.0,
            agent_busy_apps: HashMap::new(),
            ai_quotas: serde_json::json!({}),
            pending_approval: None,
            approval_decisions: HashMap::new(),
            followup_hint: FollowupHint::default(),
            latest_pet_event: None,
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub port: u16,
    pub lan_ip: String,
    pub inner: Arc<RwLock<InnerState>>,
    pub approval_notify: Arc<Notify>,
    pub pet_notify: Arc<Notify>,
}

impl AppState {
    pub fn new(port: u16, lan_ip: String) -> Self {
        Self {
            port,
            lan_ip,
            inner: Arc::new(RwLock::new(InnerState::default())),
            approval_notify: Arc::new(Notify::new()),
            pet_notify: Arc::new(Notify::new()),
        }
    }

    pub fn lan_url(&self) -> String {
        format!("{}://{}:{}", "http", self.lan_ip, self.port)
    }

    pub fn local_url(&self) -> String {
        format!("{}://127.0.0.1:{}", "http", self.port)
    }

    pub fn update_presence(&self, present: bool, idle_sec: f64, sit_sec: f64) {
        if let Ok(mut guard) = self.inner.write() {
            guard.present = present;
            guard.idle_sec = idle_sec;
            guard.sit_sec = sit_sec;
        }
    }

    pub fn set_app_busy(&self, app: &str, active: bool, ttl: f64) {
        let key = app.trim().to_lowercase();
        let now = now_secs();
        let clamped_ttl = ttl.clamp(10.0, 600.0);
        if let Ok(mut guard) = self.inner.write() {
            if key.is_empty() {
                if !active {
                    guard.agent_busy_apps.clear();
                }
            } else if active {
                guard.agent_busy_apps.insert(
                    key,
                    AgentBusyEntry {
                        ts: now,
                        ttl: clamped_ttl,
                    },
                );
            } else {
                guard.agent_busy_apps.remove(&key);
            }
        }
    }

    pub fn active_busy_state(&self) -> AgentBusyState {
        let now = now_secs();
        let mut guard = match self.inner.write() {
            Ok(g) => g,
            Err(_) => return AgentBusyState::default(),
        };
        guard
            .agent_busy_apps
            .retain(|_, meta| (now - meta.ts) <= meta.ttl);

        let mut pairs: Vec<(String, f64)> = guard
            .agent_busy_apps
            .iter()
            .map(|(k, m)| (k.clone(), m.ts))
            .collect();
        pairs.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        let latest_ts = pairs.first().map(|p| p.1).unwrap_or(0.0);
        let apps: Vec<String> = pairs.into_iter().map(|p| p.0).collect();
        AgentBusyState {
            active: !apps.is_empty(),
            app: apps.first().cloned().unwrap_or_default(),
            apps,
            ts: latest_ts,
        }
    }

    pub fn push_approval(&self, req: ApprovalRequest) {
        if let Ok(mut guard) = self.inner.write() {
            guard.approval_decisions.remove(&req.id);
            guard.pending_approval = Some(req);
        }
    }

    pub fn decide_approval(&self, id: &str, decision: &str) {
        let dec = if decision == "allow" { "allow" } else { "deny" };
        if let Ok(mut guard) = self.inner.write() {
            guard.approval_decisions.insert(
                id.to_string(),
                ApprovalDecision {
                    status: "decided".into(),
                    decision: dec.into(),
                    ts: now_secs(),
                },
            );
            if guard
                .pending_approval
                .as_ref()
                .map(|p| p.id == id)
                .unwrap_or(false)
            {
                guard.pending_approval = None;
            }
        }
        self.approval_notify.notify_waiters();
    }
}
