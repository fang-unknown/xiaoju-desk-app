use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use crate::state::{now_secs, AppState};

fn newest_mtime_in(root: &Path, exts: &[&str], depth: usize) -> Option<(f64, PathBuf)> {
    if depth == 0 || !root.is_dir() {
        return None;
    }
    let mut best: Option<(f64, PathBuf)> = None;
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(_) => return None,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(cand) = newest_mtime_in(&path, exts, depth - 1) {
                if best.as_ref().map(|b| cand.0 > b.0).unwrap_or(true) {
                    best = Some(cand);
                }
            }
        } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if !exts.is_empty() && !exts.iter().any(|e| name.ends_with(e)) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if let Ok(modified) = meta.modified() {
                    if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                        let ts = dur.as_secs_f64();
                        if best.as_ref().map(|b| ts > b.0).unwrap_or(true) {
                            best = Some((ts, path));
                        }
                    }
                }
            }
        }
    }
    best
}

fn compact_text(raw: &str, max_chars: usize) -> String {
    let mut s = String::with_capacity(raw.len().min(128));
    let mut prev_space = false;
    for ch in raw.chars() {
        if matches!(ch, '*' | '`' | '#' | '\r' | '\n' | '\t') {
            if !prev_space && !s.is_empty() {
                s.push(' ');
                prev_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && !s.is_empty() {
                s.push(' ');
                prev_space = true;
            }
        } else {
            s.push(ch);
            prev_space = false;
        }
        if s.chars().count() >= max_chars {
            break;
        }
    }
    s.trim().to_string()
}

fn basename_of(path_str: &str) -> &str {
    path_str
        .rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path_str)
}

fn parse_agent_jsonl_line(app: &str, line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return out;
    };

    match app {
        "antigravity" => {
            if v.get("type").and_then(|x| x.as_str()) != Some("PLANNER_RESPONSE") {
                return out;
            }
            if let Some(tcs) = v.get("tool_calls").and_then(|x| x.as_array()) {
                for tc in tcs {
                    let name = tc.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    if matches!(name, "" | "update_focus" | "update_steps") {
                        continue;
                    }
                    let args = tc.get("arguments").or_else(|| tc.get("args"));
                    let detail = args
                        .and_then(|a| {
                            a.get("toolSummary")
                                .or_else(|| a.get("Path"))
                                .or_else(|| a.get("CommandLine"))
                                .or_else(|| a.get("query"))
                                .and_then(|s| s.as_str())
                        })
                        .map(|s| {
                            if s.contains('/') && !s.contains(' ') {
                                basename_of(s).to_string()
                            } else {
                                compact_text(s, 32)
                            }
                        })
                        .unwrap_or_default();
                    let short_name = match name {
                        "run_command" => "run",
                        "read_file" => "read",
                        "edit_file" => "edit",
                        "write_file" => "write",
                        "search_web" => "web",
                        other => other,
                    };
                    let msg = if detail.is_empty() {
                        format!("› {}", short_name)
                    } else {
                        format!("› {} {}", short_name, detail)
                    };
                    out.push(("tool".into(), msg));
                }
            }
            if let Some(content) = v.get("content").and_then(|x| x.as_str()) {
                let txt = compact_text(content, 40);
                if !txt.is_empty() {
                    out.push(("reply".into(), format!("✓ {}", txt)));
                }
            }
        }
        "claude" => {
            if v.get("type").and_then(|x| x.as_str()) != Some("assistant") {
                return out;
            }
            if let Some(arr) = v.pointer("/message/content").and_then(|x| x.as_array()) {
                for item in arr {
                    let kind = item.get("type").and_then(|x| x.as_str()).unwrap_or("");
                    if kind == "tool_use" {
                        let name = item.get("name").and_then(|x| x.as_str()).unwrap_or("tool");
                        let detail = item
                            .pointer("/input/command")
                            .or_else(|| item.pointer("/input/file_path"))
                            .or_else(|| item.pointer("/input/path"))
                            .and_then(|x| x.as_str())
                            .map(|s| {
                                if s.contains('/') && !s.contains(' ') {
                                    basename_of(s).to_string()
                                } else {
                                    compact_text(s, 30)
                                }
                            })
                            .unwrap_or_default();
                        let msg = if detail.is_empty() {
                            format!("› {}", name)
                        } else {
                            format!("› {} {}", name, detail)
                        };
                        out.push(("tool".into(), msg));
                    } else if kind == "text" {
                        if let Some(t) = item.get("text").and_then(|x| x.as_str()) {
                            let txt = compact_text(t, 40);
                            if !txt.is_empty() {
                                out.push(("reply".into(), format!("✓ {}", txt)));
                            }
                        }
                    }
                }
            }
        }
        "codex" => {
            let kind = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
            let ptype = v.pointer("/payload/type").and_then(|x| x.as_str()).unwrap_or("");
            if kind == "response_item" && (ptype == "custom_tool_call" || ptype == "function_call") {
                let name = v
                    .pointer("/payload/name")
                    .and_then(|x| x.as_str())
                    .unwrap_or("tool");
                let raw_arg = v
                    .pointer("/payload/input")
                    .or_else(|| v.pointer("/payload/arguments"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("");
                let detail = compact_text(raw_arg, 28);
                let msg = if detail.is_empty() {
                    format!("› {}", name)
                } else {
                    format!("› {} {}", name, detail)
                };
                out.push(("tool".into(), msg));
            } else if kind == "response_item" && ptype == "reasoning" {
                if let Some(arr) = v.pointer("/payload/summary").and_then(|x| x.as_array()) {
                    for item in arr {
                        let s = item
                            .get("text")
                            .or_else(|| Some(item))
                            .and_then(|x| x.as_str())
                            .unwrap_or("");
                        let txt = compact_text(s, 38);
                        if !txt.is_empty() {
                            out.push(("tool".into(), format!("› {}", txt)));
                            break;
                        }
                    }
                }
            } else if kind == "response_item" && ptype == "message" {
                if let Some(arr) = v.pointer("/payload/content").and_then(|x| x.as_array()) {
                    for item in arr {
                        if let Some(t) = item.get("text").and_then(|x| x.as_str()) {
                            let txt = compact_text(t, 40);
                            if !txt.is_empty() {
                                out.push(("reply".into(), format!("✓ {}", txt)));
                                break;
                            }
                        }
                    }
                }
            } else if kind == "event_msg" && ptype == "task_complete" {
                if let Some(t) = v.pointer("/payload/last_agent_message").and_then(|x| x.as_str()) {
                    let txt = compact_text(t, 40);
                    if !txt.is_empty() {
                        out.push(("reply".into(), format!("✓ {}", txt)));
                    }
                }
            }
        }
        _ => {}
    }
    out
}

fn tail_new_lines(path: &Path, offsets: &mut HashMap<PathBuf, u64>) -> Vec<String> {
    let Ok(meta) = fs::metadata(path) else {
        return Vec::new();
    };
    let len = meta.len();
    let key = path.to_path_buf();
    let Some(&prev) = offsets.get(&key) else {
        // First sight: start from EOF so we only stream live new activity.
        offsets.insert(key, len);
        return Vec::new();
    };
    let mut pos = if len < prev { 0 } else { prev };
    if len <= pos {
        return Vec::new();
    }
    let Ok(mut f) = File::open(path) else {
        return Vec::new();
    };
    if f.seek(SeekFrom::Start(pos)).is_err() {
        return Vec::new();
    }

    let mut reader = BufReader::new(f);
    let mut out = Vec::new();
    let mut line_buf = Vec::new();
    const MAX_PARSE_LINE_BYTES: usize = 256 * 1024;

    loop {
        line_buf.clear();
        let Ok(n) = reader.read_until(b'\n', &mut line_buf) else {
            break;
        };
        if n == 0 {
            break;
        }
        // Only advance past complete newline-terminated lines.
        if line_buf.last() != Some(&b'\n') {
            break;
        }
        pos += n as u64;
        // Skip oversized blob lines (e.g. 700KB world_state/tool_output) without stalling offset!
        if n <= MAX_PARSE_LINE_BYTES {
            let trimmed = String::from_utf8_lossy(&line_buf).trim().to_string();
            if !trimmed.is_empty() {
                out.push(trimmed);
            }
        }
        if out.len() >= 64 {
            break;
        }
    }
    offsets.insert(key, pos);
    out
}

pub fn spawn_busy_watcher(state: AppState) {
    tokio::spawn(async move {
        let home = match dirs::home_dir() {
            Some(h) => h,
            None => return,
        };
        let mut specs: Vec<(&str, PathBuf, Vec<&str>, usize)> = vec![
            ("codex", home.join(".codex").join("sessions"), vec![".jsonl"], 5),
            ("claude", home.join(".claude").join("projects"), vec![".jsonl"], 5),
            (
                "antigravity",
                home.join(".gemini").join("antigravity").join("brain"),
                vec!["transcript.jsonl"],
                5,
            ),
            ("gemini", home.join(".gemini").join("tmp"), vec![".json"], 4),
        ];
        #[cfg(target_os = "macos")]
        specs.push((
            "gemini",
            home.join("Library")
                .join("Caches")
                .join("com.google.GeminiMacOS")
                .join("Gemini"),
            vec!["store-wal", ".store"],
            3,
        ));

        let mut offsets: HashMap<PathBuf, u64> = HashMap::new();
        let mut interval = tokio::time::interval(Duration::from_millis(800));
        loop {
            interval.tick().await;
            let now = now_secs();
            for (app, root, exts, depth) in &specs {
                if let Some((mt, path)) = newest_mtime_in(root, exts, *depth) {
                    if (now - mt) <= 8.0 {
                        state.set_app_busy(app, true, 10.0);
                    }
                    if *app != "gemini" {
                        let lines = tail_new_lines(&path, &mut offsets);
                        for ln in lines {
                            for (kind, msg) in parse_agent_jsonl_line(app, &ln) {
                                state.push_agent_log(app, &kind, &msg);
                            }
                        }
                    }
                }
            }
        }
    });
}

fn read_codex_quota(home: &Path) -> Option<serde_json::Value> {
    let root = home.join(".codex").join("sessions");
    let (_, latest_file) = newest_mtime_in(&root, &[".jsonl"], 5)?;
    let content = fs::read_to_string(latest_file).ok()?;
    for line in content.lines().rev() {
        if !line.contains("rate_limits") {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
            let rl = v
                .pointer("/payload/rate_limits")
                .or_else(|| v.pointer("/rate_limits"));
            if let Some(rl) = rl {
                // Skip auxiliary empty buckets like `premium` where primary/secondary are null
                if let Some(lid) = rl.get("limit_id").and_then(|x| x.as_str()) {
                    if lid != "codex" {
                        continue;
                    }
                }
                let Some(used_5h) = rl.pointer("/primary/used_percent").and_then(|x| x.as_f64()) else {
                    continue;
                };
                let used_7d = rl
                    .pointer("/secondary/used_percent")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(0.0);
                return Some(serde_json::json!({
                    "rem_5h": (100.0 - used_5h).clamp(0.0, 100.0).round(),
                    "rem_7d": (100.0 - used_7d).clamp(0.0, 100.0).round()
                }));
            }
        }
    }
    None
}

fn local_today_ymd() -> String {
    #[cfg(unix)]
    {
        if let Ok(out) = std::process::Command::new("/bin/date").arg("+%Y-%m-%d").output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if s.len() == 10 {
                    return s;
                }
            }
        }
    }
    let days = (now_secs() / 86400.0).floor() as i64;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02}", year, m, d)
}

fn parse_iso8601_utc_secs(s: &str) -> Option<f64> {
    let b = s.trim().as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let year: i64 = std::str::from_utf8(&b[0..4]).ok()?.parse().ok()?;
    let month: i64 = std::str::from_utf8(&b[5..7]).ok()?.parse().ok()?;
    let day: i64 = std::str::from_utf8(&b[8..10]).ok()?.parse().ok()?;
    let hour: i64 = std::str::from_utf8(&b[11..13]).ok()?.parse().ok()?;
    let min: i64 = std::str::from_utf8(&b[14..16]).ok()?.parse().ok()?;
    let sec: i64 = std::str::from_utf8(&b[17..19]).ok()?.parse().ok()?;
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m_adj = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * m_adj + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + hour * 3600 + min * 60 + sec) as f64)
}

fn collect_recent_jsonl_files(root: &Path, max_files: usize) -> Vec<(f64, std::path::PathBuf)> {
    let mut found = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 5 {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push((p, depth + 1));
            } else if p.extension().and_then(|e| e.to_str()) == Some("jsonl") {
                if let Ok(meta) = entry.metadata() {
                    if let Ok(mt) = meta.modified() {
                        if let Ok(d) = mt.duration_since(std::time::UNIX_EPOCH) {
                            found.push((d.as_secs_f64(), p));
                        }
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    found.truncate(max_files);
    found
}

fn read_claude_quota(home: &Path, now: f64) -> Option<serde_json::Value> {
    let proj_root = home.join(".claude").join("projects");
    let files = collect_recent_jsonl_files(&proj_root, 30);
    if files.is_empty() {
        return None;
    }
    let cut_5h = now - 5.0 * 3600.0;
    let cut_7d = now - 7.0 * 86400.0;
    let mut tok_5h: u64 = 0;
    let mut tok_7d: u64 = 0;
    let mut turns_5h: u64 = 0;
    let mut turns_7d: u64 = 0;

    for (mtime, fp) in files {
        if mtime < cut_7d {
            continue;
        }
        let Ok(content) = fs::read_to_string(&fp) else {
            continue;
        };
        for line in content.lines() {
            if !line.contains("\"usage\"") {
                continue;
            }
            let Ok(obj) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let ts = obj
                .get("timestamp")
                .and_then(|x| x.as_str())
                .and_then(parse_iso8601_utc_secs)
                .unwrap_or(mtime);
            if ts < cut_7d {
                continue;
            }
            let usage = obj
                .pointer("/message/usage")
                .or_else(|| obj.get("usage"));
            let Some(u) = usage.and_then(|x| x.as_object()) else {
                continue;
            };
            let inp = u.get("input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let out = u.get("output_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let cache_c = u.get("cache_creation_input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let cache_r = u.get("cache_read_input_tokens").and_then(|x| x.as_u64()).unwrap_or(0);
            let weighted = inp + out * 4 + cache_c + (cache_r / 10);
            if weighted == 0 {
                continue;
            }
            tok_7d = tok_7d.saturating_add(weighted);
            turns_7d += 1;
            if ts >= cut_5h {
                tok_5h = tok_5h.saturating_add(weighted);
                turns_5h += 1;
            }
        }
    }

    let mut cost_today = 0.0;
    let costs_path = home.join(".claude").join("metrics").join("costs.jsonl");
    let today_prefix = local_today_ymd();
    if let Ok(content) = fs::read_to_string(&costs_path) {
        for line in content.lines() {
            if !line.contains(&today_prefix) {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                cost_today += v
                    .get("costUSD")
                    .or_else(|| v.get("cost_usd"))
                    .or_else(|| v.get("cost"))
                    .and_then(|x| x.as_f64())
                    .unwrap_or(0.0);
            }
        }
    }

    let budget_5h = std::env::var("CLAUDE_5H_TOKEN_BUDGET")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .unwrap_or(1_500_000.0);
    let budget_7d = std::env::var("CLAUDE_7D_TOKEN_BUDGET")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| *v > 0.0)
        .unwrap_or(15_000_000.0);
    let used_5h = ((tok_5h as f64 / budget_5h) * 100.0).clamp(0.0, 100.0);
    let used_7d = ((tok_7d as f64 / budget_7d) * 100.0).clamp(0.0, 100.0);

    Some(serde_json::json!({
        "ok": true,
        "estimated": true,
        "rem_5h": ((100.0 - used_5h) * 10.0).round() / 10.0,
        "rem_7d": ((100.0 - used_7d) * 10.0).round() / 10.0,
        "turns_5h": turns_5h,
        "turns_7d": turns_7d,
        "tokens_5h_k": ((tok_5h as f64 / 100.0).round()) / 10.0,
        "cost_today": (cost_today * 100.0).round() / 100.0
    }))
}

fn read_antigravity_quota(
    home: &Path,
    now: f64,
    cache: &mut (f64, Option<serde_json::Value>),
) -> Option<serde_json::Value> {
    let mut map = serde_json::Map::new();
    map.insert("ok".into(), serde_json::json!(true));

    let today = local_today_ymd();
    if let Ok(raw) = fs::read_to_string("/tmp/xiaoju_agy_daily_stats.json") {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            if v.get("date").and_then(|x| x.as_str()) == Some(today.as_str()) {
                let runs = v.get("runs").and_then(|x| x.as_u64()).unwrap_or(0);
                let mins = (v.get("seconds").and_then(|x| x.as_f64()).unwrap_or(0.0) / 60.0 * 10.0)
                    .round()
                    / 10.0;
                map.insert("runs_today".into(), serde_json::json!(runs));
                map.insert("mins_today".into(), serde_json::json!(mins));
            }
        }
    }

    if cache.1.is_none() || (now - cache.0) >= 120.0 {
        let agy_bin = home.join(".local").join("bin").join("agy");
        if agy_bin.is_file() {
            if let Ok(out) = std::process::Command::new(&agy_bin)
                .args(["usage", "--json"])
                .output()
            {
                if out.status.success() {
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                        let mut cli_obj = serde_json::Map::new();
                        if let Some(groups) = v.pointer("/command/data/groups").and_then(|x| x.as_array()) {
                            for grp in groups {
                                if let Some(buckets) = grp.get("buckets").and_then(|x| x.as_array()) {
                                    for b in buckets {
                                        let bid = b.get("id").and_then(|x| x.as_str()).unwrap_or("");
                                        if let Some(frac) = b.get("remaining_fraction").and_then(|x| x.as_f64()) {
                                            let rem = ((frac * 100.0).clamp(0.0, 100.0) * 10.0).round() / 10.0;
                                            match bid {
                                                "gemini-5h" => { cli_obj.insert("rem_5h".into(), serde_json::json!(rem)); }
                                                "gemini-weekly" => { cli_obj.insert("rem_7d".into(), serde_json::json!(rem)); }
                                                "3p-5h" => { cli_obj.insert("rem_5h_3p".into(), serde_json::json!(rem)); }
                                                "3p-weekly" => { cli_obj.insert("rem_7d_3p".into(), serde_json::json!(rem)); }
                                                _ => {}
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if !cli_obj.is_empty() {
                            cache.0 = now;
                            cache.1 = Some(serde_json::Value::Object(cli_obj));
                        }
                    }
                }
            }
        }
    }

    if let Some(serde_json::Value::Object(cli_map)) = &cache.1 {
        for (k, v) in cli_map {
            map.insert(k.clone(), v.clone());
        }
    }

    if map.len() > 1 {
        Some(serde_json::Value::Object(map))
    } else {
        None
    }
}

pub fn spawn_quota_watcher(state: AppState) {
    tokio::spawn(async move {
        let home = match dirs::home_dir() {
            Some(h) => h,
            None => return,
        };
        let mut agy_cache: (f64, Option<serde_json::Value>) = (0.0, None);
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            let now = now_secs();
            let mut obj = serde_json::Map::new();
            if let Some(codex) = read_codex_quota(&home) {
                obj.insert("codex".into(), codex);
            }
            if let Some(claude) = read_claude_quota(&home, now) {
                obj.insert("claude".into(), claude);
            }
            if let Some(agy) = read_antigravity_quota(&home, now, &mut agy_cache) {
                obj.insert("antigravity".into(), agy);
            }
            if let Ok(mut guard) = state.inner.write() {
                guard.ai_quotas = serde_json::Value::Object(obj);
            }
        }
    });
}

#[cfg(target_os = "macos")]
fn match_hookless_notify_app(bundle_id: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let bid = bundle_id.trim().to_lowercase();
    if bid.is_empty() {
        return None;
    }
    const WATCHED: &[(&str, &str, &str, &[&str])] = &[
        ("doubao", "豆包", "有新回复", &["com.bot.pc.doubao", "doubao"]),
        ("workbuddy", "WorkBuddy", "任务完成", &["workbuddy", "codebuddy", "com.tencent.workbuddy"]),
        ("cursor", "Cursor", "任务完成", &["com.todesktop.230313mzl4w4u92", "com.cursor", "cursor"]),
        ("codex", "Codex", "任务完成", &["com.openai.codex"]),
        ("antigravity", "Antigravity", "任务完成", &["com.google.antigravity", "antigravity"]),
        ("gemini", "Gemini", "有新回复", &["com.google.gemini", "gemini"]),
    ];
    for (app, title, summary, patterns) in WATCHED {
        if patterns.iter().any(|p| bid.contains(p)) {
            return Some((app, title, summary));
        }
    }
    None
}

#[cfg(target_os = "macos")]
pub fn spawn_mac_notify_watcher(state: AppState) {
    tokio::spawn(async move {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut seen_uuids: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut last_app_ts: HashMap<String, f64> = HashMap::new();

        loop {
            let mut cmd = tokio::process::Command::new("/usr/bin/log");
            cmd.args([
                "stream",
                "--style",
                "compact",
                "--predicate",
                r#"process == "NotificationCenter" AND eventMessage BEGINSWITH "Adding notification to storage:""#,
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);

            if let Ok(mut child) = cmd.spawn() {
                let pid = child.id().unwrap_or(0);
                crate::lifecycle::register_child_pid(pid);
                if let Some(stdout) = child.stdout.take() {
                    let mut lines = BufReader::new(stdout).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        let Some(idx) = line.find("Adding notification to storage:") else {
                            continue;
                        };
                        let rest = line[idx + "Adding notification to storage:".len()..].trim();
                        let mut parts = rest.split(':');
                        let bundle_id = parts.next().unwrap_or("").trim();
                        let uid = parts.next().unwrap_or("").split_whitespace().next().unwrap_or("");
                        if bundle_id.is_empty() || uid.is_empty() {
                            continue;
                        }
                        if !seen_uuids.insert(uid.to_string()) {
                            continue;
                        }
                        if seen_uuids.len() > 200 {
                            seen_uuids.clear();
                        }
                        let Some((app, title, summary)) = match_hookless_notify_app(bundle_id) else {
                            continue;
                        };
                        let now = now_secs();
                        if now - *last_app_ts.get(app).unwrap_or(&0.0) < 4.0 {
                            continue;
                        }
                        last_app_ts.insert(app.to_string(), now);
                        state.push_task_flash(app, title, true, summary);
                    }
                }
                let _ = child.wait().await;
                crate::lifecycle::unregister_child_pid(pid);
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

#[cfg(not(target_os = "macos"))]
pub fn spawn_mac_notify_watcher(_state: AppState) {}
