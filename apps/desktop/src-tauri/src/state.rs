use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::{broadcast, Notify};
use xiaoju_core::{
    AgentBusyEntry, AgentBusyState, ApprovalDecision, ApprovalRequest, FollowupHint,
    LastAgentTask, LiveBeat, MusicState, PetEvent, VoicePipelineState,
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
    pub last_task: Option<LastAgentTask>,
    pub voice_state: VoicePipelineState,
    pub latest_pet_event: Option<PetEvent>,
    pub pending_camera_req: Option<String>,
    pub camera_snapshot_b64: Option<String>,
    pub music_state: MusicState,
    pub music_cover: Vec<u8>,
    pub live_beat: LiveBeat,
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
            last_task: None,
            voice_state: VoicePipelineState::default(),
            latest_pet_event: None,
            pending_camera_req: None,
            camera_snapshot_b64: None,
            music_state: MusicState::default(),
            music_cover: Vec::new(),
            live_beat: LiveBeat::default(),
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
    pub camera_notify: Arc<Notify>,
    pub events_tx: broadcast::Sender<String>,
}

impl AppState {
    pub fn new(port: u16, lan_ip: String) -> Self {
        let (events_tx, _) = broadcast::channel(128);
        Self {
            port,
            lan_ip,
            inner: Arc::new(RwLock::new(InnerState::default())),
            approval_notify: Arc::new(Notify::new()),
            pet_notify: Arc::new(Notify::new()),
            camera_notify: Arc::new(Notify::new()),
            events_tx,
        }
    }

    pub fn broadcast(&self, kind: &str, data: serde_json::Value) {
        if self.events_tx.receiver_count() == 0 {
            return;
        }
        let msg = serde_json::json!({ "type": kind, "data": data }).to_string();
        let _ = self.events_tx.send(msg);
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

    pub fn set_music_state(&self, ms: MusicState) {
        if let Ok(mut guard) = self.inner.write() {
            guard.music_state = ms.clone();
        }
        if let Ok(v) = serde_json::to_value(&ms) {
            self.broadcast("music", v);
        }
    }

    pub fn get_music_state(&self) -> MusicState {
        self.inner
            .read()
            .map(|g| g.music_state.clone())
            .unwrap_or_default()
    }

    pub fn set_music_cover(&self, bytes: Vec<u8>) {
        if let Ok(mut guard) = self.inner.write() {
            guard.music_cover = bytes;
        }
    }

    pub fn get_music_cover(&self) -> Vec<u8> {
        self.inner
            .read()
            .map(|g| g.music_cover.clone())
            .unwrap_or_default()
    }

    pub fn set_live_beat(&self, beat: LiveBeat) {
        if let Ok(mut guard) = self.inner.write() {
            guard.live_beat = beat.clone();
        }
        if let Ok(v) = serde_json::to_value(&beat) {
            self.broadcast("beat", v);
        }
    }

    pub fn get_live_beat(&self) -> LiveBeat {
        self.inner
            .read()
            .map(|g| g.live_beat.clone())
            .unwrap_or_default()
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
        let st = self.active_busy_state();
        if let Ok(v) = serde_json::to_value(&st) {
            self.broadcast("agent_busy", v);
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
            guard.pending_approval = Some(req.clone());
        }
        if let Ok(v) = serde_json::to_value(&req) {
            self.broadcast("approval", v);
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
        self.broadcast("approval", serde_json::Value::Null);
        self.approval_notify.notify_waiters();
    }

    pub fn set_last_task(&self, task: LastAgentTask) {
        if let Ok(mut guard) = self.inner.write() {
            guard.last_task = Some(task.clone());
        }
        if let Ok(v) = serde_json::to_value(&task) {
            self.broadcast("last_task", v);
        }
    }

    pub fn get_last_task(&self) -> Option<LastAgentTask> {
        self.inner.read().ok().and_then(|g| g.last_task.clone())
    }

    pub fn set_followup_hint(&self, mut hint: FollowupHint) {
        if hint.ts <= 0.0 {
            hint.ts = now_secs();
        }
        if let Ok(mut guard) = self.inner.write() {
            guard.followup_hint = hint.clone();
        }
        if let Ok(v) = serde_json::to_value(&hint) {
            self.broadcast("followup_hint", v);
        }
    }

    pub fn set_voice_state(&self, vs: VoicePipelineState) {
        if let Ok(mut guard) = self.inner.write() {
            guard.voice_state = vs.clone();
        }
        if let Ok(v) = serde_json::to_value(&vs) {
            self.broadcast("voice_state", v);
        }
    }

    pub fn get_voice_state(&self) -> VoicePipelineState {
        self.inner
            .read()
            .map(|g| g.voice_state.clone())
            .unwrap_or_default()
    }

    pub fn request_camera_frame(&self, req_id: &str, question: &str) {
        if let Ok(mut guard) = self.inner.write() {
            guard.pending_camera_req = Some(req_id.to_string());
            guard.camera_snapshot_b64 = None;
        }
        self.broadcast(
            "camera_request",
            serde_json::json!({ "id": req_id, "question": question, "ts": now_secs() }),
        );
    }

    pub fn submit_camera_frame(&self, image_b64: String) {
        if let Ok(mut guard) = self.inner.write() {
            guard.camera_snapshot_b64 = Some(image_b64);
            guard.pending_camera_req = None;
        }
        self.camera_notify.notify_waiters();
    }
}
