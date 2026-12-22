use std::fs;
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

pub fn spawn_busy_watcher(state: AppState) {
    tokio::spawn(async move {
        let home = match dirs::home_dir() {
            Some(h) => h,
            None => return,
        };
        let specs: Vec<(&str, PathBuf, Vec<&str>)> = vec![
            ("codex", home.join(".codex").join("sessions"), vec![".jsonl"]),
            ("claude", home.join(".claude").join("projects"), vec![".jsonl"]),
            ("gemini", home.join(".gemini"), vec![".json", ".jsonl", ".log"]),
        ];

        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let now = now_secs();
            for (app, root, exts) in &specs {
                if let Some((mt, _)) = newest_mtime_in(root, exts, 5) {
                    if (now - mt) <= 22.0 {
                        state.set_app_busy(app, true, 35.0);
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
                let used_5h = rl
                    .pointer("/primary/used_percent")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(0.0);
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

pub fn spawn_quota_watcher(state: AppState) {
    tokio::spawn(async move {
        let home = match dirs::home_dir() {
            Some(h) => h,
            None => return,
        };
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            let mut obj = serde_json::Map::new();
            if let Some(codex) = read_codex_quota(&home) {
                obj.insert("codex".into(), codex);
            }
            if let Ok(mut guard) = state.inner.write() {
                guard.ai_quotas = serde_json::Value::Object(obj);
            }
        }
    });
}
