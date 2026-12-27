use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DailyStats {
    pub date: String,
    #[serde(default)]
    pub agent_active_secs: HashMap<String, u64>,
    #[serde(default)]
    pub tool_calls: HashMap<String, u64>,
    #[serde(default)]
    pub approvals_allow: u64,
    #[serde(default)]
    pub approvals_deny: u64,
    #[serde(default)]
    pub approvals_custom: u64,
    #[serde(default)]
    pub approvals_high_risk: u64,
    #[serde(default)]
    pub pomodoros_completed: u64,
    #[serde(default)]
    pub pomodoro_minutes: u64,
    #[serde(default)]
    pub tasks_dispatched: u64,
    #[serde(default)]
    pub voice_interactions: u64,
    #[serde(default)]
    pub fg_category_secs: HashMap<String, u64>,
}

#[derive(Debug, Default)]
struct StoreInner {
    loaded: bool,
    days: HashMap<String, DailyStats>,
    last_flush_secs: u64,
    dirty: bool,
}

fn store() -> &'static Mutex<StoreInner> {
    static STORE: OnceLock<Mutex<StoreInner>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(StoreInner::default()))
}

fn stats_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".xiaoju-desk").join("daily_stats.json"))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Convert Unix days since 1970-01-01 to (year, month, day) using Howard Hinnant's algorithm.
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m as u32, d as u32)
}

pub fn today_date_key() -> String {
    // Use local timezone offset (UTC+8 fallback on non-unix if unavailable)
    let secs = now_unix_secs() as i64;
    let local_secs = secs + local_utc_offset_secs();
    let days = local_secs.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

#[cfg(unix)]
fn local_utc_offset_secs() -> i64 {
    // Read local offset via libc `localtime_r` without extra crates.
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: isize,
        tm_zone: *const i8,
    }
    extern "C" {
        fn localtime_r(timep: *const isize, result: *mut Tm) -> *mut Tm;
    }
    let now = now_unix_secs() as isize;
    let mut tm = Tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 8 * 3600,
        tm_zone: std::ptr::null(),
    };
    unsafe {
        if !localtime_r(&now, &mut tm).is_null() {
            return tm.tm_gmtoff as i64;
        }
    }
    8 * 3600
}

#[cfg(target_os = "windows")]
fn local_utc_offset_secs() -> i64 {
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8],
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: [u16; 8],
        daylight_bias: i32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetTimeZoneInformation(lp_time_zone_information: *mut TimeZoneInformation) -> u32;
    }
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    const TIME_ZONE_ID_INVALID: u32 = 0xFFFF_FFFF;
    let mut tzi = TimeZoneInformation {
        bias: 0,
        standard_name: [0; 32],
        standard_date: [0; 8],
        standard_bias: 0,
        daylight_name: [0; 32],
        daylight_date: [0; 8],
        daylight_bias: 0,
    };
    let res = unsafe { GetTimeZoneInformation(&mut tzi) };
    if res == TIME_ZONE_ID_INVALID {
        return 8 * 3600;
    }
    let total_bias_mins = if res == TIME_ZONE_ID_DAYLIGHT {
        tzi.bias.saturating_add(tzi.daylight_bias)
    } else {
        tzi.bias.saturating_add(tzi.standard_bias)
    };
    -(total_bias_mins as i64) * 60
}

#[cfg(not(any(unix, target_os = "windows")))]
fn local_utc_offset_secs() -> i64 {
    8 * 3600
}

fn ensure_loaded(inner: &mut StoreInner) {
    if inner.loaded {
        return;
    }
    inner.loaded = true;
    if let Some(path) = stats_path() {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(map) = serde_json::from_str::<HashMap<String, DailyStats>>(&raw) {
                inner.days = map;
            }
        }
    }
    inner.last_flush_secs = now_unix_secs();
}

fn flush_locked(inner: &mut StoreInner, force: bool) {
    if !inner.dirty {
        return;
    }
    let now = now_unix_secs();
    if !force && now.saturating_sub(inner.last_flush_secs) < 25 {
        return;
    }
    // Keep only the latest 30 days
    if inner.days.len() > 30 {
        let mut keys: Vec<String> = inner.days.keys().cloned().collect();
        keys.sort();
        while keys.len() > 30 {
            if let Some(old) = keys.first().cloned() {
                inner.days.remove(&old);
                keys.remove(0);
            }
        }
    }
    if let Some(path) = stats_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(body) = serde_json::to_string_pretty(&inner.days) {
            let _ = fs::write(path, body);
        }
    }
    inner.dirty = false;
    inner.last_flush_secs = now;
}

pub fn flush_now() {
    if let Ok(mut g) = store().lock() {
        flush_locked(&mut g, true);
    }
}

fn with_today_mut<F>(force_flush: bool, f: F)
where
    F: FnOnce(&mut DailyStats),
{
    let Ok(mut inner) = store().lock() else {
        return;
    };
    ensure_loaded(&mut inner);
    let key = today_date_key();
    let entry = inner
        .days
        .entry(key.clone())
        .or_insert_with(|| DailyStats {
            date: key,
            ..Default::default()
        });
    f(entry);
    inner.dirty = true;
    flush_locked(&mut inner, force_flush);
}

pub fn record_agent_active_tick(apps: &[String], delta_secs: u64) {
    if apps.is_empty() || delta_secs == 0 {
        return;
    }
    with_today_mut(false, |d| {
        for app in apps {
            let k = app.trim().to_lowercase();
            if !k.is_empty() {
                *d.agent_active_secs.entry(k).or_insert(0) += delta_secs;
            }
        }
    });
}

pub fn record_tool_call(app: &str) {
    let k = app.trim().to_lowercase();
    if k.is_empty() {
        return;
    }
    with_today_mut(false, |d| {
        *d.tool_calls.entry(k).or_insert(0) += 1;
    });
}

pub fn record_approval(decision: &str, risk: &str) {
    with_today_mut(true, |d| {
        match decision {
            "allow" => d.approvals_allow += 1,
            "deny" => d.approvals_deny += 1,
            _ => d.approvals_custom += 1,
        }
        if risk == "high" {
            d.approvals_high_risk += 1;
        }
    });
    let _ = record_bond_action("approval", 0, 0.0);
}

pub fn record_pomodoro(minutes: u64) {
    with_today_mut(true, |d| {
        d.pomodoros_completed += 1;
        d.pomodoro_minutes += minutes;
    });
    let _ = record_bond_action("pomodoro", minutes, 0.0);
}

pub fn record_task_dispatch() {
    with_today_mut(true, |d| {
        d.tasks_dispatched += 1;
    });
    let _ = record_bond_action("dispatch", 0, 0.0);
}

pub fn record_voice_interaction() {
    with_today_mut(false, |d| {
        d.voice_interactions += 1;
    });
}

pub fn record_fg_category_secs(category: &str, delta_secs: u64) {
    let k = category.trim().to_lowercase();
    if k.is_empty() || delta_secs == 0 {
        return;
    }
    with_today_mut(false, |d| {
        *d.fg_category_secs.entry(k).or_insert(0) += delta_secs;
    });
}

pub fn get_today_fg_stats() -> serde_json::Value {
    let Ok(mut inner) = store().lock() else {
        return json!({ "total_secs": 0, "categories": {} });
    };
    ensure_loaded(&mut inner);
    let key = today_date_key();
    let cats = inner
        .days
        .get(&key)
        .map(|d| d.fg_category_secs.clone())
        .unwrap_or_default();
    let total: u64 = cats.values().sum();
    json!({
        "date": key,
        "total_secs": total,
        "categories": cats,
    })
}

pub fn format_duration_zh(secs: u64) -> String {
    if secs < 60 {
        return format!("{}秒", secs);
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{}分钟", mins);
    }
    let h = mins / 60;
    let m = mins % 60;
    if m == 0 {
        format!("{}小时", h)
    } else {
        format!("{}小时{}分", h, m)
    }
}

pub fn get_today_stats() -> DailyStats {
    let Ok(mut inner) = store().lock() else {
        return DailyStats {
            date: today_date_key(),
            ..Default::default()
        };
    };
    ensure_loaded(&mut inner);
    let key = today_date_key();
    inner.days.get(&key).cloned().unwrap_or_else(|| DailyStats {
        date: key,
        ..Default::default()
    })
}

pub fn format_spoken_summary() -> String {
    let st = get_today_stats();
    let total_secs: u64 = st.agent_active_secs.values().sum();
    let total_tools: u64 = st.tool_calls.values().sum();
    let total_ap = st.approvals_allow + st.approvals_deny + st.approvals_custom;

    if total_secs == 0 && total_tools == 0 && total_ap == 0 && st.pomodoros_completed == 0 {
        return "今天还没有 AI 打工和番茄专注记录，准备开工时叫我就好。".into();
    }

    let mut parts: Vec<String> = Vec::new();
    if total_secs > 0 {
        let top_agent = st
            .agent_active_secs
            .iter()
            .max_by_key(|(_, v)| **v)
            .map(|(k, _)| k.as_str())
            .unwrap_or("AI");
        parts.push(format!(
            "今天 AI 累计干活{}，主力是 {}",
            format_duration_zh(total_secs),
            top_agent
        ));
    }
    if total_tools > 0 {
        parts.push(format!("执行了 {} 次工具调用", total_tools));
    }
    if total_ap > 0 {
        parts.push(format!("你拍板审批了 {} 次", total_ap));
    }
    if st.pomodoros_completed > 0 {
        parts.push(format!(
            "完成了 {} 个番茄钟共 {} 分钟",
            st.pomodoros_completed, st.pomodoro_minutes
        ));
    }
    format!("{}。", parts.join("，"))
}

pub fn get_report_json() -> Value {
    let Ok(mut inner) = store().lock() else {
        return json!({});
    };
    ensure_loaded(&mut inner);
    let key = today_date_key();
    let today = inner.days.get(&key).cloned().unwrap_or_else(|| DailyStats {
        date: key.clone(),
        ..Default::default()
    });
    let total_active_secs: u64 = today.agent_active_secs.values().sum();
    let total_tool_calls: u64 = today.tool_calls.values().sum();
    let total_approvals = today.approvals_allow + today.approvals_deny + today.approvals_custom;

    let mut agents_ranked: Vec<(String, u64, u64)> = Vec::new();
    let mut all_keys: std::collections::HashSet<String> = today.agent_active_secs.keys().cloned().collect();
    for k in today.tool_calls.keys() {
        all_keys.insert(k.clone());
    }
    for k in all_keys {
        let secs = *today.agent_active_secs.get(&k).unwrap_or(&0);
        let calls = *today.tool_calls.get(&k).unwrap_or(&0);
        agents_ranked.push((k, secs, calls));
    }
    agents_ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));

    let agents_json: Vec<Value> = agents_ranked
        .into_iter()
        .map(|(app, secs, calls)| {
            json!({
                "app": app,
                "active_secs": secs,
                "active_label": format_duration_zh(secs),
                "tool_calls": calls
            })
        })
        .collect();

    // Recent 7 days trend
    let mut sorted_days: Vec<&DailyStats> = inner.days.values().collect();
    sorted_days.sort_by(|a, b| a.date.cmp(&b.date));
    let recent_7d: Vec<Value> = sorted_days
        .into_iter()
        .rev()
        .take(7)
        .rev()
        .map(|d| {
            let secs: u64 = d.agent_active_secs.values().sum();
            let calls: u64 = d.tool_calls.values().sum();
            json!({
                "date": d.date,
                "active_secs": secs,
                "tool_calls": calls,
                "approvals": d.approvals_allow + d.approvals_deny + d.approvals_custom,
                "pomodoros": d.pomodoros_completed
            })
        })
        .collect();

    drop(inner);
    let summary_text = format_spoken_summary();

    json!({
        "date": today.date,
        "total_active_secs": total_active_secs,
        "total_active_label": format_duration_zh(total_active_secs),
        "total_tool_calls": total_tool_calls,
        "total_approvals": total_approvals,
        "approvals_allow": today.approvals_allow,
        "approvals_deny": today.approvals_deny,
        "approvals_custom": today.approvals_custom,
        "approvals_high_risk": today.approvals_high_risk,
        "pomodoros_completed": today.pomodoros_completed,
        "pomodoro_minutes": today.pomodoro_minutes,
        "tasks_dispatched": today.tasks_dispatched,
        "voice_interactions": today.voice_interactions,
        "agents": agents_json,
        "recent_7d": recent_7d,
        "summary_text": summary_text,
        "pet_bond": get_pet_bond()
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PetBondState {
    pub xp: u64,
    pub level: u32,
    pub title: String,
    pub mood: i32,
    #[serde(default)]
    pub pat_count: u64,
    #[serde(default)]
    pub poke_count: u64,
    #[serde(default)]
    pub hydrate_count: u64,
    #[serde(default)]
    pub streak_days: u32,
    #[serde(default)]
    pub streak_multiplier: f32,
    #[serde(default)]
    pub last_active_day: String,
    #[serde(default)]
    pub daily_date: String,
    #[serde(default)]
    pub daily_cowork_xp: u64,
    #[serde(default)]
    pub daily_care_xp: u64,
    #[serde(default)]
    pub daily_play_xp: u64,
    #[serde(default)]
    pub daily_checkin_done: bool,
    #[serde(default)]
    pub cowork_accum_secs: u64,
    #[serde(default = "default_auto_acc")]
    pub selected_accessory: String,
    #[serde(default)]
    pub unlocked_accessory: String,
    #[serde(default)]
    pub unlocked_accessories: Vec<String>,
    #[serde(default)]
    pub has_sparkle: bool,
    #[serde(default)]
    pub current_level_xp: u64,
    #[serde(default)]
    pub next_level_xp: u64,
    #[serde(default)]
    pub last_action_ts: HashMap<String, u64>,
    #[serde(default)]
    pub last_claimed_hydrate_ts: u64,
}

fn default_auto_acc() -> String {
    "auto".into()
}

impl Default for PetBondState {
    fn default() -> Self {
        let mut s = Self {
            xp: 0,
            level: 1,
            title: "初见".into(),
            mood: 70,
            pat_count: 0,
            poke_count: 0,
            hydrate_count: 0,
            streak_days: 1,
            streak_multiplier: 1.0,
            last_active_day: String::new(),
            daily_date: String::new(),
            daily_cowork_xp: 0,
            daily_care_xp: 0,
            daily_play_xp: 0,
            daily_checkin_done: false,
            cowork_accum_secs: 0,
            selected_accessory: "auto".into(),
            unlocked_accessory: "none".into(),
            unlocked_accessories: Vec::new(),
            has_sparkle: false,
            current_level_xp: 0,
            next_level_xp: 60,
            last_action_ts: HashMap::new(),
            last_claimed_hydrate_ts: 0,
        };
        sync_bond_derived(&mut s);
        s
    }
}

const BOND_LEVELS: &[(u32, u64, &str)] = &[
    (1, 0, "初见"),
    (2, 60, "熟络"),
    (3, 220, "贴贴好友"),
    (4, 520, "默契伙伴"),
    (5, 1000, "赛博拍档"),
    (6, 1700, "心有灵犀"),
    (7, 2700, "铁杆搭子"),
    (8, 4000, "星际旅伴"),
    (9, 5800, "灵魂共振"),
    (10, 8000, "橘座本尊"),
];

const CAP_COWORK_DAILY: u64 = 30;
const CAP_CARE_DAILY: u64 = 30;
const CAP_PLAY_DAILY: u64 = 15;

fn streak_multiplier_for(days: u32) -> f32 {
    if days >= 30 {
        1.5
    } else if days >= 14 {
        1.4
    } else if days >= 7 {
        1.25
    } else if days >= 3 {
        1.1
    } else {
        1.0
    }
}

fn yesterday_date_key() -> String {
    let secs = now_unix_secs() as i64;
    let local_secs = secs + local_utc_offset_secs() - 86_400;
    let days = local_secs.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

fn bond_level_info(xp: u64) -> (u32, &'static str, u64, u64) {
    let mut cur = BOND_LEVELS[0];
    let mut next_xp = BOND_LEVELS[1].1;
    for (idx, &entry) in BOND_LEVELS.iter().enumerate() {
        if xp >= entry.1 {
            cur = entry;
            next_xp = BOND_LEVELS.get(idx + 1).map(|n| n.1).unwrap_or(entry.1);
        }
    }
    (cur.0, cur.2, cur.1, next_xp)
}

fn sync_bond_derived(bond: &mut PetBondState) {
    let (lvl, title, cur_xp, next_xp) = bond_level_info(bond.xp);
    bond.level = lvl;
    bond.title = title.into();
    bond.current_level_xp = cur_xp;
    bond.next_level_xp = next_xp;
    bond.streak_multiplier = streak_multiplier_for(bond.streak_days.max(1));
    bond.has_sparkle = lvl >= 5;

    let mut unlocked = Vec::new();
    if lvl >= 2 {
        unlocked.push("ears".to_string());
    }
    if lvl >= 3 {
        unlocked.push("crown".to_string());
    }
    if lvl >= 4 {
        unlocked.push("halo".to_string());
    }
    bond.unlocked_accessories = unlocked.clone();

    let highest = unlocked.last().cloned().unwrap_or_else(|| "none".into());
    let sel = bond.selected_accessory.trim().to_lowercase();
    bond.unlocked_accessory = match sel.as_str() {
        "none" => "none".into(),
        "ears" | "crown" | "halo" if unlocked.iter().any(|u| u == &sel) => sel,
        _ => {
            bond.selected_accessory = "auto".into();
            highest
        }
    };
}

fn ensure_bond_day(bond: &mut PetBondState) {
    let today = today_date_key();
    if bond.daily_date != today {
        let yest = yesterday_date_key();
        if bond.last_active_day == yest {
            bond.streak_days = bond.streak_days.saturating_add(1);
        } else if !bond.last_active_day.is_empty() && bond.last_active_day != today {
            // Gentle reset: only streak resets, permanent XP is never deducted
            bond.streak_days = 1;
        } else {
            bond.streak_days = bond.streak_days.max(1);
        }
        bond.daily_date = today.clone();
        bond.last_active_day = today;
        bond.daily_cowork_xp = 0;
        bond.daily_care_xp = 0;
        bond.daily_play_xp = 0;
        bond.daily_checkin_done = false;
        // Mood gently drifts toward daily baseline (65, or 72 at Lv.6+)
        let base_mood = if bond.level >= 6 { 72 } else { 65 };
        bond.mood = ((bond.mood + base_mood) / 2).clamp(35, 90);
        sync_bond_derived(bond);
    }
}

fn bond_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".xiaoju-desk").join("pet_bond.json"))
}

fn bond_store() -> &'static Mutex<Option<PetBondState>> {
    static BOND: OnceLock<Mutex<Option<PetBondState>>> = OnceLock::new();
    BOND.get_or_init(|| Mutex::new(None))
}

fn save_bond_file(snap: &PetBondState) {
    if let Some(path) = bond_path() {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_string_pretty(snap) {
            let _ = fs::write(path, raw);
        }
    }
}

fn load_bond_locked(slot: &mut Option<PetBondState>) -> &mut PetBondState {
    if slot.is_none() {
        let mut loaded = bond_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<PetBondState>(&s).ok())
            .unwrap_or_default();
        ensure_bond_day(&mut loaded);
        sync_bond_derived(&mut loaded);
        *slot = Some(loaded);
    }
    let b = slot.as_mut().unwrap();
    ensure_bond_day(b);
    b
}

pub fn get_pet_bond() -> PetBondState {
    let Ok(mut guard) = bond_store().lock() else {
        return PetBondState::default();
    };
    load_bond_locked(&mut guard).clone()
}

pub fn set_pet_accessory(accessory: &str) -> Result<PetBondState, String> {
    let norm = accessory.trim().to_lowercase();
    if !matches!(norm.as_str(), "auto" | "none" | "ears" | "crown" | "halo") {
        return Err(format!("未知头饰: {}", accessory));
    }
    let Ok(mut guard) = bond_store().lock() else {
        return Err("亲密度状态锁异常".into());
    };
    let bond = load_bond_locked(&mut guard);
    if matches!(norm.as_str(), "ears" | "crown" | "halo")
        && !bond.unlocked_accessories.iter().any(|u| u == &norm)
    {
        return Err("该头饰尚未解锁".into());
    }
    bond.selected_accessory = norm;
    sync_bond_derived(bond);
    let snap = bond.clone();
    save_bond_file(&snap);
    Ok(snap)
}

/// Core 4-dimension anti-farming Bond action processor.
/// Returns `(updated_state, leveled_up, xp_gained)`.
fn apply_bond_action_inner(
    bond: &mut PetBondState,
    action: &str,
    amount: u64,
    ref_ts: f64,
    now_sec: u64,
) -> (bool, u64) {
    ensure_bond_day(bond);
    let prev_level = bond.level;
    let mut gained_total: u64 = 0;

    // 1. Daily automatic first-activity check-in (once/day, scaled by streak multiplier)
    if !bond.daily_checkin_done && action != "poke" {
        bond.daily_checkin_done = true;
        let checkin_xp = (10.0 * bond.streak_multiplier).round() as u64;
        bond.xp = bond.xp.saturating_add(checkin_xp);
        gained_total = gained_total.saturating_add(checkin_xp);
    }

    let check_cooldown = |map: &HashMap<String, u64>, key: &str, cd_secs: u64| -> bool {
        map.get(key)
            .map(|&last| now_sec.saturating_sub(last) >= cd_secs)
            .unwrap_or(true)
    };

    match action {
        "pat" => {
            bond.pat_count = bond.pat_count.saturating_add(1);
            bond.mood = (bond.mood + 4).clamp(0, 100);
            if check_cooldown(&bond.last_action_ts, "pat", 900) && bond.daily_play_xp < CAP_PLAY_DAILY {
                let add = 2u64.min(CAP_PLAY_DAILY - bond.daily_play_xp);
                bond.daily_play_xp += add;
                bond.xp = bond.xp.saturating_add(add);
                gained_total += add;
                bond.last_action_ts.insert("pat".into(), now_sec);
            }
        }
        "knock" => {
            bond.mood = (bond.mood + 2).clamp(0, 100);
            if check_cooldown(&bond.last_action_ts, "knock", 900) && bond.daily_play_xp < CAP_PLAY_DAILY {
                let add = 1u64.min(CAP_PLAY_DAILY - bond.daily_play_xp);
                bond.daily_play_xp += add;
                bond.xp = bond.xp.saturating_add(add);
                gained_total += add;
                bond.last_action_ts.insert("knock".into(), now_sec);
            }
        }
        "firefly" => {
            bond.mood = (bond.mood + 3).clamp(0, 100);
            if check_cooldown(&bond.last_action_ts, "firefly", 900) && bond.daily_play_xp < CAP_PLAY_DAILY {
                let add = 2u64.min(CAP_PLAY_DAILY - bond.daily_play_xp);
                bond.daily_play_xp += add;
                bond.xp = bond.xp.saturating_add(add);
                gained_total += add;
                bond.last_action_ts.insert("firefly".into(), now_sec);
            }
        }
        "voice" | "wrapup" => {
            bond.mood = (bond.mood + 3).clamp(0, 100);
            if check_cooldown(&bond.last_action_ts, "voice", 300) && bond.daily_play_xp < CAP_PLAY_DAILY {
                let add = 3u64.min(CAP_PLAY_DAILY - bond.daily_play_xp);
                bond.daily_play_xp += add;
                bond.xp = bond.xp.saturating_add(add);
                gained_total += add;
                bond.last_action_ts.insert("voice".into(), now_sec);
            }
        }
        "poke" => {
            bond.poke_count = bond.poke_count.saturating_add(1);
            bond.mood = (bond.mood - 3).clamp(0, 100);
        }
        "pomodoro" => {
            // Anti-cheese: require >= 15 minutes completed pomodoro
            if amount >= 15 {
                bond.mood = (bond.mood + 6).clamp(0, 100);
                if bond.daily_care_xp < CAP_CARE_DAILY {
                    let add = 10u64.min(CAP_CARE_DAILY - bond.daily_care_xp);
                    bond.daily_care_xp += add;
                    bond.xp = bond.xp.saturating_add(add);
                    gained_total += add;
                }
            }
        }
        "hydrate" => {
            // Anti-cheese: require a real fresh hydrate_ts triggered by presence watcher, claimable once
            let h_ts = ref_ts.max(0.0).round() as u64;
            let fresh = h_ts > 0
                && h_ts != bond.last_claimed_hydrate_ts
                && now_sec.saturating_sub(h_ts) <= 3600;
            if fresh {
                bond.last_claimed_hydrate_ts = h_ts;
                bond.hydrate_count = bond.hydrate_count.saturating_add(1);
                bond.mood = (bond.mood + 5).clamp(0, 100);
                if bond.daily_care_xp < CAP_CARE_DAILY {
                    let add = 6u64.min(CAP_CARE_DAILY - bond.daily_care_xp);
                    bond.daily_care_xp += add;
                    bond.xp = bond.xp.saturating_add(add);
                    gained_total += add;
                }
            }
        }
        "approval" => {
            bond.mood = (bond.mood + 1).clamp(0, 100);
            if check_cooldown(&bond.last_action_ts, "approval", 30) && bond.daily_cowork_xp < CAP_COWORK_DAILY {
                let add = 2u64.min(CAP_COWORK_DAILY - bond.daily_cowork_xp);
                bond.daily_cowork_xp += add;
                bond.xp = bond.xp.saturating_add(add);
                gained_total += add;
                bond.last_action_ts.insert("approval".into(), now_sec);
            }
        }
        "dispatch" => {
            bond.mood = (bond.mood + 1).clamp(0, 100);
            if check_cooldown(&bond.last_action_ts, "dispatch", 120) && bond.daily_cowork_xp < CAP_COWORK_DAILY {
                let add = 3u64.min(CAP_COWORK_DAILY - bond.daily_cowork_xp);
                bond.daily_cowork_xp += add;
                bond.xp = bond.xp.saturating_add(add);
                gained_total += add;
                bond.last_action_ts.insert("dispatch".into(), now_sec);
            }
        }
        "cowork_tick" => {
            // Accumulate seated active co-work seconds; every 15 min (900s) awards +4 XP
            bond.cowork_accum_secs = bond.cowork_accum_secs.saturating_add(amount);
            while bond.cowork_accum_secs >= 900 {
                bond.cowork_accum_secs -= 900;
                bond.mood = (bond.mood + 2).clamp(0, 100);
                if bond.daily_cowork_xp < CAP_COWORK_DAILY {
                    let add = 4u64.min(CAP_COWORK_DAILY - bond.daily_cowork_xp);
                    bond.daily_cowork_xp += add;
                    bond.xp = bond.xp.saturating_add(add);
                    gained_total += add;
                }
            }
        }
        _ => {}
    }

    sync_bond_derived(bond);
    let leveled_up = bond.level > prev_level;
    (leveled_up, gained_total)
}

pub fn record_bond_action(action: &str, amount: u64, ref_ts: f64) -> (PetBondState, bool, u64) {
    let Ok(mut guard) = bond_store().lock() else {
        return (PetBondState::default(), false, 0);
    };
    let bond = load_bond_locked(&mut guard);
    let now_sec = now_unix_secs();
    let (leveled_up, gained) = apply_bond_action_inner(bond, action, amount, ref_ts, now_sec);
    let snap = bond.clone();
    if gained > 0 || matches!(action, "pat" | "poke" | "knock" | "hydrate" | "pomodoro") {
        save_bond_file(&snap);
    }
    (snap, leveled_up, gained)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_duration_zh() {
        assert_eq!(format_duration_zh(45), "45秒");
        assert_eq!(format_duration_zh(185), "3分钟");
        assert_eq!(format_duration_zh(3600), "1小时");
        assert_eq!(format_duration_zh(4500), "1小时15分");
    }

    #[test]
    fn test_civil_from_days_epoch() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[test]
    fn test_bond_level_progression_and_anti_farming() {
        assert_eq!(bond_level_info(0).0, 1);
        assert_eq!(bond_level_info(60).0, 2);
        assert_eq!(bond_level_info(220).0, 3);
        assert_eq!(bond_level_info(520).0, 4);
        assert_eq!(bond_level_info(1000).0, 5);
        assert_eq!(bond_level_info(8000).0, 10);

        let mut b = PetBondState::default();
        b.daily_date = today_date_key();
        b.last_active_day = b.daily_date.clone();

        // First pat triggers daily checkin (+10) + pat (+2) = 12
        let (_, g1) = apply_bond_action_inner(&mut b, "pat", 0, 0.0, 10_000);
        assert_eq!(g1, 12);
        // Immediate second pat within 15m cooldown gives 0 XP
        let (_, g2) = apply_bond_action_inner(&mut b, "pat", 0, 0.0, 10_030);
        assert_eq!(g2, 0);
        // Short 1-minute pomodoro gives 0 XP
        let (_, g3) = apply_bond_action_inner(&mut b, "pomodoro", 1, 0.0, 10_100);
        assert_eq!(g3, 0);
        // Real 25-minute pomodoro gives +10 XP
        let (_, g4) = apply_bond_action_inner(&mut b, "pomodoro", 25, 0.0, 10_200);
        assert_eq!(g4, 10);
        // Fake hydrate with ref_ts=0 gives 0 XP; real hydrate gives +6 once only
        let (_, g5) = apply_bond_action_inner(&mut b, "hydrate", 0, 0.0, 10_300);
        assert_eq!(g5, 0);
        let (_, g6) = apply_bond_action_inner(&mut b, "hydrate", 0, 10_250.0, 10_300);
        assert_eq!(g6, 6);
        let (_, g7) = apply_bond_action_inner(&mut b, "hydrate", 0, 10_250.0, 10_320);
        assert_eq!(g7, 0);
    }
}
