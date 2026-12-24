use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xiaoju_core::{
    FocusModeState, ForegroundAppState, LiveBeat, MicActivityState, MusicState, SystemVolumeState,
};

use crate::state::{now_secs, AppState};

fn now_playing_json_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        PathBuf::from("/tmp/mac_now_playing.json")
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::temp_dir().join("xiaoju_now_playing.json")
    }
}

fn now_playing_art_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        PathBuf::from("/tmp/mac_now_playing_art.bin")
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::temp_dir().join("xiaoju_now_playing_art.bin")
    }
}

fn live_beat_json_path() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        PathBuf::from("/tmp/xiaoju_live_beat.json")
    }
    #[cfg(not(target_os = "macos"))]
    {
        std::env::temp_dir().join("xiaoju_live_beat.json")
    }
}

#[cfg(target_os = "macos")]
const NOWPLAYING_SWIFT_SRC: &str = include_str!("../native/macos/nowplaying_watch.swift");
#[cfg(target_os = "macos")]
const SYSBEAT_SWIFT_SRC: &str = include_str!("../native/macos/sysbeat_watch.swift");
#[cfg(target_os = "windows")]
const NOWPLAYING_PS1_SRC: &str = include_str!("../native/windows/nowplaying_watch.ps1");
#[cfg(target_os = "windows")]
const SYSBEAT_PS1_SRC: &str = include_str!("../native/windows/sysbeat_watch.ps1");

static NOWPLAYING_SPAWNED: AtomicBool = AtomicBool::new(false);
static SYSBEAT_SPAWNED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Default, Deserialize)]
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
    client_bundle: String,
    #[serde(default)]
    client_name: String,
    #[serde(default)]
    media_type: String,
    #[serde(default)]
    window_title: String,
    #[serde(default)]
    updated_at: f64,
}

/// Zero-dependency image header parser (PNG / JPEG / WebP) to distinguish
/// 1:1 music album art from 16:9 / 9:16 video thumbnails.
pub fn parse_image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    // PNG: 8-byte signature + IHDR chunk (width at 16..20, height at 20..24)
    if bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if w > 0 && h > 0 {
            return Some((w, h));
        }
    }
    // JPEG: scan SOF0/SOF1/SOF2/SOF3 markers (0xFFC0..=0xFFC3)
    if bytes.len() >= 4 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < bytes.len() && bytes[i] == 0xFF {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let marker = bytes[i];
            i += 1;
            if matches!(marker, 0xD8 | 0xD9 | 0x01) || (0xD0..=0xD7).contains(&marker) {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if seg_len < 2 || i + seg_len > bytes.len() {
                break;
            }
            if matches!(marker, 0xC0 | 0xC1 | 0xC2 | 0xC3) && seg_len >= 7 {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]) as u32;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
                if w > 0 && h > 0 {
                    return Some((w, h));
                }
            }
            i += seg_len;
        }
    }
    // WebP: RIFF....WEBP (VP8X / VP8 / VP8L)
    if bytes.len() >= 30 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        let chunk = &bytes[12..16];
        if chunk == b"VP8X" {
            let w = 1 + u32::from_le_bytes([bytes[24], bytes[25], bytes[26], 0]);
            let h = 1 + u32::from_le_bytes([bytes[27], bytes[28], bytes[29], 0]);
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        } else if chunk == b"VP8 " && bytes[23..26] == [0x9D, 0x01, 0x2A] {
            let w = (u16::from_le_bytes([bytes[26], bytes[27]]) & 0x3FFF) as u32;
            let h = (u16::from_le_bytes([bytes[28], bytes[29]]) & 0x3FFF) as u32;
            if w > 0 && h > 0 {
                return Some((w, h));
            }
        }
    }
    None
}

fn detect_video_platform_from_text(haystack: &str) -> Option<&'static str> {
    if haystack.contains("bilibili") || haystack.contains("哔哩哔哩") || haystack.contains("b站") || haystack.contains("danmaku") {
        return Some("bilibili");
    }
    if haystack.contains("youtube") || haystack.contains("youtu.be") {
        return Some("youtube");
    }
    if haystack.contains("douyin") || haystack.contains("抖音") || haystack.contains("tiktok") {
        return Some("douyin");
    }
    if haystack.contains("iqiyi") || haystack.contains("爱奇艺") {
        return Some("iqiyi");
    }
    if haystack.contains("tencentvideo") || haystack.contains("qqlive") || haystack.contains("腾讯视频") || haystack.contains("v.qq.com") {
        return Some("tencent");
    }
    if haystack.contains("youku") || haystack.contains("优酷") {
        return Some("youku");
    }
    if haystack.contains("netflix") {
        return Some("netflix");
    }
    if haystack.contains("twitch") {
        return Some("twitch");
    }
    if haystack.contains("xiaohongshu") || haystack.contains("小红书") {
        return Some("xiaohongshu");
    }
    None
}

/// Classify currently playing media into `(media_kind, video_platform)`.
/// `media_kind`: `"music"` | `"video"`
/// `video_platform`: `"bilibili"` | `"youtube"` | `"douyin"` | `"iqiyi"` | `"tencent"` |
///                   `"youku"` | `"netflix"` | `"twitch"` | `"xiaohongshu"` | `"cinema"` | `"video"` | `""`
fn classify_media(raw: &RawNowPlaying, art_dims: Option<(u32, u32)>) -> (&'static str, &'static str) {
    let client = format!(
        "{} {}",
        raw.client_bundle.to_lowercase(),
        raw.client_name.to_lowercase()
    );
    let meta = format!(
        "{} {} {} {}",
        raw.title.to_lowercase(),
        raw.artist.to_lowercase(),
        raw.album.to_lowercase(),
        raw.window_title.to_lowercase()
    );

    // 1. Dedicated music players -> always music
    let music_apps = [
        "com.apple.music",
        "spotify",
        "netease",
        "163music",
        "网易云",
        "qqmusic",
        "qq音乐",
        "yesplaymusic",
        "lx-music",
        "navidrome",
        "feishin",
        "foobar2000",
        "audirvana",
        "tidal",
        "qobuz",
        "musicbee",
        "汽水音乐",
        "kugou",
        "酷狗",
        "kuwo",
        "酷我",
        "listen1",
        "apple music",
    ];
    if music_apps.iter().any(|k| client.contains(k)) {
        return ("music", "");
    }

    // 2. Dedicated video / cinema players -> always video with platform
    if let Some(plat) = detect_video_platform_from_text(&client) {
        return ("video", plat);
    }
    let cinema_apps = [
        "iina",
        "vlc",
        "mpv",
        "potplayer",
        "infuse",
        "quicktime",
        "jellyfin",
        "plex",
        "kodi",
        "emby",
        "movist",
        "elmedia",
        "mplayer",
    ];
    if cinema_apps.iter().any(|k| client.contains(k)) {
        return ("video", "cinema");
    }

    // 3. Browser / generic client: distinguish web music vs web video
    let web_music_hints = [
        "youtube music",
        "music.youtube",
        "spotify",
        "网易云音乐",
        "qq音乐",
        "apple music",
        "navidrome",
        "soundcloud",
        "bandcamp",
        "汽水音乐",
    ];
    if web_music_hints.iter().any(|k| meta.contains(k)) {
        return ("music", "");
    }

    if let Some(plat) = detect_video_platform_from_text(&meta) {
        return ("video", plat);
    }

    if raw.media_type.eq_ignore_ascii_case("video") {
        return ("video", "video");
    }

    let is_browser = [
        "chrome",
        "safari",
        "edge",
        "firefox",
        "arc",
        "brave",
        "opera",
        "vivaldi",
        "chromium",
        "webkit",
    ]
    .iter()
    .any(|k| client.contains(k));

    if is_browser {
        if let Some((w, h)) = art_dims {
            if h > 0 {
                let ratio = w as f64 / h as f64;
                // 16:9 / 4:3 landscape or 9:16 portrait thumbnails -> video
                if ratio >= 1.38 || ratio <= 0.75 {
                    return ("video", "video");
                }
            }
        }
    }

    ("music", "")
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
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let mut cmd = std::process::Command::new(curl_bin);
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

fn fetch_lyrics_metrolist_local_db(title: &str) -> Option<String> {
    let db = dirs::home_dir()?.join(".local/share/metrolist/metrolist.db");
    if !db.is_file() {
        return None;
    }
    let clean = title.trim().replace('\'', "''");
    if clean.is_empty() {
        return None;
    }
    let sql = format!(
        "SELECT COALESCE(NULLIF(l.userLyrics,''), l.lyrics) FROM song s JOIN lyrics l ON l.id = s.id WHERE LOWER(s.title) = LOWER('{t}') OR LOWER(COALESCE(s.customTitle,'')) = LOWER('{t}') LIMIT 1;",
        t = clean
    );
    let out = std::process::Command::new("sqlite3")
        .arg(db.to_string_lossy().as_ref())
        .arg(&sql)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let lrc = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !parse_lrc(&lrc).is_empty() {
        Some(lrc)
    } else {
        None
    }
}

fn fetch_lyrics_qqmusic(artist: &str, title: &str) -> Option<String> {
    let scheme = "https";
    let search_host = "c.y.qq.com";
    let referer = format!("{}://y.qq.com/", scheme);
    let query = format!("{} {}", title.trim(), artist.trim());
    let search_url = format!(
        "{}://{}/soso/fcgi-bin/client_search_cp?p=1&n=3&w={}&format=json",
        scheme,
        search_host,
        url_encode(query.trim())
    );
    let val = curl_get_json(&search_url, &[("Referer", &referer)])?;
    let list = val.pointer("/data/song/list").and_then(|x| x.as_array())?;
    for item in list.iter().take(3) {
        let Some(mid) = item.get("songmid").and_then(|x| x.as_str()) else {
            continue;
        };
        let lrc_url = format!(
            "{}://{}/lyric/fcgi-bin/fcg_query_lyric_new.fcg?songmid={}&format=json&nobase64=1",
            scheme,
            search_host,
            url_encode(mid)
        );
        if let Some(lrc_val) = curl_get_json(&lrc_url, &[("Referer", &referer)]) {
            if let Some(lrc) = lrc_val.get("lyric").and_then(|x| x.as_str()) {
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
    fetch_lyrics_metrolist_local_db(title)
        .or_else(|| fetch_lyrics_lrclib(artist, title, duration))
        .or_else(|| fetch_lyrics_netease(artist, title))
        .or_else(|| fetch_lyrics_qqmusic(artist, title))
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

/// Parse macOS `osascript -e 'get volume settings'` output:
/// `output volume:56, input volume:100, alert volume:100, output muted:false`
pub fn parse_macos_volume_settings(raw: &str) -> Option<(u8, bool)> {
    let mut vol: Option<u8> = None;
    let mut muted: bool = false;
    for part in raw.split(',') {
        let Some((k, v)) = part.split_once(':') else {
            continue;
        };
        let key = k.trim().to_lowercase();
        let val = v.trim().to_lowercase();
        if key == "output volume" {
            if let Ok(n) = val.parse::<u16>() {
                vol = Some(n.min(100) as u8);
            }
        } else if key == "output muted" {
            muted = val == "true";
        }
    }
    vol.map(|v| (v, muted))
}

#[cfg(target_os = "macos")]
pub fn read_system_volume() -> Option<(u8, bool)> {
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "get volume settings"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    parse_macos_volume_settings(&s)
}

#[cfg(target_os = "windows")]
pub fn read_system_volume() -> Option<(u8, bool)> {
    use std::os::windows::process::CommandExt;
    let ps = r#"
Add-Type -TypeDefinition '
using System;
using System.Runtime.InteropServices;
[Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IAudioEndpointVolume {
    int f(); int g(); int h(); int i();
    int SetMasterVolumeLevelScalar(float fLevel, Guid pguidEventContext);
    int j();
    int GetMasterVolumeLevelScalar(out float pfLevel);
    int SetMute([MarshalAs(UnmanagedType.Bool)] bool bMute, Guid pguidEventContext);
    int GetMute(out bool pbMute);
}
[Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDevice { int Activate(ref Guid id, int clsCtx, int activationParams, out IAudioEndpointVolume aev); }
[Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
interface IMMDeviceEnumerator { int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice endpoint); }
[ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumeratorComObject {}
public static class WinVol {
    public static string Get() {
        var en = (IMMDeviceEnumerator)(new MMDeviceEnumeratorComObject());
        IMMDevice dev; en.GetDefaultAudioEndpoint(0, 1, out dev);
        var iid = typeof(IAudioEndpointVolume).GUID;
        IAudioEndpointVolume ep; dev.Activate(ref iid, 23, 0, out ep);
        float lv; bool m; ep.GetMasterVolumeLevelScalar(out lv); ep.GetMute(out m);
        return ((int)Math.Round(lv * 100)) + "," + (m ? "1" : "0");
    }
}
' -ErrorAction SilentlyContinue
[WinVol]::Get()
"#;
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps])
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let (v_str, m_str) = txt.split_once(',')?;
    let v = v_str.trim().parse::<u16>().ok()?.min(100) as u8;
    Some((v, m_str.trim() == "1"))
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn read_system_volume() -> Option<(u8, bool)> {
    None
}

#[cfg(target_os = "macos")]
pub fn set_system_volume_os(
    volume: Option<u8>,
    delta: Option<i16>,
    muted: Option<bool>,
    toggle_mute: bool,
) -> Option<(u8, bool)> {
    let (cur_v, cur_m) = read_system_volume().unwrap_or((50, false));
    let mut next_v = cur_v;
    let mut next_m = cur_m;

    if let Some(v) = volume {
        next_v = v.min(100);
        if next_v > 0 && muted.is_none() && !toggle_mute {
            next_m = false;
        }
    } else if let Some(d) = delta {
        next_v = (cur_v as i16 + d).clamp(0, 100) as u8;
        if d > 0 && muted.is_none() && !toggle_mute {
            next_m = false;
        }
    }

    if toggle_mute {
        next_m = !cur_m;
    } else if let Some(m) = muted {
        next_m = m;
    }

    let script = format!(
        "set volume output volume {} {} output muted",
        next_v,
        if next_m { "with" } else { "without" }
    );
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    read_system_volume().or(Some((next_v, next_m)))
}

#[cfg(target_os = "windows")]
pub fn set_system_volume_os(
    volume: Option<u8>,
    delta: Option<i16>,
    muted: Option<bool>,
    toggle_mute: bool,
) -> Option<(u8, bool)> {
    #[link(name = "user32")]
    extern "system" {
        fn keybd_event(b_vk: u8, b_scan: u8, dw_flags: u32, dw_extra_info: usize);
    }
    if toggle_mute {
        unsafe {
            keybd_event(173, 0, 0, 0); // VK_VOLUME_MUTE
            keybd_event(173, 0, 2, 0);
        }
        return read_system_volume();
    }
    if let Some(d) = delta {
        let vk: u8 = if d >= 0 { 175 } else { 174 }; // VK_VOLUME_UP / DOWN
        let steps = (d.abs() / 2).max(1).min(10);
        for _ in 0..steps {
            unsafe {
                keybd_event(vk, 0, 0, 0);
                keybd_event(vk, 0, 2, 0);
            }
        }
        return read_system_volume();
    }
    let _ = (volume, muted);
    read_system_volume()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn set_system_volume_os(
    _volume: Option<u8>,
    _delta: Option<i16>,
    _muted: Option<bool>,
    _toggle_mute: bool,
) -> Option<(u8, bool)> {
    None
}

/// Classify an external process / bundle name holding the microphone or camera.
/// Returns `None` for XiaoJu Desk itself or background loopback routers (`ffmpeg`) so it never self-triggers.
/// Otherwise returns `Some((mode, display_label))` where `mode` is `"meeting"` or `"dictation"`.
pub fn classify_mic_app(raw: &str) -> Option<(&'static str, &'static str)> {
    let low = raw.trim().to_lowercase();
    if low.is_empty()
        || low.contains("xiaoju")
        || low.contains("ffmpeg")
        || low.contains("coreaudiod")
        || low.contains("replayd")
        || low.contains("audiomxd")
        || low.contains("scrcpy")
        || low.contains("blackhole_sink")
    {
        return None;
    }

    // 1. Voice-input / dictation / transcription apps -> "dictation"
    // Checked before meeting_rules so "微信输入法" never collides with "微信" (WeChat call).
    let dictation_rules: &[(&[&str], &str)] = &[
        (&["wetype", "微信输入法", "微信輸入法"], "微信输入法"),
        (&["dictationim", "corespeechd", "textinputhost"], "系统听写"),
        (&["wispr"], "Wispr Flow"),
        (&["typeless"], "Typeless"),
        (&["superwhisper"], "Superwhisper"),
        (&["macwhisper"], "MacWhisper"),
        (&["spokenly"], "Spokenly"),
        (&["capswriter"], "CapsWriter"),
        (&["voiceink"], "VoiceInk"),
        (&["aquavoice", "aqua voice"], "Aqua Voice"),
        (&["sogou", "搜狗"], "搜狗语音"),
        (&["ifly", "讯飞"], "讯飞语音"),
    ];
    for (keys, label) in dictation_rules {
        if keys.iter().any(|k| low.contains(k)) {
            return Some(("dictation", label));
        }
    }

    // 2. Meeting / voice-call / streaming apps -> "meeting" (ON AIR DND stage)
    let meeting_rules: &[(&[&str], &str)] = &[
        (&["wemeet", "tencentmeeting", "腾讯会议"], "腾讯会议"),
        (&["cpthost", "zoom.us", "zoom"], "Zoom"),
        (&["feishu", "lark", "飞书"], "飞书会议"),
        (&["dingtalk", "钉钉"], "钉钉会议"),
        (&["ms-teams", "teams"], "Teams"),
        (&["discord"], "Discord"),
        (&["avconferenced", "facetime"], "FaceTime"),
        (&["webex", "ciscowebex"], "Webex"),
        (&["slack"], "Slack 通话"),
        (&["wechat", "微信"], "微信通话"),
        (&["obs", "streamlabs"], "直播录制"),
    ];
    for (keys, label) in meeting_rules {
        if keys.iter().any(|k| low.contains(k)) {
            return Some(("meeting", label));
        }
    }

    Some(("dictation", "语音输入"))
}

/// Native macOS WeType (微信输入法) voice-input floating window detector.
/// Mirrors legacy dictation_watch.swift without needing an external helper binary:
/// checks on-screen windows owned by WeType/微信输入法 when either the window title
/// indicates voice mode or no keyboard keyDown happened in the last 0.85s.
#[cfg(target_os = "macos")]
fn macos_wetype_voice_active() -> bool {
    use std::ffi::{c_char, c_void, CStr};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *const c_void;
        fn CGEventSourceSecondsSinceLastEventType(source_state_id: i32, event_type: u32) -> f64;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFArrayGetCount(the_array: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: isize) -> *const c_void;
        fn CFDictionaryGetValue(the_dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> bool;
        fn CFRelease(cf: *const c_void);
    }

    const K_CG_WINDOW_LIST_ON_SCREEN_ONLY: u32 = 1 << 0;
    const K_CG_EVENT_KEY_DOWN: u32 = 10;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    unsafe {
        let since_key = CGEventSourceSecondsSinceLastEventType(0, K_CG_EVENT_KEY_DOWN);
        let arr = CGWindowListCopyWindowInfo(K_CG_WINDOW_LIST_ON_SCREEN_ONLY, 0);
        if arr.is_null() {
            return false;
        }
        let k_owner = CFStringCreateWithCString(
            std::ptr::null(),
            b"kCGWindowOwnerName\0".as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );
        let k_name = CFStringCreateWithCString(
            std::ptr::null(),
            b"kCGWindowName\0".as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );

        let mut active = false;
        let count = CFArrayGetCount(arr);
        let mut buf = [0i8; 256];
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(arr, i);
            if dict.is_null() {
                continue;
            }
            let owner_ref = CFDictionaryGetValue(dict, k_owner);
            if owner_ref.is_null() {
                continue;
            }
            if !CFStringGetCString(
                owner_ref,
                buf.as_mut_ptr() as *mut c_char,
                buf.len() as isize,
                K_CF_STRING_ENCODING_UTF8,
            ) {
                continue;
            }
            let owner = CStr::from_ptr(buf.as_ptr() as *const c_char)
                .to_string_lossy()
                .to_lowercase();
            if owner.contains("wetype")
                || owner.contains("微信输入法")
                || owner.contains("微信輸入法")
            {
                let mut wname = String::new();
                let name_ref = CFDictionaryGetValue(dict, k_name);
                if !name_ref.is_null()
                    && CFStringGetCString(
                        name_ref,
                        buf.as_mut_ptr() as *mut c_char,
                        buf.len() as isize,
                        K_CF_STRING_ENCODING_UTF8,
                    )
                {
                    wname = CStr::from_ptr(buf.as_ptr() as *const c_char)
                        .to_string_lossy()
                        .to_lowercase();
                }
                if wname.contains("语音")
                    || wname.contains("voice")
                    || wname.contains("dictat")
                    || since_key > 0.85
                {
                    active = true;
                    break;
                }
            }
        }

        if !k_owner.is_null() {
            CFRelease(k_owner);
        }
        if !k_name.is_null() {
            CFRelease(k_name);
        }
        CFRelease(arr);
        active
    }
}

/// Query macOS CoreAudio per-process input status (`kAudioHardwarePropertyProcessObjectList` +
/// `kAudioProcessPropertyIsRunningInput`). Returns the exact external app actively capturing
/// microphone audio (ignoring XiaoJu Desk itself, idle daemons, and BlackHole loopback).
#[cfg(target_os = "macos")]
fn macos_active_input_process() -> Option<(&'static str, &'static str)> {
    use std::ffi::{c_char, c_void, CStr};

    #[repr(C)]
    struct AudioObjectPropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }
    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyDataSize(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            out_data_size: *mut u32,
        ) -> i32;
        fn AudioObjectGetPropertyData(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> i32;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> bool;
        fn CFRelease(cf: *const c_void);
    }

    const K_AUDIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    let glob = u32::from_be_bytes(*b"glob");

    let addr_list = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"prs#"),
        scope: glob,
        element: 0,
    };
    let mut size: u32 = 0;
    let s1 = unsafe {
        AudioObjectGetPropertyDataSize(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &addr_list,
            0,
            std::ptr::null(),
            &mut size,
        )
    };
    if s1 != 0 || size == 0 {
        return None;
    }
    let count = (size as usize) / std::mem::size_of::<u32>();
    let mut obj_ids = vec![0u32; count];
    let s2 = unsafe {
        AudioObjectGetPropertyData(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &addr_list,
            0,
            std::ptr::null(),
            &mut size,
            obj_ids.as_mut_ptr() as *mut c_void,
        )
    };
    if s2 != 0 {
        return None;
    }

    let my_pid = std::process::id() as i32;
    let addr_piri = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"piri"),
        scope: glob,
        element: 0,
    };
    let addr_ppid = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"ppid"),
        scope: glob,
        element: 0,
    };
    let addr_pbid = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"pbid"),
        scope: glob,
        element: 0,
    };

    let mut best_dictation: Option<(&'static str, &'static str)> = None;
    for obj in obj_ids {
        let mut is_in: u32 = 0;
        let mut sz: u32 = std::mem::size_of::<u32>() as u32;
        let st = unsafe {
            AudioObjectGetPropertyData(
                obj,
                &addr_piri,
                0,
                std::ptr::null(),
                &mut sz,
                &mut is_in as *mut u32 as *mut c_void,
            )
        };
        if st != 0 || is_in == 0 {
            continue;
        }

        let mut pid: i32 = 0;
        let mut psz: u32 = std::mem::size_of::<i32>() as u32;
        let _ = unsafe {
            AudioObjectGetPropertyData(
                obj,
                &addr_ppid,
                0,
                std::ptr::null(),
                &mut psz,
                &mut pid as *mut i32 as *mut c_void,
            )
        };
        if pid == my_pid {
            continue;
        }

        let mut cf_str: *const c_void = std::ptr::null();
        let mut bsz: u32 = std::mem::size_of::<*const c_void>() as u32;
        let bst = unsafe {
            AudioObjectGetPropertyData(
                obj,
                &addr_pbid,
                0,
                std::ptr::null(),
                &mut bsz,
                &mut cf_str as *mut *const c_void as *mut c_void,
            )
        };
        let mut bundle = String::new();
        if bst == 0 && !cf_str.is_null() {
            let mut buf = [0i8; 256];
            let ok = unsafe {
                CFStringGetCString(
                    cf_str,
                    buf.as_mut_ptr() as *mut c_char,
                    buf.len() as isize,
                    K_CF_STRING_ENCODING_UTF8,
                )
            };
            if ok {
                bundle = unsafe {
                    CStr::from_ptr(buf.as_ptr() as *const c_char)
                        .to_string_lossy()
                        .to_string()
                };
            }
            unsafe { CFRelease(cf_str) };
        }

        let candidate = if bundle.is_empty() {
            format!("pid-{}", pid)
        } else {
            bundle
        };
        if let Some((mode, label)) = classify_mic_app(&candidate) {
            if mode == "meeting" {
                return Some((mode, label));
            }
            if best_dictation.is_none() {
                best_dictation = Some((mode, label));
            }
        }
    }

    best_dictation
}

#[cfg(target_os = "windows")]
fn read_windows_mic_camera_activity() -> Option<MicActivityState> {
    use std::os::windows::process::CommandExt;
    let ps = r#"
$roots = @(
  @{ kind='mic'; path='HKCU:\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone' },
  @{ kind='cam'; path='HKCU:\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam' }
)
foreach ($r in $roots) {
  if (!(Test-Path $r.path)) { continue }
  Get-ChildItem $r.path -ErrorAction SilentlyContinue | ForEach-Object {
    if ($_.PSChildName -eq 'NonPackaged') {
      Get-ChildItem $_.PSPath -ErrorAction SilentlyContinue | ForEach-Object {
        $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
        if ($p.LastUsedTimeStart -gt 0 -and $p.LastUsedTimeStop -eq 0) {
          Write-Output ($r.kind + ':' + $_.PSChildName)
        }
      }
    } else {
      $p = Get-ItemProperty $_.PSPath -ErrorAction SilentlyContinue
      if ($p.LastUsedTimeStart -gt 0 -and $p.LastUsedTimeStop -eq 0) {
        Write-Output ($r.kind + ':' + $_.PSChildName)
      }
    }
  }
}
"#;
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", ps])
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    let mut mic_in_use = false;
    let mut cam_in_use = false;
    let mut best_mode = "idle";
    let mut best_app = "";

    for line in txt.lines() {
        let Some((kind, raw_app)) = line.trim().split_once(':') else {
            continue;
        };
        let Some((mode, label)) = classify_mic_app(raw_app) else {
            continue; // excludes xiaoju itself
        };
        if kind == "mic" {
            mic_in_use = true;
        } else if kind == "cam" {
            cam_in_use = true;
        }
        if mode == "meeting" || kind == "cam" {
            best_mode = "meeting";
            best_app = if mode == "meeting" { label } else { "视频通话" };
        } else if best_mode == "idle" {
            best_mode = mode;
            best_app = label;
        }
    }

    Some(MicActivityState {
        mode: best_mode.into(),
        app: best_app.into(),
        mic_in_use,
        camera_in_use: cam_in_use,
        ts: now_secs(),
    })
}

/// Classify the active foreground desktop app into a high-level activity category:
/// `"coding"` | `"gaming"` | `"creative"` | `"reading"` | `"normal"`.
pub fn classify_foreground_app(app: &str, bundle: &str) -> &'static str {
    let hay = format!("{} {}", app.trim().to_lowercase(), bundle.trim().to_lowercase());
    if hay.trim().is_empty() {
        return "normal";
    }

    let gaming_keys = [
        "steam",
        "genshin",
        "yuanshen",
        "starrail",
        "zenless",
        "league of legends",
        "riotclient",
        "valorant",
        "cs2",
        "dota2",
        "b1-win64",
        "blackmyth",
        "cyberpunk",
        "eldenring",
        "minecraft",
        "overwatch",
        "apex",
        "pubg",
        "naraka",
        "wegame",
        "epicgames",
        "battle.net",
        "ryujinx",
        "retroarch",
        "world of warcraft",
    ];
    if gaming_keys.iter().any(|k| hay.contains(k)) {
        return "gaming";
    }

    let creative_keys = [
        "premiere",
        "after effects",
        "photoshop",
        "illustrator",
        "lightroom",
        "final cut",
        "finalcut",
        "davinci",
        "resolve",
        "jianying",
        "剪映",
        "capcut",
        "figma",
        "sketch",
        "blender",
        "cinema 4d",
        "logic pro",
        "ableton",
        "audition",
        "affinity",
        "krita",
    ];
    if creative_keys.iter().any(|k| hay.contains(k)) {
        return "creative";
    }

    let reading_keys = [
        "obsidian",
        "notion",
        "typora",
        "logseq",
        "craft",
        "bear",
        "ulysses",
        "ia writer",
        "weread",
        "微信读书",
        "kindle",
        "ibooks",
        "com.apple.books",
        "com.apple.preview",
        "acrobat",
        "zotero",
        "readwise",
        "calibre",
        "com.apple.iwork.pages",
        "winword",
        "microsoft word",
        "wps",
        "yuque",
        "语雀",
    ];
    if reading_keys.iter().any(|k| hay.contains(k)) {
        return "reading";
    }

    let coding_keys = [
        "visual studio code",
        "com.microsoft.vscode",
        "code.exe",
        "cursor",
        "xcode",
        "intellij",
        "webstorm",
        "pycharm",
        "goland",
        "rustrover",
        "clion",
        "rider",
        "zed",
        "ghostty",
        "iterm",
        "warp",
        "alacritty",
        "kitty",
        "windowsterminal",
        "com.apple.terminal",
        "antigravity",
        "trae",
        "windsurf",
        "sublime",
    ];
    if coding_keys.iter().any(|k| hay.contains(k)) {
        return "coding";
    }

    "normal"
}

/// Parse `/usr/bin/lsappinfo info -only name,bundleid,pid <asn>` output.
pub fn parse_macos_lsappinfo(raw: &str) -> Option<(String, String, i32)> {
    let mut name = String::new();
    let mut bundle = String::new();
    let mut pid: i32 = 0;
    for line in raw.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim().trim_matches('"');
        let val = v.trim().trim_matches('"');
        match key {
            "LSDisplayName" => name = val.to_string(),
            "CFBundleIdentifier" => bundle = val.to_string(),
            "pid" => {
                if let Ok(p) = val.parse::<i32>() {
                    pid = p;
                }
            }
            _ => {}
        }
    }
    if name.is_empty() && bundle.is_empty() {
        None
    } else {
        Some((name, bundle, pid))
    }
}

#[cfg(target_os = "macos")]
fn macos_pid_is_fullscreen(target_pid: i32) -> bool {
    use std::ffi::c_void;

    if target_pid <= 0 {
        return false;
    }

    #[repr(C)]
    #[derive(Copy, Clone, Default)]
    struct CGPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Copy, Clone, Default)]
    struct CGSize {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Copy, Clone, Default)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayBounds(display: u32) -> CGRect;
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *const c_void;
        fn CGRectMakeWithDictionaryRepresentation(
            dict: *const c_void,
            rect: *mut CGRect,
        ) -> bool;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFArrayGetCount(the_array: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: isize) -> *const c_void;
        fn CFDictionaryGetValue(the_dict: *const c_void, key: *const c_void) -> *const c_void;
        fn CFNumberGetValue(number: *const c_void, the_type: isize, value_ptr: *mut c_void)
            -> bool;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            c_str: *const std::ffi::c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    const K_CG_WINDOW_LIST_OPT: u32 = (1 << 0) | (1 << 4); // OnScreenOnly | ExcludeDesktopElements
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    unsafe {
        let disp = CGDisplayBounds(CGMainDisplayID());
        if disp.size.width < 100.0 || disp.size.height < 100.0 {
            return false;
        }
        let arr = CGWindowListCopyWindowInfo(K_CG_WINDOW_LIST_OPT, 0);
        if arr.is_null() {
            return false;
        }

        let k_pid = CFStringCreateWithCString(
            std::ptr::null(),
            b"kCGWindowOwnerPID\0".as_ptr() as *const _,
            K_CF_STRING_ENCODING_UTF8,
        );
        let k_layer = CFStringCreateWithCString(
            std::ptr::null(),
            b"kCGWindowLayer\0".as_ptr() as *const _,
            K_CF_STRING_ENCODING_UTF8,
        );
        let k_bounds = CFStringCreateWithCString(
            std::ptr::null(),
            b"kCGWindowBounds\0".as_ptr() as *const _,
            K_CF_STRING_ENCODING_UTF8,
        );

        let mut full = false;
        let count = CFArrayGetCount(arr);
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(arr, i);
            if dict.is_null() {
                continue;
            }
            let pid_ref = CFDictionaryGetValue(dict, k_pid);
            let mut wpid: i32 = 0;
            if pid_ref.is_null()
                || !CFNumberGetValue(
                    pid_ref,
                    K_CF_NUMBER_SINT32_TYPE,
                    &mut wpid as *mut i32 as *mut c_void,
                )
                || wpid != target_pid
            {
                continue;
            }
            let layer_ref = CFDictionaryGetValue(dict, k_layer);
            let mut layer: i32 = -1;
            if layer_ref.is_null()
                || !CFNumberGetValue(
                    layer_ref,
                    K_CF_NUMBER_SINT32_TYPE,
                    &mut layer as *mut i32 as *mut c_void,
                )
                || layer != 0
            {
                continue;
            }
            let bounds_ref = CFDictionaryGetValue(dict, k_bounds);
            let mut rect = CGRect::default();
            if !bounds_ref.is_null() && CGRectMakeWithDictionaryRepresentation(bounds_ref, &mut rect)
            {
                if rect.size.width >= disp.size.width * 0.98
                    && rect.size.height >= disp.size.height * 0.98
                {
                    full = true;
                    break;
                }
            }
        }

        if !k_pid.is_null() {
            CFRelease(k_pid);
        }
        if !k_layer.is_null() {
            CFRelease(k_layer);
        }
        if !k_bounds.is_null() {
            CFRelease(k_bounds);
        }
        CFRelease(arr);
        full
    }
}

#[cfg(target_os = "macos")]
fn read_macos_foreground_app() -> Option<ForegroundAppState> {
    let front_out = std::process::Command::new("/usr/bin/lsappinfo")
        .arg("front")
        .output()
        .ok()?;
    if !front_out.status.success() {
        return None;
    }
    let asn = String::from_utf8_lossy(&front_out.stdout).trim().to_string();
    if asn.is_empty() {
        return None;
    }
    let info_out = std::process::Command::new("/usr/bin/lsappinfo")
        .args(["info", "-only", "name,bundleid,pid", &asn])
        .output()
        .ok()?;
    if !info_out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&info_out.stdout);
    let (app, bundle, pid) = parse_macos_lsappinfo(&raw)?;
    let low_b = bundle.to_lowercase();
    let ignore_fs = low_b == "com.apple.finder"
        || low_b == "com.apple.dock"
        || low_b == "com.apple.loginwindow";
    let is_fullscreen = if ignore_fs {
        false
    } else {
        macos_pid_is_fullscreen(pid)
    };
    let category = classify_foreground_app(&app, &bundle);
    Some(ForegroundAppState {
        app,
        bundle,
        category: category.into(),
        is_fullscreen,
        ts: now_secs(),
    })
}

#[cfg(target_os = "windows")]
fn read_windows_foreground_app() -> Option<ForegroundAppState> {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default, Copy, Clone)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    #[repr(C)]
    struct MONITORINFO {
        cb_size: u32,
        rc_monitor: RECT,
        rc_work: RECT,
        dw_flags: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(hwnd: *mut c_void, lpdw_process_id: *mut u32) -> u32;
        fn GetWindowRect(hwnd: *mut c_void, lp_rect: *mut RECT) -> i32;
        fn MonitorFromWindow(hwnd: *mut c_void, dw_flags: u32) -> *mut c_void;
        fn GetMonitorInfoW(h_monitor: *mut c_void, lpmi: *mut MONITORINFO) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32)
            -> *mut c_void;
        fn QueryFullProcessImageNameW(
            h_process: *mut c_void,
            dw_flags: u32,
            lp_exe_name: *mut u16,
            lpdw_size: *mut u32,
        ) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return None;
        }
        let hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if hproc.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(hproc, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(hproc);
        if ok == 0 || len == 0 {
            return None;
        }
        let full_path = String::from_utf16_lossy(&buf[..len as usize]);
        let exe_name = full_path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_string();
        let app = exe_name
            .strip_suffix(".exe")
            .or_else(|| exe_name.strip_suffix(".EXE"))
            .unwrap_or(&exe_name)
            .to_string();

        let low_exe = exe_name.to_lowercase();
        let is_shell = matches!(
            low_exe.as_str(),
            "explorer.exe" | "searchhost.exe" | "shellexperiencehost.exe" | "lockapp.exe"
        );
        let mut is_fullscreen = false;
        if !is_shell {
            let mut wr = RECT::default();
            if GetWindowRect(hwnd, &mut wr) != 0 {
                let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                if !hmon.is_null() {
                    let mut mi = MONITORINFO {
                        cb_size: std::mem::size_of::<MONITORINFO>() as u32,
                        rc_monitor: RECT::default(),
                        rc_work: RECT::default(),
                        dw_flags: 0,
                    };
                    if GetMonitorInfoW(hmon, &mut mi) != 0 {
                        let mw = (mi.rc_monitor.right - mi.rc_monitor.left).max(1);
                        let mh = (mi.rc_monitor.bottom - mi.rc_monitor.top).max(1);
                        let ww = wr.right - wr.left;
                        let wh = wr.bottom - wr.top;
                        if ww >= mw - 2 && wh >= mh - 2 {
                            is_fullscreen = true;
                        }
                    }
                }
            }
        }

        let category = classify_foreground_app(&app, &exe_name);
        Some(ForegroundAppState {
            app,
            bundle: exe_name,
            category: category.into(),
            is_fullscreen,
            ts: now_secs(),
        })
    }
}

/// Parse macOS `~/Library/DoNotDisturb/DB/Assertions.json` (and optional `ModeConfigurations.json`)
/// into `Some((mode, label))` when any Focus / Do Not Disturb assertion is active.
pub fn parse_macos_dnd_assertions(
    assertions_json: &str,
    configs_json: Option<&str>,
) -> Option<(String, String)> {
    let val: serde_json::Value = serde_json::from_str(assertions_json).ok()?;
    let records = val
        .get("data")
        .and_then(|d| d.as_array())
        .and_then(|arr| arr.first())
        .and_then(|obj| obj.get("storeAssertionRecords"))
        .and_then(|r| r.as_array())?;
    if records.is_empty() {
        return None;
    }

    let mode_id = records
        .iter()
        .find_map(|rec| {
            rec.get("assertionDetails")
                .and_then(|d| d.get("assertionDetailsModeIdentifier"))
                .and_then(|s| s.as_str())
        })
        .unwrap_or("com.apple.donotdisturb.mode.default");

    // Look up custom display name in ModeConfigurations.json if present
    let custom_name = configs_json
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .and_then(|cv| {
            cv.get("data")
                .and_then(|d| d.as_array())
                .and_then(|arr| arr.first())
                .and_then(|obj| obj.get("modeConfigurations"))
                .and_then(|mc| mc.get(mode_id))
                .and_then(|entry| entry.get("mode"))
                .and_then(|m| m.get("name"))
                .and_then(|n| n.as_str())
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty());

    let hay = format!(
        "{} {}",
        mode_id.to_lowercase(),
        custom_name.as_deref().unwrap_or("").to_lowercase()
    );
    if hay.contains("sleep") || hay.contains("睡眠") {
        return Some(("sleep".into(), "睡眠模式".into()));
    }
    if hay.contains("work") || hay.contains("工作") {
        return Some(("work".into(), custom_name.unwrap_or_else(|| "工作专注".into())));
    }
    if hay.contains("personal") || hay.contains("个人") {
        return Some(("personal".into(), custom_name.unwrap_or_else(|| "个人专注".into())));
    }
    let label = custom_name
        .map(|n| if n.eq_ignore_ascii_case("Do Not Disturb") { "勿扰模式".into() } else { n })
        .unwrap_or_else(|| "勿扰模式".into());
    Some(("dnd".into(), label))
}

#[cfg(target_os = "macos")]
fn read_macos_focus_mode() -> FocusModeState {
    let now = now_secs();
    let Some(home) = dirs::home_dir() else {
        return FocusModeState { active: false, mode: "off".into(), label: String::new(), ts: now };
    };
    let db_dir = home.join("Library/DoNotDisturb/DB");
    let assertions_path = db_dir.join("Assertions.json");
    let Ok(assertions_txt) = fs::read_to_string(&assertions_path) else {
        return FocusModeState { active: false, mode: "off".into(), label: String::new(), ts: now };
    };
    let configs_txt = fs::read_to_string(db_dir.join("ModeConfigurations.json")).ok();
    if let Some((mode, label)) = parse_macos_dnd_assertions(&assertions_txt, configs_txt.as_deref()) {
        FocusModeState { active: true, mode, label, ts: now }
    } else {
        FocusModeState { active: false, mode: "off".into(), label: String::new(), ts: now }
    }
}

#[cfg(target_os = "windows")]
fn read_windows_focus_mode() -> FocusModeState {
    use std::ffi::c_void;
    let now = now_secs();

    // 1. Query Windows 10/11 Focus Assist via ntdll!RtlQueryWnfStateData
    //    WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED = [0xA3BC1C75, 0x0D83063E]
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlQueryWnfStateData(
            change_stamp: *mut u32,
            state_name: *const [u32; 2],
            callback: *const c_void,
            callback_ctx: *const c_void,
            type_id: *const c_void,
        ) -> i32;
    }
    // Simpler & guaranteed-safe fallback: shell32!SHQueryUserNotificationState
    // QUNS_QUIET_TIME = 6, QUNS_PRESENTATION_MODE = 4
    #[link(name = "shell32")]
    extern "system" {
        fn SHQueryUserNotificationState(pquns: *mut u32) -> i32;
    }
    let _ = RtlQueryWnfStateData as usize;
    let mut quns: u32 = 0;
    let hr = unsafe { SHQueryUserNotificationState(&mut quns) };
    if hr == 0 {
        if quns == 6 {
            return FocusModeState {
                active: true,
                mode: "dnd".into(),
                label: "勿扰模式".into(),
                ts: now,
            };
        }
        if quns == 4 {
            return FocusModeState {
                active: true,
                mode: "work".into(),
                label: "演示勿扰".into(),
                ts: now,
            };
        }
    }
    FocusModeState {
        active: false,
        mode: "off".into(),
        label: String::new(),
        ts: now,
    }
}

#[cfg(target_os = "macos")]
fn ensure_nowplaying_helper_running() {
    use std::sync::atomic::AtomicU64;
    static LAST_SPAWN_MS: AtomicU64 = AtomicU64::new(0);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let prev = LAST_SPAWN_MS.load(Ordering::Relaxed);
    if prev > 0 && now_ms.saturating_sub(prev) < 15_000 {
        return;
    }

    let need_spawn = match fs::read_to_string(now_playing_json_path())
        .ok()
        .and_then(|s| serde_json::from_str::<RawNowPlaying>(&s).ok())
    {
        Some(raw) => (now_secs() - raw.updated_at).abs() > 10.0,
        None => true,
    };
    if !need_spawn {
        return;
    }
    LAST_SPAWN_MS.store(now_ms, Ordering::Relaxed);
    let _ = std::process::Command::new("/usr/bin/pkill")
        .args(["-f", "xiaoju_nowplaying_watch.swift"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    // macOS 15.4+ restricts MediaRemote to Apple-signed binaries, so run via /usr/bin/swift
    // (interpreted swift-frontend retains Apple signature) instead of an ad-hoc swiftc binary.
    let tmp_script = PathBuf::from("/tmp/xiaoju_nowplaying_watch.swift");
    if fs::write(&tmp_script, NOWPLAYING_SWIFT_SRC).is_ok() {
        if let Ok(child) = std::process::Command::new("/usr/bin/swift")
            .arg(&tmp_script)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            crate::lifecycle::register_child_pid(child.id());
            NOWPLAYING_SPAWNED.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(target_os = "macos")]
fn spawn_macos_swift_helper(bin_name: &str, swift_src: &str) -> bool {
    // 1. Prefer precompiled binary bundled in App Resources/helpers or sibling dir
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidates = [
                dir.join(bin_name),
                dir.join("..").join("Resources").join("helpers").join(bin_name),
            ];
            for cand in candidates {
                if cand.is_file() {
                    if let Ok(child) = std::process::Command::new(&cand)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                    {
                        crate::lifecycle::register_child_pid(child.id());
                        return true;
                    }
                }
            }
        }
    }

    // 2. Compile once with swiftc into user cache so runtime uses native binary
    let cache_dir = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("xiaoju-desk");
    let _ = fs::create_dir_all(&cache_dir);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(swift_src, &mut hasher);
    let sig = format!("{:x}", std::hash::Hasher::finish(&hasher));
    let bin_path = cache_dir.join(format!("{}-{}", bin_name, &sig[..sig.len().min(8)]));
    let script_path = cache_dir.join(format!("{}.swift", bin_name));

    if !bin_path.is_file() && fs::write(&script_path, swift_src).is_ok() {
        let _ = std::process::Command::new("/usr/bin/swiftc")
            .args(["-O", "-o"])
            .arg(&bin_path)
            .arg(&script_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }

    if bin_path.is_file() {
        if let Ok(child) = std::process::Command::new(&bin_path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            crate::lifecycle::register_child_pid(child.id());
            return true;
        }
    }

    // 3. Fallback to /usr/bin/swift interpreter with tracked PID
    let tmp_script = PathBuf::from(format!("/tmp/{}.swift", bin_name.replace('-', "_")));
    if fs::write(&tmp_script, swift_src).is_ok() {
        if let Ok(child) = std::process::Command::new("/usr/bin/swift")
            .arg(&tmp_script)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            crate::lifecycle::register_child_pid(child.id());
            return true;
        }
    }
    false
}

#[cfg(target_os = "macos")]
fn ensure_sysbeat_helper_running() {
    if SYSBEAT_SPAWNED.load(Ordering::Relaxed) {
        return;
    }
    let need_spawn = match fs::read_to_string(live_beat_json_path())
        .ok()
        .and_then(|s| serde_json::from_str::<LiveBeat>(&s).ok())
    {
        Some(b) => b.ts <= 0.0 || (now_secs() - b.ts).abs() > 8.0,
        None => true,
    };
    if !need_spawn {
        return;
    }
    if spawn_macos_swift_helper("xiaoju-sysbeat-watch", SYSBEAT_SWIFT_SRC) {
        SYSBEAT_SPAWNED.store(true, Ordering::Relaxed);
    }
}

#[cfg(target_os = "windows")]
fn spawn_windows_ps1_helper(filename: &str, src: &str) -> bool {
    let script_path = std::env::temp_dir().join(filename);
    if fs::write(&script_path, src).is_err() {
        return false;
    }
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
        &script_path.to_string_lossy(),
    ])
    .creation_flags(0x08000000)
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
    if let Ok(child) = cmd.spawn() {
        crate::lifecycle::register_child_pid(child.id());
        return true;
    }
    false
}

#[cfg(target_os = "windows")]
fn ensure_nowplaying_helper_running() {
    if NOWPLAYING_SPAWNED.load(Ordering::Relaxed) {
        return;
    }
    if spawn_windows_ps1_helper("xiaoju_nowplaying_watch.ps1", NOWPLAYING_PS1_SRC) {
        NOWPLAYING_SPAWNED.store(true, Ordering::Relaxed);
    }
}

#[cfg(target_os = "windows")]
fn ensure_sysbeat_helper_running() {
    if SYSBEAT_SPAWNED.load(Ordering::Relaxed) {
        return;
    }
    if spawn_windows_ps1_helper("xiaoju_sysbeat_watch.ps1", SYSBEAT_PS1_SRC) {
        SYSBEAT_SPAWNED.store(true, Ordering::Relaxed);
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn ensure_nowplaying_helper_running() {}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn ensure_sysbeat_helper_running() {}

pub fn spawn_media_watchers(state: AppState) {
    ensure_nowplaying_helper_running();
    ensure_sysbeat_helper_running();

    // 1. Metadata & cover sync (500ms) + async online synced lyrics lookup & local cache
    let st_meta = state.clone();
    tokio::spawn(async move {
        let mut last_art_hash = String::new();
        let mut last_art_dims: Option<(u32, u32)> = None;
        let mut last_track_key = String::new();
        let lyric_slot: Arc<Mutex<(String, Vec<(f64, String)>)>> =
            Arc::new(Mutex::new((String::new(), Vec::new())));
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        let mut watchdog_ticks: u32 = 0;

        loop {
            interval.tick().await;
            watchdog_ticks = watchdog_ticks.wrapping_add(1);
            if watchdog_ticks % 10 == 0 {
                ensure_nowplaying_helper_running();
            }
            let now = now_secs();

            if let Ok(raw_txt) = fs::read_to_string(now_playing_json_path()) {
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

                    let mut has_cover = !raw.art_hash.is_empty();
                    if has_cover && raw.art_hash != last_art_hash {
                        if let Ok(bytes) = fs::read(now_playing_art_path()) {
                            if !bytes.is_empty() {
                                last_art_dims = parse_image_dimensions(&bytes);
                                st_meta.set_music_cover(bytes);
                                last_art_hash = raw.art_hash.clone();
                            } else {
                                has_cover = false;
                                last_art_dims = None;
                            }
                        } else {
                            has_cover = false;
                            last_art_dims = None;
                        }
                    } else if !has_cover {
                        last_art_dims = None;
                    }

                    let (media_kind, video_platform) = if has_track {
                        classify_media(&raw, last_art_dims)
                    } else {
                        ("none", "")
                    };

                    let track_key = format!("{}|{}|{}", media_kind, raw.artist, raw.title);
                    if track_key != last_track_key {
                        last_track_key = track_key.clone();
                        if media_kind == "music" {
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
                        } else if let Ok(mut guard) = lyric_slot.lock() {
                            *guard = (track_key.clone(), Vec::new());
                        }
                    }

                    let cached_lyrics = if media_kind == "music" {
                        lyric_slot
                            .lock()
                            .ok()
                            .filter(|g| g.0 == last_track_key)
                            .map(|g| g.1.clone())
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };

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
                        media_kind: media_kind.into(),
                        video_platform: video_platform.into(),
                    });
                }
            }
        }
    });

    // 2. High-frequency FFT beat sync (30fps push into broadcast channel)
    let st_vol = state.clone();
    tokio::spawn(async move {
        let mut last_vol: Option<(u8, bool)> = None;
        let mut interval = tokio::time::interval(Duration::from_millis(1200));
        loop {
            interval.tick().await;
            if let Ok(Some((vol, muted))) = tokio::task::spawn_blocking(read_system_volume).await {
                let changed = match last_vol {
                    Some((pv, pm)) => pv != vol || pm != muted,
                    None => false,
                };
                if last_vol.is_none() || changed {
                    last_vol = Some((vol, muted));
                    st_vol.set_system_volume(
                        SystemVolumeState {
                            volume: vol,
                            muted,
                            ts: now_secs(),
                        },
                        changed,
                    );
                }
            }
        }
    });

    let st_dict = state.clone();
    let st_fg = state.clone();
    let st_focus = state.clone();
    tokio::spawn(async move {
        let mut last_beat_ts: f64 = 0.0;
        let mut interval = tokio::time::interval(Duration::from_millis(33));
        loop {
            interval.tick().await;
            let now = now_secs();
            if let Ok(beat_txt) = fs::read_to_string(live_beat_json_path()) {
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

    // 3. Unified External Mic & Camera Awareness Watcher (macOS + Windows)
    // Detects meetings (ON AIR DND) & universal voice input (Fn / WeType / Wispr / Typeless / Superwhisper / etc.),
    // broadcasts SSE `mic_activity`, suppresses wake-word, and auto-pauses/resumes music.
    #[cfg(target_os = "macos")]
    tokio::spawn(async move {
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGEventSourceFlagsState(source_state_id: i32) -> u64;
        }
        const MASK_SECONDARY_FN: u64 = 0x0080_0000;
        let mut paused_by_mode: Option<&'static str> = None;
        let mut quiet_ticks: u32 = 0;
        let mut last_state_key = (String::from("idle"), String::new(), false, false);
        let mut interval = tokio::time::interval(Duration::from_millis(100));

        loop {
            interval.tick().await;
            let now = now_secs();
            let flags0 = unsafe { CGEventSourceFlagsState(0) };
            let flags1 = unsafe { CGEventSourceFlagsState(1) };
            let fn_held = ((flags0 | flags1) & MASK_SECONDARY_FN) != 0;
            let wt_file_fresh = fs::metadata("/tmp/wetype_voice")
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|e| e.as_secs_f64() < 10.0)
                .unwrap_or(false);
            let wt_voice = macos_wetype_voice_active()
                || (wt_file_fresh
                    && fs::read_to_string("/tmp/wetype_voice")
                        .map(|s| s.trim() == "1")
                        .unwrap_or(false));

            let (mode, app, mic_in_use) = if let Some((m, a)) = macos_active_input_process() {
                (m, a, true)
            } else if wt_voice {
                ("dictation", "微信输入法", true)
            } else if fn_held {
                ("dictation", "语音输入", true)
            } else {
                ("idle", "", false)
            };

            let key = (mode.to_string(), app.to_string(), mic_in_use, false);
            if key != last_state_key {
                last_state_key = key;
                st_dict.set_mic_activity(
                    MicActivityState {
                        mode: mode.into(),
                        app: app.into(),
                        mic_in_use,
                        camera_in_use: false,
                        ts: now,
                    },
                    true,
                );
            }

            if mode != "idle" {
                quiet_ticks = 0;
                if paused_by_mode.is_none() {
                    let ms = st_dict.get_music_state();
                    if ms.state == "playing" && ms.media_kind != "none" {
                        if send_media_command("pause") {
                            paused_by_mode = Some(if mode == "meeting" { "meeting" } else { "dictation" });
                        }
                    }
                }
            } else if let Some(prev_mode) = paused_by_mode {
                if prev_mode == "dictation" {
                    quiet_ticks += 1;
                    // Wait ~1.2s after dictation ends before resuming music
                    if quiet_ticks >= 12 {
                        let _ = send_media_command("play");
                        paused_by_mode = None;
                        quiet_ticks = 0;
                    }
                } else {
                    // Do not abruptly blast music when a meeting ends
                    paused_by_mode = None;
                    quiet_ticks = 0;
                }
            }
        }
    });

    #[cfg(target_os = "windows")]
    tokio::spawn(async move {
        let mut paused_by_mode: Option<String> = None;
        let mut last_state_key = (String::from("idle"), String::new(), false, false);
        let mut interval = tokio::time::interval(Duration::from_millis(1200));
        loop {
            interval.tick().await;
            if let Ok(Some(ma)) = tokio::task::spawn_blocking(read_windows_mic_camera_activity).await {
                let key = (ma.mode.clone(), ma.app.clone(), ma.mic_in_use, ma.camera_in_use);
                if key != last_state_key {
                    last_state_key = key;
                    st_dict.set_mic_activity(ma.clone(), true);
                }
                if ma.mode != "idle" {
                    if paused_by_mode.is_none() {
                        let ms = st_dict.get_music_state();
                        if ms.state == "playing" && ms.media_kind != "none" {
                            if send_media_command("pause") {
                                paused_by_mode = Some(ma.mode.clone());
                            }
                        }
                    }
                } else if let Some(prev_mode) = paused_by_mode.take() {
                    if prev_mode == "dictation" {
                        let _ = send_media_command("play");
                    }
                }
            }
        }
    });

    // 4. Foreground App & Fullscreen Awareness Watcher (macOS + Windows, zero Screen Recording permission)
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    tokio::spawn(async move {
        let mut debouncer = ForegroundDebouncer::new(3.5);
        let mut interval = tokio::time::interval(Duration::from_millis(1200));
        loop {
            interval.tick().await;
            #[cfg(target_os = "macos")]
            let res = tokio::task::spawn_blocking(read_macos_foreground_app).await;
            #[cfg(target_os = "windows")]
            let res = tokio::task::spawn_blocking(read_windows_foreground_app).await;

            if let Ok(Some(fa)) = res {
                let now = crate::state::now_secs();
                if let Some((emit_fa, is_update)) = debouncer.feed(fa, now) {
                    st_fg.set_foreground_app(emit_fa, is_update);
                }
            }
        }
    });

    // 5. System Focus / Do Not Disturb Watcher (macOS + Windows, zero extra permissions)
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    tokio::spawn(async move {
        let mut last_key = (false, String::from("off"), String::new());
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            #[cfg(target_os = "macos")]
            let res = tokio::task::spawn_blocking(read_macos_focus_mode).await;
            #[cfg(target_os = "windows")]
            let res = tokio::task::spawn_blocking(read_windows_focus_mode).await;

            if let Ok(fm) = res {
                let key = (fm.active, fm.mode.clone(), fm.label.clone());
                if key != last_key {
                    last_key = key;
                    st_focus.set_focus_mode(fm, true);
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

    #[test]
    fn test_classify_music_vs_video_and_platform() {
        let spotify = RawNowPlaying {
            client_bundle: "com.spotify.client".into(),
            title: "晴天".into(),
            ..Default::default()
        };
        assert_eq!(classify_media(&spotify, Some((640, 640))), ("music", ""));

        let bili_browser = RawNowPlaying {
            client_name: "Google Chrome".into(),
            title: "用废旧手机做桌面AI助手 - 哔哩哔哩".into(),
            ..Default::default()
        };
        assert_eq!(classify_media(&bili_browser, Some((1280, 720))), ("video", "bilibili"));

        let yt_music = RawNowPlaying {
            client_name: "Google Chrome".into(),
            album: "YouTube Music".into(),
            title: "稻香".into(),
            ..Default::default()
        };
        assert_eq!(classify_media(&yt_music, Some((544, 544))), ("music", ""));

        let iina = RawNowPlaying {
            client_name: "IINA".into(),
            title: "Interstellar.2014.mkv".into(),
            ..Default::default()
        };
        assert_eq!(classify_media(&iina, None), ("video", "cinema"));

        let chrome_16_9 = RawNowPlaying {
            client_name: "Google Chrome".into(),
            title: "Random Tech Talk".into(),
            ..Default::default()
        };
        assert_eq!(classify_media(&chrome_16_9, Some((1280, 720))), ("video", "video"));
        assert_eq!(classify_media(&chrome_16_9, Some((600, 600))), ("music", ""));
    }

    #[test]
    fn test_parse_png_dimensions() {
        let mut png = vec![0u8; 24];
        png[0..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png[16..20].copy_from_slice(&1280u32.to_be_bytes());
        png[20..24].copy_from_slice(&720u32.to_be_bytes());
        assert_eq!(parse_image_dimensions(&png), Some((1280, 720)));
    }

    #[test]
    fn test_parse_macos_volume_settings() {
        let s = "output volume:62, input volume:100, alert volume:100, output muted:false";
        assert_eq!(parse_macos_volume_settings(s), Some((62, false)));
        let s2 = "output volume:0, input volume:50, alert volume:50, output muted:true";
        assert_eq!(parse_macos_volume_settings(s2), Some((0, true)));
    }

    #[test]
    fn test_classify_mic_app() {
        assert_eq!(classify_mic_app("xiaoju-desk-app"), None);
        assert_eq!(classify_mic_app("C:\\Program Files\\XiaoJuDesk\\xiaoju-desk-app.exe"), None);
        assert_eq!(classify_mic_app("TencentMeeting"), Some(("meeting", "腾讯会议")));
        assert_eq!(classify_mic_app("CptHost"), Some(("meeting", "Zoom")));
        assert_eq!(classify_mic_app("Feishu"), Some(("meeting", "飞书会议")));
        assert_eq!(classify_mic_app("Discord"), Some(("meeting", "Discord")));
        assert_eq!(classify_mic_app("Wispr Flow"), Some(("dictation", "Wispr Flow")));
        assert_eq!(classify_mic_app("Typeless"), Some(("dictation", "Typeless")));
        assert_eq!(classify_mic_app("Superwhisper"), Some(("dictation", "Superwhisper")));
        assert_eq!(classify_mic_app("CapsWriter-Client.exe"), Some(("dictation", "CapsWriter")));
        assert_eq!(classify_mic_app("DictationIM"), Some(("dictation", "系统听写")));
        assert_eq!(classify_mic_app("SomeCustomVoiceApp"), Some(("dictation", "语音输入")));
        assert_eq!(classify_mic_app("com.apple.replayd"), None);
        assert_eq!(classify_mic_app("com.tencent.inputmethod.wetype"), Some(("dictation", "微信输入法")));
    }

    #[test]
    fn test_classify_foreground_app_and_lsappinfo() {
        assert_eq!(classify_foreground_app("Cursor", "com.todesktop.230313mzl4w4u92"), "coding");
        assert_eq!(classify_foreground_app("Ghostty", "com.mitchellh.ghostty"), "coding");
        assert_eq!(classify_foreground_app("Obsidian", "md.obsidian"), "reading");
        assert_eq!(classify_foreground_app("微信读书", ""), "reading");
        assert_eq!(classify_foreground_app("Figma", "com.figma.Desktop"), "creative");
        assert_eq!(classify_foreground_app("剪映专业版", "com.lemon.lvpro"), "creative");
        assert_eq!(classify_foreground_app("b1-Win64-Shipping", "b1-Win64-Shipping.exe"), "gaming");
        assert_eq!(classify_foreground_app("Google Chrome", "com.google.Chrome"), "normal");

        let sample = "\"LSDisplayName\"=\"Obsidian\"\n\"CFBundleIdentifier\"=\"md.obsidian\"\n\"pid\"=1234\n";
        assert_eq!(
            parse_macos_lsappinfo(sample),
            Some(("Obsidian".into(), "md.obsidian".into(), 1234))
        );
    }

    #[test]
    fn test_parse_macos_dnd_assertions() {
        let empty = r#"{"data":[{"storeAssertionRecords":[]}]}"#;
        assert_eq!(parse_macos_dnd_assertions(empty, None), None);

        let dnd = r#"{"data":[{"storeAssertionRecords":[{"assertionDetails":{"assertionDetailsModeIdentifier":"com.apple.donotdisturb.mode.default"}}]}]}"#;
        assert_eq!(
            parse_macos_dnd_assertions(dnd, None),
            Some(("dnd".into(), "勿扰模式".into()))
        );

        let sleep = r#"{"data":[{"storeAssertionRecords":[{"assertionDetails":{"assertionDetailsModeIdentifier":"com.apple.sleep.sleep-mode"}}]}]}"#;
        assert_eq!(
            parse_macos_dnd_assertions(sleep, None),
            Some(("sleep".into(), "睡眠模式".into()))
        );

        let custom_assert = r#"{"data":[{"storeAssertionRecords":[{"assertionDetails":{"assertionDetailsModeIdentifier":"custom-work-id"}}]}]}"#;
        let custom_cfg = r#"{"data":[{"modeConfigurations":{"custom-work-id":{"mode":{"name":"深度工作"}}}}]}"#;
        assert_eq!(
            parse_macos_dnd_assertions(custom_assert, Some(custom_cfg)),
            Some(("work".into(), "深度工作".into()))
        );
    }

    #[test]
    fn test_foreground_debouncer_ignores_brief_switch_and_commits_after_cooldown() {
        let mut d = ForegroundDebouncer::new(3.5);
        let mk = |app: &str, cat: &str, fs: bool| xiaoju_core::ForegroundAppState {
            app: app.into(),
            bundle: format!("com.test.{}", app.to_lowercase()),
            category: cat.into(),
            is_fullscreen: fs,
            ts: 0.0,
        };

        // Initial observation emits immediately
        let first = d.feed(mk("Cursor", "coding", false), 10.0);
        assert!(first.is_some());
        assert!(!first.unwrap().1);

        // Brief 2s switch to WeChat (normal) should NOT emit
        assert!(d.feed(mk("WeChat", "normal", false), 11.2).is_none());
        assert!(d.feed(mk("WeChat", "normal", false), 12.4).is_none());

        // Switching back to Cursor cancels pending switch cleanly
        assert!(d.feed(mk("Cursor", "coding", false), 13.0).is_none());

        // Sustained switch to reading for >= 3.5s commits
        assert!(d.feed(mk("Notion", "reading", false), 20.0).is_none());
        assert!(d.feed(mk("Notion", "reading", false), 22.0).is_none());
        let committed = d.feed(mk("Notion", "reading", false), 23.6);
        assert!(committed.is_some());
        let (fa, is_upd) = committed.unwrap();
        assert_eq!(fa.category, "reading");
        assert!(is_upd);

        // Fullscreen change emits immediately without waiting for cooldown
        let fs_change = d.feed(mk("Notion", "reading", true), 24.0);
        assert!(fs_change.is_some());
        assert!(fs_change.unwrap().0.is_fullscreen);
    }
}

struct ForegroundDebouncer {
    debounce_secs: f64,
    committed: Option<xiaoju_core::ForegroundAppState>,
    pending_cat: Option<(String, f64)>,
}

impl ForegroundDebouncer {
    fn new(debounce_secs: f64) -> Self {
        Self {
            debounce_secs,
            committed: None,
            pending_cat: None,
        }
    }

    fn feed(
        &mut self,
        fa: xiaoju_core::ForegroundAppState,
        now: f64,
    ) -> Option<(xiaoju_core::ForegroundAppState, bool)> {
        let Some(cur) = self.committed.as_ref() else {
            self.committed = Some(fa.clone());
            return Some((fa, false));
        };

        // Fullscreen transition takes effect immediately so dim/un-dim never lags
        if fa.is_fullscreen != cur.is_fullscreen {
            self.pending_cat = None;
            self.committed = Some(fa.clone());
            return Some((fa, true));
        }

        // Same category: cancel any pending switch; update immediately if app/bundle changed
        if fa.category == cur.category {
            self.pending_cat = None;
            if fa.app != cur.app || fa.bundle != cur.bundle {
                self.committed = Some(fa.clone());
                return Some((fa, true));
            }
            return None;
        }

        // Different category: require stability for debounce_secs before switching OLED props
        match &self.pending_cat {
            Some((cat, since)) if *cat == fa.category => {
                if (now - *since) >= self.debounce_secs {
                    self.pending_cat = None;
                    self.committed = Some(fa.clone());
                    return Some((fa, true));
                }
                None
            }
            _ => {
                self.pending_cat = Some((fa.category.clone(), now));
                None
            }
        }
    }
}
