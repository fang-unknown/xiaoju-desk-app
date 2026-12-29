use serde_json::{json, Value};
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::Command;
use xiaoju_core::{CampNodeConfig, PeripheralEvent, PowerNetState};

use crate::state::AppState;

/// Parse `netstat -ibn` output on macOS and sum `(rx_bytes, tx_bytes)` across physical `en*` `<Link#...>` rows.
#[cfg(any(target_os = "macos", test))]
pub fn parse_macos_netstat_bytes(raw: &str) -> (u64, u64) {
    let mut rx_total: u64 = 0;
    let mut tx_total: u64 = 0;
    for line in raw.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 10 {
            continue;
        }
        let iface = cols[0];
        let net = cols[2];
        if !iface.starts_with("en") || !net.starts_with("<Link#") {
            continue;
        }
        // Standard macOS `netstat -ibn` columns on `<Link#N>` rows:
        // Name Mtu Network Address Ipkts Ierrs Ibytes Opkts Oerrs Obytes Coll
        // Note: Address may be omitted on some virtual links, so take Ibytes/Obytes from the right
        // (cols[len-5] = Ibytes, cols[len-2] = Obytes when Coll is present -> check numeric).
        let (ib, ob) = if cols.len() >= 11 {
            (cols[6].parse::<u64>().ok(), cols[9].parse::<u64>().ok())
        } else {
            (cols[5].parse::<u64>().ok(), cols[8].parse::<u64>().ok())
        };
        if let (Some(i), Some(o)) = (ib, ob) {
            rx_total = rx_total.saturating_add(i);
            tx_total = tx_total.saturating_add(o);
        }
    }
    (rx_total, tx_total)
}

/// Parse `pmset -g batt` output on macOS into `(has_battery, battery_pct, charging, plugged_in)`.
#[cfg(any(target_os = "macos", test))]
pub fn parse_macos_pmset_batt(raw: &str) -> (bool, u8, bool, bool) {
    let low = raw.to_lowercase();
    let plugged_in = low.contains("'ac power'");
    for line in raw.lines() {
        if line.contains("InternalBattery") {
            let l = line.to_lowercase();
            let pct = line
                .split('%')
                .next()
                .and_then(|before| before.split_whitespace().last())
                .and_then(|s| s.parse::<u16>().ok())
                .map(|v| v.min(100) as u8)
                .unwrap_or(100);
            let charging = !l.contains("discharging")
                && (l.contains("charging;") || l.contains("finishing charge"));
            return (true, pct, charging, plugged_in);
        }
    }
    (false, 100, false, plugged_in)
}

/// Parse `H:MM remaining` from `pmset -g batt` output into total remaining minutes.
#[cfg(any(target_os = "macos", test))]
pub fn parse_macos_pmset_rem_min(raw: &str) -> Option<u32> {
    for line in raw.lines() {
        if !line.contains("InternalBattery") {
            continue;
        }
        for tok in line.split_whitespace() {
            if let Some((h_s, m_s)) = tok.split_once(':') {
                if let (Ok(h), Ok(m)) = (h_s.parse::<u32>(), m_s.parse::<u32>()) {
                    if h <= 48 && m < 60 {
                        return Some(h * 60 + m);
                    }
                }
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
async fn sample_net_bytes() -> (u64, u64) {
    let out = run_stdout("/usr/sbin/netstat", &["-ibn"]).await;
    parse_macos_netstat_bytes(&out)
}

#[cfg(target_os = "macos")]
async fn sample_battery() -> (bool, u8, bool, bool, Option<u32>) {
    let out = run_stdout("/usr/bin/pmset", &["-g", "batt"]).await;
    let (has, pct, chg, plug) = parse_macos_pmset_batt(&out);
    let rem_min = parse_macos_pmset_rem_min(&out);
    (has, pct, chg, plug, rem_min)
}

#[cfg(target_os = "windows")]
async fn sample_net_bytes() -> (u64, u64) {
    tokio::task::spawn_blocking(crate::win_native::sample_net_bytes)
        .await
        .unwrap_or((0, 0))
}

#[cfg(target_os = "windows")]
async fn sample_battery() -> (bool, u8, bool, bool, Option<u32>) {
    #[repr(C)]
    #[derive(Default)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemPowerStatus(lp_system_power_status: *mut SystemPowerStatus) -> i32;
    }
    let mut sps = SystemPowerStatus::default();
    let ok = unsafe { GetSystemPowerStatus(&mut sps) };
    if ok == 0 {
        return (false, 100, false, true, None);
    }
    let has_battery = (sps.battery_flag & 128) == 0 && sps.battery_life_percent <= 100;
    let plugged_in = sps.ac_line_status == 1;
    let charging = has_battery && ((sps.battery_flag & 8) != 0);
    let pct = if has_battery { sps.battery_life_percent } else { 100 };
    let rem_min = if has_battery && sps.battery_life_time != u32::MAX && sps.battery_life_time > 0 {
        Some((sps.battery_life_time / 60).min(2880))
    } else {
        None
    };
    (has_battery, pct, charging, plugged_in, rem_min)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_net_bytes() -> (u64, u64) {
    (0, 0)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_battery() -> (bool, u8, bool, bool, Option<u32>) {
    (false, 100, false, true, None)
}

async fn run_stdout(bin: &str, args: &[&str]) -> String {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x08000000);
    }
    cmd.output()
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
async fn sample_local_hardware() -> (u64, f64, f64, u64, u64, f64) {
    // Returns (cpu_pct, mem_used_gb, mem_tot_gb, disk_pct, free_gb, load1)
    static MEM_TOT_GB: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
    let mem_tot_gb = match MEM_TOT_GB.get() {
        Some(&v) => v,
        None => {
            let mem_bytes_str = run_stdout("/usr/sbin/sysctl", &["-n", "hw.memsize"]).await;
            let mem_tot_bytes = mem_bytes_str
                .trim()
                .parse::<u64>()
                .unwrap_or(16 * 1024 * 1024 * 1024);
            let gb = (mem_tot_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
            let _ = MEM_TOT_GB.set(gb);
            gb
        }
    };

    let vm_out = run_stdout("/usr/bin/vm_stat", &[]).await;
    let mut page_size: u64 = 16384;
    let mut active: u64 = 0;
    let mut wired: u64 = 0;
    let mut compressed: u64 = 0;
    for line in vm_out.lines() {
        if let Some(pos) = line.find("page size of ") {
            let rest = &line[pos + 13..];
            if let Some(num) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok()) {
                page_size = num;
            }
        } else if let Some((_, val)) = line.split_once(':') {
            let pages = val.trim().trim_end_matches('.').parse::<u64>().unwrap_or(0);
            if line.starts_with("Pages active") {
                active = pages;
            } else if line.starts_with("Pages wired down") {
                wired = pages;
            } else if line.starts_with("Pages occupied by compressor") {
                compressed = pages;
            }
        }
    }
    let used_bytes = (active + wired + compressed).saturating_mul(page_size);
    let mem_used_gb = ((used_bytes as f64) / (1024.0 * 1024.0 * 1024.0)).min(mem_tot_gb);

    // Load average
    let load_out = run_stdout("/usr/sbin/sysctl", &["-n", "vm.loadavg"]).await;
    let load1 = load_out
        .trim()
        .trim_matches(|c| c == '{' || c == '}')
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);

    // CPU percentage from `top -l 1 -n 0`
    let top_out = run_stdout("/usr/bin/top", &["-l", "1", "-n", "0"]).await;
    let mut cpu_pct: u64 = 0;
    for line in top_out.lines() {
        if line.starts_with("CPU usage:") {
            let mut idle_val: Option<f64> = None;
            for part in line.split(',') {
                if part.contains("idle") {
                    idle_val = part
                        .split('%')
                        .next()
                        .and_then(|s| s.split_whitespace().last())
                        .and_then(|s| s.parse::<f64>().ok());
                }
            }
            if let Some(idle) = idle_val {
                cpu_pct = (100.0 - idle).clamp(0.0, 100.0).round() as u64;
            }
            break;
        }
    }

    // Disk usage on `/`
    let df_out = run_stdout("/bin/df", &["-k", "/"]).await;
    let mut disk_pct: u64 = 0;
    let mut free_gb: u64 = 0;
    if let Some(line) = df_out.lines().nth(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 5 {
            if let Ok(avail_kb) = cols[3].parse::<u64>() {
                free_gb = avail_kb / (1024 * 1024);
            }
            if let Ok(pct) = cols[4].trim_end_matches('%').parse::<u64>() {
                disk_pct = pct.min(100);
            }
        }
    }

    (cpu_pct, mem_used_gb, mem_tot_gb, disk_pct, free_gb, load1)
}

#[cfg(target_os = "windows")]
async fn sample_local_hardware() -> (u64, f64, f64, u64, u64, f64) {
    tokio::task::spawn_blocking(crate::win_native::sample_cpu_mem_disk)
        .await
        .unwrap_or((0, 0.0, 16.0, 0, 0, 0.0))
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_local_hardware() -> (u64, f64, f64, u64, u64, f64) {
    (12, 6.0, 16.0, 40, 200, 0.5)
}

fn map_weather_kind(code: u32) -> &'static str {
    match code {
        113 => "sunny",
        116 | 119 | 122 | 143 | 248 | 260 => "cloudy",
        176..=200 | 263..=314 | 353..=365 | 386..=389 => "rain",
        227 | 230 | 317..=350 | 368..=377 | 392..=395 => "snow",
        _ => "cloudy",
    }
}

fn url_encode_weather_city(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(*b as char),
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// Detect the real local city via domestic CN-direct endpoints (bypassing proxies/VPNs)
/// so weather never mislocates to an overseas proxy exit node.
async fn detect_real_local_city(curl_bin: &str) -> Option<String> {
    // 1. Primary: myip.ipip.net/json (domestic CN-direct)
    let mut cmd = Command::new(curl_bin);
    cmd.args(["-fsSL", "--noproxy", "*", "--max-time", "4", "https://myip.ipip.net/json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x08000000);
    }
    if let Ok(out) = cmd.output().await {
        if out.status.success() {
            if let Ok(val) = serde_json::from_slice::<Value>(&out.stdout) {
                if let Some(locs) = val.pointer("/data/location").and_then(|v| v.as_array()) {
                    let city = locs
                        .get(2)
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            locs.get(1)
                                .and_then(|v| v.as_str())
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                        });
                    if let Some(c) = city {
                        return Some(c.to_string());
                    }
                }
            }
        }
    }

    // 2. Fallback: whois.pconline.com.cn (domestic CN-direct)
    let mut cmd2 = Command::new(curl_bin);
    cmd2.args([
        "-fsSL",
        "--noproxy",
        "*",
        "--max-time",
        "4",
        "https://whois.pconline.com.cn/ipJson.jsp?json=true",
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        cmd2.creation_flags(0x08000000);
    }
    if let Ok(out2) = cmd2.output().await {
        if out2.status.success() {
            let raw = String::from_utf8_lossy(&out2.stdout);
            if let (Some(s), Some(e)) = (raw.find('{'), raw.rfind('}')) {
                if e > s {
                    if let Ok(j) = serde_json::from_str::<Value>(&raw[s..=e]) {
                        let city = j
                            .get("city")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|c| !c.is_empty())
                            .or_else(|| {
                                j.get("pro")
                                    .and_then(|v| v.as_str())
                                    .map(str::trim)
                                    .filter(|c| !c.is_empty())
                            })
                            .map(|c| c.trim_end_matches('市').trim_end_matches('省').to_string());
                        if let Some(c) = city {
                            if !c.is_empty() {
                                return Some(c);
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

/// Query real-time weather & forecast for a city (or auto-detect user's real local city
/// via CN-direct IP lookup when `city_opt` is empty or a placeholder like "本地").
pub async fn query_weather_detail(city_opt: Option<&str>) -> Value {
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let raw_city = city_opt.unwrap_or("").trim();
    let low = raw_city.to_lowercase();
    let is_local = raw_city.is_empty()
        || matches!(
            low.as_str(),
            "本地" | "当地" | "当前" | "当前城市" | "这里" | "我这里" | "我这" | "local" | "current" | "here"
        );
    let target_city = if is_local {
        detect_real_local_city(curl_bin).await
    } else {
        Some(raw_city.to_string())
    };
    let url = match target_city.as_deref() {
        Some(c) if !c.is_empty() => format!(
            "https://wttr.in/{}?format=j1&lang=zh",
            url_encode_weather_city(c)
        ),
        _ => "https://wttr.in/?format=j1&lang=zh".to_string(),
    };
    let mut cmd = Command::new(curl_bin);
    cmd.args(["-fsSL", "--max-time", "7", &url])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x08000000);
    }
    let Ok(out) = cmd.output().await else {
        return json!({ "ok": false, "error": "天气接口连接失败" });
    };
    if !out.status.success() {
        return json!({ "ok": false, "error": "天气服务暂不可用" });
    }
    let Ok(root) = serde_json::from_slice::<Value>(&out.stdout) else {
        return json!({ "ok": false, "error": "天气数据解析失败" });
    };
    let Some(cur) = root.pointer("/current_condition/0") else {
        return json!({ "ok": false, "error": "未获取到天气实况" });
    };
    let temp = cur.get("temp_C").and_then(|v| v.as_str()).unwrap_or("");
    let feels = cur.get("FeelsLikeC").and_then(|v| v.as_str()).unwrap_or("");
    let humidity = cur.get("humidity").and_then(|v| v.as_str()).unwrap_or("");
    let desc = cur
        .pointer("/lang_zh/0/value")
        .or_else(|| cur.pointer("/weatherDesc/0/value"))
        .and_then(|v| v.as_str())
        .unwrap_or("多云");
    let city = target_city.unwrap_or_else(|| {
        root.pointer("/nearest_area/0/areaName/0/value")
            .and_then(|v| v.as_str())
            .unwrap_or("本地")
            .to_string()
    });
    let today_min = root.pointer("/weather/0/mintempC").and_then(|v| v.as_str()).unwrap_or("");
    let today_max = root.pointer("/weather/0/maxtempC").and_then(|v| v.as_str()).unwrap_or("");
    let tomorrow_min = root.pointer("/weather/1/mintempC").and_then(|v| v.as_str()).unwrap_or("");
    let tomorrow_max = root.pointer("/weather/1/maxtempC").and_then(|v| v.as_str()).unwrap_or("");
    let tomorrow_desc = root
        .pointer("/weather/1/hourly/4/lang_zh/0/value")
        .or_else(|| root.pointer("/weather/1/hourly/4/weatherDesc/0/value"))
        .and_then(|v| v.as_str())
        .unwrap_or("");

    json!({
        "ok": true,
        "city": city,
        "temp_c": temp,
        "feels_like_c": feels,
        "humidity_pct": humidity,
        "desc": desc,
        "today_range_c": format!("{}~{}°C", today_min, today_max),
        "tomorrow": {
            "range_c": format!("{}~{}°C", tomorrow_min, tomorrow_max),
            "desc": tomorrow_desc
        }
    })
}

async fn fetch_weather() -> Option<Value> {
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let detected_city = detect_real_local_city(curl_bin).await;
    let url = match detected_city.as_deref() {
        Some(c) if !c.is_empty() => format!(
            "https://wttr.in/{}?format=j1&lang=zh",
            url_encode_weather_city(c)
        ),
        _ => "https://wttr.in/?format=j1&lang=zh".to_string(),
    };
    let mut cmd = Command::new(curl_bin);
    cmd.args(["-fsSL", "--max-time", "6", &url])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    let root: Value = serde_json::from_slice(&out.stdout).ok()?;
    let cur = root.pointer("/current_condition/0")?;
    let temp = cur
        .get("temp_C")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(20);
    let code = cur
        .get("weatherCode")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(116);
    let desc = cur
        .pointer("/lang_zh/0/value")
        .or_else(|| cur.pointer("/weatherDesc/0/value"))
        .and_then(|v| v.as_str())
        .unwrap_or("多云");
    let city = detected_city.unwrap_or_else(|| {
        root.pointer("/nearest_area/0/areaName/0/value")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    });
    Some(json!({
        "kind": map_weather_kind(code),
        "temp": temp,
        "desc": desc,
        "city": city
    }))
}

/// Classify a connected Bluetooth / HID peripheral into `"headphones"` or `"gamepad"`.
pub fn classify_peripheral_name(name: &str, minor_type: &str) -> Option<&'static str> {
    let n = name.trim().to_lowercase();
    let m = minor_type.trim().to_lowercase();
    if n.is_empty() && m.is_empty() {
        return None;
    }
    if n.contains("host controller") || n.contains("usb controller") || n.contains("rgb controller") {
        return None;
    }

    let gamepad_keys = [
        "dualsense",
        "dualshock",
        "xbox",
        "pro controller",
        "joy-con",
        "8bitdo",
        "gamepad",
        "joystick",
        "flydigi",
        "飞智",
        "beitong",
        "北通",
        "gamesir",
        "盖世小鸡",
        "gulikit",
        "wireless controller",
    ];
    if m.contains("gamepad") || m.contains("joystick") || gamepad_keys.iter().any(|k| n.contains(k))
    {
        return Some("gamepad");
    }

    let headphone_keys = [
        "airpods",
        "beats",
        "headphone",
        "headset",
        "earbud",
        "freebuds",
        "wh-1000",
        "wf-1000",
        "quietcomfort",
        "bose qc",
        "marshall",
        "sennheiser",
        "edifier",
        "漫步者",
        "linkbuds",
        "beoplay",
        "shokz",
        "韶音",
        "buds",
        "耳机",
    ];
    if m.contains("headphone")
        || m.contains("headset")
        || m.contains("earbud")
        || headphone_keys.iter().any(|k| n.contains(k))
    {
        return Some("headphones");
    }

    let mouse_keys = [
        "magic mouse",
        "magic trackpad",
        "mx master",
        "mx anywhere",
        "mx vertical",
        "mouse",
        "trackpad",
        "鼠标",
        "触控板",
        "g pro x",
        "viper",
        "deathadder",
    ];
    if m.contains("mouse") || m.contains("pointing") || m.contains("trackpad") || mouse_keys.iter().any(|k| n.contains(k)) {
        return Some("mouse");
    }

    let kb_keys = [
        "magic keyboard",
        "keyboard",
        "keychron",
        "hhkb",
        "nuphy",
        "lofree",
        "mx keys",
        "mx mechanical",
        "filco",
        "leopold",
        "键盘",
    ];
    if m.contains("keyboard") || kb_keys.iter().any(|k| n.contains(k)) {
        return Some("keyboard");
    }

    None
}

/// Parse `system_profiler SPBluetoothDataType -json` output into connected headphone/gamepad events.
#[cfg(any(target_os = "macos", test))]
pub fn parse_macos_bt_profiler_json(raw: &str) -> Vec<PeripheralEvent> {
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let Some(bt_list) = root.get("SPBluetoothDataType").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let now = crate::state::now_secs();
    for section in bt_list {
        let Some(connected) = section.get("device_connected").and_then(|v| v.as_array()) else {
            continue;
        };
        for item in connected {
            let Some(obj) = item.as_object() else {
                continue;
            };
            for (dev_name, props) in obj {
                let minor = props
                    .get("device_minorType")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let Some(kind) = classify_peripheral_name(dev_name, minor) else {
                    continue;
                };
                let batt_str = props
                    .get("device_batteryLevelMain")
                    .or_else(|| props.get("device_batteryLevelLeft"))
                    .or_else(|| props.get("device_batteryLevelRight"))
                    .and_then(|v| v.as_str());
                let battery = batt_str.and_then(|s| {
                    s.trim()
                        .trim_end_matches('%')
                        .trim()
                        .parse::<u16>()
                        .ok()
                        .map(|n| n.min(100) as u8)
                });
                out.push(PeripheralEvent {
                    kind: kind.into(),
                    name: dev_name.trim().to_string(),
                    battery,
                    connected: true,
                    ts: now,
                });
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
async fn sample_connected_peripherals() -> Vec<PeripheralEvent> {
    let out = run_stdout("/usr/sbin/system_profiler", &["SPBluetoothDataType", "-json"]).await;
    parse_macos_bt_profiler_json(&out)
}

#[cfg(target_os = "windows")]
async fn sample_connected_peripherals() -> Vec<PeripheralEvent> {
    let names = tokio::task::spawn_blocking(crate::win_native::sample_bluetooth_device_names)
        .await
        .unwrap_or_default();
    let now = crate::state::now_secs();
    let mut list = Vec::new();
    for name in names {
        if let Some(kind) = classify_peripheral_name(&name, "") {
            list.push(PeripheralEvent {
                kind: kind.into(),
                name,
                battery: None,
                connected: true,
                ts: now,
            });
        }
    }
    list
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_connected_peripherals() -> Vec<PeripheralEvent> {
    Vec::new()
}

fn curl_bin() -> &'static str {
    if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" }
}

fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    }
}

async fn curl_get_json(url: &str, auth_header: Option<&str>, timeout_secs: u64) -> Result<(Value, u64), String> {
    let started = Instant::now();
    let mut rb = crate::http_client::insecure_lan_client()
        .get(url)
        .timeout(Duration::from_secs(timeout_secs));
    if let Some(auth) = auth_header {
        if let Some((k, v)) = auth.split_once(':') {
            rb = rb.header(k.trim(), v.trim());
        }
    }
    let resp = rb
        .send()
        .await
        .map_err(|e| format!("HTTP 请求失败: {}", e))?;
    let ms = started.elapsed().as_millis().max(1) as u64;
    if !resp.status().is_success() {
        return Err(format!("HTTP 请求失败 ({})", resp.status()));
    }
    let val: Value = resp
        .json()
        .await
        .map_err(|e| format!("JSON 解析失败: {}", e))?;
    Ok((val, ms))
}

async fn sample_local_hostname() -> String {
    let name = if cfg!(target_os = "windows") {
        std::env::var("COMPUTERNAME").unwrap_or_default()
    } else {
        run_stdout("/bin/hostname", &["-s"]).await
    };
    let clean = name.trim().trim_end_matches(".local").to_string();
    if clean.is_empty() { "本机".into() } else { clean }
}

pub async fn probe_camp_node(cfg: &CampNodeConfig) -> Value {
    let base = normalize_base_url(&cfg.url);
    if base.is_empty() {
        return json!({
            "id": cfg.id,
            "name": cfg.name,
            "kind": cfg.kind,
            "ok": false,
            "ms": 0,
            "error": "地址为空"
        });
    }

    match cfg.kind.as_str() {
        "pve" => {
            let mut pve_url = base.clone();
            if !pve_url.contains("://") {
                pve_url = format!("https://{}", pve_url);
            } else if pve_url.starts_with("http://") && cfg.url.contains(":8006") {
                pve_url = pve_url.replacen("http://", "https://", 1);
            }
            let auth = if cfg.token.trim().is_empty() {
                return json!({
                    "id": cfg.id,
                    "name": cfg.name,
                    "kind": "pve",
                    "ok": false,
                    "ms": 0,
                    "error": "请在桌面端填写 PVE 只读 API Token"
                });
            } else if cfg.token.trim().starts_with("PVEAPIToken=") {
                Some(cfg.token.trim().to_string())
            } else {
                Some(format!("Authorization: PVEAPIToken={}", cfg.token.trim()))
            };
            let auth_hdr = auth.as_deref().map(|a| {
                if a.starts_with("Authorization:") {
                    a.to_string()
                } else {
                    format!("Authorization: {}", a)
                }
            });

            let nodes_res = curl_get_json(&format!("{}/api2/json/nodes", pve_url), auth_hdr.as_deref(), 5).await;
            let (nodes_json, ms) = match nodes_res {
                Ok(v) => v,
                Err(e) => {
                    return json!({
                        "id": cfg.id, "name": cfg.name, "kind": "pve",
                        "ok": false, "ms": 0, "error": e
                    });
                }
            };
            let node_name = if !cfg.node.trim().is_empty() {
                cfg.node.trim().to_string()
            } else {
                nodes_json
                    .pointer("/data/0/node")
                    .and_then(|v| v.as_str())
                    .unwrap_or("pve")
                    .to_string()
            };

            let status_url = format!("{}/api2/json/nodes/{}/status", pve_url, node_name);
            let status = curl_get_json(&status_url, auth_hdr.as_deref(), 5).await;
            let (cpu, mem_pct, mem_used, mem_tot, disk_pct, free_gb, ok, err_msg) = match status {
                Ok((sj, _)) => {
                    let d = sj.get("data").unwrap_or(&Value::Null);
                    let cpu = (d.get("cpu").and_then(|v| v.as_f64()).unwrap_or(0.0) * 100.0).round() as u64;
                    let mu = d.pointer("/memory/used").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let mt = d.pointer("/memory/total").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let mem_pct = if mt > 0.0 { ((mu / mt) * 100.0).round() as u64 } else { 0 };
                    let mem_used = (mu / (1024.0 * 1024.0 * 1024.0) * 10.0).round() / 10.0;
                    let mem_tot = (mt / (1024.0 * 1024.0 * 1024.0)).round() as u64;
                    let ru = d.pointer("/rootfs/used").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let rt = d.pointer("/rootfs/total").and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let disk_pct = if rt > 0.0 { ((ru / rt) * 100.0).round() as u64 } else { 0 };
                    let free_gb = ((rt - ru).max(0.0) / (1024.0 * 1024.0 * 1024.0)).round() as u64;
                    (cpu, mem_pct, mem_used, mem_tot, disk_pct, free_gb, true, None)
                }
                Err(e) => (0, 0, 0.0, 0, 0, 0, false, Some(e)),
            };

            let mut vms = Vec::new();
            for kind_ep in ["qemu", "lxc"] {
                if let Ok((vj, _)) = curl_get_json(&format!("{}/api2/json/nodes/{}/{}", pve_url, node_name, kind_ep), auth_hdr.as_deref(), 4).await {
                    if let Some(arr) = vj.get("data").and_then(|v| v.as_array()) {
                        for item in arr {
                            let vname = item.get("name").and_then(|v| v.as_str()).unwrap_or("vm");
                            let st = item.get("status").and_then(|v| v.as_str()).unwrap_or("stopped");
                            let vcpu = (item.get("cpu").and_then(|v| v.as_f64()).unwrap_or(0.0) * 100.0).round() as u64;
                            vms.push(json!({ "name": vname, "status": st, "cpu": vcpu }));
                        }
                    }
                }
            }

            json!({
                "id": cfg.id,
                "name": cfg.name,
                "kind": "pve",
                "node": node_name,
                "ok": ok,
                "ms": ms,
                "cpu": cpu,
                "mem": mem_pct,
                "memUsed": mem_used,
                "memTot": mem_tot,
                "disk_pct": disk_pct,
                "free_gb": free_gb,
                "vms": vms,
                "error": err_msg
            })
        }
        "glances" => {
            let quick = match curl_get_json(&format!("{}/api/4/quicklook", base), None, 4).await {
                Ok(v) => Ok(v),
                Err(_) => curl_get_json(&format!("{}/api/3/quicklook", base), None, 4).await,
            };
            let (qj, ms) = match quick {
                Ok(v) => v,
                Err(e) => {
                    return json!({
                        "id": cfg.id, "name": cfg.name, "kind": "glances",
                        "ok": false, "ms": 0, "error": e
                    });
                }
            };
            let cpu = qj.get("cpu").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as u64;
            let mem = qj.get("mem").and_then(|v| v.as_f64()).unwrap_or(0.0).round() as u64;

            let mut cpu_temp: Option<i64> = None;
            let sensors = match curl_get_json(&format!("{}/api/4/sensors", base), None, 3).await {
                Ok(v) => Ok(v),
                Err(_) => curl_get_json(&format!("{}/api/3/sensors", base), None, 3).await,
            };
            if let Ok((sj, _)) = sensors {
                if let Some(arr) = sj.as_array() {
                    for s in arr {
                        if s.get("type").and_then(|v| v.as_str()) == Some("temperature_core") {
                            if let Some(val) = s.get("value").and_then(|v| v.as_f64()) {
                                cpu_temp = Some(val.round() as i64);
                                break;
                            }
                        }
                    }
                }
            }

            let mut disk_pct: Option<u64> = None;
            let mut free_gb: Option<u64> = None;
            let fs_res = match curl_get_json(&format!("{}/api/4/fs", base), None, 3).await {
                Ok(v) => Ok(v),
                Err(_) => curl_get_json(&format!("{}/api/3/fs", base), None, 3).await,
            };
            if let Ok((fj, _)) = fs_res {
                if let Some(arr) = fj.as_array() {
                    if let Some(root_fs) = arr.iter().find(|x| x.get("mnt_point").and_then(|v| v.as_str()) == Some("/")).or_else(|| arr.first()) {
                        if let Some(p) = root_fs.get("percent").and_then(|v| v.as_f64()) {
                            disk_pct = Some(p.round() as u64);
                        }
                        if let Some(f) = root_fs.get("free").and_then(|v| v.as_f64()) {
                            free_gb = Some((f / (1024.0 * 1024.0 * 1024.0)).round() as u64);
                        }
                    }
                }
            }

            json!({
                "id": cfg.id,
                "name": cfg.name,
                "kind": "glances",
                "ok": true,
                "ms": ms,
                "cpu": cpu,
                "mem": mem,
                "disk_pct": disk_pct,
                "free_gb": free_gb,
                "cpu_temp": cpu_temp
            })
        }
        "netdata" => {
            let cpu_res = curl_get_json(&format!("{}/api/v1/data?chart=system.cpu&points=1&format=json", base), None, 4).await;
            let (cj, ms) = match cpu_res {
                Ok(v) => v,
                Err(e) => {
                    return json!({
                        "id": cfg.id, "name": cfg.name, "kind": "netdata",
                        "ok": false, "ms": 0, "error": e
                    });
                }
            };
            let cpu = cj.pointer("/data/0")
                .and_then(|v| v.as_array())
                .map(|row| row.iter().skip(1).filter_map(|x| x.as_f64()).sum::<f64>().clamp(0.0, 100.0).round() as u64)
                .unwrap_or(0);
            let mut mem: u64 = 0;
            if let Ok((rj, _)) = curl_get_json(&format!("{}/api/v1/data?chart=system.ram&points=1&format=json", base), None, 4).await {
                if let (Some(labels), Some(row)) = (rj.get("labels").and_then(|v| v.as_array()), rj.pointer("/data/0").and_then(|v| v.as_array())) {
                    let mut used = 0.0;
                    let mut total = 0.0;
                    for (i, lbl) in labels.iter().enumerate().skip(1) {
                        let val = row.get(i).and_then(|v| v.as_f64()).unwrap_or(0.0);
                        total += val;
                        if lbl.as_str() == Some("used") {
                            used += val;
                        }
                    }
                    if total > 0.0 {
                        mem = ((used / total) * 100.0).round() as u64;
                    }
                }
            }
            json!({
                "id": cfg.id,
                "name": cfg.name,
                "kind": "netdata",
                "ok": true,
                "ms": ms,
                "cpu": cpu,
                "mem": mem
            })
        }
        _ => {
            // "probe": simple HTTP/URL reachability & latency check
            let started = Instant::now();
            let null_sink = if cfg!(target_os = "windows") { "NUL" } else { "/dev/null" };
            let mut probe_cmd = Command::new(curl_bin());
            probe_cmd
                .args(["-sSLk", "-o", null_sink, "--max-time", "4", &base])
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            #[cfg(target_os = "windows")]
            {
                probe_cmd.creation_flags(0x08000000);
            }
            let out = probe_cmd.output().await;
            let ms = started.elapsed().as_millis().max(1) as u64;
            match out {
                Ok(o) if o.status.success() => json!({
                    "id": cfg.id, "name": cfg.name, "kind": "probe", "ok": true, "ms": ms
                }),
                Ok(o) => json!({
                    "id": cfg.id, "name": cfg.name, "kind": "probe", "ok": false, "ms": 0,
                    "error": String::from_utf8_lossy(&o.stderr).trim().to_string()
                }),
                Err(e) => json!({
                    "id": cfg.id, "name": cfg.name, "kind": "probe", "ok": false, "ms": 0,
                    "error": e.to_string()
                }),
            }
        }
    }
}

fn find_ascii_case_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.is_empty() || nb.len() > hb.len() {
        return None;
    }
    hb.windows(nb.len())
        .position(|w| w.eq_ignore_ascii_case(nb))
}

fn extract_html_title(raw: &str) -> Option<String> {
    let start = find_ascii_case_insensitive(raw, "<title")?;
    let after_tag = raw[start..].find('>')? + start + 1;
    let end = find_ascii_case_insensitive(&raw[after_tag..], "</title>")? + after_tag;
    let title = raw[after_tag..end]
        .replace('\n', " ")
        .replace('\r', " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .trim()
        .to_string();
    if title.is_empty() || title.len() > 60 {
        None
    } else {
        Some(title)
    }
}

async fn fingerprint_http_service(url: &str, port: u16, fallback_label: &str, default_kind: &str, ip: &str, is_local: bool) -> Option<(String, String)> {
    let mut cmd = Command::new(curl_bin());
    cmd.args(["-sSLk", "--compressed", "-i", "--max-time", "1", "--max-filesize", "65536", url])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output().await;
    let raw = match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout[..o.stdout.len().min(32768)]).to_string(),
        Err(_) => String::new(),
    };
    let low = raw.to_lowercase();

    // Filter out macOS AirPlay Receiver (AirTunes) on port 5000/7000
    if low.contains("server: airtunes") || low.contains("airtunes/") {
        return None;
    }

    let title = extract_html_title(&raw);
    let title_low = title.as_deref().unwrap_or("").to_lowercase();

    let mut kind = default_kind.to_string();
    let matched_name: Option<&str> = if title_low.contains("proxmox") || (port == 8006 && low.contains("pve")) {
        kind = "pve".into();
        Some("Proxmox VE")
    } else if title_low.contains("synology") || title_low.contains("diskstation") || title_low.contains("dsm") {
        Some("群晖 DSM")
    } else if title_low.contains("fnos") || title_low.contains("飞牛") {
        Some("飞牛 fnOS")
    } else if title_low.contains("home assistant") {
        Some("Home Assistant")
    } else if title_low.contains("navidrome") {
        Some("Navidrome")
    } else if title_low.contains("uptime kuma") {
        Some("Uptime Kuma")
    } else if title_low.contains("vuetorrent") {
        Some("qBittorrent (VueTorrent)")
    } else if title_low.contains("qbittorrent") {
        Some("qBittorrent")
    } else if title_low.contains("transmission") {
        Some("Transmission")
    } else if title_low.contains("moviepilot") {
        Some("MoviePilot")
    } else if title_low.contains("sonarr") {
        Some("Sonarr")
    } else if title_low.contains("radarr") {
        Some("Radarr")
    } else if title_low.contains("lidarr") {
        Some("Lidarr")
    } else if title_low.contains("prowlarr") {
        Some("Prowlarr")
    } else if title_low.contains("bazarr") {
        Some("Bazarr")
    } else if title_low.contains("overseerr") || title_low.contains("jellyseerr") {
        Some("Overseerr")
    } else if title_low.contains("grafana") {
        Some("Grafana")
    } else if title_low.contains("adguard") {
        Some("AdGuard Home")
    } else if title_low.contains("gitea") {
        Some("Gitea")
    } else if title_low.contains("portainer") {
        Some("Portainer")
    } else if title_low.contains("jellyfin") {
        Some("Jellyfin")
    } else if title_low.contains("emby") {
        Some("Emby")
    } else if title_low.contains("plex") {
        Some("Plex")
    } else if title_low.contains("immich") {
        Some("Immich")
    } else if title_low.contains("alist") {
        Some("AList")
    } else if low.contains("ollama is running") {
        Some("Ollama AI")
    } else if title_low.contains("glances") || (port == 61208 && low.contains("glances")) {
        kind = "glances".into();
        Some("Glances")
    } else if title_low.contains("netdata") || (port == 19999 && low.contains("netdata")) {
        kind = "netdata".into();
        Some("Netdata")
    } else if low.contains("cgi-bin/luci") || title_low.contains("openwrt") || title_low.contains("luci") || title_low.contains("ikuai") || title_low.contains("routeros") {
        Some("OpenWrt / 路由器")
    } else if low.contains("const pagedata =") && low.contains("data-scheme=") {
        Some("Glance 仪表盘")
    } else if (low.contains("<rss ") || low.contains("<feed ")) && title.is_some() {
        let short = title.as_deref().unwrap_or("").chars().take(20).collect::<String>();
        let label = if is_local {
            format!("本机 RSS · {}", short)
        } else {
            format!("RSS · {} ({})", short, ip.split('.').last().unwrap_or(ip))
        };
        return Some((label, kind));
    } else if let Some(ref t) = title {
        let short = t.chars().take(24).collect::<String>();
        let label = if is_local {
            format!("本机 {}", short)
        } else {
            format!("{} ({})", short, ip.split('.').last().unwrap_or(ip))
        };
        return Some((label, kind));
    } else if port == 80 {
        // Don't label arbitrary port 80 hosts as "路由器" unless they are .1
        let fallback = if ip.ends_with(".1") { "路由器面板" } else { "Web 服务" };
        Some(fallback)
    } else if port == 5000 || port == 5001 {
        // Don't assume every port 5000/5001 is Synology DSM without a signature
        if raw.is_empty() {
            return None;
        }
        Some(fallback_label)
    } else {
        Some(fallback_label)
    };

    let base_name = matched_name.unwrap_or(fallback_label);
    let label = if is_local {
        format!("本机 {}", base_name)
    } else {
        format!("{} ({})", base_name, ip.split('.').last().unwrap_or(ip))
    };
    Some((label, kind))
}

pub async fn discover_lan_services(lan_ip: &str) -> Vec<Value> {
    let mut ips: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let has_lan = !lan_ip.trim().is_empty() && lan_ip != "127.0.0.1";
    if has_lan {
        ips.insert(lan_ip.trim().to_string());
        let parts: Vec<&str> = lan_ip.trim().split('.').collect();
        if parts.len() == 4 {
            ips.insert(format!("{}.{}.{}.1", parts[0], parts[1], parts[2]));
            ips.insert(format!("{}.{}.{}.254", parts[0], parts[1], parts[2]));
        }
    } else {
        ips.insert("127.0.0.1".into());
    }

    // Read active ARP table neighbors for fast real-host discovery
    let arp_out = if cfg!(target_os = "windows") {
        run_stdout("arp", &["-a"]).await
    } else {
        run_stdout("/usr/sbin/arp", &["-an"]).await
    };
    for line in arp_out.lines() {
        for tok in line.split_whitespace() {
            let clean = tok.trim_matches(|c| c == '(' || c == ')');
            let segs: Vec<&str> = clean.split('.').collect();
            if segs.len() == 4 && segs.iter().all(|s| s.parse::<u8>().is_ok()) {
                if !clean.ends_with(".255") && !clean.starts_with("224.") && !clean.starts_with("239.") {
                    ips.insert(clean.to_string());
                }
            }
        }
    }

    let ip_list: Vec<String> = ips.into_iter().take(28).collect();
    let ports: &[(u16, &str, &str, &str)] = &[
        (8006, "Proxmox VE", "pve", "https"),
        (5000, "Web 服务 (5000)", "probe", "http"),
        (5001, "HTTPS 服务 (5001)", "probe", "https"),
        (5666, "飞牛 fnOS / NAS", "probe", "http"),
        (5678, "n8n / AList", "probe", "http"),
        (61208, "Glances 监控", "glances", "http"),
        (19999, "Netdata 监控", "netdata", "http"),
        (8090, "Beszel 监控", "probe", "http"),
        (9100, "Node Exporter", "probe", "http"),
        (8123, "Home Assistant", "probe", "http"),
        (9000, "Portainer", "probe", "http"),
        (9443, "Portainer (HTTPS)", "probe", "https"),
        (3001, "Uptime Kuma", "probe", "http"),
        (3000, "Web 服务 (3000)", "probe", "http"),
        (8096, "Jellyfin / Emby", "probe", "http"),
        (32400, "Plex 媒体库", "probe", "http"),
        (4533, "Navidrome 音乐", "probe", "http"),
        (2283, "Immich 相册", "probe", "http"),
        (5244, "AList 网盘", "probe", "http"),
        (8080, "Web 服务 (8080)", "probe", "http"),
        (8081, "Web 服务 (8081)", "probe", "http"),
        (8082, "Web 服务 (8082)", "probe", "http"),
        (8083, "Web 服务 (8083)", "probe", "http"),
        (8084, "Web 服务 (8084)", "probe", "http"),
        (8085, "qBittorrent / Web", "probe", "http"),
        (8086, "Web 服务 (8086)", "probe", "http"),
        (8088, "Web 服务 (8088)", "probe", "http"),
        (8686, "Lidarr", "probe", "http"),
        (8989, "Sonarr", "probe", "http"),
        (7878, "Radarr", "probe", "http"),
        (9696, "Prowlarr", "probe", "http"),
        (9091, "Transmission", "probe", "http"),
        (6767, "Bazarr", "probe", "http"),
        (5055, "Overseerr", "probe", "http"),
        (8384, "Syncthing", "probe", "http"),
        (11434, "Ollama AI", "probe", "http"),
        (7860, "AI WebUI", "probe", "http"),
        (80, "Web 服务", "probe", "http"),
    ];

    let lan_ip_owned = lan_ip.trim().to_string();
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(32));
    let mut futs = Vec::new();
    for ip in &ip_list {
        let is_local = ip == "127.0.0.1" || ip == &lan_ip_owned;
        for &(port, label, kind, scheme) in ports {
            let addr = format!("{}:{}", ip, port);
            let ip_c = ip.clone();
            let sem_c = sem.clone();
            futs.push(async move {
                let _permit = sem_c.acquire().await.ok()?;
                let started = Instant::now();
                let res = tokio::time::timeout(
                    Duration::from_millis(420),
                    tokio::net::TcpStream::connect(&addr),
                )
                .await;
                if let Ok(Ok(_stream)) = res {
                    let ms = started.elapsed().as_millis().max(1) as u64;
                    let url = format!("{}://{}:{}", scheme, ip_c, port);
                    let (display_name, real_kind) =
                        fingerprint_http_service(&url, port, label, kind, &ip_c, is_local).await?;
                    Some(json!({
                        "name": display_name,
                        "kind": real_kind,
                        "url": url,
                        "ip": ip_c,
                        "port": port,
                        "ms": ms
                    }))
                } else {
                    None
                }
            });
        }
    }

    let all = futures_util::future::join_all(futs).await;
    let mut found: Vec<Value> = all.into_iter().flatten().collect();
    found.sort_by(|a, b| {
        let ia = a.get("ip").and_then(|v| v.as_str()).unwrap_or("");
        let ib = b.get("ip").and_then(|v| v.as_str()).unwrap_or("");
        let pa = a.get("port").and_then(|v| v.as_u64()).unwrap_or(0);
        let pb = b.get("port").and_then(|v| v.as_u64()).unwrap_or(0);
        ia.cmp(ib).then(pa.cmp(&pb))
    });
    found
}

pub async fn build_sys_snapshot(state: &AppState, weather_cache: Option<&Value>) -> Value {
    let (cpu, mem_used, mem_tot, disk_pct, free_gb, load1) = sample_local_hardware().await;
    let hostname = sample_local_hostname().await;
    let mem_pct = if mem_tot > 0.1 {
        ((mem_used / mem_tot) * 100.0).clamp(0.0, 100.0).round() as u64
    } else {
        0
    };

    let cfg = crate::config::load_config();
    let alert_cfg = cfg.node_alerts.clone();
    let enabled_nodes: Vec<CampNodeConfig> = cfg.camp_nodes.into_iter().filter(|n| n.enabled).collect();
    let mut probed_nodes = Vec::new();
    let mut services = Vec::new();
    let mut pve_vms: Vec<Value> = Vec::new();
    let mut alerts: Vec<String> = Vec::new();

    if !enabled_nodes.is_empty() {
        let futs = enabled_nodes.iter().map(probe_camp_node);
        let results = futures_util::future::join_all(futs).await;
        for item in results {
            let kind = item.get("kind").and_then(|v| v.as_str()).unwrap_or("probe");
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("节点");
            let ok = item.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            let ms = item.get("ms").and_then(|v| v.as_u64()).unwrap_or(0);
            services.push(json!({ "name": name, "ok": ok, "ms": ms }));
            if alert_cfg.enabled {
                if !ok && alert_cfg.alert_on_offline {
                    alerts.push(format!("{} 离线", name));
                } else if ok && kind != "probe" {
                    let n_cpu = item.get("cpu").and_then(|v| v.as_u64()).unwrap_or(0);
                    let n_mem = item.get("mem").and_then(|v| v.as_u64()).unwrap_or(0);
                    let n_disk = item.get("disk_pct").and_then(|v| v.as_u64()).unwrap_or(0);
                    if n_cpu >= alert_cfg.cpu_threshold as u64 {
                        alerts.push(format!("{} CPU {}%", name, n_cpu));
                    }
                    if n_mem >= alert_cfg.mem_threshold as u64 {
                        alerts.push(format!("{} 内存 {}%", name, n_mem));
                    }
                    if n_disk >= alert_cfg.disk_threshold as u64 {
                        alerts.push(format!("{} 磁盘 {}%", name, n_disk));
                    }
                }
            }
            if kind != "probe" {
                if kind == "pve" {
                    if let Some(arr) = item.get("vms").and_then(|v| v.as_array()) {
                        for vm in arr {
                            pve_vms.push(vm.clone());
                        }
                    }
                }
                probed_nodes.push(item);
            }
        }
    }

    if alert_cfg.enabled {
        if cpu >= alert_cfg.cpu_threshold as u64 {
            alerts.push(format!("本机 CPU {}%", cpu));
        }
        if mem_pct >= alert_cfg.mem_threshold as u64 {
            alerts.push(format!("本机内存 {}%", mem_pct));
        }
        if disk_pct >= alert_cfg.disk_threshold as u64 {
            alerts.push(format!("本机磁盘 {}% (剩{}G)", disk_pct, free_gb));
        }
    }

    // Merge autonomous one-line-command pushed nodes
    let now_s = crate::state::now_secs();
    for pn in state.get_pushed_nodes() {
        let fresh = (now_s - pn.updated_at) <= 25.0;
        services.push(json!({
            "name": pn.name,
            "ok": fresh,
            "ms": if fresh { 1 } else { 0 }
        }));
        if alert_cfg.enabled {
            if !fresh && alert_cfg.alert_on_offline {
                alerts.push(format!("{} 心跳超时", pn.name));
            } else if fresh {
                if pn.cpu >= alert_cfg.cpu_threshold as u64 {
                    alerts.push(format!("{} CPU {}%", pn.name, pn.cpu));
                }
                if pn.mem >= alert_cfg.mem_threshold as u64 {
                    alerts.push(format!("{} 内存 {}%", pn.name, pn.mem));
                }
                if let Some(dp) = pn.disk_pct {
                    if dp >= alert_cfg.disk_threshold as u64 {
                        alerts.push(format!("{} 磁盘 {}%", pn.name, dp));
                    }
                }
            }
        }
        probed_nodes.push(json!({
            "id": pn.id,
            "name": pn.name,
            "kind": "agent",
            "ok": fresh,
            "ms": if fresh { 1 } else { 0 },
            "cpu": pn.cpu,
            "mem": pn.mem,
            "memUsed": pn.mem_used,
            "memTot": pn.mem_tot,
            "disk_pct": pn.disk_pct,
            "free_gb": pn.free_gb,
            "cpu_temp": pn.cpu_temp,
            "net_rx_bps": pn.net_rx_bps,
            "net_tx_bps": pn.net_tx_bps,
            "error": if fresh { Value::Null } else { json!("上报超时") }
        }));
    }

    let svc_ok = services.is_empty() || services.iter().all(|s| s.get("ok").and_then(|v| v.as_bool()).unwrap_or(false));
    let mut snap = json!({
        "netOk": true,
        "svcOk": svc_ok,
        "local": {
            "name": hostname,
            "cpu": cpu,
            "mem": mem_pct,
            "memUsed": (mem_used * 10.0).round() / 10.0,
            "memTot": mem_tot.round() as u64,
            "disk_pct": disk_pct,
            "free_gb": free_gb,
            "load1": (load1 * 100.0).round() / 100.0,
            "net_rx_bps": state.get_power_net().rx_bps,
            "net_tx_bps": state.get_power_net().tx_bps
        },
        "pve": {
            "configured": !pve_vms.is_empty(),
            "ok": true,
            "cpu": cpu,
            "mem": mem_pct,
            "memUsed": (mem_used * 10.0).round() / 10.0,
            "memTot": mem_tot.round() as u64
        },
        "hwPve": {
            "load1": (load1 * 100.0).round() / 100.0
        },
        "hwAi": {
            "cpu": cpu,
            "mem_pct": mem_pct,
            "mem_used": (mem_used * 10.0).round() / 10.0,
            "mem_tot": mem_tot.round() as u64,
            "disk_pct": disk_pct,
            "free_gb": free_gb,
            "net_rx_bps": state.get_power_net().rx_bps,
            "net_tx_bps": state.get_power_net().tx_bps
        },
        "vms": pve_vms,
        "nodes": probed_nodes,
        "net": [{ "name": hostname, "ok": true, "ms": 1 }],
        "nets": [{ "name": hostname, "ok": true, "ms": 1 }],
        "services": services,
        "alerts": alerts
    });
    if let Some(w) = weather_cache {
        snap["weather"] = w.clone();
    }
    snap
}

pub fn spawn_sysmon_watcher(state: AppState) {
    // Peripheral connection watcher (15s): Bluetooth headphones / AirPods & gamepads
    let st_periph = state.clone();
    tokio::spawn(async move {
        let mut seen_keys: Option<std::collections::HashSet<String>> = None;
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        loop {
            interval.tick().await;
            let list = sample_connected_peripherals().await;
            let cur_keys: std::collections::HashSet<String> = list
                .iter()
                .map(|p| format!("{}|{}", p.kind, p.name))
                .collect();
            let newly_connected = match &seen_keys {
                Some(prev) => list
                    .iter()
                    .filter(|p| !prev.contains(&format!("{}|{}", p.kind, p.name)))
                    .cloned()
                    .collect(),
                None => Vec::new(), // skip startup snapshot so existing devices don't spam
            };
            seen_keys = Some(cur_keys);
            if st_periph.get_sensing().peripherals {
                let now = crate::state::now_secs();
                for p in &list {
                    if let Some(batt) = p.battery {
                        if batt <= 15 {
                            let kind_label = match p.kind.as_str() {
                                "headphones" => "耳机",
                                "gamepad" => "手柄",
                                "mouse" => "鼠标",
                                "keyboard" => "键盘",
                                _ => "外设",
                            };
                            st_periph.emit_ambient_notice(xiaoju_core::AmbientNotice {
                                id: format!("bt-low-{}-{}", p.name, (now as u64) / 60),
                                kind: "bt_low".into(),
                                priority: 1,
                                title: format!("{} 电量低 ({}%)", p.name, batt),
                                subtitle: format!("{}电量不足，记得充电", kind_label),
                                action_kind: String::new(),
                                action_payload: String::new(),
                                ttl_ms: 5200,
                                cooldown_key: format!("bt_low:{}", p.name),
                                cooldown_sec: 1800,
                                ts: now,
                            });
                        }
                    }
                }
            }
            st_periph.set_peripherals(list, newly_connected);
        }
    });

    // High-frequency (2s) real-time net speed + laptop battery/charging watcher
    let st_pn = state.clone();
    tokio::spawn(async move {
        let mut prev_bytes: Option<(u64, u64, f64)> = None;
        let mut last_broadcast_high = false;
        let mut last_batt_key: Option<(bool, u8, bool, bool)> = None;
        let mut high_dl_ticks: u32 = 0;
        let mut high_dl_bytes: u64 = 0;
        let mut high_dl_peak_bps: u64 = 0;
        let mut low_dl_ticks: u32 = 0;
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let now = crate::state::now_secs();
            let (rx_b, tx_b) = sample_net_bytes().await;
            let (rx_bps, tx_bps) = if let Some((prx, ptx, pts)) = prev_bytes {
                let dt = (now - pts).max(0.5);
                let drx = rx_b.saturating_sub(prx) as f64 / dt;
                let dtx = tx_b.saturating_sub(ptx) as f64 / dt;
                (drx.round() as u64, dtx.round() as u64)
            } else {
                (0, 0)
            };
            prev_bytes = Some((rx_b, tx_b, now));

            // Detect sustained large download completion (>=5 MB/s for >=8s & >=60 MB, then quiet <400 KB/s for 4s)
            if rx_bps >= 5_000_000 {
                high_dl_ticks = high_dl_ticks.saturating_add(1);
                high_dl_bytes = high_dl_bytes.saturating_add(rx_bps.saturating_mul(2));
                if rx_bps > high_dl_peak_bps {
                    high_dl_peak_bps = rx_bps;
                }
                low_dl_ticks = 0;
            } else if high_dl_ticks >= 4 && high_dl_bytes >= 60_000_000 {
                if rx_bps < 400_000 {
                    low_dl_ticks = low_dl_ticks.saturating_add(1);
                    if low_dl_ticks >= 2 {
                        if st_pn.get_sensing().power_net && st_pn.get_dashboard_card().is_none() {
                            let mb = (high_dl_bytes as f64 / (1024.0 * 1024.0)).round() as u64;
                            let peak_mb = high_dl_peak_bps as f64 / (1024.0 * 1024.0);
                            st_pn.set_dashboard_card(Some(xiaoju_core::DashboardCard {
                                id: format!("dl-done-{}", (now * 1000.0) as u64),
                                title: "下载已完成".into(),
                                body: format!("本次高速接收约 {} MB · 峰值 {:.1} MB/s", mb, peak_mb),
                                level: "success".into(),
                                progress: Some(100),
                                app: "net".into(),
                                ts: now,
                                ttl: 12.0,
                            }));
                        }
                        high_dl_ticks = 0;
                        high_dl_bytes = 0;
                        high_dl_peak_bps = 0;
                        low_dl_ticks = 0;
                    }
                } else {
                    low_dl_ticks = 0;
                }
            } else if rx_bps < 1_000_000 {
                high_dl_ticks = 0;
                high_dl_bytes = 0;
                high_dl_peak_bps = 0;
                low_dl_ticks = 0;
            }

            let (has_battery, battery_pct, charging, plugged_in, battery_rem_min) = sample_battery().await;
            let high_now = rx_bps >= 2_000_000 || tx_bps >= 2_000_000;
            let batt_key = (has_battery, battery_pct, charging, plugged_in);
            let batt_changed = last_batt_key.map(|k| k != batt_key).unwrap_or(false);
            let should_broadcast = high_now || last_broadcast_high || batt_changed;
            last_broadcast_high = high_now;
            last_batt_key = Some(batt_key);

            st_pn.set_power_net(
                PowerNetState {
                    rx_bps,
                    tx_bps,
                    has_battery,
                    battery_pct,
                    charging,
                    plugged_in,
                    battery_rem_min,
                    battery_watts: None,
                    ts: now,
                },
                should_broadcast,
            );
        }
    });

    tokio::spawn(async move {
        let mut weather_cache: Option<Value> = None;
        let mut last_weather_ts: f64 = 0.0;
        let mut prev_alerts: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut last_spoken_alert_ts: f64 = 0.0;
        let mut interval = tokio::time::interval(Duration::from_secs(6));
        loop {
            interval.tick().await;
            let now = crate::state::now_secs();

            // Accumulate local daily AI active duration (6s tick) + seated co-work Bond XP
            let busy = state.active_busy_state();
            if busy.active {
                crate::daily_report::record_agent_active_tick(&busy.apps, 6);
                let (present, locked) = state
                    .inner
                    .read()
                    .map(|g| (g.present, g.screen_locked))
                    .unwrap_or((false, true));
                if present && !locked {
                    let (bond, leveled_up, gained) =
                        crate::daily_report::record_bond_action("cowork_tick", 6, 0.0);
                    if gained > 0 || leveled_up {
                        if let Ok(mut v) = serde_json::to_value(&bond) {
                            if let Some(obj) = v.as_object_mut() {
                                obj.insert("leveled_up".into(), serde_json::Value::Bool(leveled_up));
                                obj.insert("xp_gained".into(), serde_json::Value::from(gained));
                            }
                            state.broadcast("pet_bond", v);
                        }
                    }
                }
            }

            if weather_cache.is_none() || (now - last_weather_ts) > 1800.0 {
                if let Some(w) = fetch_weather().await {
                    weather_cache = Some(w);
                    last_weather_ts = now;
                }
            }
            let snap = build_sys_snapshot(&state, weather_cache.as_ref()).await;
            let cur_alerts: Vec<String> = snap
                .get("alerts")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();

            let newly_triggered: Vec<String> = cur_alerts
                .iter()
                .filter(|a| !prev_alerts.contains(*a))
                .cloned()
                .collect();
            prev_alerts = cur_alerts.iter().cloned().collect();

            state.set_sys_snapshot(snap);

            if !newly_triggered.is_empty() {
                let cfg = crate::config::load_config();
                if cfg.node_alerts.enabled {
                    state.broadcast(
                        "node_alert",
                        json!({
                            "alerts": cur_alerts,
                            "newly_triggered": newly_triggered,
                            "ts": now
                        }),
                    );
                    if cfg.node_alerts.speak_on_alert && (now - last_spoken_alert_ts) >= 120.0 {
                        last_spoken_alert_ts = now;
                        let msg = format!("注意，节点告警：{}", newly_triggered.join("，"));
                        let vcfg = cfg.voice.clone();
                        let st_bg = state.clone();
                        tokio::spawn(async move {
                            crate::voice::pipeline::speak_with_stage(&st_bg, &msg, &vcfg).await;
                        });
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_macos_netstat_and_pmset() {
        let netstat = "\
Name  Mtu   Network       Address            Ipkts Ierrs     Ibytes    Opkts Oerrs     Obytes  Coll
lo0   16384 <Link#1>                        100000     0   50000000   100000     0   50000000     0
en0   1500  <Link#4>      aa:bb:cc:dd:ee:ff  50000     0  123456789    40000     0   98765432     0
en0   1500  192.168.1     192.168.1.10       50000     -  123456789    40000     -   98765432     -
";
        assert_eq!(parse_macos_netstat_bytes(netstat), (123456789, 98765432));

        let desktop = "Now drawing from 'AC Power'\n";
        assert_eq!(parse_macos_pmset_batt(desktop), (false, 100, false, true));

        let laptop_low = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=123)\t14%; discharging; 0:42 remaining present: true\n";
        assert_eq!(parse_macos_pmset_batt(laptop_low), (true, 14, false, false));
        assert_eq!(parse_macos_pmset_rem_min(laptop_low), Some(42));

        let laptop_chg = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=123)\t68%; charging; 0:35 remaining present: true\n";
        assert_eq!(parse_macos_pmset_batt(laptop_chg), (true, 68, true, true));
        assert_eq!(parse_macos_pmset_rem_min(laptop_chg), Some(35));
    }

    #[test]
    fn test_classify_and_parse_macos_bt_peripherals() {
        assert_eq!(classify_peripheral_name("AirPods Pro", "Headphones"), Some("headphones"));
        assert_eq!(classify_peripheral_name("DualSense Wireless Controller", "Gamepad"), Some("gamepad"));
        assert_eq!(classify_peripheral_name("Xbox Wireless Controller", ""), Some("gamepad"));
        assert_eq!(classify_peripheral_name("USB Host Controller", ""), None);
        assert_eq!(classify_peripheral_name("Magic Keyboard", "Keyboard"), Some("keyboard"));
        assert_eq!(classify_peripheral_name("Magic Mouse", "Mouse"), Some("mouse"));

        let bt_json = r#"{
          "SPBluetoothDataType": [{
            "device_connected": [
              { "AirPods Pro": { "device_minorType": "Headphones", "device_batteryLevelMain": "85%" } },
              { "DualSense": { "device_minorType": "Gamepad", "device_batteryLevelMain": "70%" } },
              { "Magic Mouse": { "device_minorType": "Mouse", "device_batteryLevelMain": "12%" } }
            ]
          }]
        }"#;
        let list = parse_macos_bt_profiler_json(bt_json);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].kind, "headphones");
        assert_eq!(list[0].name, "AirPods Pro");
        assert_eq!(list[0].battery, Some(85));
        assert_eq!(list[1].kind, "gamepad");
        assert_eq!(list[1].name, "DualSense");
        assert_eq!(list[1].battery, Some(70));
        assert_eq!(list[2].kind, "mouse");
        assert_eq!(list[2].name, "Magic Mouse");
        assert_eq!(list[2].battery, Some(12));
    }
}
