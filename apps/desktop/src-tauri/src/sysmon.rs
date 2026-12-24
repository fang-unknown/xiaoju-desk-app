use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use xiaoju_core::{PeripheralEvent, PowerNetState};

use crate::state::AppState;

/// Parse `netstat -ibn` output on macOS and sum `(rx_bytes, tx_bytes)` across physical `en*` `<Link#...>` rows.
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

#[cfg(target_os = "macos")]
async fn sample_net_bytes() -> (u64, u64) {
    let out = run_stdout("/usr/sbin/netstat", &["-ibn"]).await;
    parse_macos_netstat_bytes(&out)
}

#[cfg(target_os = "macos")]
async fn sample_battery() -> (bool, u8, bool, bool) {
    let out = run_stdout("/usr/bin/pmset", &["-g", "batt"]).await;
    parse_macos_pmset_batt(&out)
}

#[cfg(target_os = "windows")]
async fn sample_net_bytes() -> (u64, u64) {
    let ps = r#"
$s = Get-NetAdapterStatistics -ErrorAction SilentlyContinue | Where-Object { $_.ReceivedBytes -gt 0 -or $_.SentBytes -gt 0 }
$rx = ($s | Measure-Object -Property ReceivedBytes -Sum).Sum
$tx = ($s | Measure-Object -Property SentBytes -Sum).Sum
Write-Output "$rx,$tx"
"#;
    let out = run_stdout(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps],
    )
    .await;
    if let Some((r, t)) = out.trim().split_once(',') {
        return (
            r.trim().parse::<u64>().unwrap_or(0),
            t.trim().parse::<u64>().unwrap_or(0),
        );
    }
    (0, 0)
}

#[cfg(target_os = "windows")]
async fn sample_battery() -> (bool, u8, bool, bool) {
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
        return (false, 100, false, true);
    }
    let has_battery = (sps.battery_flag & 128) == 0 && sps.battery_life_percent <= 100;
    let plugged_in = sps.ac_line_status == 1;
    let charging = has_battery && ((sps.battery_flag & 8) != 0);
    let pct = if has_battery { sps.battery_life_percent } else { 100 };
    (has_battery, pct, charging, plugged_in)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_net_bytes() -> (u64, u64) {
    (0, 0)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn sample_battery() -> (bool, u8, bool, bool) {
    (false, 100, false, true)
}

async fn run_stdout(bin: &str, args: &[&str]) -> String {
    Command::new(bin)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
async fn sample_local_hardware() -> (u64, f64, f64, u64, u64, f64) {
    // Returns (cpu_pct, mem_used_gb, mem_tot_gb, disk_pct, free_gb, load1)
    let mem_bytes_str = run_stdout("/usr/sbin/sysctl", &["-n", "hw.memsize"]).await;
    let mem_tot_bytes = mem_bytes_str.trim().parse::<u64>().unwrap_or(16 * 1024 * 1024 * 1024);
    let mem_tot_gb = (mem_tot_bytes as f64) / (1024.0 * 1024.0 * 1024.0);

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
    let ps = r#"
$cpu = (Get-CimInstance Win32_Processor | Measure-Object -Property LoadPercentage -Average).Average;
$os = Get-CimInstance Win32_OperatingSystem;
$tot = [math]::Round($os.TotalVisibleMemorySize / 1MB, 1);
$free = [math]::Round($os.FreePhysicalMemory / 1MB, 1);
$used = [math]::Round($tot - $free, 1);
$d = Get-CimInstance Win32_LogicalDisk -Filter "DeviceID='C:'";
$dFree = [math]::Round($d.FreeSpace / 1GB, 0);
$dPct = if ($d.Size -gt 0) { [math]::Round((($d.Size - $d.FreeSpace) / $d.Size) * 100, 0) } else { 0 };
Write-Output "$cpu,$used,$tot,$dPct,$dFree"
"#;
    let out = run_stdout("powershell", &["-NoProfile", "-WindowStyle", "Hidden", "-Command", ps]).await;
    let parts: Vec<&str> = out.trim().split(',').collect();
    if parts.len() >= 5 {
        let cpu = parts[0].trim().parse::<f64>().unwrap_or(0.0).clamp(0.0, 100.0) as u64;
        let used = parts[1].trim().parse::<f64>().unwrap_or(0.0);
        let tot = parts[2].trim().parse::<f64>().unwrap_or(16.0);
        let dpct = parts[3].trim().parse::<u64>().unwrap_or(0).min(100);
        let dfree = parts[4].trim().parse::<u64>().unwrap_or(0);
        return (cpu, used, tot, dpct, dfree, (cpu as f64) / 25.0);
    }
    (0, 0.0, 16.0, 0, 0, 0.0)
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

async fn fetch_weather() -> Option<Value> {
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let out = Command::new(curl_bin)
        .args(["-fsSL", "--max-time", "6", "https://wttr.in/?format=j1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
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
    let city = root
        .pointer("/nearest_area/0/areaName/0/value")
        .and_then(|v| v.as_str())
        .unwrap_or("");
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

    None
}

/// Parse `system_profiler SPBluetoothDataType -json` output into connected headphone/gamepad events.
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
    let ps = r#"
Get-PnpDevice -Status OK -Class Bluetooth,HIDClass -ErrorAction SilentlyContinue |
  Where-Object { $_.FriendlyName } |
  Select-Object -ExpandProperty FriendlyName -Unique
"#;
    let out = run_stdout(
        "powershell",
        &["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps],
    )
    .await;
    let now = crate::state::now_secs();
    let mut list = Vec::new();
    for line in out.lines() {
        let name = line.trim();
        if let Some(kind) = classify_peripheral_name(name, "") {
            list.push(PeripheralEvent {
                kind: kind.into(),
                name: name.to_string(),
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

pub fn spawn_sysmon_watcher(state: AppState) {
    // Peripheral connection watcher (5s): Bluetooth headphones / AirPods & gamepads
    let st_periph = state.clone();
    tokio::spawn(async move {
        let mut seen_keys: Option<std::collections::HashSet<String>> = None;
        let mut interval = tokio::time::interval(Duration::from_secs(5));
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
            st_periph.set_peripherals(list, newly_connected);
        }
    });

    // High-frequency (2s) real-time net speed + laptop battery/charging watcher
    let st_pn = state.clone();
    tokio::spawn(async move {
        let mut prev_bytes: Option<(u64, u64, f64)> = None;
        let mut last_broadcast_high = false;
        let mut last_batt_key: Option<(bool, u8, bool, bool)> = None;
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

            let (has_battery, battery_pct, charging, plugged_in) = sample_battery().await;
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
                    ts: now,
                },
                should_broadcast,
            );
        }
    });

    tokio::spawn(async move {
        let mut weather_cache: Option<Value> = None;
        let mut last_weather_ts: f64 = 0.0;
        let mut interval = tokio::time::interval(Duration::from_secs(6));
        loop {
            interval.tick().await;
            let (cpu, mem_used, mem_tot, disk_pct, free_gb, load1) = sample_local_hardware().await;
            let mem_pct = if mem_tot > 0.1 {
                ((mem_used / mem_tot) * 100.0).clamp(0.0, 100.0).round() as u64
            } else {
                0
            };

            let now = crate::state::now_secs();
            if weather_cache.is_none() || (now - last_weather_ts) > 1800.0 {
                if let Some(w) = fetch_weather().await {
                    weather_cache = Some(w);
                    last_weather_ts = now;
                }
            }

            let mut alerts: Vec<String> = Vec::new();
            if cpu >= 90 {
                alerts.push(format!("本机 CPU {}%", cpu));
            }
            if disk_pct >= 92 {
                alerts.push(format!("磁盘 {}% (剩{}G)", disk_pct, free_gb));
            }

            let mut snap = json!({
                "netOk": true,
                "svcOk": true,
                "pve": {
                    "configured": true,
                    "ok": true,
                    "cpu": cpu,
                    "mem": mem_pct,
                    "memUsed": (mem_used * 10.0).round() / 10.0,
                    "memTot": mem_tot.round() as u64
                },
                "hwPve": {
                    "cpu_temp": 45,
                    "nvme_temp": 38,
                    "board_temp": 36,
                    "cpu_ghz": 3.2,
                    "load1": (load1 * 100.0).round() / 100.0
                },
                "hwAi": {
                    "cpu": cpu,
                    "cpu_temp": 45,
                    "gpu_temp": 40,
                    "mem_pct": mem_pct,
                    "mem_used": (mem_used * 10.0).round() / 10.0,
                    "mem_tot": mem_tot.round() as u64,
                    "disk_pct": disk_pct,
                    "free_gb": free_gb,
                    "net_rx_bps": state.get_power_net().rx_bps,
                    "net_tx_bps": state.get_power_net().tx_bps
                },
                "hw_nas": {
                    "disk_pct": disk_pct,
                    "free_gb": free_gb
                },
                "net": [{ "name": "本机", "ok": true, "ms": 1 }],
                "nets": [{ "name": "本机", "ok": true, "ms": 1 }],
                "services": [],
                "alerts": alerts
            });
            if let Some(ref w) = weather_cache {
                snap["weather"] = w.clone();
            }
            state.set_sys_snapshot(snap);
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
en0   1500  192.168.2     192.168.2.24       50000     -  123456789    40000     -   98765432     -
";
        assert_eq!(parse_macos_netstat_bytes(netstat), (123456789, 98765432));

        let desktop = "Now drawing from 'AC Power'\n";
        assert_eq!(parse_macos_pmset_batt(desktop), (false, 100, false, true));

        let laptop_low = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=123)\t14%; discharging; 0:42 remaining present: true\n";
        assert_eq!(parse_macos_pmset_batt(laptop_low), (true, 14, false, false));

        let laptop_chg = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=123)\t68%; charging; 0:35 remaining present: true\n";
        assert_eq!(parse_macos_pmset_batt(laptop_chg), (true, 68, true, true));
    }

    #[test]
    fn test_classify_and_parse_macos_bt_peripherals() {
        assert_eq!(classify_peripheral_name("AirPods Pro", "Headphones"), Some("headphones"));
        assert_eq!(classify_peripheral_name("DualSense Wireless Controller", "Gamepad"), Some("gamepad"));
        assert_eq!(classify_peripheral_name("Xbox Wireless Controller", ""), Some("gamepad"));
        assert_eq!(classify_peripheral_name("USB Host Controller", ""), None);
        assert_eq!(classify_peripheral_name("Magic Keyboard", "Keyboard"), None);

        let bt_json = r#"{
          "SPBluetoothDataType": [{
            "device_connected": [
              { "AirPods Pro": { "device_minorType": "Headphones", "device_batteryLevelMain": "85%" } },
              { "DualSense": { "device_minorType": "Gamepad", "device_batteryLevelMain": "70%" } },
              { "Magic Mouse": { "device_minorType": "Mouse" } }
            ]
          }]
        }"#;
        let list = parse_macos_bt_profiler_json(bt_json);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].kind, "headphones");
        assert_eq!(list[0].name, "AirPods Pro");
        assert_eq!(list[0].battery, Some(85));
        assert_eq!(list[1].kind, "gamepad");
        assert_eq!(list[1].name, "DualSense");
        assert_eq!(list[1].battery, Some(70));
    }
}
