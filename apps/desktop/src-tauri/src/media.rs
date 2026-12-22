use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xiaoju_core::{LiveBeat, MusicState};

use crate::state::{now_secs, AppState};

const NOW_PLAYING_JSON: &str = "/tmp/mac_now_playing.json";
const NOW_PLAYING_ART: &str = "/tmp/mac_now_playing_art.bin";
const LIVE_BEAT_JSON: &str = "/tmp/xiaoju_live_beat.json";

#[cfg(target_os = "macos")]
const NOWPLAYING_SWIFT_SRC: &str = include_str!("../native/macos/nowplaying_watch.swift");
#[cfg(target_os = "macos")]
const SYSBEAT_SWIFT_SRC: &str = include_str!("../native/macos/sysbeat_watch.swift");

static NOWPLAYING_SPAWNED: AtomicBool = AtomicBool::new(false);
static SYSBEAT_SPAWNED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Deserialize)]
struct RawNowPlaying {
    #[serde(default)]
    is_playing: bool,
    #[serde(default)]
    title: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    album: String,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    elapsed: f64,
    #[serde(default)]
    rate: f64,
    #[serde(default)]
    ts: f64,
    #[serde(default)]
    art_hash: String,
    #[serde(default)]
    client_name: String,
    #[serde(default)]
    updated_at: f64,
}

/// Parse standard `[mm:ss.xx] lyric` LRC text into sorted `(seconds, text)` pairs.
pub fn parse_lrc(raw: &str) -> Vec<(f64, String)> {
    let mut lines: Vec<(f64, String)> = Vec::new();
    for line in raw.lines() {
        let mut rest = line.trim();
        let mut timestamps: Vec<f64> = Vec::new();
        while rest.starts_with('[') {
            if let Some(end) = rest.find(']') {
                let tag = &rest[1..end];
                if let Some((m_str, s_str)) = tag.split_once(':') {
                    if let (Ok(m), Ok(s)) = (m_str.trim().parse::<f64>(), s_str.trim().parse::<f64>())
                    {
                        timestamps.push(m * 60.0 + s);
                    }
                }
                rest = rest[end + 1..].trim();
            } else {
                break;
            }
        }
        if !timestamps.is_empty() && !rest.is_empty() {
            for t in timestamps {
                lines.push((t, rest.to_string()));
            }
        }
    }
    lines.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    lines
}

fn lyrics_cache_dir() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".xiaoju-desk").join("lyrics"))
}

fn safe_filename(s: &str) -> String {
    s.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_")
}

fn load_local_lyrics(artist: &str, title: &str) -> Vec<(f64, String)> {
    if title.trim().is_empty() {
        return Vec::new();
    }
    let Some(dir) = lyrics_cache_dir() else {
        return Vec::new();
    };
    if !dir.is_dir() {
        return Vec::new();
    }
    let candidates = [
        dir.join(format!("{} - {}.lrc", safe_filename(artist.trim()), safe_filename(title.trim()))),
        dir.join(format!("{}.lrc", safe_filename(title.trim()))),
    ];
    for p in candidates {
        if let Ok(txt) = fs::read_to_string(p) {
            let parsed = parse_lrc(&txt);
            if !parsed.is_empty() {
                return parsed;
            }
        }
    }
    Vec::new()
}

fn save_local_lyrics(artist: &str, title: &str, raw_lrc: &str) {
    if title.trim().is_empty() || raw_lrc.trim().is_empty() {
        return;
    }
    let Some(dir) = lyrics_cache_dir() else {
        return;
    };
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let fname = if artist.trim().is_empty() {
        format!("{}.lrc", safe_filename(title.trim()))
    } else {
        format!("{} - {}.lrc", safe_filename(artist.trim()), safe_filename(title.trim()))
    };
    let _ = fs::write(dir.join(fname), raw_lrc);
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn curl_get_json(url: &str, extra_headers: &[(&str, &str)]) -> Option<serde_json::Value> {
    let mut cmd = std::process::Command::new("/usr/bin/curl");
    cmd.arg("-sS")
        .arg("-L")
        .arg("--max-time")
        .arg("6")
        .arg("-A")
        .arg("XiaoJuDesk/0.1 (macOS)");
    for (k, v) in extra_headers {
        cmd.arg("-H").arg(format!("{}: {}", k, v));
    }
    cmd.arg(url);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

fn extract_lrclib_synced(val: &serde_json::Value) -> Option<String> {
    if let Some(s) = val.get("syncedLyrics").and_then(|v| v.as_str()) {
        if !s.trim().is_empty() {
            return Some(s.to_string());
        }
    }
    if let Some(arr) = val.as_array() {
        for item in arr {
            if let Some(s) = item.get("syncedLyrics").and_then(|v| v.as_str()) {
                if !s.trim().is_empty() {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}

fn fetch_lyrics_lrclib(artist: &str, title: &str, duration: f64) -> Option<String> {
    let scheme = "https";
    let host = "lrclib.net";
    if !artist.trim().is_empty() {
        let mut url = format!(
            "{}://{}/api/get?track_name={}&artist_name={}",
            scheme,
            host,
            url_encode(title.trim()),
            url_encode(artist.trim())
        );
        if duration > 1.0 {
            url.push_str(&format!("&duration={}", duration.round() as i64));
        }
        if let Some(val) = curl_get_json(&url, &[]) {
            if let Some(lrc) = extract_lrclib_synced(&val) {
                return Some(lrc);
            }
        }
    }
    let query = format!("{} {}", title.trim(), artist.trim());
    let search_url = format!("{}://{}/api/search?q={}", scheme, host, url_encode(query.trim()));
    if let Some(val) = curl_get_json(&search_url, &[]) {
        if let Some(lrc) = extract_lrclib_synced(&val) {
            return Some(lrc);
        }
    }
    None
}

fn fetch_lyrics_netease(artist: &str, title: &str) -> Option<String> {
    let scheme = "https";
    let host = "music.163.com";
    let referer = format!("{}://{}/", scheme, host);
    let query = format!("{} {}", title.trim(), artist.trim());
    let search_url = format!(
        "{}://{}/api/search/get/web?s={}&type=1&limit=3",
        scheme,
        host,
        url_encode(query.trim())
    );
    let search_val = curl_get_json(&search_url, &[("Referer", &referer)])?;
    let songs = search_val
        .get("result")
        .and_then(|r| r.get("songs"))
        .and_then(|s| s.as_array())?;
    for song in songs.iter().take(3) {
        let Some(id) = song.get("id").and_then(|v| v.as_i64()) else {
            continue;
        };
        let lrc_url = format!("{}://{}/api/song/lyric?id={}&lv=1", scheme, host, id);
        if let Some(lrc_val) = curl_get_json(&lrc_url, &[("Referer", &referer)]) {
            if let Some(lrc) = lrc_val
                .get("lrc")
                .and_then(|l| l.get("lyric"))
                .and_then(|s| s.as_str())
            {
                if !parse_lrc(lrc).is_empty() {
                    return Some(lrc.to_string());
                }
            }
        }
    }
    None
}

fn fetch_online_lyrics_blocking(artist: &str, title: &str, duration: f64) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    fetch_lyrics_lrclib(artist, title, duration)
        .or_else(|| fetch_lyrics_netease(artist, title))
}

#[cfg(target_os = "macos")]
pub fn send_media_command(action: &str) -> bool {
    use std::ffi::{c_char, c_int, c_void, CString};

    const RTLD_NOW: c_int = 0x2;
    extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    type SendCmdFn = unsafe extern "C" fn(u32, *const c_void) -> bool;

    let cmd_code: u32 = match action.trim().to_lowercase().as_str() {
        "play" | "resume" => 0,
        "pause" => 1,
        "toggle" | "play_pause" => 2,
        "stop" => 3,
        "next" => 4,
        "prev" | "previous" => 5,
        _ => return false,
    };

    unsafe {
        let fw = CString::new("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote").ok();
        let sym = CString::new("MRMediaRemoteSendCommand").ok();
        let (Some(fw), Some(sym)) = (fw, sym) else {
            return false;
        };
        let handle = dlopen(fw.as_ptr(), RTLD_NOW);
        if handle.is_null() {
            return false;
        }
        let ptr = dlsym(handle, sym.as_ptr());
        if ptr.is_null() {
            return false;
        }
        let func: SendCmdFn = std::mem::transmute(ptr);
        func(cmd_code, std::ptr::null())
    }
}

#[cfg(target_os = "linux")]
pub fn send_media_command(action: &str) -> bool {
    let sub = match action.trim().to_lowercase().as_str() {
        "play" | "resume" => "play",
        "pause" => "pause",
        "toggle" | "play_pause" => "play-pause",
        "stop" => "stop",
        "next" => "next",
        "prev" | "previous" => "previous",
        _ => return false,
    };
    std::process::Command::new("playerctl")
        .arg(sub)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(target_os = "windows")]
pub fn send_media_command(action: &str) -> bool {
    let key_code = match action.trim().to_lowercase().as_str() {
        "play" | "resume" | "pause" | "toggle" | "play_pause" => 179, // VK_MEDIA_PLAY_PAUSE
        "stop" => 178,                                                // VK_MEDIA_STOP
        "next" => 176,                                                // VK_MEDIA_NEXT_TRACK
        "prev" | "previous" => 177,                                   // VK_MEDIA_PREV_TRACK
        _ => return false,
    };
    #[link(name = "user32")]
    extern "system" {
        fn keybd_event(b_vk: u8, b_scan: u8, dw_flags: u32, dw_extra_info: usize);
    }
    unsafe {
        keybd_event(key_code, 0, 0, 0);
        keybd_event(key_code, 0, 2, 0);
    }
    true
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn send_media_command(_action: &str) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn ensure_nowplaying_helper_running() {
    if NOWPLAYING_SPAWNED.load(Ordering::Relaxed) {
        return;
    }
    let need_spawn = match fs::read_to_string(NOW_PLAYING_JSON)
        .ok()
        .and_then(|s| serde_json::from_str::<RawNowPlaying>(&s).ok())
    {
        Some(raw) => (now_secs() - raw.updated_at).abs() > 10.0,
        None => true,
    };
    if !need_spawn {
        return;
    }
    let script_path = PathBuf::from("/tmp/xiaoju_nowplaying_watch.swift");
    if fs::write(&script_path, NOWPLAYING_SWIFT_SRC).is_ok() {
        if std::process::Command::new("/usr/bin/swift")
            .arg(&script_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
        {
            NOWPLAYING_SPAWNED.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(target_os = "macos")]
fn ensure_sysbeat_helper_running() {
    if SYSBEAT_SPAWNED.load(Ordering::Relaxed) {
        return;
    }
    let need_spawn = match fs::read_to_string(LIVE_BEAT_JSON)
        .ok()
        .and_then(|s| serde_json::from_str::<LiveBeat>(&s).ok())
    {
        Some(b) => b.ts <= 0.0 || (now_secs() - b.ts).abs() > 8.0,
        None => true,
    };
    if !need_spawn {
        return;
    }
    let script_path = PathBuf::from("/tmp/xiaoju_sysbeat_watch.swift");
    if fs::write(&script_path, SYSBEAT_SWIFT_SRC).is_ok() {
        if std::process::Command::new("/usr/bin/swift")
            .arg(&script_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
        {
            SYSBEAT_SPAWNED.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn ensure_nowplaying_helper_running() {}

#[cfg(not(target_os = "macos"))]
fn ensure_sysbeat_helper_running() {}

pub fn spawn_media_watchers(state: AppState) {
    ensure_nowplaying_helper_running();
    ensure_sysbeat_helper_running();

    // 1. Metadata & cover sync (500ms) + async online synced lyrics lookup & local cache
    let st_meta = state.clone();
    tokio::spawn(async move {
        let mut last_art_hash = String::new();
        let mut last_track_key = String::new();
        let lyric_slot: Arc<Mutex<(String, Vec<(f64, String)>)>> =
            Arc::new(Mutex::new((String::new(), Vec::new())));
        let mut interval = tokio::time::interval(Duration::from_millis(500));

        loop {
            interval.tick().await;
            let now = now_secs();

            if let Ok(raw_txt) = fs::read_to_string(NOW_PLAYING_JSON) {
                if let Ok(raw) = serde_json::from_str::<RawNowPlaying>(&raw_txt) {
                    let stale = raw.updated_at > 0.0 && (now - raw.updated_at) > 30.0;
                    let has_track = !raw.title.trim().is_empty() && !stale;
                    let m_state = if !has_track {
                        "stopped"
                    } else if raw.is_playing {
                        "playing"
                    } else {
                        "paused"
                    };

                    let mut elapsed = raw.elapsed.max(0.0);
                    if m_state == "playing" && raw.ts > 0.0 {
                        let rate = if raw.rate > 0.0 { raw.rate } else { 1.0 };
                        elapsed += (now - raw.ts).max(0.0) * rate;
                    }
                    if raw.duration > 0.0 {
                        elapsed = elapsed.min(raw.duration);
                    }

                    let track_key = format!("{}|{}", raw.artist, raw.title);
                    if track_key != last_track_key {
                        last_track_key = track_key.clone();
                        let local = load_local_lyrics(&raw.artist, &raw.title);
                        let need_online = local.is_empty() && has_track;
                        if let Ok(mut guard) = lyric_slot.lock() {
                            *guard = (track_key.clone(), local);
                        }
                        if need_online {
                            let slot_bg = lyric_slot.clone();
                            let artist_bg = raw.artist.clone();
                            let title_bg = raw.title.clone();
                            let dur_bg = raw.duration;
                            let key_bg = track_key.clone();
                            tokio::task::spawn_blocking(move || {
                                if let Some(raw_lrc) =
                                    fetch_online_lyrics_blocking(&artist_bg, &title_bg, dur_bg)
                                {
                                    let parsed = parse_lrc(&raw_lrc);
                                    if !parsed.is_empty() {
                                        save_local_lyrics(&artist_bg, &title_bg, &raw_lrc);
                                        if let Ok(mut guard) = slot_bg.lock() {
                                            if guard.0 == key_bg {
                                                guard.1 = parsed;
                                            }
                                        }
                                    }
                                }
                            });
                        }
                    }

                    let cached_lyrics = lyric_slot
                        .lock()
                        .ok()
                        .filter(|g| g.0 == last_track_key)
                        .map(|g| g.1.clone())
                        .unwrap_or_default();

                    let mut has_cover = !raw.art_hash.is_empty();
                    if has_cover && raw.art_hash != last_art_hash {
                        if let Ok(bytes) = fs::read(NOW_PLAYING_ART) {
                            if !bytes.is_empty() {
                                st_meta.set_music_cover(bytes);
                                last_art_hash = raw.art_hash.clone();
                            } else {
                                has_cover = false;
                            }
                        } else {
                            has_cover = false;
                        }
                    }

                    st_meta.set_music_state(MusicState {
                        state: m_state.into(),
                        title: raw.title,
                        artist: raw.artist,
                        album: raw.album,
                        duration: raw.duration,
                        elapsed,
                        index: 0,
                        queue_len: if has_track { 1 } else { 0 },
                        lyrics: cached_lyrics,
                        has_cover,
                        cover_id: raw.art_hash,
                        ts: now,
                        client_name: raw.client_name,
                    });
                }
            }
        }
    });

    // 2. High-frequency FFT beat sync (30fps push into broadcast channel)
    tokio::spawn(async move {
        let mut last_beat_ts: f64 = 0.0;
        let mut interval = tokio::time::interval(Duration::from_millis(33));
        loop {
            interval.tick().await;
            let now = now_secs();
            if let Ok(beat_txt) = fs::read_to_string(LIVE_BEAT_JSON) {
                if let Ok(beat) = serde_json::from_str::<LiveBeat>(&beat_txt) {
                    if beat.ts > 0.0
                        && (beat.ts - last_beat_ts).abs() > 0.001
                        && (now - beat.ts).abs() <= 5.0
                    {
                        last_beat_ts = beat.ts;
                        state.set_live_beat(beat);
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
    fn test_parse_lrc_basic_and_multi_tag() {
        let sample = "[00:12.50]第一句歌词\n[01:02.00][02:05.25]副歌重复句\n[ar:测试歌手]\n";
        let parsed = parse_lrc(sample);
        assert_eq!(parsed.len(), 3);
        assert!((parsed[0].0 - 12.5).abs() < 0.01);
        assert_eq!(parsed[0].1, "第一句歌词");
        assert!((parsed[1].0 - 62.0).abs() < 0.01);
        assert_eq!(parsed[1].1, "副歌重复句");
        assert!((parsed[2].0 - 125.25).abs() < 0.01);
    }

    #[test]
    fn test_url_encode_and_lrclib_extract() {
        assert_eq!(url_encode("晴天 周杰伦"), "%E6%99%B4%E5%A4%A9%20%E5%91%A8%E6%9D%B0%E4%BC%A6");
        let v = serde_json::json!([
            {"syncedLyrics": ""},
            {"syncedLyrics": "[00:10.00]故事的小黄花"}
        ]);
        let lrc = extract_lrclib_synced(&v).unwrap();
        assert_eq!(parse_lrc(&lrc)[0].1, "故事的小黄花");
    }
}
