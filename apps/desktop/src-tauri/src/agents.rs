use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use crate::state::{now_secs, AppState};

fn is_noisy_cache_dir(name: &str) -> bool {
    matches!(
        name,
        "Cache"
            | "Code Cache"
            | "GPUCache"
            | "DawnCache"
            | "DawnGraphiteCache"
            | "DawnWebGPUCache"
            | "ShaderCache"
            | "GrShaderCache"
            | "CachedData"
            | "Crashpad"
            | "node_modules"
            | ".git"
            | "blob_storage"
            | "Service Worker"
            | "WebStorage"
            | "IndexedDB"
            | "Local Storage"
            | "Session Storage"
            | "CachedExtensionVSIXs"
            | "extensions"
            | "Backups"
            | "History"
            | "steps"
            | "chunks"
            | "tasks"
            | "messages"
            | "browser_evidence"
            | "scratch"
            | ".user_uploaded"
            | "tempmediaStorage"
    )
}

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
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if ft.is_dir() {
            if let Some(dname) = entry.file_name().to_str() {
                if is_noisy_cache_dir(dname) {
                    continue;
                }
            }
            if let Some(cand) = newest_mtime_in(&path, exts, depth - 1) {
                if best.as_ref().map(|b| cand.0 > b.0).unwrap_or(true) {
                    best = Some(cand);
                }
            }
        } else if ft.is_file() {
            let fname = entry.file_name();
            let Some(name) = fname.to_str() else {
                continue;
            };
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

/// Fast O(N_conversations) lookup for Antigravity transcripts without descending into
/// thousands of `.system_generated/steps/*` subdirectories.
fn newest_antigravity_transcript(brain_root: &Path) -> Option<(f64, PathBuf)> {
    let entries = fs::read_dir(brain_root).ok()?;
    let mut best: Option<(f64, PathBuf)> = None;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let cand = entry
            .path()
            .join(".system_generated")
            .join("logs")
            .join("transcript.jsonl");
        if let Ok(meta) = fs::metadata(&cand) {
            if let Ok(modified) = meta.modified() {
                if let Ok(dur) = modified.duration_since(UNIX_EPOCH) {
                    let ts = dur.as_secs_f64();
                    if best.as_ref().map(|b| ts > b.0).unwrap_or(true) {
                        best = Some((ts, cand));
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

fn is_agent_jsonl_turn_end(app: &str, line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
        return false;
    };
    match app {
        "antigravity" => {
            if v.get("type").and_then(|x| x.as_str()) != Some("PLANNER_RESPONSE") {
                return false;
            }
            let has_tools = v
                .get("tool_calls")
                .and_then(|x| x.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            let has_content = v
                .get("content")
                .and_then(|x| x.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false);
            !has_tools && has_content
        }
        "claude" => {
            if v.get("type").and_then(|x| x.as_str()) != Some("assistant") {
                return false;
            }
            let stop_reason = v
                .pointer("/message/stop_reason")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            matches!(stop_reason, "end_turn" | "stop_sequence")
        }
        "codex" => {
            v.get("type").and_then(|x| x.as_str()) == Some("event_msg")
                && v.pointer("/payload/type").and_then(|x| x.as_str()) == Some("task_complete")
        }
        _ => false,
    }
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
                            if (s.contains('/') || s.contains('\\')) && !s.contains(' ') {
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
                                if (s.contains('/') || s.contains('\\')) && !s.contains(' ') {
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
        let specs: Vec<(&str, PathBuf, Vec<&str>, usize)> = vec![
            ("codex", home.join(".codex").join("sessions"), vec![".jsonl"], 5),
            ("claude", home.join(".claude").join("projects"), vec![".jsonl"], 5),
            (
                "antigravity",
                home.join(".gemini").join("antigravity").join("brain"),
                vec!["transcript.jsonl"],
                5,
            ),
            ("gemini", home.join(".gemini").join("tmp"), vec![".json"], 4),
            #[cfg(target_os = "macos")]
            (
                "gemini",
                home.join("Library")
                    .join("Caches")
                    .join("com.google.GeminiMacOS")
                    .join("Gemini"),
                vec!["store-wal", ".store"],
                3,
            ),
        ];

        let mut offsets: HashMap<PathBuf, u64> = HashMap::new();
        let mut last_seen_mtime: HashMap<String, f64> = HashMap::new();
        let mut active_paths: HashMap<usize, PathBuf> = HashMap::new();
        let mut interval = tokio::time::interval(Duration::from_millis(1000));
        let mut tick_count: u64 = 0;
        let mut extra_agents = crate::agent_registry::get_discovered_agents_cached();
        loop {
            interval.tick().await;
            tick_count = tick_count.wrapping_add(1);
            let now = now_secs();
            let do_rescan = tick_count == 1 || tick_count % 8 == 0;
            for (idx, (app, root, exts, depth)) in specs.iter().enumerate() {
                let hit = if do_rescan || !active_paths.contains_key(&idx) {
                    let found = if *app == "antigravity" {
                        newest_antigravity_transcript(root)
                    } else {
                        newest_mtime_in(root, exts, *depth)
                    };
                    if let Some((_, ref p)) = found {
                        active_paths.insert(idx, p.clone());
                    }
                    found
                } else if let Some(p) = active_paths.get(&idx) {
                    fs::metadata(p)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| (d.as_secs_f64(), p.clone()))
                } else {
                    None
                };

                if let Some((mt, path)) = hit {
                    let prev_mt = last_seen_mtime.get(*app).copied().unwrap_or(0.0);
                    let mtime_advanced = mt > prev_mt + 0.05;
                    if mtime_advanced {
                        last_seen_mtime.insert((*app).to_string(), mt);
                    }
                    let mut turn_ended = false;
                    if *app != "gemini" && mtime_advanced {
                        let lines = tail_new_lines(&path, &mut offsets);
                        for ln in lines {
                            if is_agent_jsonl_turn_end(app, &ln) {
                                turn_ended = true;
                            } else if !ln.trim().is_empty() {
                                turn_ended = false;
                            }
                            for (kind, msg) in parse_agent_jsonl_line(app, &ln) {
                                state.push_agent_log(app, &kind, &msg);
                            }
                        }
                    }
                    if mtime_advanced && (now - mt) <= 8.0 {
                        if turn_ended {
                            state.set_app_busy(app, false, 18.0);
                        } else {
                            state.set_app_busy(app, true, 18.0);
                        }
                    }
                }
            }

            // Refresh discovered domestic/global agents periodically (~60s) and watch their activity (~6s)
            if tick_count % 60 == 0 {
                extra_agents = crate::agent_registry::get_discovered_agents_cached();
            }
            if tick_count % 6 == 0 {
                for ag in &extra_agents {
                    // Core 4 already handled above with dedicated parsers
                    if matches!(
                        ag.key.as_str(),
                        "codex" | "claude" | "antigravity" | "gemini"
                    ) {
                        continue;
                    }
                    for wt in &ag.watch_paths {
                        let ext_refs: Vec<&str> = wt.exts.iter().map(|s| s.as_str()).collect();
                        if let Some((mt, _)) = newest_mtime_in(&wt.path, &ext_refs, wt.depth) {
                            if (now - mt) <= 8.0 {
                                state.set_app_busy(&ag.key, true, 18.0);
                                break;
                            }
                        }
                    }
                }
            }
        }
    });
}

fn read_file_tail_string(path: &Path, max_bytes: u64) -> Option<String> {
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(max_bytes);
    if start > 0 {
        f.seek(SeekFrom::Start(start)).ok()?;
    }
    let mut buf = Vec::with_capacity((len - start).min(max_bytes) as usize);
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn parse_codex_rate_limits(
    rl: &serde_json::Value,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    // Skip auxiliary empty buckets like `premium` where limit_id != "codex"
    if let Some(lid) = rl.get("limit_id").and_then(|x| x.as_str()) {
        if lid != "codex" {
            return None;
        }
    }

    let mut m = serde_json::Map::new();
    let slots = [
        ("primary", false),
        ("secondary", true),
    ];
    for (slot, default_is_7d) in slots {
        let Some(bucket) = rl.get(slot).and_then(|x| x.as_object()) else {
            continue;
        };
        let Some(used) = bucket.get("used_percent").and_then(|x| x.as_f64()) else {
            continue;
        };
        // Preserve fractional use until recovery detection. Rounding 99.9% would falsely signal a full bucket.
        let rem = (100.0 - used).clamp(0.0, 100.0);
        let reset = bucket.get("resets_at").and_then(|x| x.as_f64());
        // Some plans only expose a weekly window (or place a multi-day window in `primary`).
        // Classify by `window_minutes` when present (>= 24h => 7D), otherwise by slot role.
        let is_7d = bucket
            .get("window_minutes")
            .and_then(|x| x.as_f64())
            .map(|mins| mins >= 1440.0)
            .unwrap_or(default_is_7d);
        if is_7d {
            m.insert("rem_7d".into(), serde_json::json!(rem));
            if let Some(r) = reset {
                m.insert("reset_7d".into(), serde_json::json!(r));
            }
        } else {
            m.insert("rem_5h".into(), serde_json::json!(rem));
            if let Some(r) = reset {
                m.insert("reset_5h".into(), serde_json::json!(r));
            }
        }
    }

    if m.is_empty() {
        None
    } else {
        Some(m)
    }
}

fn read_codex_quota(home: &Path) -> Option<serde_json::Value> {
    let root = home.join(".codex").join("sessions");
    let (_, latest_file) = newest_mtime_in(&root, &[".jsonl"], 5)?;
    // Read only the tail (256 KB, fallback 4 MB) so multi-hundred-MB session files never spike RAM.
    for window in [256 * 1024u64, 4 * 1024 * 1024u64] {
        let Some(content) = read_file_tail_string(&latest_file, window) else {
            return None;
        };
        for line in content.lines().rev() {
            if !line.contains("rate_limits") {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
                let rl = v
                    .pointer("/payload/rate_limits")
                    .or_else(|| v.pointer("/rate_limits"));
                if let Some(rl) = rl {
                    if let Some(m) = parse_codex_rate_limits(rl) {
                        return Some(serde_json::Value::Object(m));
                    }
                }
            }
        }
    }
    None
}

fn local_today_ymd() -> String {
    crate::daily_report::today_date_key()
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
    let mut oldest_5h_ts: Option<f64> = None;

    for (mtime, fp) in files {
        if mtime < cut_7d {
            continue;
        }
        let Ok(file) = fs::File::open(&fp) else {
            continue;
        };
        for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
            if !line.contains("\"usage\"") {
                continue;
            }
            let Ok(obj) = serde_json::from_str::<serde_json::Value>(&line) else {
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
                oldest_5h_ts = Some(match oldest_5h_ts {
                    Some(prev) => prev.min(ts),
                    None => ts,
                });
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

    let mut out = serde_json::json!({
        "ok": true,
        "estimated": true,
        "rem_5h": 100.0 - used_5h,
        "rem_7d": 100.0 - used_7d,
        "turns_5h": turns_5h,
        "turns_7d": turns_7d,
        "tokens_5h_k": ((tok_5h as f64 / 100.0).round()) / 10.0,
        "cost_today": (cost_today * 100.0).round() / 100.0
    });
    if let (Some(ts), Some(obj)) = (oldest_5h_ts, out.as_object_mut()) {
        obj.insert("reset_5h".into(), serde_json::json!(ts + 5.0 * 3600.0));
    }
    Some(out)
}

fn read_antigravity_quota(
    home: &Path,
    now: f64,
    cache: &mut (f64, Option<serde_json::Value>),
) -> Option<serde_json::Value> {
    let mut map = serde_json::Map::new();
    map.insert("ok".into(), serde_json::json!(true));

    let today = local_today_ymd();
    let stats_path = if cfg!(target_os = "macos") {
        PathBuf::from("/tmp/xiaoju_agy_daily_stats.json")
    } else {
        std::env::temp_dir().join("xiaoju_agy_daily_stats.json")
    };
    if let Ok(raw) = fs::read_to_string(&stats_path) {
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
        let agy_bin: Option<PathBuf> = {
            #[cfg(target_os = "windows")]
            {
                let mut cands = vec![
                    home.join(".local").join("bin").join("agy.exe"),
                    home.join(".local").join("bin").join("agy.cmd"),
                ];
                if let Ok(local_appdata) = std::env::var("LOCALAPPDATA") {
                    let la = PathBuf::from(&local_appdata);
                    cands.push(la.join("agy").join("bin").join("agy.exe"));
                    cands.push(la.join("agy").join("bin").join("agy.cmd"));
                    cands.push(la.join("Programs").join("Antigravity").join("bin").join("agy.exe"));
                    cands.push(la.join("Programs").join("Antigravity").join("bin").join("agy.cmd"));
                }
                if let Ok(pf) = std::env::var("ProgramFiles") {
                    let p = PathBuf::from(&pf).join("Antigravity").join("bin");
                    cands.push(p.join("agy.exe"));
                    cands.push(p.join("agy.cmd"));
                }
                if let Ok(appdata) = std::env::var("APPDATA") {
                    let npm = PathBuf::from(appdata).join("npm");
                    cands.push(npm.join("agy.exe"));
                    cands.push(npm.join("agy.cmd"));
                }
                if let Ok(path_var) = std::env::var("PATH") {
                    for dir in std::env::split_paths(&path_var) {
                        cands.push(dir.join("agy.exe"));
                        cands.push(dir.join("agy.cmd"));
                    }
                }
                cands.into_iter().find(|p| p.is_file())
            }
            #[cfg(not(target_os = "windows"))]
            {
                let p = home.join(".local").join("bin").join("agy");
                if p.is_file() { Some(p) } else { None }
            }
        };
        if let Some(agy_bin) = agy_bin {
            let mut cmd = std::process::Command::new(&agy_bin);
            cmd.args(["usage", "--json"]);
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            if let Ok(out) = cmd.output() {
                if out.status.success() {
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                        let mut cli_obj = serde_json::Map::new();
                        if let Some(groups) = v.pointer("/command/data/groups").and_then(|x| x.as_array()) {
                            for grp in groups {
                                if let Some(buckets) = grp.get("buckets").and_then(|x| x.as_array()) {
                                    for b in buckets {
                                        let bid = b.get("id").and_then(|x| x.as_str()).unwrap_or("");
                                        let reset_ts = b
                                            .get("reset_time")
                                            .and_then(|x| x.as_str())
                                            .and_then(parse_iso8601_utc_secs);
                                        if let Some(frac) = b.get("remaining_fraction").and_then(|x| x.as_f64()) {
                                            let rem = (frac * 100.0).clamp(0.0, 100.0);
                                            match bid {
                                                "gemini-5h" => {
                                                    cli_obj.insert("rem_5h".into(), serde_json::json!(rem));
                                                    if let Some(r) = reset_ts { cli_obj.insert("reset_5h".into(), serde_json::json!(r)); }
                                                }
                                                "gemini-weekly" => {
                                                    cli_obj.insert("rem_7d".into(), serde_json::json!(rem));
                                                    if let Some(r) = reset_ts { cli_obj.insert("reset_7d".into(), serde_json::json!(r)); }
                                                }
                                                "3p-5h" => {
                                                    cli_obj.insert("rem_5h_3p".into(), serde_json::json!(rem));
                                                    if let Some(r) = reset_ts { cli_obj.insert("reset_5h_3p".into(), serde_json::json!(r)); }
                                                }
                                                "3p-weekly" => {
                                                    cli_obj.insert("rem_7d_3p".into(), serde_json::json!(rem));
                                                    if let Some(r) = reset_ts { cli_obj.insert("reset_7d_3p".into(), serde_json::json!(r)); }
                                                }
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

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct DepletedQuotaEntry {
    agent: String,
    agent_label: String,
    bucket_label: String,
    resets_at: Option<f64>,
    depleted_at: f64,
}

#[derive(Debug, Clone)]
struct QuotaRecoveryAlert {
    agent: String,
    agent_label: String,
    bucket_label: String,
}

fn quota_alerts_store_path() -> Option<std::path::PathBuf> {
    Some(dirs::home_dir()?.join(".xiaoju-desk").join("quota_alerts.json"))
}

fn load_depleted_quotas() -> std::collections::HashMap<String, DepletedQuotaEntry> {
    let Some(path) = quota_alerts_store_path() else {
        return std::collections::HashMap::new();
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_depleted_quotas(map: &std::collections::HashMap<String, DepletedQuotaEntry>) {
    let Some(path) = quota_alerts_store_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(raw) = serde_json::to_string_pretty(map) {
        let _ = fs::write(path, raw);
    }
}

fn evaluate_quota_recoveries(
    quotas: &serde_json::Map<String, serde_json::Value>,
    now: f64,
    depleted: &mut std::collections::HashMap<String, DepletedQuotaEntry>,
) -> (Vec<QuotaRecoveryAlert>, bool) {
    let specs: &[(&str, &str, &str, &str, &str)] = &[
        ("codex", "Codex", "5H", "rem_5h", "reset_5h"),
        ("codex", "Codex", "7D", "rem_7d", "reset_7d"),
        ("claude", "Claude", "5H", "rem_5h", "reset_5h"),
        ("antigravity", "Antigravity", "Gemini 5H", "rem_5h", "reset_5h"),
        ("antigravity", "Antigravity", "Gemini 7D", "rem_7d", "reset_7d"),
        ("antigravity", "Antigravity", "3P 5H", "rem_5h_3p", "reset_5h_3p"),
        ("antigravity", "Antigravity", "3P 7D", "rem_7d_3p", "reset_7d_3p"),
    ];
    let mut alerts = Vec::new();
    let mut dirty = false;

    for &(agent, agent_label, bucket_label, rem_key, reset_key) in specs {
        let key = format!("{}:{}", agent, rem_key);
        let q_obj = quotas.get(agent).and_then(|v| v.as_object());
        let rem = q_obj.and_then(|o| o.get(rem_key)).and_then(|v| v.as_f64());
        let reset_ts = q_obj.and_then(|o| o.get(reset_key)).and_then(|v| v.as_f64());

        if let Some(prev) = depleted.get(&key).cloned() {
            // A reset timestamp is only a prediction. Wait for an actual full reading.
            if rem == Some(100.0) {
                alerts.push(QuotaRecoveryAlert {
                    agent: prev.agent,
                    agent_label: prev.agent_label,
                    bucket_label: prev.bucket_label,
                });
                depleted.remove(&key);
                dirty = true;
            } else if let Some(new_r) = reset_ts {
                // Keep freshest future reset timestamp if it was missing before
                if prev.resets_at.is_none() && new_r > now {
                    if let Some(slot) = depleted.get_mut(&key) {
                        slot.resets_at = Some(new_r);
                        dirty = true;
                    }
                }
            }
        } else if let Some(r) = rem {
            if r <= 5.0 {
                // Only record future reset timestamps so stale past logs don't fire immediately
                let valid_reset = reset_ts.filter(|&ts| ts > now);
                if valid_reset.is_some() || agent != "codex" {
                    depleted.insert(
                        key,
                        DepletedQuotaEntry {
                            agent: agent.into(),
                            agent_label: agent_label.into(),
                            bucket_label: bucket_label.into(),
                            resets_at: valid_reset,
                            depleted_at: now,
                        },
                    );
                    dirty = true;
                }
            }
        }
    }

    // Prune orphaned entries older than 8 days
    let before_len = depleted.len();
    depleted.retain(|_, v| (now - v.depleted_at) < 8.0 * 86400.0);
    if depleted.len() != before_len {
        dirty = true;
    }

    (alerts, dirty)
}

fn send_desktop_quota_notification(title: &str, body: &str) {
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!(
            "display notification \"{}\" with title \"{}\"",
            esc(body),
            esc(title)
        );
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .output();
    }
    #[cfg(target_os = "windows")]
    {
        crate::win_native::show_balloon_notification(title, body);
    }
}

pub fn spawn_quota_watcher(state: AppState) {
    tokio::spawn(async move {
        let home = match dirs::home_dir() {
            Some(h) => h,
            None => return,
        };
        let mut agy_cache: (f64, Option<serde_json::Value>) = (0.0, None);
        let mut depleted = load_depleted_quotas();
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

            let (recoveries, dirty) = evaluate_quota_recoveries(&obj, now, &mut depleted);
            if dirty {
                save_depleted_quotas(&depleted);
            }
            for rec in recoveries {
                let title = format!("{} {} 额度已恢复", rec.agent_label, rec.bucket_label);
                let body = "额度已满血恢复至 100%，可以继续使用".to_string();
                state.push_task_flash(&rec.agent, &title, true, &body);
                state.set_dashboard_card(Some(xiaoju_core::DashboardCard {
                    id: format!("quota-rec-{}-{}", rec.agent, now as u64),
                    title: title.clone(),
                    body: body.clone(),
                    level: "success".into(),
                    progress: Some(100),
                    app: rec.agent.clone(),
                    ttl: 30.0,
                    ts: now,
                }));
                let t_bg = title.clone();
                let b_bg = body.clone();
                tokio::task::spawn_blocking(move || send_desktop_quota_notification(&t_bg, &b_bg));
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
                        let matched = match_hookless_notify_app(bundle_id)
                            .map(|(a, t, s)| (a.to_string(), t.to_string(), s.to_string()))
                            .or_else(|| crate::agent_registry::match_discovered_notify_app(bundle_id));
                        let Some((app, title, summary)) = matched else {
                            continue;
                        };
                        let now = now_secs();
                        if now - *last_app_ts.get(&app).unwrap_or(&0.0) < 4.0 {
                            continue;
                        }
                        last_app_ts.insert(app.clone(), now);
                        state.push_task_flash(&app, &title, true, &summary);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_quota_recovery_state_machine() {
        let mut depleted = std::collections::HashMap::new();
        let now = 1_700_000_000.0;

        // 1. Codex 5H hits 0% with future reset timestamp -> marked depleted, no alert yet
        let mut q1 = serde_json::Map::new();
        q1.insert(
            "codex".into(),
            serde_json::json!({ "rem_5h": 0.0, "reset_5h": now + 3600.0 }),
        );
        let (a1, dirty1) = evaluate_quota_recoveries(&q1, now, &mut depleted);
        assert!(a1.is_empty());
        assert!(dirty1);
        assert!(depleted.contains_key("codex:rem_5h"));

        // Elapsed reset time, a missing bucket or even 99.99% cannot imply full recovery.
        for remaining in [0.0, 50.0, 94.0, 95.0, 99.0, 99.99] {
            let mut partial = serde_json::Map::new();
            partial.insert("codex".into(), serde_json::json!({ "rem_5h": remaining }));
            let (alerts, _) = evaluate_quota_recoveries(&partial, now + 3615.0, &mut depleted);
            assert!(alerts.is_empty());
        }
        let empty = serde_json::Map::new();
        assert!(evaluate_quota_recoveries(&empty, now + 3620.0, &mut depleted).0.is_empty());
        assert!(depleted.contains_key("codex:rem_5h"));

        // Only a confirmed full bucket fires, exactly once.
        let mut full = serde_json::Map::new();
        full.insert("codex".into(), serde_json::json!({ "rem_5h": 100.0 }));
        let (a3, dirty3) = evaluate_quota_recoveries(&full, now + 3630.0, &mut depleted);
        assert_eq!(a3.len(), 1);
        assert_eq!(a3[0].agent, "codex");
        assert!(dirty3);
        assert!(!depleted.contains_key("codex:rem_5h"));
        assert!(evaluate_quota_recoveries(&full, now + 3640.0, &mut depleted).0.is_empty());

        // 4. Antigravity 5H hits 0%, then jumps to 100% -> triggers immediately
        let mut q4 = serde_json::Map::new();
        q4.insert(
            "antigravity".into(),
            serde_json::json!({ "rem_5h": 0.0, "reset_5h": now + 7200.0 }),
        );
        let (a4, _) = evaluate_quota_recoveries(&q4, now, &mut depleted);
        assert!(a4.is_empty());
        let mut q5 = serde_json::Map::new();
        q5.insert("antigravity".into(), serde_json::json!({ "rem_5h": 100.0 }));
        let (a5, _) = evaluate_quota_recoveries(&q5, now + 60.0, &mut depleted);
        assert_eq!(a5.len(), 1);
        assert_eq!(a5[0].agent, "antigravity");
    }

    #[test]
    fn test_parse_codex_rate_limits_handles_missing_5h_and_window_minutes() {
        let almost_full = serde_json::json!({ "primary": { "used_percent": 0.01 } });
        let m = parse_codex_rate_limits(&almost_full).unwrap();
        assert!(m["rem_5h"].as_f64().unwrap() < 100.0);

        // 1. Standard 5H + 7D
        let std_rl = serde_json::json!({
            "limit_id": "codex",
            "primary": { "used_percent": 30.0, "window_minutes": 300, "resets_at": 1000.0 },
            "secondary": { "used_percent": 15.0, "window_minutes": 10080, "resets_at": 2000.0 }
        });
        let m1 = parse_codex_rate_limits(&std_rl).unwrap();
        assert_eq!(m1.get("rem_5h").and_then(|v| v.as_f64()), Some(70.0));
        assert_eq!(m1.get("rem_7d").and_then(|v| v.as_f64()), Some(85.0));

        // 2. Plan without 5H limit (primary is null, only secondary 7D exists)
        let weekly_only = serde_json::json!({
            "limit_id": "codex",
            "primary": null,
            "secondary": { "used_percent": 40.0, "window_minutes": 10080, "resets_at": 3000.0 }
        });
        let m2 = parse_codex_rate_limits(&weekly_only).unwrap();
        assert!(m2.get("rem_5h").is_none());
        assert_eq!(m2.get("rem_7d").and_then(|v| v.as_f64()), Some(60.0));

        // 3. Plan where primary itself is a 7D window (window_minutes = 10080)
        let primary_weekly = serde_json::json!({
            "limit_id": "codex",
            "primary": { "used_percent": 25.0, "window_minutes": 10080, "resets_at": 4000.0 }
        });
        let m3 = parse_codex_rate_limits(&primary_weekly).unwrap();
        assert!(m3.get("rem_5h").is_none());
        assert_eq!(m3.get("rem_7d").and_then(|v| v.as_f64()), Some(75.0));

        // 4. Plan with only 5H does not fabricate a fake 100% 7D bar
        let only_5h = serde_json::json!({
            "limit_id": "codex",
            "primary": { "used_percent": 20.0, "window_minutes": 300 }
        });
        let m4 = parse_codex_rate_limits(&only_5h).unwrap();
        assert_eq!(m4.get("rem_5h").and_then(|v| v.as_f64()), Some(80.0));
        assert!(m4.get("rem_7d").is_none());
    }

    #[test]
    fn test_is_agent_jsonl_turn_end() {
        assert!(is_agent_jsonl_turn_end(
            "antigravity",
            r#"{"type":"PLANNER_RESPONSE","content":"搞定了！"}"#
        ));
        assert!(!is_agent_jsonl_turn_end(
            "antigravity",
            r#"{"type":"PLANNER_RESPONSE","content":"先看下文件","tool_calls":[{"name":"read_file"}]}"#
        ));
        assert!(is_agent_jsonl_turn_end(
            "claude",
            r#"{"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"done"}]}}"#
        ));
        assert!(!is_agent_jsonl_turn_end(
            "claude",
            r#"{"type":"assistant","message":{"stop_reason":"tool_use","content":[]}}"#
        ));
        assert!(is_agent_jsonl_turn_end(
            "codex",
            r#"{"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"ok"}}"#
        ));
        assert!(!is_agent_jsonl_turn_end(
            "codex",
            r#"{"type":"response_item","payload":{"type":"function_call","name":"shell"}}"#
        ));
    }
}
