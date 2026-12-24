use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use serde::Serialize;
use tokio::sync::{broadcast, Notify};
use xiaoju_core::{
    AgentBusyEntry, AgentBusyState, ApprovalDecision, ApprovalRequest, FocusModeState,
    FollowupHint, ForegroundAppState, LastAgentTask, LiveBeat, MicActivityState, MusicState,
    PeripheralEvent, PetEvent, PowerNetState, SensingConfig, SystemVolumeState, VoicePipelineState,
};

#[derive(Debug, Clone, Serialize)]
pub struct AgentLogEntry {
    pub id: u64,
    pub app: String,
    pub kind: String,
    pub text: String,
    pub ts: f64,
}

static AGENT_LOG_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn normalize_theme_color(raw: &str) -> String {
    let s = raw.trim().to_lowercase();
    match s.as_str() {
        "cyan" | "ice" | "冰蓝" | "青色" => return "#29e3ff".into(),
        "blue" | "蓝" | "蓝色" => return "#3b82f6".into(),
        "orange" | "amber" | "橘" | "橘色" | "橙" | "橙色" | "琥珀" => return "#ff9f0a".into(),
        "pink" | "粉" | "粉色" | "樱花粉" => return "#ff6b9d".into(),
        "green" | "绿" | "绿色" | "翡翠绿" => return "#34d399".into(),
        "purple" | "紫" | "紫色" | "极光紫" => return "#c084fc".into(),
        "red" | "红" | "红色" => return "#ff4d6d".into(),
        "white" | "白" | "白色" => return "#e2e8f0".into(),
        _ => {}
    }
    let hex = s.trim_start_matches('#');
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return format!("#{}", hex);
    }
    "#29e3ff".into()
}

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
    pub seated_min: u64,
    pub deep_sleep: bool,
    pub screen_locked: bool,
    pub hydrate_ts: f64,
    pub return_ts: f64,
    pub sys_snapshot: serde_json::Value,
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
    pub system_volume: SystemVolumeState,
    pub mic_activity: MicActivityState,
    pub foreground_app: ForegroundAppState,
    pub focus_mode: FocusModeState,
    pub power_net: PowerNetState,
    pub peripherals: Vec<PeripheralEvent>,
    pub agent_logs: VecDeque<AgentLogEntry>,
    pub pomodoro: serde_json::Value,
    pub task_flash: Option<serde_json::Value>,
    pub theme_color: String,
    pub sensing: SensingConfig,
}

impl Default for InnerState {
    fn default() -> Self {
        Self {
            present: true,
            idle_sec: 0.0,
            sit_sec: 0.0,
            seated_min: 0,
            deep_sleep: false,
            screen_locked: false,
            hydrate_ts: 0.0,
            return_ts: 0.0,
            sys_snapshot: serde_json::json!({
                "netOk": true,
                "svcOk": true,
                "pve": { "configured": true, "ok": true, "cpu": 0, "mem": 0, "memUsed": 0, "memTot": 16 },
                "hwPve": { "cpu_temp": 42, "nvme_temp": 38, "board_temp": 36, "cpu_ghz": 3.2, "load1": 0.0 },
                "hwAi": { "cpu": 0, "cpu_temp": 42, "gpu_temp": 38, "mem_pct": 0, "mem_used": 0, "mem_tot": 16, "disk_pct": 0, "free_gb": 0, "net_rx_bps": 0, "net_tx_bps": 0 },
                "net": [{ "name": "本机", "ok": true, "ms": 1 }],
                "nets": [{ "name": "本机", "ok": true, "ms": 1 }],
                "services": [],
                "alerts": []
            }),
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
            system_volume: SystemVolumeState::default(),
            mic_activity: MicActivityState::default(),
            foreground_app: ForegroundAppState::default(),
            focus_mode: FocusModeState::default(),
            power_net: PowerNetState::default(),
            peripherals: Vec::new(),
            agent_logs: VecDeque::with_capacity(20),
            pomodoro: serde_json::json!({ "active": false }),
            task_flash: None,
            theme_color: crate::config::load_config().theme_color,
            sensing: crate::config::load_config().sensing,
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
    pub mic_level_bits: Arc<AtomicU32>,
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
            mic_level_bits: Arc::new(AtomicU32::new(0)),
        }
    }

    pub fn set_mic_level(&self, level: f32) {
        self.mic_level_bits
            .store(level.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn get_mic_level(&self) -> f32 {
        f32::from_bits(self.mic_level_bits.load(Ordering::Relaxed))
    }

    pub fn set_sensing(&self, sensing: SensingConfig) {
        if let Ok(mut guard) = self.inner.write() {
            guard.sensing = sensing.clone();
        }
        if let Ok(v) = serde_json::to_value(&sensing) {
            self.broadcast("sensing", v);
        }
    }

    pub fn get_sensing(&self) -> SensingConfig {
        self.inner
            .read()
            .map(|g| g.sensing.clone())
            .unwrap_or_default()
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

    pub fn update_presence_full(
        &self,
        present: bool,
        idle_sec: f64,
        sit_sec: f64,
        deep_sleep: bool,
        hydrate_ts: f64,
        return_ts: f64,
    ) {
        if let Ok(mut guard) = self.inner.write() {
            let locked = guard.screen_locked;
            guard.present = if locked { false } else { present };
            guard.idle_sec = idle_sec;
            guard.sit_sec = sit_sec;
            guard.seated_min = (sit_sec / 60.0).floor() as u64;
            guard.deep_sleep = locked || deep_sleep;
            if hydrate_ts > 0.0 {
                guard.hydrate_ts = hydrate_ts;
            }
            if return_ts > 0.0 {
                guard.return_ts = return_ts;
            }
        }
    }

    pub fn set_screen_locked(&self, locked: bool, return_ts: f64) {
        if let Ok(mut guard) = self.inner.write() {
            guard.screen_locked = locked;
            guard.present = !locked;
            guard.deep_sleep = locked;
            if return_ts > 0.0 {
                guard.return_ts = return_ts;
            }
        }
        self.broadcast(
            "screen_lock",
            serde_json::json!({
                "locked": locked,
                "present": !locked,
                "deep_sleep": locked,
                "return_ts": return_ts,
                "ts": now_secs(),
            }),
        );
    }

    pub fn set_sys_snapshot(&self, snap: serde_json::Value) {
        if let Ok(mut guard) = self.inner.write() {
            guard.sys_snapshot = snap;
        }
    }

    pub fn get_sys_snapshot(&self) -> serde_json::Value {
        self.inner
            .read()
            .map(|g| g.sys_snapshot.clone())
            .unwrap_or_else(|_| serde_json::json!({ "netOk": true, "svcOk": true, "alerts": [] }))
    }

    pub fn update_presence(&self, present: bool, idle_sec: f64, sit_sec: f64) {
        self.update_presence_full(present, idle_sec, sit_sec, idle_sec >= 600.0, 0.0, 0.0);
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

    pub fn set_system_volume(&self, sv: SystemVolumeState, broadcast_event: bool) {
        if let Ok(mut guard) = self.inner.write() {
            guard.system_volume = sv.clone();
        }
        if broadcast_event {
            if let Ok(v) = serde_json::to_value(&sv) {
                self.broadcast("system_volume", v);
            }
        }
    }

    pub fn get_system_volume(&self) -> SystemVolumeState {
        self.inner
            .read()
            .map(|g| g.system_volume.clone())
            .unwrap_or_default()
    }

    pub fn set_mic_activity(&self, ma: MicActivityState, broadcast_event: bool) {
        if let Ok(mut guard) = self.inner.write() {
            guard.mic_activity = ma.clone();
        }
        if broadcast_event {
            if let Ok(v) = serde_json::to_value(&ma) {
                self.broadcast("mic_activity", v);
            }
        }
    }

    pub fn get_mic_activity(&self) -> MicActivityState {
        self.inner
            .read()
            .map(|g| g.mic_activity.clone())
            .unwrap_or_default()
    }

    pub fn is_external_mic_busy(&self) -> bool {
        self.inner
            .read()
            .map(|g| matches!(g.mic_activity.mode.as_str(), "meeting" | "dictation"))
            .unwrap_or(false)
    }

    pub fn set_foreground_app(&self, fa: ForegroundAppState, broadcast_event: bool) {
        if let Ok(mut guard) = self.inner.write() {
            guard.foreground_app = fa.clone();
        }
        if broadcast_event {
            if let Ok(v) = serde_json::to_value(&fa) {
                self.broadcast("foreground_app", v);
            }
        }
    }

    pub fn get_foreground_app(&self) -> ForegroundAppState {
        self.inner
            .read()
            .map(|g| g.foreground_app.clone())
            .unwrap_or_default()
    }

    pub fn set_focus_mode(&self, fm: FocusModeState, broadcast_event: bool) {
        if let Ok(mut guard) = self.inner.write() {
            guard.focus_mode = fm.clone();
        }
        if broadcast_event {
            if let Ok(v) = serde_json::to_value(&fm) {
                self.broadcast("focus_mode", v);
            }
        }
    }

    pub fn get_focus_mode(&self) -> FocusModeState {
        self.inner
            .read()
            .map(|g| g.focus_mode.clone())
            .unwrap_or_default()
    }

    pub fn set_power_net(&self, pn: PowerNetState, broadcast_event: bool) {
        if let Ok(mut guard) = self.inner.write() {
            guard.power_net = pn.clone();
        }
        if broadcast_event {
            if let Ok(v) = serde_json::to_value(&pn) {
                self.broadcast("power_net", v);
            }
        }
    }

    pub fn get_power_net(&self) -> PowerNetState {
        self.inner
            .read()
            .map(|g| g.power_net.clone())
            .unwrap_or_default()
    }

    pub fn set_peripherals(
        &self,
        list: Vec<PeripheralEvent>,
        newly_connected: Vec<PeripheralEvent>,
    ) {
        if let Ok(mut guard) = self.inner.write() {
            guard.peripherals = list;
        }
        for ev in newly_connected {
            if let Ok(v) = serde_json::to_value(&ev) {
                self.broadcast("peripheral_event", v);
            }
        }
    }

    pub fn get_peripherals(&self) -> Vec<PeripheralEvent> {
        self.inner
            .read()
            .map(|g| g.peripherals.clone())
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

    pub fn set_theme_color(&self, color: &str) -> String {
        let norm = normalize_theme_color(color);
        if let Ok(mut guard) = self.inner.write() {
            guard.theme_color = norm.clone();
        }
        self.broadcast("theme_color", serde_json::json!({ "color": norm }));
        norm
    }

    pub fn get_theme_color(&self) -> String {
        self.inner
            .read()
            .map(|g| g.theme_color.clone())
            .unwrap_or_else(|_| xiaoju_core::default_theme_color())
    }

    pub fn set_pomodoro(&self, active: bool, label: &str, duration_sec: u64) {
        let now = now_secs();
        let val = if active {
            serde_json::json!({
                "active": true,
                "label": label,
                "duration": duration_sec,
                "started_at": now,
                "ends_at": now + duration_sec as f64
            })
        } else {
            serde_json::json!({ "active": false })
        };
        if let Ok(mut guard) = self.inner.write() {
            guard.pomodoro = val.clone();
        }
        self.broadcast("pomodoro", val);
    }

    pub fn get_pomodoro(&self) -> serde_json::Value {
        self.inner
            .read()
            .map(|g| g.pomodoro.clone())
            .unwrap_or_else(|_| serde_json::json!({ "active": false }))
    }

    pub fn push_task_flash(&self, app: &str, title: &str, ok: bool, summary: &str) {
        let val = serde_json::json!({
            "ts": now_secs(),
            "app": app,
            "title": title,
            "status": if ok { "ok" } else { "err" },
            "summary": summary
        });
        if let Ok(mut guard) = self.inner.write() {
            guard.task_flash = Some(val);
        }
    }

    pub fn get_task_flash(&self) -> Option<serde_json::Value> {
        let now = now_secs();
        self.inner.read().ok().and_then(|g| {
            g.task_flash.as_ref().and_then(|v| {
                let ts = v.get("ts").and_then(|x| x.as_f64()).unwrap_or(0.0);
                if (now - ts) <= 25.0 {
                    Some(v.clone())
                } else {
                    None
                }
            })
        })
    }

    pub fn push_agent_log(&self, app: &str, kind: &str, text: &str) {
        let clean = text.trim();
        if clean.is_empty() {
            return;
        }
        let entry = AgentLogEntry {
            id: AGENT_LOG_SEQ.fetch_add(1, Ordering::Relaxed),
            app: app.trim().to_lowercase(),
            kind: kind.to_string(),
            text: clean.chars().take(72).collect(),
            ts: now_secs(),
        };
        if let Ok(mut guard) = self.inner.write() {
            if let Some(last) = guard.agent_logs.back() {
                if last.app == entry.app && last.text == entry.text && (entry.ts - last.ts) < 2.0 {
                    return;
                }
            }
            guard.agent_logs.push_back(entry.clone());
            while guard.agent_logs.len() > 16 {
                guard.agent_logs.pop_front();
            }
        }
        if let Ok(v) = serde_json::to_value(&entry) {
            self.broadcast("agent_log", v);
        }
    }

    pub fn recent_agent_logs(&self) -> Vec<AgentLogEntry> {
        let now = now_secs();
        self.inner
            .read()
            .map(|g| {
                g.agent_logs
                    .iter()
                    .filter(|e| (now - e.ts) <= 30.0)
                    .cloned()
                    .collect()
            })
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
