use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use serde::Serialize;
use tokio::sync::{broadcast, Notify};
use xiaoju_core::{
    classify_approval_risk, ActiveDispatchTask, AgentBusyEntry, AgentBusyState, AmbientNotice,
    ApprovalDecision, ApprovalRequest, CalendarNextState, ClipboardRelayState, DashboardCard,
    DevContextState, DisplayEnvState, FocusModeState, FollowupHint, ForegroundAppState,
    LastAgentTask, LiveBeat, MicActivityState, MusicState, PeripheralEvent, PetEvent,
    PowerNetState, SensingConfig, SystemVolumeState, ThermalGpuState, UnreadBadgesState,
    VoicePipelineState,
};

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct PushedNodeSample {
    pub id: String,
    pub name: String,
    pub cpu: u64,
    pub mem: u64,
    #[serde(default)]
    pub mem_used: Option<f64>,
    #[serde(default)]
    pub mem_tot: Option<u64>,
    #[serde(default)]
    pub disk_pct: Option<u64>,
    #[serde(default)]
    pub free_gb: Option<u64>,
    #[serde(default)]
    pub cpu_temp: Option<i64>,
    #[serde(default)]
    pub net_rx_bps: Option<u64>,
    #[serde(default)]
    pub net_tx_bps: Option<u64>,
    pub updated_at: f64,
}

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
    pub approval_queue: VecDeque<ApprovalRequest>,
    pub approval_decisions: HashMap<String, ApprovalDecision>,
    pub dashboard_card: Option<DashboardCard>,
    pub followup_hint: FollowupHint,
    pub active_dispatch: Option<ActiveDispatchTask>,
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
    pub thermal_gpu: ThermalGpuState,
    pub unread_badges: UnreadBadgesState,
    pub calendar_next: CalendarNextState,
    pub dev_context: DevContextState,
    pub clipboard_relay: Option<ClipboardRelayState>,
    pub display_env: DisplayEnvState,
    pub notice_cooldowns: HashMap<String, f64>,
    pub agent_logs: VecDeque<AgentLogEntry>,
    pub pomodoro: serde_json::Value,
    pub task_flash: Option<serde_json::Value>,
    pub theme_color: String,
    pub sensing: SensingConfig,
    pub lan_auth_enabled: bool,
    pub lan_pair_token: String,
    pub pushed_nodes: HashMap<String, PushedNodeSample>,
    pub voice_chat_history: VecDeque<(String, String, f64)>,
    pub active_display_clients: HashMap<String, f64>,
}

fn last_task_path() -> Option<std::path::PathBuf> {
    dirs::home_dir().map(|h| h.join(".xiaoju-desk").join("last_task.json"))
}

fn load_persisted_last_task() -> Option<LastAgentTask> {
    let path = last_task_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str::<LastAgentTask>(&raw).ok()
}

fn save_persisted_last_task(task: &LastAgentTask) {
    #[cfg(test)]
    {
        let _ = task;
        return;
    }
    #[cfg(not(test))]
    if let Some(path) = last_task_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(body) = serde_json::to_string_pretty(task) {
            let _ = std::fs::write(path, body);
        }
    }
}

impl Default for InnerState {
    fn default() -> Self {
        let initial_cfg = crate::config::load_config();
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
                "local": { "name": "本机", "cpu": 0, "mem": 0, "memUsed": 0, "memTot": 16, "disk_pct": 0, "free_gb": 0, "load1": 0.0 },
                "pve": { "configured": false, "ok": true, "cpu": 0, "mem": 0, "memUsed": 0, "memTot": 16 },
                "hwPve": { "load1": 0.0 },
                "hwAi": { "cpu": 0, "mem_pct": 0, "mem_used": 0, "mem_tot": 16, "disk_pct": 0, "free_gb": 0, "net_rx_bps": 0, "net_tx_bps": 0 },
                "nodes": [],
                "net": [{ "name": "本机", "ok": true, "ms": 1 }],
                "nets": [{ "name": "本机", "ok": true, "ms": 1 }],
                "services": [],
                "alerts": []
            }),
            agent_busy_apps: HashMap::new(),
            ai_quotas: serde_json::json!({}),
            approval_queue: VecDeque::new(),
            approval_decisions: HashMap::new(),
            dashboard_card: None,
            followup_hint: FollowupHint::default(),
            active_dispatch: None,
            last_task: load_persisted_last_task(),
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
            thermal_gpu: ThermalGpuState::default(),
            unread_badges: UnreadBadgesState::default(),
            calendar_next: CalendarNextState::default(),
            dev_context: DevContextState::default(),
            clipboard_relay: None,
            display_env: DisplayEnvState::default(),
            notice_cooldowns: HashMap::new(),
            agent_logs: VecDeque::with_capacity(20),
            pomodoro: serde_json::json!({ "active": false }),
            task_flash: None,
            theme_color: initial_cfg.theme_color,
            sensing: initial_cfg.sensing,
            lan_auth_enabled: initial_cfg.lan_auth_enabled,
            lan_pair_token: initial_cfg.lan_pair_token,
            pushed_nodes: HashMap::new(),
            voice_chat_history: VecDeque::with_capacity(10),
            active_display_clients: HashMap::new(),
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub listener_status: Arc<RwLock<crate::server::ListenerStatus>>,
    pub port: u16,
    pub lan_ip: String,
    pub inner: Arc<RwLock<InnerState>>,
    pub approval_notify: Arc<Notify>,
    pub pet_notify: Arc<Notify>,
    pub camera_notify: Arc<Notify>,
    pub events_tx: broadcast::Sender<String>,
    pub mic_level_bits: Arc<AtomicU32>,
    pub mic_level_ts_ms: Arc<AtomicU64>,
    pub dispatch_cancel:
        Arc<std::sync::Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>>,
}

impl AppState {
    pub fn new(port: u16, lan_ip: String) -> Self {
        let (events_tx, _) = broadcast::channel(128);
        Self {
            listener_status: Arc::new(RwLock::new(crate::server::ListenerStatus::Starting)),
            port,
            lan_ip,
            inner: Arc::new(RwLock::new(InnerState::default())),
            approval_notify: Arc::new(Notify::new()),
            pet_notify: Arc::new(Notify::new()),
            camera_notify: Arc::new(Notify::new()),
            events_tx,
            mic_level_bits: Arc::new(AtomicU32::new(0)),
            mic_level_ts_ms: Arc::new(AtomicU64::new(0)),
            dispatch_cancel: Arc::new(std::sync::Mutex::new(HashMap::new())),
        }
    }

    pub fn set_mic_level(&self, level: f32) {
        self.mic_level_bits
            .store(level.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.mic_level_ts_ms.store(now_ms, Ordering::Relaxed);
    }

    pub fn get_mic_level(&self) -> f32 {
        let last_ms = self.mic_level_ts_ms.load(Ordering::Relaxed);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        if last_ms == 0 || now_ms.saturating_sub(last_ms) > 650 {
            return 0.0;
        }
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

    pub fn touch_display_client(&self, key: String) {
        if key.is_empty() {
            return;
        }
        let now = now_secs();
        if let Ok(mut guard) = self.inner.write() {
            guard.active_display_clients.insert(key, now);
            if guard.active_display_clients.len() > 32 {
                guard
                    .active_display_clients
                    .retain(|_, ts| (now - *ts) <= 12.0);
            }
        }
    }

    pub fn active_display_client_count(&self) -> usize {
        let now = now_secs();
        let polled = if let Ok(mut guard) = self.inner.write() {
            guard
                .active_display_clients
                .retain(|_, ts| (now - *ts) <= 20.0);
            guard.active_display_clients.len()
        } else {
            0
        };
        polled.max(self.events_tx.receiver_count())
    }

    pub fn get_lan_auth(&self) -> (bool, String) {
        self.inner
            .read()
            .map(|g| (g.lan_auth_enabled, g.lan_pair_token.clone()))
            .unwrap_or((false, String::new()))
    }

    pub fn set_lan_auth(&self, enabled: bool, token: String) {
        if let Ok(mut guard) = self.inner.write() {
            guard.lan_auth_enabled = enabled;
            guard.lan_pair_token = token;
        }
    }

    pub fn current_lan_ip(&self) -> String {
        static CACHE: std::sync::OnceLock<std::sync::Mutex<(std::time::Instant, String)>> =
            std::sync::OnceLock::new();
        let cache = CACHE.get_or_init(|| {
            std::sync::Mutex::new((
                std::time::Instant::now()
                    .checked_sub(std::time::Duration::from_secs(30))
                    .unwrap_or_else(std::time::Instant::now),
                self.lan_ip.clone(),
            ))
        });
        if let Ok(mut guard) = cache.lock() {
            if guard.0.elapsed().as_secs() < 15 && !guard.1.is_empty() && guard.1 != "127.0.0.1" {
                return guard.1.clone();
            }
            let fresh = local_ip_address::local_ip()
                .map(|ip| ip.to_string())
                .unwrap_or_else(|_| self.lan_ip.clone());
            guard.0 = std::time::Instant::now();
            guard.1 = fresh.clone();
            return fresh;
        }
        self.lan_ip.clone()
    }

    pub fn lan_url(&self) -> String {
        let ip = self.current_lan_ip();
        let base = format!("{}://{}:{}", "http", ip, self.port);
        let (enabled, token) = self.get_lan_auth();
        if enabled && !token.trim().is_empty() {
            format!("{}?token={}", base, token.trim())
        } else {
            base
        }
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

    pub fn upsert_pushed_node(&self, sample: PushedNodeSample) {
        const MAX_PUSHED_NODES: usize = 64;
        const PUSHED_NODE_TTL_SECS: f64 = 600.0;
        if let Ok(mut g) = self.inner.write() {
            let now = now_secs();
            g.pushed_nodes
                .retain(|_, v| now - v.updated_at <= PUSHED_NODE_TTL_SECS);
            if !g.pushed_nodes.contains_key(&sample.id) && g.pushed_nodes.len() >= MAX_PUSHED_NODES {
                if let Some(oldest_key) = g
                    .pushed_nodes
                    .iter()
                    .min_by(|a, b| {
                        a.1.updated_at
                            .partial_cmp(&b.1.updated_at)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(k, _)| k.clone())
                {
                    g.pushed_nodes.remove(&oldest_key);
                }
            }
            g.pushed_nodes.insert(sample.id.clone(), sample);
        }
    }

    pub fn remove_pushed_node(&self, id: &str) -> bool {
        if let Ok(mut g) = self.inner.write() {
            return g.pushed_nodes.remove(id).is_some();
        }
        false
    }

    pub fn get_pushed_nodes(&self) -> Vec<PushedNodeSample> {
        if let Ok(g) = self.inner.read() {
            let mut list: Vec<PushedNodeSample> = g.pushed_nodes.values().cloned().collect();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            return list;
        }
        Vec::new()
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

    pub fn set_music_state(&self, ms: MusicState) {
        let should_broadcast = if let Ok(mut guard) = self.inner.write() {
            let prev = &guard.music_state;
            let changed = prev.state != ms.state
                || prev.title != ms.title
                || prev.artist != ms.artist
                || prev.album != ms.album
                || prev.cover_id != ms.cover_id
                || prev.has_cover != ms.has_cover
                || prev.media_kind != ms.media_kind
                || prev.video_platform != ms.video_platform
                || (prev.duration - ms.duration).abs() >= 0.5
                || prev.lyrics.len() != ms.lyrics.len()
                || (ms.elapsed - prev.elapsed).abs() >= 1.5;
            guard.music_state = ms.clone();
            changed
        } else {
            true
        };
        if should_broadcast {
            if let Ok(v) = serde_json::to_value(&ms) {
                self.broadcast("music", v);
            }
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

    pub fn set_mic_muted(&self, muted: bool, broadcast_event: bool) -> MicActivityState {
        let updated = if let Ok(mut guard) = self.inner.write() {
            guard.mic_activity.mic_muted = muted;
            guard.mic_activity.ts = now_secs();
            guard.mic_activity.clone()
        } else {
            MicActivityState {
                mic_muted: muted,
                ts: now_secs(),
                ..Default::default()
            }
        };
        if broadcast_event {
            if let Ok(v) = serde_json::to_value(&updated) {
                self.broadcast("mic_activity", v);
            }
        }
        updated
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
                "ends_at": now + duration_sec as f64,
                "server_now": now,
                "remaining_sec": duration_sec as f64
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
        let mut val = self
            .inner
            .read()
            .map(|g| g.pomodoro.clone())
            .unwrap_or_else(|_| serde_json::json!({ "active": false }));
        if val.get("active").and_then(|v| v.as_bool()).unwrap_or(false) {
            let now = now_secs();
            let dur = val
                .get("duration")
                .and_then(|v| v.as_f64())
                .unwrap_or(1500.0)
                .max(1.0);
            let ends = val.get("ends_at").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let rem = (ends - now).clamp(0.0, dur);
            if let Some(obj) = val.as_object_mut() {
                obj.insert("server_now".into(), serde_json::json!(now));
                obj.insert("remaining_sec".into(), serde_json::json!(rem));
            }
        }
        val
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
        if kind == "tool" {
            crate::daily_report::record_tool_call(app);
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

    pub fn current_approval(&self) -> Option<ApprovalRequest> {
        let now = now_secs();
        let mut guard = self.inner.write().ok()?;
        guard.approval_queue.retain(|ap| (now - ap.ts) <= 95.0);
        let len = guard.approval_queue.len();
        guard.approval_queue.front().cloned().map(|mut ap| {
            ap.queue_len = len;
            ap
        })
    }

    pub fn push_approval(&self, mut req: ApprovalRequest) {
        if req.risk.trim().is_empty() {
            req.risk = classify_approval_risk(&req.tool, &req.summary);
        }
        if req.ts <= 0.0 {
            req.ts = now_secs();
        }
        let front_after = if let Ok(mut guard) = self.inner.write() {
            let now = now_secs();
            guard.approval_queue.retain(|ap| (now - ap.ts) <= 95.0 && ap.id != req.id);
            guard.approval_decisions.remove(&req.id);
            guard.approval_queue.push_back(req);
            let len = guard.approval_queue.len();
            guard.approval_queue.front().cloned().map(|mut ap| {
                ap.queue_len = len;
                ap
            })
        } else {
            None
        };
        if let Some(ap) = front_after {
            if let Ok(v) = serde_json::to_value(&ap) {
                self.broadcast("approval", v);
            }
        }
    }

    /// A cancelled or timed-out request must release its own card, including
    /// when the HTTP client disconnects before the handler returns.
    pub async fn wait_for_approval(
        &self,
        id: &str,
        timeout: std::time::Duration,
    ) -> Option<ApprovalDecision> {
        struct Pending<'a>(&'a AppState, &'a str);
        impl Drop for Pending<'_> {
            fn drop(&mut self) {
                self.0.dismiss_approval(self.1);
            }
        }
        let _pending = Pending(self, id);
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.approval_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(decision) = self.inner.read().ok()?.approval_decisions.get(id) {
                return Some(decision.clone());
            }
            tokio::time::timeout_at(deadline, notified).await.ok()?;
        }
    }

    pub fn decide_approval(&self, id: &str, decision: &str) -> bool {
        let trimmed = decision.trim();
        let dec = if trimmed.is_empty() { "deny" } else { trimmed };
        let resolved_risk;
        let next_front = if let Ok(mut guard) = self.inner.write() {
            let now = now_secs();
            guard.approval_queue.retain(|ap| (now - ap.ts) <= 95.0);
            let Some(pos) = guard.approval_queue.iter().position(|p| p.id == id) else {
                return false;
            };
            resolved_risk = guard.approval_queue.remove(pos).unwrap().risk;
            guard.approval_decisions.insert(
                id.to_string(),
                ApprovalDecision {
                    status: "decided".into(),
                    decision: dec.into(),
                    ts: now,
                },
            );
            guard.approval_decisions.retain(|_, d| (now - d.ts) <= 600.0);
            let len = guard.approval_queue.len();
            guard.approval_queue.front().cloned().map(|mut ap| {
                ap.queue_len = len;
                ap
            })
        } else {
            return false;
        };
        crate::daily_report::record_approval(dec, &resolved_risk);
        match next_front {
            Some(ap) => {
                if let Ok(v) = serde_json::to_value(&ap) {
                    self.broadcast("approval", v);
                }
            }
            None => {
                self.broadcast("approval", serde_json::Value::Null);
            }
        }
        self.approval_notify.notify_waiters();
        true
    }

    /// Dismiss a pending approval when the desktop hook disconnects (e.g. user approved/denied
    /// directly on the computer) or times out, without inflating phone-approval stats.
    pub fn dismiss_approval(&self, id: &str) {
        let mut removed = false;
        let next_front = if let Ok(mut guard) = self.inner.write() {
            if let Some(pos) = guard.approval_queue.iter().position(|p| p.id == id) {
                guard.approval_queue.remove(pos);
                removed = true;
            }
            if removed {
                let now = now_secs();
                guard.approval_queue.retain(|ap| (now - ap.ts) <= 95.0);
                let len = guard.approval_queue.len();
                guard.approval_queue.front().cloned().map(|mut ap| {
                    ap.queue_len = len;
                    ap
                })
            } else {
                None
            }
        } else {
            None
        };
        if !removed {
            return;
        }
        match next_front {
            Some(ap) => {
                if let Ok(v) = serde_json::to_value(&ap) {
                    self.broadcast("approval", v);
                }
            }
            None => {
                self.broadcast("approval", serde_json::Value::Null);
            }
        }
    }

    pub fn clear_all_approvals(&self) {
        if let Ok(mut guard) = self.inner.write() {
            guard.approval_queue.clear();
        }
        self.broadcast("approval", serde_json::Value::Null);
    }

    pub fn set_dashboard_card(&self, card: Option<DashboardCard>) {
        if let Ok(mut guard) = self.inner.write() {
            guard.dashboard_card = card.clone();
        }
        match card {
            Some(c) => {
                if let Ok(v) = serde_json::to_value(&c) {
                    self.broadcast("dashboard_card", v);
                }
            }
            None => {
                self.broadcast("dashboard_card", serde_json::Value::Null);
            }
        }
    }

    pub fn get_dashboard_card(&self) -> Option<DashboardCard> {
        let now = now_secs();
        let mut guard = self.inner.write().ok()?;
        if let Some(ref c) = guard.dashboard_card {
            if (now - c.ts) > c.ttl.max(3.0) {
                guard.dashboard_card = None;
                return None;
            }
            return Some(c.clone());
        }
        None
    }

    pub fn set_last_task(&self, task: LastAgentTask) {
        if let Ok(mut guard) = self.inner.write() {
            guard.last_task = Some(task.clone());
        }
        save_persisted_last_task(&task);
        if let Ok(v) = serde_json::to_value(&task) {
            self.broadcast("last_task", v);
        }
    }

    pub fn set_active_dispatch(&self, task: Option<ActiveDispatchTask>) {
        if let Ok(mut guard) = self.inner.write() {
            guard.active_dispatch = task.clone();
        }
        match task {
            Some(t) => {
                if let Ok(v) = serde_json::to_value(&t) {
                    self.broadcast("active_dispatch", v);
                }
            }
            None => {
                self.broadcast("active_dispatch", serde_json::Value::Null);
            }
        }
    }

    pub fn update_active_dispatch_progress(&self, id: &str, progress: String) {
        let updated = if let Ok(mut guard) = self.inner.write() {
            if let Some(ref mut cur) = guard.active_dispatch {
                if cur.id == id {
                    cur.progress = progress;
                    cur.updated_at = now_secs();
                    Some(cur.clone())
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        if let Some(t) = updated {
            if let Ok(v) = serde_json::to_value(&t) {
                self.broadcast("active_dispatch", v);
            }
        }
    }

    pub fn clear_active_dispatch_if(&self, id: &str) {
        let cleared = if let Ok(mut guard) = self.inner.write() {
            if guard
                .active_dispatch
                .as_ref()
                .map(|t| t.id == id)
                .unwrap_or(false)
            {
                guard.active_dispatch = None;
                true
            } else {
                false
            }
        } else {
            false
        };
        if cleared {
            self.broadcast("active_dispatch", serde_json::Value::Null);
        }
    }

    pub fn get_active_dispatch(&self) -> Option<ActiveDispatchTask> {
        self.inner.read().ok().and_then(|g| g.active_dispatch.clone())
    }

    pub fn register_dispatch_cancel(&self, id: String, tx: tokio::sync::oneshot::Sender<()>) {
        if let Ok(mut map) = self.dispatch_cancel.lock() {
            map.insert(id, tx);
        }
    }

    pub fn unregister_dispatch_cancel(&self, id: &str) {
        if let Ok(mut map) = self.dispatch_cancel.lock() {
            map.remove(id);
        }
    }

    pub fn cancel_active_dispatch(&self, id: Option<&str>) -> bool {
        let mut cancelled = false;
        let target_id = id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| self.get_active_dispatch().map(|t| t.id));
        if let Ok(mut map) = self.dispatch_cancel.lock() {
            if let Some(ref tid) = target_id {
                if let Some(tx) = map.remove(tid) {
                    let _ = tx.send(());
                    cancelled = true;
                }
            } else {
                for (_, tx) in map.drain() {
                    let _ = tx.send(());
                    cancelled = true;
                }
            }
        }
        if let Some(ref tid) = target_id {
            self.clear_active_dispatch_if(tid);
        } else if cancelled {
            self.set_active_dispatch(None);
        }
        cancelled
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
        self.advance_voice_state(None, vs);
    }

    /// A delayed timer must not overwrite a newer utterance or microphone phase.
    pub fn advance_voice_state(&self, expected_ts: Option<f64>, vs: VoicePipelineState) -> bool {
        let Ok(mut guard) = self.inner.write() else { return false };
        if expected_ts.is_some_and(|ts| guard.voice_state.ts != ts) {
            return false;
        }
        guard.voice_state = vs.clone();
        drop(guard);
        if let Ok(v) = serde_json::to_value(&vs) {
            self.broadcast("voice_state", v);
        }
        true
    }

    pub fn get_voice_state(&self) -> VoicePipelineState {
        self.inner
            .read()
            .map(|g| g.voice_state.clone())
            .unwrap_or_default()
    }

    pub fn push_voice_turn(&self, user_text: &str, assistant_text: &str) {
        let u = user_text.trim();
        let a = assistant_text.trim();
        if u.is_empty() || a.is_empty() {
            return;
        }
        let now = now_secs();
        if let Ok(mut guard) = self.inner.write() {
            guard.voice_chat_history.retain(|(_, _, ts)| (now - *ts) <= 180.0);
            guard.voice_chat_history.push_back((
                "user".into(),
                u.chars().take(240).collect(),
                now,
            ));
            guard.voice_chat_history.push_back((
                "assistant".into(),
                a.chars().take(240).collect(),
                now,
            ));
            while guard.voice_chat_history.len() > 8 {
                guard.voice_chat_history.pop_front();
            }
        }
    }

    pub fn recent_voice_history(&self) -> Vec<(String, String)> {
        let now = now_secs();
        self.inner
            .read()
            .map(|g| {
                g.voice_chat_history
                    .iter()
                    .filter(|(_, _, ts)| (now - *ts) <= 180.0)
                    .map(|(r, c, _)| (r.clone(), c.clone()))
                    .collect()
            })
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

    pub fn emit_ambient_notice(&self, notice: AmbientNotice) {
        let now = if notice.ts > 0.0 { notice.ts } else { now_secs() };
        if !notice.cooldown_key.is_empty() && notice.cooldown_sec > 0 {
            if let Ok(mut guard) = self.inner.write() {
                if let Some(&last_ts) = guard.notice_cooldowns.get(&notice.cooldown_key) {
                    if (now - last_ts) < (notice.cooldown_sec as f64) {
                        return;
                    }
                }
                guard.notice_cooldowns.insert(notice.cooldown_key.clone(), now);
                if guard.notice_cooldowns.len() > 128 {
                    guard.notice_cooldowns.retain(|_, ts| (now - *ts) < 7200.0);
                }
            }
        }
        if let Ok(v) = serde_json::to_value(&notice) {
            self.broadcast("ambient_notice", v);
        }
    }

    pub fn set_thermal_gpu(&self, tg: ThermalGpuState, broadcast: bool) {
        if let Ok(mut guard) = self.inner.write() {
            guard.thermal_gpu = tg.clone();
        }
        if broadcast {
            if let Ok(v) = serde_json::to_value(&tg) {
                self.broadcast("thermal_gpu", v);
            }
        }
    }

    pub fn get_thermal_gpu(&self) -> ThermalGpuState {
        self.inner
            .read()
            .map(|g| g.thermal_gpu.clone())
            .unwrap_or_default()
    }

    pub fn set_unread_badges(&self, ub: UnreadBadgesState, broadcast: bool) {
        let changed = if let Ok(mut guard) = self.inner.write() {
            let diff = guard.unread_badges.total != ub.total
                || guard.unread_badges.items.len() != ub.items.len();
            guard.unread_badges = ub.clone();
            diff
        } else {
            false
        };
        if broadcast && changed {
            if let Ok(v) = serde_json::to_value(&ub) {
                self.broadcast("unread_badges", v);
            }
        }
    }

    pub fn get_unread_badges(&self) -> UnreadBadgesState {
        self.inner
            .read()
            .map(|g| g.unread_badges.clone())
            .unwrap_or_default()
    }

    pub fn set_calendar_next(&self, cal: CalendarNextState, broadcast: bool) {
        let changed = if let Ok(mut guard) = self.inner.write() {
            let diff = guard.calendar_next.has_next != cal.has_next
                || guard.calendar_next.title != cal.title
                || guard.calendar_next.minutes_until != cal.minutes_until;
            guard.calendar_next = cal.clone();
            diff
        } else {
            false
        };
        if broadcast && changed {
            if let Ok(v) = serde_json::to_value(&cal) {
                self.broadcast("calendar_next", v);
            }
        }
    }

    pub fn get_calendar_next(&self) -> CalendarNextState {
        self.inner
            .read()
            .map(|g| g.calendar_next.clone())
            .unwrap_or_default()
    }

    pub fn set_dev_context(&self, dev: DevContextState, broadcast: bool) {
        let changed = if let Ok(mut guard) = self.inner.write() {
            let diff = guard.dev_context.branch != dev.branch
                || guard.dev_context.dirty_count != dev.dirty_count
                || guard.dev_context.docker_running != dev.docker_running
                || guard.dev_context.active_build != dev.active_build
                || guard.dev_context.download_active != dev.download_active
                || (dev.download_active && guard.dev_context.download_bps != dev.download_bps);
            guard.dev_context = dev.clone();
            diff
        } else {
            false
        };
        if broadcast && changed {
            if let Ok(v) = serde_json::to_value(&dev) {
                self.broadcast("dev_context", v);
            }
        }
    }

    pub fn get_dev_context(&self) -> DevContextState {
        self.inner
            .read()
            .map(|g| g.dev_context.clone())
            .unwrap_or_default()
    }

    pub fn set_clipboard_relay(&self, cb: ClipboardRelayState) {
        if let Ok(mut guard) = self.inner.write() {
            guard.clipboard_relay = Some(cb.clone());
        }
        if let Ok(v) = serde_json::to_value(&cb) {
            self.broadcast("clipboard_relay", v);
        }
    }

    pub fn get_clipboard_relay(&self) -> Option<ClipboardRelayState> {
        self.inner
            .read()
            .ok()
            .and_then(|g| g.clipboard_relay.clone())
    }

    pub fn set_display_env(&self, env: DisplayEnvState, broadcast: bool) {
        if let Ok(mut guard) = self.inner.write() {
            guard.display_env = env.clone();
        }
        if broadcast {
            if let Ok(v) = serde_json::to_value(&env) {
                self.broadcast("display_env", v);
            }
        }
    }

    pub fn get_display_env(&self) -> DisplayEnvState {
        self.inner
            .read()
            .map(|g| g.display_env.clone())
            .unwrap_or_default()
    }
}
