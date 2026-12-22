use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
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

fn load_local_lyrics(artist: &str, title: &str) -> Vec<(f64, String)> {
    if title.trim().is_empty() {
        return Vec::new();
    }
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let dir = home.join(".xiaoju-desk").join("lyrics");
    if !dir.is_dir() {
        return Vec::new();
    }
    let safe = |s: &str| s.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
    let candidates = [
        dir.join(format!("{} - {}.lrc", safe(artist.trim()), safe(title.trim()))),
        dir.join(format!("{}.lrc", safe(title.trim()))),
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

    // 1. Metadata & cover sync (500ms)
    let st_meta = state.clone();
    tokio::spawn(async move {
        let mut last_art_hash = String::new();
        let mut last_track_key = String::new();
        let mut cached_lyrics: Vec<(f64, String)> = Vec::new();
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
                        last_track_key = track_key;
                        cached_lyrics = load_local_lyrics(&raw.artist, &raw.title);
                    }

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
                        lyrics: cached_lyrics.clone(),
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
}
