use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use crate::state::now_secs;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryItem {
    pub key: String,
    pub content: String,
    pub ts: f64,
}

fn mem_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn memory_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".xiaoju-desk").join("memory.json"))
}

pub fn load_memories() -> Vec<MemoryItem> {
    let _g = mem_lock().lock().ok();
    memory_path()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Vec<MemoryItem>>(&s).ok())
        .unwrap_or_default()
}

pub fn remember(key: &str, content: &str) -> Result<String, String> {
    let k = key.trim();
    let c = content.trim();
    if c.is_empty() {
        return Err("记忆内容不能为空".into());
    }
    let path = memory_path().ok_or("无法定位用户目录")?;
    let _g = mem_lock().lock().map_err(|_| "锁异常")?;
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut items: Vec<MemoryItem> = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let norm_key = if k.is_empty() {
        c.chars().take(16).collect::<String>()
    } else {
        k.to_string()
    };

    if let Some(existing) = items.iter_mut().find(|m| m.key == norm_key) {
        existing.content = c.to_string();
        existing.ts = now_secs();
    } else {
        items.push(MemoryItem {
            key: norm_key.clone(),
            content: c.to_string(),
            ts: now_secs(),
        });
    }
    if items.len() > 80 {
        items.sort_by(|a, b| b.ts.partial_cmp(&a.ts).unwrap_or(std::cmp::Ordering::Equal));
        items.truncate(80);
    }
    let raw = serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?;
    fs::write(&path, raw).map_err(|e| e.to_string())?;
    Ok(format!("已记住：{} = {}", norm_key, c))
}

pub fn recall(query: &str, limit: usize) -> Vec<MemoryItem> {
    let items = load_memories();
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        let mut sorted = items;
        sorted.sort_by(|a, b| b.ts.partial_cmp(&a.ts).unwrap_or(std::cmp::Ordering::Equal));
        sorted.truncate(limit);
        return sorted;
    }
    let mut scored: Vec<(usize, MemoryItem)> = items
        .into_iter()
        .filter_map(|m| {
            let hay = format!("{} {}", m.key, m.content).to_lowercase();
            let mut score = 0usize;
            if hay.contains(&q) {
                score += 10;
            }
            for ch in q.chars().filter(|c| !c.is_whitespace()) {
                if hay.contains(ch) {
                    score += 1;
                }
            }
            if score > 0 {
                Some((score, m))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.ts.partial_cmp(&a.1.ts).unwrap_or(std::cmp::Ordering::Equal))
    });
    scored.into_iter().take(limit).map(|(_, m)| m).collect()
}

pub fn prompt_context() -> String {
    let recent = recall("", 8);
    if recent.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = recent
        .into_iter()
        .map(|m| format!("- {}: {}", m.key, m.content))
        .collect();
    format!("\n\n你记住的用户偏好与事实：\n{}", lines.join("\n"))
}
