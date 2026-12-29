use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xiaoju_core::{
    FocusModeState, ForegroundAppState, LiveBeat, MicActivityState, MusicState, SystemVolumeState,
};

use crate::state::{now_secs, AppState};

#[cfg(not(target_os = "windows"))]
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

#[cfg(not(target_os = "windows"))]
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

#[cfg(target_os = "macos")]
static NOWPLAYING_SPAWNED: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "macos")]
static SYSBEAT_SPAWNED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Default, Clone, Deserialize)]
pub(crate) struct RawNowPlaying {
    #[serde(default)]
    pub(crate) is_playing: bool,
    #[serde(default)]
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) artist: String,
    #[serde(default)]
    pub(crate) album: String,
    #[serde(default)]
    pub(crate) duration: f64,
    #[serde(default)]
    pub(crate) elapsed: f64,
    #[serde(default)]
    pub(crate) rate: f64,
    #[serde(default)]
    pub(crate) ts: f64,
    #[serde(default)]
    pub(crate) art_hash: String,
    #[serde(default)]
    pub(crate) client_bundle: String,
    #[serde(default)]
    pub(crate) client_name: String,
    #[serde(default)]
    pub(crate) media_type: String,
    #[serde(default)]
    pub(crate) window_title: String,
    #[serde(default)]
    pub(crate) updated_at: f64,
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

pub(crate) fn is_browser_client(client_bundle: &str, client_name: &str) -> bool {
    let client = format!(
        "{} {}",
        client_bundle.to_lowercase(),
        client_name.to_lowercase()
    );
    [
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
    .any(|k| client.contains(k))
}

pub(crate) fn browser_owner_matches_client(
    owner: &str,
    client_bundle: &str,
    client_name: &str,
) -> bool {
    let o = owner.trim().to_lowercase();
    if o.is_empty() {
        return false;
    }
    let client = format!(
        "{} {}",
        client_bundle.to_lowercase(),
        client_name.to_lowercase()
    );
    let families: &[&[&str]] = &[
        &["chrome", "chromium"],
        &["safari", "webkit"],
        &["edge", "msedge"],
        &["firefox"],
        &["arc"],
        &["brave"],
        &["opera"],
        &["vivaldi"],
    ];
    for fam in families {
        let client_in_fam = fam.iter().any(|k| client.contains(k));
        let owner_in_fam = fam.iter().any(|k| o.contains(k));
        if client_in_fam && owner_in_fam {
            return true;
        }
    }
    let cn = client_name.trim().to_lowercase();
    !cn.is_empty() && (o.contains(&cn) || cn.contains(&o))
}

/// Choose the most accurate browser window title for the currently playing media.
/// Priority:
/// 1. Window title containing the media title prefix AND a recognized platform hint.
/// 2. Window title containing the media title prefix.
/// 3. If no window matches the media title, fall back ONLY when there is a single
///    unambiguous video platform across the browser's open windows.
pub(crate) fn pick_best_browser_window_title(candidates: &[String], media_title: &str) -> String {
    let non_empty: Vec<&str> = candidates
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if non_empty.is_empty() {
        return String::new();
    }

    let needle: String = media_title
        .trim()
        .to_lowercase()
        .chars()
        .take(24)
        .collect();
    let has_needle = needle.chars().count() >= 3;

    if has_needle {
        if let Some(best) = non_empty.iter().find(|t| {
            let low = t.to_lowercase();
            low.contains(&needle) && detect_video_platform_from_text(&low).is_some()
        }) {
            return (*best).to_string();
        }
        if let Some(best) = non_empty
            .iter()
            .find(|t| t.to_lowercase().contains(&needle))
        {
            return (*best).to_string();
        }
    }

    let mut matched_plat: Option<(&str, &str)> = None;
    for t in &non_empty {
        let low = t.to_lowercase();
        if let Some(plat) = detect_video_platform_from_text(&low) {
            match matched_plat {
                None => matched_plat = Some((plat, *t)),
                Some((prev_plat, _)) if prev_plat == plat => {}
                Some(_) => return String::new(),
            }
        }
    }
    matched_plat.map(|(_, t)| t.to_string()).unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn macos_browser_window_title(client_bundle: &str, client_name: &str, media_title: &str) -> String {
    use std::ffi::{c_char, c_void, CStr};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *const c_void;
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

    // kCGWindowListExcludeDesktopElements (1 << 4) covers both on-screen and background/other-Space windows.
    const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP: u32 = 1 << 4;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    let mut candidates: Vec<String> = Vec::new();
    unsafe {
        let arr = CGWindowListCopyWindowInfo(K_CG_WINDOW_LIST_EXCLUDE_DESKTOP, 0);
        if arr.is_null() {
            return String::new();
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

        let count = CFArrayGetCount(arr);
        let mut owner_buf = [0i8; 256];
        let mut name_buf = [0i8; 1024];
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(arr, i);
            if dict.is_null() {
                continue;
            }
            let owner_ref = CFDictionaryGetValue(dict, k_owner);
            if owner_ref.is_null()
                || !CFStringGetCString(
                    owner_ref,
                    owner_buf.as_mut_ptr() as *mut c_char,
                    owner_buf.len() as isize,
                    K_CF_STRING_ENCODING_UTF8,
                )
            {
                continue;
            }
            let owner = CStr::from_ptr(owner_buf.as_ptr() as *const c_char).to_string_lossy();
            if !browser_owner_matches_client(&owner, client_bundle, client_name) {
                continue;
            }
            let name_ref = CFDictionaryGetValue(dict, k_name);
            if name_ref.is_null()
                || !CFStringGetCString(
                    name_ref,
                    name_buf.as_mut_ptr() as *mut c_char,
                    name_buf.len() as isize,
                    K_CF_STRING_ENCODING_UTF8,
                )
            {
                continue;
            }
            let wname = CStr::from_ptr(name_buf.as_ptr() as *const c_char)
                .to_string_lossy()
                .trim()
                .to_string();
            if !wname.is_empty() {
                candidates.push(wname);
            }
        }

        if !k_owner.is_null() {
            CFRelease(k_owner);
        }
        if !k_name.is_null() {
            CFRelease(k_name);
        }
        CFRelease(arr);
    }

    pick_best_browser_window_title(&candidates, media_title)
}

#[cfg(not(target_os = "macos"))]
fn macos_browser_window_title(_client_bundle: &str, _client_name: &str, _media_title: &str) -> String {
    String::new()
}

fn resolve_media_classification(
    raw: &RawNowPlaying,
    art_dims: Option<(u32, u32)>,
    cached: &mut Option<(String, &'static str, &'static str)>,
) -> (&'static str, &'static str) {
    let (mut kind, mut plat) = classify_media(raw, art_dims);
    let identity = format!("{}|{}|{}", raw.client_name, raw.artist, raw.title);

    if let Some((prev_id, prev_kind, prev_plat)) = cached.as_ref() {
        if *prev_id == identity
            && kind == "video"
            && (plat.is_empty() || plat == "video")
            && *prev_kind == "video"
            && !prev_plat.is_empty()
            && *prev_plat != "video"
        {
            kind = *prev_kind;
            plat = *prev_plat;
        }
    }

    if kind == "video" && !plat.is_empty() && plat != "video" {
        *cached = Some((identity, kind, plat));
    } else if cached.as_ref().map(|(id, _, _)| id != &identity).unwrap_or(false) {
        *cached = None;
    }

    (kind, plat)
}

/// Parse a Windows desktop player window title + exe basename into
/// `(client_name, media_type, title, artist)`.
/// Returns `None` if the exe is not a known fallback player or the window is idle/auxiliary.
#[allow(dead_code)]
pub(crate) fn parse_win_desktop_media_window(
    exe_lower: &str,
    raw_title: &str,
) -> Option<(&'static str, &'static str, String, String)> {
    let trimmed = raw_title.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    if matches!(
        lower.as_str(),
        "msctfime ui"
            | "default ime"
            | "desktoplyrics"
            | "桌面歌词"
            | "mini"
            | "playlist"
            | "播放列表"
            | "settings"
            | "设置"
            | "preferences"
            | "首选项"
    ) {
        return None;
    }

    // 1. Desktop music players (require "title - artist" / "artist - title" format)
    let music_spec = match exe_lower {
        "cloudmusic.exe" => Some(("网易云音乐", false)),
        "qqmusic.exe" => Some(("QQ音乐", false)),
        "kugou.exe" => Some(("酷狗音乐", false)),
        "kwmusic.exe" => Some(("酷我音乐", false)),
        "sodamusic.exe" => Some(("汽水音乐", false)),
        "spotify.exe" => Some(("Spotify", true)),
        _ => None,
    };
    if let Some((client_name, artist_first)) = music_spec {
        if matches!(
            lower.as_str(),
            "网易云音乐" | "qq音乐" | "酷狗音乐" | "酷我音乐" | "汽水音乐"
                | "spotify" | "spotify free" | "spotify premium"
        ) {
            return None;
        }
        let cleaned = trimmed
            .trim_end_matches(" - 网易云音乐")
            .trim_end_matches(" - QQ音乐")
            .trim_end_matches(" - 酷狗音乐")
            .trim_end_matches(" - 酷我音乐")
            .trim_end_matches(" - 汽水音乐")
            .trim();
        let (title, artist) = if let Some((left, right)) = cleaned.split_once(" - ") {
            if artist_first {
                (right.trim().to_string(), left.trim().to_string())
            } else {
                (left.trim().to_string(), right.trim().to_string())
            }
        } else if let Some((left, right)) = cleaned.split_once(" – ") {
            if artist_first {
                (right.trim().to_string(), left.trim().to_string())
            } else {
                (left.trim().to_string(), right.trim().to_string())
            }
        } else {
            return None;
        };
        if !title.is_empty() {
            return Some((client_name, "music", title, artist));
        }
        return None;
    }

    // 2. Desktop video / cinema players (PotPlayer, VLC, mpv, MPC-HC/BE, domestic video apps, etc.)
    let video_spec: Option<(&'static str, &[&str], &[&str])> = match exe_lower {
        "potplayermini64.exe"
        | "potplayermini.exe"
        | "potplayer64.exe"
        | "potplayer.exe" => Some((
            "PotPlayer",
            &[" - potplayer", " - potplayer64", " - potplayermini", " - potplayermini64"],
            &["potplayer", "potplayer64", "potplayermini", "potplayermini64", "daum potplayer"],
        )),
        "vlc.exe" => Some((
            "VLC",
            &[" - vlc media player", " - vlc 媒体播放器", " - vlc"],
            &["vlc media player", "vlc 媒体播放器", "vlc"],
        )),
        "mpv.exe" | "mpvnet.exe" => Some((
            "mpv",
            &[" - mpv", " - mpv.net"],
            &["mpv", "mpv.net", "no file - mpv"],
        )),
        "mpc-hc64.exe" | "mpc-hc.exe" => Some((
            "MPC-HC",
            &[" - mpc-hc", " - media player classic home cinema"],
            &["mpc-hc", "media player classic home cinema", "media player classic"],
        )),
        "mpc-be64.exe" | "mpc-be.exe" => Some((
            "MPC-BE",
            &[" - mpc-be", " - media player classic - be"],
            &["mpc-be", "media player classic - be", "media player classic"],
        )),
        "kmplayer.exe" | "kmplayer64.exe" => Some((
            "KMPlayer",
            &[" - kmplayer", " - kmplayer 64x"],
            &["kmplayer", "kmplayer 64x"],
        )),
        "stellarplayer.exe" => Some((
            "恒星播放器",
            &[" - 恒星播放器", " - stellarplayer"],
            &["恒星播放器", "stellarplayer"],
        )),
        "qqplayer.exe" => Some((
            "QQ影音",
            &[" - qq影音", " - qqplayer"],
            &["qq影音", "qqplayer"],
        )),
        "xmp.exe" => Some((
            "迅雷影音",
            &[" - 迅雷影音"],
            &["迅雷影音"],
        )),
        "stormplayer.exe" => Some((
            "暴风影音",
            &[" - 暴风影音"],
            &["暴风影音"],
        )),
        "kodi.exe" => Some(("Kodi", &[" - kodi"], &["kodi"])),
        "jellyfinmediaplayer.exe" => Some(("Jellyfin", &[" - jellyfin"], &["jellyfin", "jellyfin media player"])),
        "plex.exe" | "plexhtpc.exe" => Some(("Plex", &[" - plex"], &["plex", "plex htpc"])),
        "emby.theater.exe" => Some(("Emby", &[" - emby"], &["emby", "emby theater"])),
        "bilibili.exe" => Some((
            "哔哩哔哩",
            &["_哔哩哔哩_bilibili", " - 哔哩哔哩", " - bilibili"],
            &["哔哩哔哩", "bilibili"],
        )),
        "qqlive.exe" => Some((
            "腾讯视频",
            &[" - 腾讯视频", "_腾讯视频"],
            &["腾讯视频", "qqlive"],
        )),
        "qyplayer.exe" | "iqiyiclient.exe" | "iqiyi.exe" => Some((
            "爱奇艺",
            &[" - 爱奇艺", "-爱奇艺"],
            &["爱奇艺", "iqiyi"],
        )),
        "youkumediacenter.exe" | "youkudesktop.exe" | "youku.exe" => Some((
            "优酷",
            &[" - 优酷", "—优酷"],
            &["优酷", "优酷视频", "youku"],
        )),
        "douyin.exe" => Some((
            "抖音",
            &[" - 抖音"],
            &["抖音", "douyin"],
        )),
        "" => {
            // Fallback when exe basename cannot be queried (e.g. elevated/admin player process):
            // only match unambiguous desktop player window title suffixes.
            if lower.ends_with(" - potplayer")
                || lower.ends_with(" - potplayer64")
                || lower.ends_with(" - potplayermini")
                || lower.ends_with(" - potplayermini64")
            {
                Some((
                    "PotPlayer",
                    &[" - potplayer", " - potplayer64", " - potplayermini", " - potplayermini64"],
                    &["potplayer", "potplayer64", "potplayermini", "potplayermini64"],
                ))
            } else if lower.ends_with(" - vlc media player") || lower.ends_with(" - vlc 媒体播放器") {
                Some((
                    "VLC",
                    &[" - vlc media player", " - vlc 媒体播放器"],
                    &["vlc media player", "vlc 媒体播放器"],
                ))
            } else if lower.ends_with(" - mpc-hc") || lower.ends_with(" - media player classic home cinema") {
                Some((
                    "MPC-HC",
                    &[" - mpc-hc", " - media player classic home cinema"],
                    &["mpc-hc", "media player classic home cinema"],
                ))
            } else if lower.ends_with(" - mpc-be") || lower.ends_with(" - media player classic - be") {
                Some((
                    "MPC-BE",
                    &[" - mpc-be", " - media player classic - be"],
                    &["mpc-be", "media player classic - be"],
                ))
            } else if lower.ends_with(" - mpv") || lower.ends_with(" - mpv.net") {
                Some(("mpv", &[" - mpv", " - mpv.net"], &["mpv", "mpv.net", "no file - mpv"]))
            } else {
                None
            }
        }
        _ => None,
    };

    if let Some((client_name, suffixes, idle_titles)) = video_spec {
        if idle_titles.iter().any(|idle| lower == *idle) {
            return None;
        }
        let mut cleaned = trimmed.to_string();
        let cleaned_lower = cleaned.to_lowercase();
        for suf in suffixes {
            if cleaned_lower.ends_with(suf) && cleaned.len() > suf.len() {
                cleaned.truncate(cleaned.len() - suf.len());
                break;
            }
        }
        // Strip leading "[00:12/01:30] " or "[暂停] " prefix that PotPlayer may prepend
        let mut title = cleaned.trim().to_string();
        if title.starts_with('[') {
            if let Some(end_idx) = title.find(']') {
                let rest = title[end_idx + 1..].trim();
                if !rest.is_empty() {
                    title = rest.to_string();
                }
            }
        }
        if title.is_empty() || idle_titles.iter().any(|idle| title.to_lowercase() == *idle) {
            return None;
        }
        return Some((client_name, "video", title, String::new()));
    }

    // 3. Browser window playing a known video platform (e.g. Xiaohongshu / Douyin web videos
    // that output audio without registering with Windows SMTC)
    if is_browser_client(exe_lower, exe_lower) && detect_video_platform_from_text(&lower).is_some() {
        let client_name = if exe_lower.contains("edge") {
            "Microsoft Edge"
        } else if exe_lower.contains("firefox") {
            "Firefox"
        } else if exe_lower.contains("brave") {
            "Brave"
        } else if exe_lower.contains("arc") {
            "Arc"
        } else {
            "Google Chrome"
        };
        let mut title = trimmed.to_string();
        for suf in [
            " - Google Chrome",
            " - Microsoft​ Edge",
            " - Microsoft Edge",
            " - Mozilla Firefox",
            " - Brave",
        ] {
            if title.ends_with(suf) && title.len() > suf.len() {
                title.truncate(title.len() - suf.len());
                break;
            }
        }
        let title = title.trim().to_string();
        if !title.is_empty() {
            return Some((client_name, "video", title, String::new()));
        }
    }

    None
}

/// Parse a macOS desktop video player's owner name + window title into
/// `(client_name, video_title)`. Returns `None` if not a recognized video player
/// or the window is idle/auxiliary.
#[allow(dead_code)]
pub(crate) fn parse_macos_desktop_video_window(
    owner: &str,
    raw_title: &str,
) -> Option<(&'static str, String)> {
    let o = owner.trim().to_lowercase();
    let trimmed = raw_title.trim();
    if o.is_empty() || trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    if matches!(
        lower.as_str(),
        "preferences"
            | "settings"
            | "设置"
            | "偏好设置"
            | "playlist"
            | "播放列表"
            | "open file"
            | "open..."
            | "inspector"
            | "检查器"
            | "about"
            | "关于"
            | "window"
    ) {
        return None;
    }

    let spec: Option<(&'static str, &[&str], &[&str])> = if o == "iina" {
        Some(("IINA", &[" - iina"], &["iina", "welcome", "欢迎"]))
    } else if o == "vlc" || o.contains("vlc media player") {
        Some((
            "VLC",
            &[" - vlc media player", " - vlc 媒体播放器", " - vlc"],
            &["vlc", "vlc media player", "vlc 媒体播放器"],
        ))
    } else if o == "mpv" {
        Some(("mpv", &[" - mpv"], &["mpv", "no file - mpv"]))
    } else if o == "infuse" {
        Some(("Infuse", &[" - infuse"], &["infuse"]))
    } else if o == "quicktime player" {
        Some((
            "QuickTime Player",
            &[" - quicktime player"],
            &["quicktime player"],
        ))
    } else if o.starts_with("movist") {
        Some((
            "Movist",
            &[" - movist pro", " - movist"],
            &["movist", "movist pro"],
        ))
    } else if o.contains("elmedia") {
        Some((
            "Elmedia",
            &[" - elmedia video player", " - elmedia player"],
            &["elmedia", "elmedia video player", "elmedia player"],
        ))
    } else if o.contains("omniplayer") {
        Some(("OmniPlayer", &[" - omniplayer"], &["omniplayer"]))
    } else if o.contains("mplayerx") {
        Some(("MPlayerX", &[" - mplayerx"], &["mplayerx"]))
    } else if o == "nplayer" {
        Some(("nPlayer", &[" - nplayer"], &["nplayer"]))
    } else if o.contains("potplayer") {
        Some(("PotPlayer", &[" - potplayer"], &["potplayer"]))
    } else if o == "kodi" {
        Some(("Kodi", &[" - kodi"], &["kodi"]))
    } else if o.contains("jellyfin") {
        Some(("Jellyfin", &[" - jellyfin"], &["jellyfin", "jellyfin media player"]))
    } else if o.starts_with("plex") {
        Some(("Plex", &[" - plex"], &["plex", "plex htpc"]))
    } else if o.contains("emby") {
        Some(("Emby", &[" - emby"], &["emby", "emby theater"]))
    } else if o.contains("bilibili") || o.contains("哔哩哔哩") {
        Some((
            "哔哩哔哩",
            &["_哔哩哔哩_bilibili", " - 哔哩哔哩", " - bilibili"],
            &["哔哩哔哩", "bilibili"],
        ))
    } else if o.contains("tencentvideo") || o.contains("qqlive") || o.contains("腾讯视频") {
        Some(("腾讯视频", &[" - 腾讯视频", "_腾讯视频"], &["腾讯视频", "tencentvideo", "qqlive"]))
    } else if o.contains("iqiyi") || o.contains("爱奇艺") {
        Some(("爱奇艺", &[" - 爱奇艺", "-爱奇艺"], &["爱奇艺", "iqiyi"]))
    } else if o.contains("youku") || o.contains("优酷") {
        Some(("优酷", &[" - 优酷", "—优酷"], &["优酷", "优酷视频", "youku"]))
    } else if o.contains("douyin") || o.contains("抖音") {
        Some(("抖音", &[" - 抖音"], &["抖音", "douyin"]))
    } else if is_browser_client(&o, &o) && detect_video_platform_from_text(&lower).is_some() {
        let client_name = if o.contains("safari") {
            "Safari"
        } else if o.contains("arc") {
            "Arc"
        } else if o.contains("edge") {
            "Microsoft Edge"
        } else if o.contains("firefox") {
            "Firefox"
        } else if o.contains("brave") {
            "Brave"
        } else {
            "Google Chrome"
        };
        return Some((client_name, trimmed.to_string()));
    } else {
        None
    };

    let (client_name, suffixes, idle_titles) = spec?;
    if idle_titles.iter().any(|idle| lower == *idle) {
        return None;
    }

    let mut cleaned = trimmed.to_string();
    let cleaned_lower = cleaned.to_lowercase();
    for suf in suffixes {
        if cleaned_lower.ends_with(suf) && cleaned.len() > suf.len() {
            cleaned.truncate(cleaned.len() - suf.len());
            break;
        }
    }
    let mut title = cleaned.trim().to_string();
    if title.starts_with('[') {
        if let Some(end_idx) = title.find(']') {
            let rest = title[end_idx + 1..].trim();
            if !rest.is_empty() {
                title = rest.to_string();
            }
        }
    }
    if title.is_empty() || idle_titles.iter().any(|idle| title.to_lowercase() == *idle) {
        return None;
    }
    Some((client_name, title))
}

/// Query macOS CoreAudio per-process output status (`kAudioHardwarePropertyProcessObjectList` +
/// `kAudioProcessPropertyIsRunningOutput`, macOS 14.2+). Returns active audio-outputting
/// `(pid, bundle_id)` pairs so both direct players and helper-process browsers (e.g. Chrome Helper)
/// can be matched accurately.
#[cfg(target_os = "macos")]
fn macos_active_output_processes() -> Option<Vec<(i32, String)>> {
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
    let addr_piro = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"piro"),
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

    let mut out = Vec::new();
    for obj in obj_ids {
        let mut is_out: u32 = 0;
        let mut sz: u32 = std::mem::size_of::<u32>() as u32;
        let st = unsafe {
            AudioObjectGetPropertyData(
                obj,
                &addr_piro,
                0,
                std::ptr::null(),
                &mut sz,
                &mut is_out as *mut u32 as *mut c_void,
            )
        };
        if st != 0 || is_out == 0 {
            continue;
        }
        let mut pid: i32 = 0;
        let mut psz: u32 = std::mem::size_of::<i32>() as u32;
        let pst = unsafe {
            AudioObjectGetPropertyData(
                obj,
                &addr_ppid,
                0,
                std::ptr::null(),
                &mut psz,
                &mut pid as *mut i32 as *mut c_void,
            )
        };
        if pst != 0 || pid <= 0 || pid == my_pid {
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
                bundle = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }
                    .to_string_lossy()
                    .to_string();
            }
            unsafe { CFRelease(cf_str) };
        }
        out.push((pid, bundle));
    }
    Some(out)
}

/// Fallback detector for macOS desktop video players (mpv, VLC, Movist, Elmedia, domestic video
/// apps, etc.) that do not publish playback metadata to MediaRemote.
/// Returns `(client_name, video_title, raw_window_title, is_audio_active)`.
#[cfg(target_os = "macos")]
fn macos_detect_desktop_video_fallback() -> Option<(String, String, String, bool)> {
    use std::ffi::{c_char, c_void, CStr};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *const c_void;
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
        fn CFNumberGetValue(number: *const c_void, the_type: isize, value_ptr: *mut c_void) -> bool;
        fn CFRelease(cf: *const c_void);
    }

    const K_CG_WINDOW_LIST_EXCLUDE_DESKTOP: u32 = 1 << 4;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;

    let mut candidates: Vec<(i32, String, String, String)> = Vec::new();
    unsafe {
        let arr = CGWindowListCopyWindowInfo(K_CG_WINDOW_LIST_EXCLUDE_DESKTOP, 0);
        if arr.is_null() {
            return None;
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
        let k_pid = CFStringCreateWithCString(
            std::ptr::null(),
            b"kCGWindowOwnerPID\0".as_ptr() as *const c_char,
            K_CF_STRING_ENCODING_UTF8,
        );

        let count = CFArrayGetCount(arr);
        let mut owner_buf = [0i8; 256];
        let mut name_buf = [0i8; 1024];
        for i in 0..count {
            let dict = CFArrayGetValueAtIndex(arr, i);
            if dict.is_null() {
                continue;
            }
            let owner_ref = CFDictionaryGetValue(dict, k_owner);
            if owner_ref.is_null()
                || !CFStringGetCString(
                    owner_ref,
                    owner_buf.as_mut_ptr() as *mut c_char,
                    owner_buf.len() as isize,
                    K_CF_STRING_ENCODING_UTF8,
                )
            {
                continue;
            }
            let owner = CStr::from_ptr(owner_buf.as_ptr() as *const c_char).to_string_lossy();
            let name_ref = CFDictionaryGetValue(dict, k_name);
            if name_ref.is_null()
                || !CFStringGetCString(
                    name_ref,
                    name_buf.as_mut_ptr() as *mut c_char,
                    name_buf.len() as isize,
                    K_CF_STRING_ENCODING_UTF8,
                )
            {
                continue;
            }
            let wname = CStr::from_ptr(name_buf.as_ptr() as *const c_char)
                .to_string_lossy()
                .trim()
                .to_string();
            if let Some((client_name, title)) = parse_macos_desktop_video_window(&owner, &wname) {
                let mut pid: i32 = 0;
                let pid_ref = CFDictionaryGetValue(dict, k_pid);
                if !pid_ref.is_null() {
                    let _ = CFNumberGetValue(
                        pid_ref,
                        K_CF_NUMBER_SINT32_TYPE,
                        &mut pid as *mut i32 as *mut c_void,
                    );
                }
                if !candidates.iter().any(|(p, c, t, _)| *p == pid && c == client_name && t == &title) {
                    candidates.push((pid, client_name.to_string(), title, wname));
                }
            }
        }

        if !k_owner.is_null() {
            CFRelease(k_owner);
        }
        if !k_name.is_null() {
            CFRelease(k_name);
        }
        if !k_pid.is_null() {
            CFRelease(k_pid);
        }
        CFRelease(arr);
    }

    if candidates.is_empty() {
        return None;
    }

    let active_procs = macos_active_output_processes();
    if let Some(ref procs) = active_procs {
        if let Some((_, client, title, wname)) = candidates.iter().find(|(pid, client, _, _)| {
            procs.iter().any(|(ap, ab)| {
                *ap == *pid
                    || (is_browser_client(client, client)
                        && browser_owner_matches_client(ab, client, client))
            })
        }) {
            return Some((client.clone(), title.clone(), wname.clone(), true));
        }
        // Do not treat an idle/silent browser tab (e.g. reading Xiaohongshu text notes) as paused video
        if let Some((_, client, title, wname)) =
            candidates.iter().find(|(_, client, _, _)| !is_browser_client(client, client))
        {
            return Some((client.clone(), title.clone(), wname.clone(), false));
        }
        return None;
    }

    if let Some((_, client, title, wname)) =
        candidates.iter().find(|(_, client, _, _)| !is_browser_client(client, client))
    {
        return Some((client.clone(), title.clone(), wname.clone(), false));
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
        "mpc-hc",
        "mpc-be",
        "kmplayer",
        "stellarplayer",
        "恒星播放器",
        "qqplayer",
        "qq影音",
        "xmp",
        "迅雷影音",
        "stormplayer",
        "暴风影音",
        "infuse",
        "quicktime",
        "jellyfin",
        "plex",
        "kodi",
        "emby",
        "movist",
        "elmedia",
        "omniplayer",
        "mplayerx",
        "nplayer",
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

    if let Some((w, h)) = art_dims {
        if h > 0 {
            let ratio = w as f64 / h as f64;
            // 16:9 / 4:3 landscape or 9:16 portrait thumbnails -> video
            if ratio >= 1.38 || ratio <= 0.75 {
                return ("video", "video");
            }
        }
    } else if raw.artist.trim().is_empty() && raw.album.trim().is_empty() {
        // Non-music-whitelist apps (browsers, Electron/IDE/Agent apps like Antigravity,
        // chat apps like WeChat/Feishu) playing media with no artwork, no artist and no album
        // are video/clip playback — never misclassify as music or fetch random album art.
        return ("video", "video");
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
    let mut rb = crate::http_client::blocking_client()
        .get(url)
        .timeout(Duration::from_secs(6))
        .header(reqwest::header::USER_AGENT, "XiaoJuDesk/0.1");
    for (k, v) in extra_headers {
        rb = rb.header(*k, *v);
    }
    let resp = rb.send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<serde_json::Value>().ok()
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
    let mut cmd = std::process::Command::new("sqlite3");
    cmd.arg(db.to_string_lossy().as_ref()).arg(&sql);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output().ok()?;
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

fn fetch_online_track_meta_blocking(artist: &str, title: &str) -> (Option<f64>, Option<Vec<u8>>) {
    let query = format!("{} {}", title.trim(), artist.trim());
    if query.trim().is_empty() {
        return (None, None);
    }
    let mut dur_opt: Option<f64> = None;
    let mut cover_url: Option<String> = None;

    // 1. QQMusic search (fast & reliable in CN; returns interval + albummid)
    let qq_url = format!(
        "https://c.y.qq.com/soso/fcgi-bin/client_search_cp?p=1&n=3&w={}&format=json",
        url_encode(query.trim())
    );
    if let Some(val) = curl_get_json(&qq_url, &[("Referer", "https://y.qq.com/")]) {
        if let Some(item) = val.pointer("/data/song/list/0") {
            if let Some(sec) = item.get("interval").and_then(|v| v.as_f64()) {
                if sec > 10.0 {
                    dur_opt = Some(sec);
                }
            }
            if let Some(albummid) = item.get("albummid").and_then(|v| v.as_str()) {
                if !albummid.is_empty() {
                    cover_url = Some(format!(
                        "https://y.gtimg.cn/music/photo_new/T002R300x300M000{}.jpg",
                        albummid
                    ));
                }
            }
        }
    }

    // 2. NetEase fallback for duration / album cover
    if dur_opt.is_none() || cover_url.is_none() {
        let ne_url = format!(
            "https://music.163.com/api/search/get/web?s={}&type=1&limit=3",
            url_encode(query.trim())
        );
        if let Some(val) = curl_get_json(&ne_url, &[("Referer", "https://music.163.com/")]) {
            if let Some(song) = val.pointer("/result/songs/0") {
                if dur_opt.is_none() {
                    if let Some(ms) = song.get("duration").and_then(|v| v.as_f64()) {
                        if ms > 10_000.0 {
                            dur_opt = Some(ms / 1000.0);
                        }
                    }
                }
                if cover_url.is_none() {
                    if let Some(pic) = song
                        .pointer("/album/picUrl")
                        .or_else(|| song.pointer("/al/picUrl"))
                        .and_then(|v| v.as_str())
                    {
                        if pic.starts_with("http") {
                            cover_url = Some(format!("{}?param=300y300", pic.replace("http://", "https://")));
                        }
                    } else if let Some(song_id) = song.get("id").and_then(|v| v.as_i64()) {
                        let detail_url = format!(
                            "https://music.163.com/api/song/detail/?ids=%5B{}%5D",
                            song_id
                        );
                        if let Some(det) = curl_get_json(&detail_url, &[("Referer", "https://music.163.com/")]) {
                            if let Some(pic) = det
                                .pointer("/songs/0/album/picUrl")
                                .or_else(|| det.pointer("/songs/0/album/blurPicUrl"))
                                .and_then(|v| v.as_str())
                            {
                                if pic.starts_with("http") {
                                    cover_url = Some(format!(
                                        "{}?param=300y300",
                                        pic.replace("http://", "https://")
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let cover_bytes = cover_url.and_then(|u| {
        crate::http_client::blocking_client()
            .get(&u)
            .timeout(Duration::from_secs(5))
            .header("User-Agent", "Mozilla/5.0")
            .send()
            .ok()
            .filter(|r| r.status().is_success())
            .and_then(|r| r.bytes().ok())
            .map(|b| b.to_vec())
            .filter(|b| b.len() > 256 && b.len() < 5_242_880)
    });

    (dur_opt, cover_bytes)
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
    crate::win_native::MediaTarget::displayed().is_some_and(|target| target.command(action))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
pub fn send_media_command(_action: &str) -> bool {
    false
}

/// Parse macOS `osascript -e 'get volume settings'` output:
/// `output volume:56, input volume:100, alert volume:100, output muted:false`
#[cfg(any(target_os = "macos", test))]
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

/// Parse macOS `osascript -e 'get volume settings'` output for input volume (0..=100).
#[cfg(target_os = "macos")]
pub fn parse_macos_input_volume(raw: &str) -> Option<u8> {
    for part in raw.split(',') {
        let Some((k, v)) = part.split_once(':') else {
            continue;
        };
        if k.trim().eq_ignore_ascii_case("input volume") {
            if let Ok(n) = v.trim().parse::<u16>() {
                return Some(n.min(100) as u8);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
static LAST_NONZERO_INPUT_VOL: std::sync::atomic::AtomicU8 =
    std::sync::atomic::AtomicU8::new(75);

#[cfg(target_os = "macos")]
pub fn read_system_mic_muted() -> Option<bool> {
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "get volume settings"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let iv = parse_macos_input_volume(&s)?;
    if iv > 0 {
        LAST_NONZERO_INPUT_VOL.store(iv, std::sync::atomic::Ordering::Relaxed);
    }
    Some(iv == 0)
}

#[cfg(target_os = "macos")]
pub fn set_system_mic_mute_os(muted: Option<bool>, toggle: bool) -> Option<bool> {
    let cur_muted = read_system_mic_muted().unwrap_or(false);
    let next_muted = if toggle {
        !cur_muted
    } else {
        muted.unwrap_or(cur_muted)
    };
    let target_vol = if next_muted {
        0
    } else {
        let saved = LAST_NONZERO_INPUT_VOL.load(std::sync::atomic::Ordering::Relaxed);
        if saved > 0 { saved } else { 75 }
    };
    let script = format!("set volume input volume {}", target_vol);
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &script])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    read_system_mic_muted().or(Some(next_muted))
}

#[cfg(target_os = "windows")]
mod win_audio_com {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Copy, Clone)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
        data1: 0xBCDE0395,
        data2: 0xE52F,
        data3: 0x467C,
        data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
    };
    const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid {
        data1: 0xA95664D2,
        data2: 0x9614,
        data3: 0x4F35,
        data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
    };
    const IID_IAUDIO_ENDPOINT_VOLUME: Guid = Guid {
        data1: 0x5CDF2C82,
        data2: 0x841E,
        data3: 0x4546,
        data4: [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A],
    };
    const GUID_NULL: Guid = Guid {
        data1: 0,
        data2: 0,
        data3: 0,
        data4: [0; 8],
    };

    const CLSCTX_ALL: u32 = 23;
    const COINIT_MULTITHREADED: u32 = 0x0;
    const RPC_E_CHANGED_MODE: i32 = -2147417850; // 0x80010106

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
    }

    #[inline]
    unsafe fn vtable_entry(obj: *mut c_void, idx: usize) -> *const c_void {
        let vtbl = *(obj as *const *const *const c_void);
        *vtbl.add(idx)
    }

    #[inline]
    unsafe fn com_release(obj: *mut c_void) {
        if !obj.is_null() {
            let f: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(vtable_entry(obj, 2));
            f(obj);
        }
    }

    /// Execute `op(endpoint_volume_ptr)` on the default Windows audio endpoint.
    /// `data_flow`: 0 = eRender (speakers), 1 = eCapture (microphone).
    /// `role`: 0 = eConsole, 1 = eMultimedia.
    fn with_endpoint_volume<T, F>(data_flow: i32, role: i32, op: F) -> Option<T>
    where
        F: FnOnce(*mut c_void) -> Option<T>,
    {
        unsafe {
            let hr_init = CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED);
            let need_uninit = hr_init == 0 || hr_init == 1;
            if hr_init < 0 && hr_init != RPC_E_CHANGED_MODE {
                return None;
            }

            let mut enumerator: *mut c_void = std::ptr::null_mut();
            let hr_enum = CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                std::ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enumerator,
            );
            if hr_enum < 0 || enumerator.is_null() {
                if need_uninit {
                    CoUninitialize();
                }
                return None;
            }

            let get_default: unsafe extern "system" fn(
                *mut c_void,
                i32,
                i32,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(vtable_entry(enumerator, 4));
            let mut device: *mut c_void = std::ptr::null_mut();
            let hr_dev = get_default(enumerator, data_flow, role, &mut device);
            com_release(enumerator);
            if hr_dev < 0 || device.is_null() {
                if need_uninit {
                    CoUninitialize();
                }
                return None;
            }

            let activate: unsafe extern "system" fn(
                *mut c_void,
                *const Guid,
                u32,
                *mut c_void,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(vtable_entry(device, 3));
            let mut ep: *mut c_void = std::ptr::null_mut();
            let hr_ep = activate(
                device,
                &IID_IAUDIO_ENDPOINT_VOLUME,
                CLSCTX_ALL,
                std::ptr::null_mut(),
                &mut ep,
            );
            com_release(device);
            if hr_ep < 0 || ep.is_null() {
                if need_uninit {
                    CoUninitialize();
                }
                return None;
            }

            let res = op(ep);
            com_release(ep);
            if need_uninit {
                CoUninitialize();
            }
            res
        }
    }

    pub fn get_default_output_device() -> Option<super::OutputDevice> {
        // PKEY_Device_FriendlyName = {a45c254e-df1c-4efd-8020-67d146a850e0}, pid 14
        #[repr(C)]
        struct PropertyKey {
            fmtid: Guid,
            pid: u32,
        }
        #[repr(C)]
        struct PropVariant {
            vt: u16,
            reserved1: u16,
            reserved2: u16,
            reserved3: u16,
            ptr_val: *mut u16,
            pad: usize,
        }
        #[link(name = "ole32")]
        extern "system" {
            fn PropVariantClear(pvar: *mut PropVariant) -> i32;
            fn CoTaskMemFree(ptr: *mut c_void);
        }
        const PKEY_FRIENDLY_NAME: PropertyKey = PropertyKey {
            fmtid: Guid {
                data1: 0xa45c254e,
                data2: 0xdf1c,
                data3: 0x4efd,
                data4: [0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0],
            },
            pid: 14,
        };
        const VT_LPWSTR: u16 = 31;
        const STGM_READ: u32 = 0;

        unsafe {
            let hr_init = CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED);
            let need_uninit = hr_init == 0 || hr_init == 1;
            let mut enumerator: *mut c_void = std::ptr::null_mut();
            let hr_enum = CoCreateInstance(
                &CLSID_MM_DEVICE_ENUMERATOR,
                std::ptr::null_mut(),
                CLSCTX_ALL,
                &IID_IMM_DEVICE_ENUMERATOR,
                &mut enumerator,
            );
            if hr_enum < 0 || enumerator.is_null() {
                if need_uninit {
                    CoUninitialize();
                }
                return None;
            }
            let get_default: unsafe extern "system" fn(
                *mut c_void,
                i32,
                i32,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(vtable_entry(enumerator, 4));
            let mut device: *mut c_void = std::ptr::null_mut();
            let hr_dev = get_default(enumerator, 0, 1, &mut device);
            com_release(enumerator);
            if hr_dev < 0 || device.is_null() {
                if need_uninit {
                    CoUninitialize();
                }
                return None;
            }
            // IMMDevice::GetId returns a CoTaskMem-allocated, opaque endpoint ID.
            let get_id: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32 =
                std::mem::transmute(vtable_entry(device, 5));
            let mut raw_id = std::ptr::null_mut();
            let id = if get_id(device, &mut raw_id) >= 0 && !raw_id.is_null() {
                let mut len = 0;
                while *raw_id.add(len) != 0 {
                    len += 1;
                }
                let value = String::from_utf16_lossy(std::slice::from_raw_parts(raw_id, len));
                CoTaskMemFree(raw_id.cast());
                Some(value)
            } else {
                None
            };
            // IMMDevice::OpenPropertyStore is vtable index 4
            let open_store: unsafe extern "system" fn(
                *mut c_void,
                u32,
                *mut *mut c_void,
            ) -> i32 = std::mem::transmute(vtable_entry(device, 4));
            let mut store: *mut c_void = std::ptr::null_mut();
            let hr_st = open_store(device, STGM_READ, &mut store);
            com_release(device);
            if hr_st < 0 || store.is_null() {
                if need_uninit {
                    CoUninitialize();
                }
                return None;
            }
            // IPropertyStore::GetValue is vtable index 5
            let get_val: unsafe extern "system" fn(
                *mut c_void,
                *const PropertyKey,
                *mut PropVariant,
            ) -> i32 = std::mem::transmute(vtable_entry(store, 5));
            let mut pv = PropVariant {
                vt: 0,
                reserved1: 0,
                reserved2: 0,
                reserved3: 0,
                ptr_val: std::ptr::null_mut(),
                pad: 0,
            };
            let hr_v = get_val(store, &PKEY_FRIENDLY_NAME, &mut pv);
            com_release(store);
            let mut result = None;
            if hr_v >= 0 && pv.vt == VT_LPWSTR && !pv.ptr_val.is_null() {
                let mut len = 0usize;
                while len < 256 && *pv.ptr_val.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(pv.ptr_val, len);
                let name = String::from_utf16_lossy(slice).trim().to_string();
                if !name.is_empty() {
                    result = Some(name);
                }
            }
            let _ = PropVariantClear(&mut pv);
            if need_uninit {
                CoUninitialize();
            }
            result.map(|name| super::OutputDevice { name, id })
        }
    }

    pub fn get_volume_and_mute(data_flow: i32) -> Option<(u8, bool)> {
        with_endpoint_volume(data_flow, 1, |ep| unsafe {
            let get_vol: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32 =
                std::mem::transmute(vtable_entry(ep, 9));
            let get_mute: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(vtable_entry(ep, 15));
            let mut lv: f32 = 0.0;
            let mut muted: i32 = 0;
            if get_vol(ep, &mut lv) < 0 || get_mute(ep, &mut muted) < 0 {
                return None;
            }
            let pct = (lv.clamp(0.0, 1.0) * 100.0).round() as u8;
            Some((pct, muted != 0))
        })
    }

    pub fn get_mute(data_flow: i32) -> Option<bool> {
        with_endpoint_volume(data_flow, 1, |ep| unsafe {
            let get_mute: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(vtable_entry(ep, 15));
            let mut muted: i32 = 0;
            if get_mute(ep, &mut muted) < 0 {
                return None;
            }
            Some(muted != 0)
        })
    }

    pub fn set_mute(data_flow: i32, muted: bool) -> Option<bool> {
        with_endpoint_volume(data_flow, 1, |ep| unsafe {
            let set_m: unsafe extern "system" fn(*mut c_void, i32, *const Guid) -> i32 =
                std::mem::transmute(vtable_entry(ep, 14));
            let get_m: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(vtable_entry(ep, 15));
            if set_m(ep, if muted { 1 } else { 0 }, &GUID_NULL) < 0 {
                return None;
            }
            let mut cur: i32 = if muted { 1 } else { 0 };
            let _ = get_m(ep, &mut cur);
            Some(cur != 0)
        })
    }

    pub fn set_volume_and_mute(
        data_flow: i32,
        volume: Option<u8>,
        muted: Option<bool>,
    ) -> Option<(u8, bool)> {
        with_endpoint_volume(data_flow, 1, |ep| unsafe {
            let set_vol: unsafe extern "system" fn(*mut c_void, f32, *const Guid) -> i32 =
                std::mem::transmute(vtable_entry(ep, 7));
            let get_vol: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32 =
                std::mem::transmute(vtable_entry(ep, 9));
            let set_m: unsafe extern "system" fn(*mut c_void, i32, *const Guid) -> i32 =
                std::mem::transmute(vtable_entry(ep, 14));
            let get_m: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(vtable_entry(ep, 15));

            if let Some(v) = volume {
                let scalar = (v.min(100) as f32) / 100.0;
                let _ = set_vol(ep, scalar, &GUID_NULL);
                if v > 0 && muted.is_none() {
                    let _ = set_m(ep, 0, &GUID_NULL);
                }
            }
            if let Some(m) = muted {
                let _ = set_m(ep, if m { 1 } else { 0 }, &GUID_NULL);
            }
            let mut lv: f32 = 0.0;
            let mut cur_m: i32 = 0;
            if get_vol(ep, &mut lv) < 0 || get_m(ep, &mut cur_m) < 0 {
                return None;
            }
            let pct = (lv.clamp(0.0, 1.0) * 100.0).round() as u8;
            Some((pct, cur_m != 0))
        })
    }
}

#[cfg(target_os = "windows")]
pub fn read_system_mic_muted() -> Option<bool> {
    win_audio_com::get_mute(1)
}

#[cfg(target_os = "windows")]
pub fn set_system_mic_mute_os(muted: Option<bool>, toggle: bool) -> Option<bool> {
    let cur = read_system_mic_muted().unwrap_or(false);
    let next = if toggle { !cur } else { muted.unwrap_or(cur) };
    win_audio_com::set_mute(1, next).or(Some(next))
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn read_system_mic_muted() -> Option<bool> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn set_system_mic_mute_os(_muted: Option<bool>, _toggle: bool) -> Option<bool> {
    None
}

pub fn classify_audio_output_kind(name: &str) -> &'static str {
    let low = name.trim().to_lowercase();
    if low.is_empty() {
        return "speaker";
    }
    if low.contains("airpods")
        || low.contains("headphone")
        || low.contains("headset")
        || low.contains("earbud")
        || low.contains("buds")
        || low.contains("beats")
        || low.contains("wh-1000")
        || low.contains("wf-1000")
        || low.contains("bose")
        || low.contains("耳机")
        || low.contains("耳麦")
    {
        return "headphones";
    }
    if low.contains("hdmi") || low.contains("display") || low.contains("monitor") || low.contains("dell") || low.contains("lg ") || low.contains("studio display") {
        return "hdmi";
    }
    if low.contains("bluetooth") || low.contains("bt ") || low.contains("marshall") || low.contains("homepod") {
        return "bt";
    }
    "speaker"
}

// The identifier stays local. Two endpoints can share a friendly name.
#[derive(Clone, Debug)]
struct OutputDevice {
    name: String,
    id: Option<String>,
}

impl OutputDevice {
    fn different_endpoint(&self, other: &Self) -> bool {
        match (&self.id, &other.id) {
            (Some(a), Some(b)) => a != b,
            _ => self.name != other.name,
        }
    }
}

fn update_output(
    state: &mut SystemVolumeState,
    previous: &mut Option<OutputDevice>,
    device: Option<OutputDevice>,
    level: Option<(u8, bool)>,
) -> (bool, bool) {
    let mut changed = false;
    let mut switched = false;
    if let Some(mut device) = device {
        if let Some(old) = previous {
            switched = old.different_endpoint(&device);
            if !switched && device.id.is_none() {
                device.id.clone_from(&old.id);
            }
        }
        changed = switched || state.output_device != device.name;
        state.output_kind = classify_audio_output_kind(&device.name).into();
        state.output_device.clone_from(&device.name);
        *previous = Some(device);
    }
    // Fixed-level outputs (e.g. HDMI) can have no readable volume or mute.
    // Keep the last observation without inventing a value for this device.
    if let Some((volume, muted)) = level {
        changed |= state.volume != volume || state.muted != muted;
        state.volume = volume;
        state.muted = muted;
    }
    (changed, switched)
}

#[cfg(target_os = "macos")]
fn read_default_output_device() -> Option<OutputDevice> {
    use std::ffi::{c_char, c_void, CStr};

    #[repr(C)]
    struct AudioObjectPropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }
    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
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

    let addr_dev = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"dOut"),
        scope: glob,
        element: 0,
    };
    let mut dev_id: u32 = 0;
    let mut sz: u32 = std::mem::size_of::<u32>() as u32;
    let st = unsafe {
        AudioObjectGetPropertyData(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &addr_dev,
            0,
            std::ptr::null(),
            &mut sz,
            &mut dev_id as *mut u32 as *mut c_void,
        )
    };
    if st != 0 || dev_id == 0 {
        return None;
    }

    let addr_name = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"lnam"),
        scope: glob,
        element: 0,
    };
    let mut cf_str: *const c_void = std::ptr::null();
    let mut nsz: u32 = std::mem::size_of::<*const c_void>() as u32;
    let st2 = unsafe {
        AudioObjectGetPropertyData(
            dev_id,
            &addr_name,
            0,
            std::ptr::null(),
            &mut nsz,
            &mut cf_str as *mut *const c_void as *mut c_void,
        )
    };
    if st2 != 0 || cf_str.is_null() {
        return None;
    }
    let mut buf = [0i8; 256];
    let ok = unsafe {
        CFStringGetCString(
            cf_str,
            buf.as_mut_ptr() as *mut c_char,
            buf.len() as isize,
            K_CF_STRING_ENCODING_UTF8,
        )
    };
    unsafe { CFRelease(cf_str) };
    if ok {
        let name = unsafe { CStr::from_ptr(buf.as_ptr() as *const c_char) }
            .to_string_lossy()
            .trim()
            .to_string();
        if !name.is_empty() {
            return Some(OutputDevice {
                name,
                id: Some(dev_id.to_string()),
            });
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn read_default_output_device() -> Option<OutputDevice> {
    win_audio_com::get_default_output_device()
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn read_default_output_device() -> Option<OutputDevice> {
    None
}

#[cfg(target_os = "macos")]
fn read_macos_coreaudio_volume() -> Option<(u8, bool)> {
    use std::ffi::c_void;

    #[repr(C)]
    struct AudioObjectPropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }
    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectHasProperty(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
        ) -> u8;
        fn AudioObjectGetPropertyData(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> i32;
    }

    const K_AUDIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
    let glob = u32::from_be_bytes(*b"glob");
    let outp = u32::from_be_bytes(*b"outp");

    let addr_dev = AudioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"dOut"),
        scope: glob,
        element: 0,
    };
    let mut dev_id: u32 = 0;
    let mut sz: u32 = std::mem::size_of::<u32>() as u32;
    if unsafe {
        AudioObjectGetPropertyData(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &addr_dev,
            0,
            std::ptr::null(),
            &mut sz,
            &mut dev_id as *mut u32 as *mut c_void,
        )
    } != 0
        || dev_id == 0
    {
        return None;
    }

    // Try VirtualMainVolume ('vmvc'), then VolumeScalar ('volm') on element 0 or 1
    let mut vol_scalar: Option<f32> = None;
    for (sel, elem) in [(*b"vmvc", 0u32), (*b"volm", 0u32), (*b"volm", 1u32)] {
        let addr = AudioObjectPropertyAddress {
            selector: u32::from_be_bytes(sel),
            scope: outp,
            element: elem,
        };
        if unsafe { AudioObjectHasProperty(dev_id, &addr) } == 0 {
            continue;
        }
        let mut v: f32 = 0.0;
        let mut vsz: u32 = std::mem::size_of::<f32>() as u32;
        if unsafe {
            AudioObjectGetPropertyData(
                dev_id,
                &addr,
                0,
                std::ptr::null(),
                &mut vsz,
                &mut v as *mut f32 as *mut c_void,
            )
        } == 0
        {
            vol_scalar = Some(v.clamp(0.0, 1.0));
            break;
        }
    }
    let vol_pct = (vol_scalar? * 100.0).round() as u8;

    let mut muted = false;
    for elem in [0u32, 1u32] {
        let addr_m = AudioObjectPropertyAddress {
            selector: u32::from_be_bytes(*b"mute"),
            scope: outp,
            element: elem,
        };
        if unsafe { AudioObjectHasProperty(dev_id, &addr_m) } == 0 {
            continue;
        }
        let mut m: u32 = 0;
        let mut msz: u32 = std::mem::size_of::<u32>() as u32;
        if unsafe {
            AudioObjectGetPropertyData(
                dev_id,
                &addr_m,
                0,
                std::ptr::null(),
                &mut msz,
                &mut m as *mut u32 as *mut c_void,
            )
        } == 0
        {
            muted = m != 0;
            break;
        }
    }

    Some((vol_pct, muted))
}

#[cfg(target_os = "macos")]
pub fn read_system_volume() -> Option<(u8, bool)> {
    if let Some(res) = read_macos_coreaudio_volume() {
        return Some(res);
    }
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
    win_audio_com::get_volume_and_mute(0)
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
    let (cur_v, cur_m) = read_system_volume()?;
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
    read_system_volume()
}

#[cfg(target_os = "windows")]
pub fn set_system_volume_os(
    volume: Option<u8>,
    delta: Option<i16>,
    muted: Option<bool>,
    toggle_mute: bool,
) -> Option<(u8, bool)> {
    let current = read_system_volume();
    let target_vol = if let Some(v) = volume {
        Some(v.min(100))
    } else if let Some(d) = delta {
        current.map(|(v, _)| (i32::from(v) + i32::from(d)).clamp(0, 100) as u8)
    } else {
        None
    };
    let target_mute = if toggle_mute {
        current.map(|(_, m)| !m)
    } else {
        muted
    };
    if target_vol.is_some() || target_mute.is_some() {
        if let Some(res) = win_audio_com::set_volume_and_mute(0, target_vol, target_mute) {
            return Some(res);
        }
    }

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
        || low.contains("blackhole")
        || low.contains("eqmac")
        || low.contains("soundsource")
        || low.contains("loopback")
        || low.contains("backgroundmusic")
        || low.contains("soundflower")
        || low.contains("voicemeeter")
        || low.contains("vb-cable")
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
        (&["wemeet", "tencentmeeting", "tencent.meeting", "tencent.voov", "voovmeeting", "腾讯会议"], "腾讯会议"),
        (&["wework", "企业微信"], "企业微信"),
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
/// Only triggers when an on-screen WeType window's title explicitly indicates voice dictation;
/// real-time microphone usage is primarily detected via CoreAudio `macos_active_input_process()`.
#[cfg(target_os = "macos")]
fn macos_wetype_voice_active() -> bool {
    use std::ffi::{c_char, c_void, CStr};

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGWindowListCopyWindowInfo(option: u32, relative_to_window: u32) -> *const c_void;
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
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    unsafe {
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

/// Query macOS CoreMediaIO to detect whether any hardware/virtual camera is actively streaming.
/// Uses public `CoreMediaIO.framework` (macOS 10.7+), requires zero camera permission.
#[cfg(target_os = "macos")]
fn macos_any_camera_in_use() -> bool {
    use std::ffi::c_void;

    #[repr(C)]
    struct CmioObjectPropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }
    #[link(name = "CoreMediaIO", kind = "framework")]
    extern "C" {
        fn CMIOObjectGetPropertyDataSize(
            object_id: u32,
            address: *const CmioObjectPropertyAddress,
            qualifier_data_size: u32,
            qualifier_data: *const c_void,
            data_size: *mut u32,
        ) -> i32;
        fn CMIOObjectGetPropertyData(
            object_id: u32,
            address: *const CmioObjectPropertyAddress,
            qualifier_data_size: u32,
            qualifier_data: *const c_void,
            data_size: u32,
            data_used: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    const K_CMIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
    let glob = u32::from_be_bytes(*b"glob");
    let addr_devs = CmioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"dev#"),
        scope: glob,
        element: 0,
    };
    let mut size: u32 = 0;
    if unsafe {
        CMIOObjectGetPropertyDataSize(
            K_CMIO_OBJECT_SYSTEM_OBJECT,
            &addr_devs,
            0,
            std::ptr::null(),
            &mut size,
        )
    } != 0
        || size == 0
    {
        return false;
    }
    let count = (size as usize) / std::mem::size_of::<u32>();
    if count == 0 || count > 64 {
        return false;
    }
    let mut devs = vec![0u32; count];
    let mut used: u32 = 0;
    if unsafe {
        CMIOObjectGetPropertyData(
            K_CMIO_OBJECT_SYSTEM_OBJECT,
            &addr_devs,
            0,
            std::ptr::null(),
            size,
            &mut used,
            devs.as_mut_ptr() as *mut c_void,
        )
    } != 0
    {
        return false;
    }

    let addr_running = CmioObjectPropertyAddress {
        selector: u32::from_be_bytes(*b"gone"),
        scope: glob,
        element: 0,
    };
    for dev in devs {
        let mut running: u32 = 0;
        let mut rused: u32 = 0;
        let st = unsafe {
            CMIOObjectGetPropertyData(
                dev,
                &addr_running,
                0,
                std::ptr::null(),
                std::mem::size_of::<u32>() as u32,
                &mut rused,
                &mut running as *mut u32 as *mut c_void,
            )
        };
        if st == 0 && running != 0 {
            return true;
        }
    }
    false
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
    use std::ffi::c_void;

    const HKEY_CURRENT_USER: *mut c_void = 0x8000_0001usize as *mut c_void;
    const KEY_READ: u32 = 0x20019;
    const REG_QWORD: u32 = 11;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            h_key: *mut c_void,
            lp_sub_key: *const u16,
            ul_options: u32,
            sam_desired: u32,
            phk_result: *mut *mut c_void,
        ) -> i32;
        fn RegEnumKeyExW(
            h_key: *mut c_void,
            dw_index: u32,
            lp_name: *mut u16,
            lpcch_name: *mut u32,
            lp_reserved: *mut u32,
            lp_class: *mut u16,
            lpcch_class: *mut u32,
            lpft_last_write_time: *mut c_void,
        ) -> i32;
        fn RegQueryValueExW(
            h_key: *mut c_void,
            lp_value_name: *const u16,
            lp_reserved: *mut u32,
            lp_type: *mut u32,
            lp_data: *mut u8,
            lpcb_data: *mut u32,
        ) -> i32;
        fn RegCloseKey(h_key: *mut c_void) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn read_qword(hkey: *mut c_void, name: &[u16]) -> Option<u64> {
        let mut rtype: u32 = 0;
        let mut val: u64 = 0;
        let mut len: u32 = std::mem::size_of::<u64>() as u32;
        let rc = RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut rtype,
            &mut val as *mut u64 as *mut u8,
            &mut len,
        );
        if rc == 0 && rtype == REG_QWORD && len == 8 {
            Some(val)
        } else {
            None
        }
    }

    unsafe fn scan_consent_key(
        parent: *mut c_void,
        start_w: &[u16],
        stop_w: &[u16],
        allow_nonpackaged: bool,
        out: &mut Vec<String>,
    ) {
        let mut idx: u32 = 0;
        let mut name_buf = [0u16; 512];
        loop {
            let mut name_len = name_buf.len() as u32;
            let rc = RegEnumKeyExW(
                parent,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc != 0 {
                break;
            }
            idx += 1;
            let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let mut sub_key: *mut c_void = std::ptr::null_mut();
            let sub_w = to_wide(&sub_name);
            if RegOpenKeyExW(parent, sub_w.as_ptr(), 0, KEY_READ, &mut sub_key) != 0
                || sub_key.is_null()
            {
                continue;
            }
            if allow_nonpackaged && sub_name.eq_ignore_ascii_case("NonPackaged") {
                scan_consent_key(sub_key, start_w, stop_w, false, out);
            } else {
                let start = read_qword(sub_key, start_w).unwrap_or(0);
                let stop = read_qword(sub_key, stop_w).unwrap_or(1);
                if start > 0 && stop == 0 {
                    out.push(sub_name);
                }
            }
            RegCloseKey(sub_key);
        }
    }

    let start_w = to_wide("LastUsedTimeStart");
    let stop_w = to_wide("LastUsedTimeStop");
    let roots = [
        (
            "mic",
            r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone",
        ),
        (
            "cam",
            r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam",
        ),
    ];

    let mut mic_in_use = false;
    let mut cam_in_use = false;
    let mut best_mode = "idle";
    let mut best_app = "";

    for (kind, sub_path) in roots {
        let path_w = to_wide(sub_path);
        let mut hkey: *mut c_void = std::ptr::null_mut();
        let mut active_names = Vec::new();
        unsafe {
            if RegOpenKeyExW(HKEY_CURRENT_USER, path_w.as_ptr(), 0, KEY_READ, &mut hkey) == 0
                && !hkey.is_null()
            {
                scan_consent_key(hkey, &start_w, &stop_w, true, &mut active_names);
                RegCloseKey(hkey);
            }
        }
        if kind == "mic" {
            for exe in crate::win_native::list_active_capture_process_names() {
                if !active_names.iter().any(|n| n.eq_ignore_ascii_case(&exe)) {
                    active_names.push(exe);
                }
            }
        }
        for raw_app in active_names {
            let Some((mode, label)) = classify_mic_app(&raw_app) else {
                continue;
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
    }

    Some(MicActivityState {
        mode: best_mode.into(),
        app: best_app.into(),
        mic_in_use,
        camera_in_use: cam_in_use,
        mic_muted: false,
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
        // Microsoft Office (Windows + macOS)
        "winword",
        "microsoft word",
        "powerpnt",
        "powerpoint",
        "microsoft powerpoint",
        "excel.exe",
        "microsoft excel",
        "com.microsoft.excel",
        "com.microsoft.powerpoint",
        "com.microsoft.word",
        "onenote",
        "visio",
        // Apple iWork & Notes (macOS)
        "com.apple.iwork.pages",
        "com.apple.iwork.keynote",
        "com.apple.iwork.numbers",
        "com.apple.notes",
        // WPS / LibreOffice / OnlyOffice / 腾讯文档
        "wps",
        "wpp.exe",
        "et.exe",
        "kingsoft",
        "libreoffice",
        "soffice",
        "onlyoffice",
        "腾讯文档",
        "tencentdocs",
        "tdocs",
        // Notes / Knowledge / Mindmap
        "obsidian",
        "notion",
        "typora",
        "logseq",
        "craft",
        "bear",
        "ulysses",
        "ia writer",
        "yuque",
        "语雀",
        "siyuan",
        "思源笔记",
        "evernote",
        "印象笔记",
        "yinxiang",
        "wolai",
        "flowus",
        "flomo",
        "heptabase",
        "xmind",
        "mindnode",
        "marginnote",
        "goodnotes",
        "anki",
        // Reading & PDF
        "weread",
        "微信读书",
        "kindle",
        "ibooks",
        "com.apple.books",
        "com.apple.preview",
        "acrobat",
        "foxit",
        "福昕",
        "pdfexpert",
        "pdf expert",
        "sumatrapdf",
        "cajviewer",
        "zotero",
        "mendeley",
        "endnote",
        "readwise",
        "calibre",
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
#[cfg(any(target_os = "macos", test))]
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

fn fg_icon_cache_key(app: &str, bundle: &str) -> String {
    let raw = if !app.trim().is_empty() { app } else { bundle };
    let slug: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in raw.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        format!("fg_{:08x}", (h & 0xffff_ffff) as u32)
    } else {
        format!("fg_{}", &trimmed[..trimmed.len().min(32)])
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
        .args(["info", "-only", "name,bundleid,pid,bundlepath", &asn])
        .output()
        .ok()?;
    if !info_out.status.success() {
        return None;
    }
    let raw = String::from_utf8_lossy(&info_out.stdout);
    let (app, bundle, pid) = parse_macos_lsappinfo(&raw)?;
    let bundle_path = raw.lines().find_map(|ln| {
        let idx = ln.find("\"LSBundlePath\"=")?;
        let rest = ln[idx + 15..].trim();
        let unquoted = rest.trim_matches('"').trim();
        if unquoted.ends_with(".app") {
            Some(unquoted.to_string())
        } else {
            None
        }
    });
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
    let icon_key = if category == "reading" || category == "creative" || category == "gaming" {
        let key = fg_icon_cache_key(&app, &bundle);
        if let Some(ref bp) = bundle_path {
            if crate::agent_registry::ensure_app_icon_png(&key, std::path::Path::new(bp)).is_some() {
                key
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    Some(ForegroundAppState {
        app,
        bundle,
        category: category.into(),
        is_fullscreen,
        icon_key,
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
        let icon_key = if category == "reading" || category == "creative" || category == "gaming" {
            let key = fg_icon_cache_key(&app, &exe_name);
            if crate::agent_registry::ensure_app_icon_png(&key, std::path::Path::new(&full_path)).is_some() {
                key
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        Some(ForegroundAppState {
            app,
            bundle: exe_name,
            category: category.into(),
            is_fullscreen,
            icon_key,
            ts: now_secs(),
        })
    }
}

/// Parse macOS `~/Library/DoNotDisturb/DB/Assertions.json` (and optional `ModeConfigurations.json`)
/// into `Some((mode, label))` when any Focus / Do Not Disturb assertion is active.
#[cfg(any(target_os = "macos", test))]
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
    let now = now_secs();

    // Guaranteed-safe public API: shell32!SHQueryUserNotificationState
    // QUNS_QUIET_TIME = 6, QUNS_PRESENTATION_MODE = 4
    #[link(name = "shell32")]
    extern "system" {
        fn SHQueryUserNotificationState(pquns: *mut u32) -> i32;
    }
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
        .args(["-f", "xiaoju_nowplaying_watch.swift|xiaoju-nowplaying-watch"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    // On Macs with Xcode CLT installed, /usr/bin/swift retains Apple's signature (needed for
    // MediaRemote on macOS 15.4+). On non-developer Macs without CLT, prefer the precompiled
    // bundled helper in Resources/helpers/ so macOS never pops up an "Install CLT" dialog.
    let has_clt = std::process::Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);

    if has_clt {
        let tmp_script = PathBuf::from("/tmp/xiaoju_nowplaying_watch.swift");
        if fs::write(&tmp_script, NOWPLAYING_SWIFT_SRC).is_ok() {
            if let Ok(child) = std::process::Command::new("/usr/bin/swift")
                .arg(&tmp_script)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                crate::lifecycle::track_and_reap_child(child);
                NOWPLAYING_SPAWNED.store(true, Ordering::Relaxed);
                return;
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidates = [
                dir.join("xiaoju-nowplaying-watch"),
                dir.join("..").join("Resources").join("helpers").join("xiaoju-nowplaying-watch"),
            ];
            for cand in candidates {
                if cand.is_file() {
                    if let Ok(child) = std::process::Command::new(&cand)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                    {
                        crate::lifecycle::track_and_reap_child(child);
                        NOWPLAYING_SPAWNED.store(true, Ordering::Relaxed);
                        return;
                    }
                }
            }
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
                        crate::lifecycle::track_and_reap_child(child);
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
            crate::lifecycle::track_and_reap_child(child);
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
            crate::lifecycle::track_and_reap_child(child);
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
fn ensure_nowplaying_helper_running() {
    crate::win_native::spawn_nowplaying_thread();
}

#[cfg(target_os = "windows")]
fn ensure_sysbeat_helper_running() {
    crate::win_native::spawn_sysbeat_thread();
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
        let mut active_cover_id = String::new();
        let mut last_art_dims: Option<(u32, u32)> = None;
        let mut last_track_key = String::new();
        let mut cached_media_class: Option<(String, &'static str, &'static str)> = None;
        #[cfg(target_os = "macos")]
        let mut mac_fb_key = String::new();
        #[cfg(target_os = "macos")]
        let mut mac_fb_elapsed: f64 = 0.0;
        #[cfg(target_os = "macos")]
        let mut mac_fb_last_tick = std::time::Instant::now();
        #[cfg(target_os = "macos")]
        let mut mac_fb_last_sound_at: Option<std::time::Instant> = None;
        let lyric_slot: Arc<Mutex<(String, Vec<(f64, String)>)>> =
            Arc::new(Mutex::new((String::new(), Vec::new())));
        let meta_slot: Arc<Mutex<(String, Option<f64>, Option<(String, Vec<u8>)>)>> =
            Arc::new(Mutex::new((String::new(), None, None)));
        let mut interval = tokio::time::interval(Duration::from_millis(500));
        let mut watchdog_ticks: u32 = 0;

        loop {
            interval.tick().await;
            watchdog_ticks = watchdog_ticks.wrapping_add(1);
            if watchdog_ticks % 10 == 0 {
                ensure_nowplaying_helper_running();
            }
            let now = now_secs();

            #[cfg(target_os = "windows")]
            let mut media_target = None;
            #[allow(unused_mut)]
            let mut maybe_raw_and_art: Option<(RawNowPlaying, Option<Vec<u8>>)> = {
                #[cfg(target_os = "windows")]
                {
                    crate::win_native::latest_now_playing().map(|s| {
                        media_target = s.target;
                        (s.raw, s.art_bytes)
                    })
                }
                #[cfg(not(target_os = "windows"))]
                {
                    fs::read_to_string(now_playing_json_path())
                        .ok()
                        .and_then(|raw_txt| serde_json::from_str::<RawNowPlaying>(&raw_txt).ok())
                        .map(|raw| (raw, None))
                }
            };

            #[cfg(target_os = "macos")]
            {
                let mr_playing = maybe_raw_and_art
                    .as_ref()
                    .map(|(r, _)| {
                        let stale = r.updated_at > 0.0 && (now - r.updated_at) > 30.0;
                        let has_sig = !r.title.trim().is_empty()
                            || (!r.client_name.trim().is_empty()
                                || !r.client_bundle.trim().is_empty()
                                || !r.media_type.trim().is_empty());
                        has_sig && !stale && r.is_playing
                    })
                    .unwrap_or(false);
                if !mr_playing {
                    if let Some((client, title, wname, raw_active)) =
                        macos_detect_desktop_video_fallback()
                    {
                        let cur_key = format!("{}|{}", client, title);
                        if cur_key != mac_fb_key {
                            mac_fb_key = cur_key;
                            mac_fb_elapsed = 0.0;
                            mac_fb_last_sound_at = if raw_active {
                                Some(std::time::Instant::now())
                            } else {
                                None
                            };
                        } else if raw_active {
                            mac_fb_last_sound_at = Some(std::time::Instant::now());
                        }
                        let active = if raw_active {
                            true
                        } else {
                            mac_fb_last_sound_at
                                .map(|t0| t0.elapsed() < Duration::from_millis(3500))
                                .unwrap_or(false)
                        };
                        let mr_has_track = maybe_raw_and_art
                            .as_ref()
                            .map(|(r, _)| {
                                let stale = r.updated_at > 0.0 && (now - r.updated_at) > 30.0;
                                let has_sig = !r.title.trim().is_empty()
                                    || ((r.is_playing || r.duration > 0.0)
                                        && (!r.client_name.trim().is_empty()
                                            || !r.client_bundle.trim().is_empty()
                                            || !r.media_type.trim().is_empty()));
                                has_sig && !stale
                            })
                            .unwrap_or(false);
                        if active || !mr_has_track {
                            let dt = mac_fb_last_tick.elapsed().as_secs_f64().clamp(0.0, 3.0);
                            mac_fb_last_tick = std::time::Instant::now();
                            if active {
                                mac_fb_elapsed += dt;
                            }
                            maybe_raw_and_art = Some((
                                RawNowPlaying {
                                    is_playing: active,
                                    title,
                                    artist: String::new(),
                                    album: String::new(),
                                    duration: 0.0,
                                    elapsed: mac_fb_elapsed,
                                    rate: if active { 1.0 } else { 0.0 },
                                    ts: now,
                                    art_hash: String::new(),
                                    client_bundle: client.clone(),
                                    client_name: client,
                                    media_type: "video".into(),
                                    window_title: wname,
                                    updated_at: now,
                                },
                                None,
                            ));
                        }
                    } else {
                        mac_fb_last_sound_at = None;
                        mac_fb_last_tick = std::time::Instant::now();
                    }
                } else {
                    mac_fb_key.clear();
                    mac_fb_elapsed = 0.0;
                    mac_fb_last_sound_at = None;
                    mac_fb_last_tick = std::time::Instant::now();
                }
            }

            if let Some((mut raw, native_art_bytes)) = maybe_raw_and_art {
                {
                    let stale = raw.updated_at > 0.0 && (now - raw.updated_at) > 30.0;
                    let has_media_signal = !raw.title.trim().is_empty()
                        || ((raw.is_playing || raw.duration > 0.0)
                            && (!raw.client_name.trim().is_empty()
                                || !raw.client_bundle.trim().is_empty()
                                || !raw.media_type.trim().is_empty()));
                    let has_track = has_media_signal && !stale;
                    if has_track && raw.title.trim().is_empty() {
                        #[cfg(target_os = "macos")]
                        if let Some((_, fb_title, fb_wname, _)) = macos_detect_desktop_video_fallback() {
                            if !fb_title.trim().is_empty() {
                                raw.title = fb_title;
                            }
                            if raw.window_title.trim().is_empty() && !fb_wname.trim().is_empty() {
                                raw.window_title = fb_wname;
                            }
                        }
                        if raw.title.trim().is_empty() {
                            if !raw.client_name.trim().is_empty() {
                                raw.title = raw.client_name.trim().to_string();
                            } else {
                                raw.title = "正在播放".into();
                            }
                        }
                    }
                    if has_track
                        && raw.window_title.trim().is_empty()
                        && is_browser_client(&raw.client_bundle, &raw.client_name)
                    {
                        raw.window_title = macos_browser_window_title(
                            &raw.client_bundle,
                            &raw.client_name,
                            &raw.title,
                        );
                    }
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
                    if has_cover && raw.art_hash != active_cover_id {
                        let loaded_bytes = native_art_bytes
                            .or_else(|| fs::read(now_playing_art_path()).ok());
                        if let Some(bytes) = loaded_bytes {
                            if !bytes.is_empty() {
                                last_art_dims = parse_image_dimensions(&bytes);
                                st_meta.set_music_cover(bytes);
                                active_cover_id = raw.art_hash.clone();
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
                        resolve_media_classification(&raw, last_art_dims, &mut cached_media_class)
                    } else {
                        cached_media_class = None;
                        ("none", "")
                    };

                    let track_key = format!("{}|{}|{}", media_kind, raw.artist, raw.title);
                    if track_key != last_track_key {
                        last_track_key = track_key.clone();
                        if let Ok(mut guard) = meta_slot.lock() {
                            *guard = (track_key.clone(), None, None);
                        }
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
                            if has_track && (!has_cover || raw.duration <= 0.0) {
                                let meta_bg = meta_slot.clone();
                                let artist_bg = raw.artist.clone();
                                let title_bg = raw.title.clone();
                                let key_bg = track_key.clone();
                                let need_cover = !has_cover;
                                tokio::task::spawn_blocking(move || {
                                    let (dur_opt, cover_opt) =
                                        fetch_online_track_meta_blocking(&artist_bg, &title_bg);
                                    let cover_entry = if need_cover {
                                        cover_opt.map(|bytes| {
                                            let mut h: u64 = 0xcbf29ce484222325;
                                            for b in key_bg.as_bytes() {
                                                h ^= *b as u64;
                                                h = h.wrapping_mul(0x100000001b3);
                                            }
                                            (format!("web_{:016x}", h), bytes)
                                        })
                                    } else {
                                        None
                                    };
                                    if let Ok(mut guard) = meta_bg.lock() {
                                        if guard.0 == key_bg {
                                            guard.1 = dur_opt;
                                            guard.2 = cover_entry;
                                        }
                                    }
                                });
                            }
                        } else if let Ok(mut guard) = lyric_slot.lock() {
                            *guard = (track_key.clone(), Vec::new());
                        }
                    }

                    let (online_dur, online_cover) = if media_kind == "music" {
                        meta_slot
                            .lock()
                            .ok()
                            .filter(|g| g.0 == last_track_key)
                            .map(|g| (g.1, g.2.clone()))
                            .unwrap_or((None, None))
                    } else {
                        (None, None)
                    };
                    let effective_duration = if raw.duration > 0.0 {
                        raw.duration
                    } else {
                        online_dur.unwrap_or(0.0)
                    };
                    if effective_duration > 0.0 {
                        elapsed = elapsed.min(effective_duration);
                    }
                    let (effective_has_cover, effective_cover_id) = if has_cover {
                        (true, raw.art_hash)
                    } else if let Some((cid, bytes)) = online_cover {
                        if cid != active_cover_id {
                            st_meta.set_music_cover(bytes);
                            active_cover_id = cid.clone();
                        }
                        (true, cid)
                    } else {
                        (false, String::new())
                    };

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

                    let music = MusicState {
                        state: m_state.into(),
                        title: raw.title,
                        artist: raw.artist,
                        album: raw.album,
                        duration: effective_duration,
                        elapsed,
                        index: 0,
                        queue_len: if has_track { 1 } else { 0 },
                        lyrics: cached_lyrics,
                        has_cover: effective_has_cover,
                        cover_id: effective_cover_id,
                        ts: now,
                        client_name: raw.client_name,
                        media_kind: media_kind.into(),
                        video_platform: video_platform.into(),
                    };
                    #[cfg(target_os = "windows")]
                    crate::win_native::publish_music(media_target.filter(|_| has_track), || {
                        st_meta.set_music_state(music);
                    });
                    #[cfg(not(target_os = "windows"))]
                    st_meta.set_music_state(music);
                }
            }
        }
    });

    // 2. High-frequency FFT beat sync (30fps push into broadcast channel)
    let st_vol = state.clone();
    tokio::spawn(async move {
        let mut previous = None;
        let mut initial = true;
        let mut interval = tokio::time::interval(Duration::from_millis(1200));
        loop {
            interval.tick().await;
            let res = tokio::task::spawn_blocking(|| {
                (read_default_output_device(), read_system_volume())
            })
            .await;
            if let Ok((device, level)) = res {
                if device.is_none() && level.is_none() {
                    continue;
                }
                let mut state = st_vol.get_system_volume();
                let (changed, dev_changed) =
                    update_output(&mut state, &mut previous, device, level);
                if !initial && !changed {
                    continue;
                }
                state.ts = now_secs();
                let dev = state.output_device.clone();
                let out_kind = state.output_kind.clone();
                st_vol.set_system_volume(state, !initial);
                initial = false;
                if dev_changed && st_vol.get_sensing().peripherals {
                    st_vol.emit_ambient_notice(xiaoju_core::AmbientNotice {
                        id: format!("audio-{}", (now_secs() * 1000.0) as u64),
                        kind: "audio_switch".into(),
                        priority: 1,
                        title: format!("音频已切换 · {}", dev),
                        subtitle: if out_kind == "headphones" {
                            "耳机模式".into()
                        } else {
                            "系统输出".into()
                        },
                        action_kind: String::new(),
                        action_payload: String::new(),
                        ttl_ms: 3600,
                        cooldown_key: "audio_switch".into(),
                        cooldown_sec: 3,
                        ts: now_secs(),
                    });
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
            let maybe_beat: Option<LiveBeat> = {
                #[cfg(target_os = "windows")]
                {
                    crate::win_native::latest_live_beat()
                }
                #[cfg(not(target_os = "windows"))]
                {
                    fs::read_to_string(live_beat_json_path())
                        .ok()
                        .and_then(|beat_txt| serde_json::from_str::<LiveBeat>(&beat_txt).ok())
                }
            };
            if let Some(beat) = maybe_beat {
                if beat.ts > 0.0
                    && (beat.ts - last_beat_ts).abs() > 0.001
                    && (now - beat.ts).abs() <= 5.0
                {
                    last_beat_ts = beat.ts;
                    state.set_live_beat(beat);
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
        let mut mic_mute_poll_ticks: u32 = 0;
        let mut cam_poll_ticks: u32 = 0;
        let mut cached_cam_in_use = false;
        let mut last_state_key = (String::from("idle"), String::new(), false, false);
        let mut interval = tokio::time::interval(Duration::from_millis(100));

        loop {
            interval.tick().await;
            let now = now_secs();
            cam_poll_ticks = cam_poll_ticks.wrapping_add(1);
            if cam_poll_ticks % 10 == 1 {
                cached_cam_in_use = macos_any_camera_in_use();
            }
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
            } else if cached_cam_in_use {
                ("meeting", "视频通话", false)
            } else if wt_voice {
                ("dictation", "微信输入法", true)
            } else if fn_held {
                ("dictation", "语音输入", true)
            } else {
                ("idle", "", false)
            };

            let key = (mode.to_string(), app.to_string(), mic_in_use, cached_cam_in_use);
            if key != last_state_key {
                last_state_key = key;
                let mic_muted = if mode == "meeting" {
                    mic_mute_poll_ticks = 0;
                    tokio::task::spawn_blocking(read_system_mic_muted)
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| st_dict.get_mic_activity().mic_muted)
                } else {
                    st_dict.get_mic_activity().mic_muted
                };
                st_dict.set_mic_activity(
                    MicActivityState {
                        mode: mode.into(),
                        app: app.into(),
                        mic_in_use,
                        camera_in_use: cached_cam_in_use,
                        mic_muted,
                        ts: now,
                    },
                    true,
                );
            } else if mode == "meeting" {
                mic_mute_poll_ticks += 1;
                if mic_mute_poll_ticks >= 15 {
                    mic_mute_poll_ticks = 0;
                    if let Ok(Some(muted)) = tokio::task::spawn_blocking(read_system_mic_muted).await {
                        if muted != st_dict.get_mic_activity().mic_muted {
                            st_dict.set_mic_muted(muted, true);
                        }
                    }
                }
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
        let mut paused_by_mode: Option<(String, crate::win_native::MediaTarget)> = None;
        let mut last_state_key = (String::from("idle"), String::new(), false, false);
        let mut interval = tokio::time::interval(Duration::from_millis(1200));
        loop {
            interval.tick().await;
            if let Ok(Some(mut ma)) = tokio::task::spawn_blocking(read_windows_mic_camera_activity).await {
                if ma.mode == "meeting" {
                    ma.mic_muted = tokio::task::spawn_blocking(read_system_mic_muted)
                        .await
                        .ok()
                        .flatten()
                        .unwrap_or_else(|| st_dict.get_mic_activity().mic_muted);
                } else {
                    ma.mic_muted = st_dict.get_mic_activity().mic_muted;
                }
                let key = (ma.mode.clone(), ma.app.clone(), ma.mic_in_use, ma.camera_in_use);
                if key != last_state_key || ma.mic_muted != st_dict.get_mic_activity().mic_muted {
                    last_state_key = key;
                    st_dict.set_mic_activity(ma.clone(), true);
                }
                if ma.mode != "idle" {
                    if paused_by_mode.is_none() {
                        let ms = st_dict.get_music_state();
                        if ms.state == "playing" && ms.media_kind != "none" {
                            if let Some(target) = crate::win_native::MediaTarget::displayed() {
                                if target.command("auto_pause") {
                                    paused_by_mode = Some((ma.mode.clone(), target));
                                }
                            }
                        }
                    }
                } else if let Some((prev_mode, target)) = paused_by_mode.take() {
                    if prev_mode == "dictation" {
                        let _ = target.command("auto_resume");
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
        let mut screen_time_ticks: u32 = 0;
        loop {
            interval.tick().await;
            #[cfg(target_os = "macos")]
            let res = tokio::task::spawn_blocking(read_macos_foreground_app).await;
            #[cfg(target_os = "windows")]
            let res = tokio::task::spawn_blocking(read_windows_foreground_app).await;

            if let Ok(Some(fa)) = res {
                screen_time_ticks = screen_time_ticks.wrapping_add(1);
                if screen_time_ticks % 5 == 0 {
                    let (present, locked) = st_fg
                        .inner
                        .read()
                        .map(|g| (g.present, g.screen_locked))
                        .unwrap_or((false, true));
                    if present && !locked {
                        crate::daily_report::record_fg_category_secs(&fa.category, 6);
                    }
                }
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

        let yt_via_window = RawNowPlaying {
            client_name: "Google Chrome".into(),
            title: "Can GPT-6.3 Astra Animate Characters in Blender?".into(),
            artist: "Aidan Stanik".into(),
            window_title: "Can GPT-6.3 Astra Animate Characters in Blender? - YouTube".into(),
            ..Default::default()
        };
        assert_eq!(classify_media(&yt_via_window, Some((1280, 720))), ("video", "youtube"));
    }

    #[test]
    fn test_browser_window_title_matching_and_platform_cache() {
        assert!(browser_owner_matches_client("Google Chrome", "com.google.Chrome", "Google Chrome"));
        assert!(browser_owner_matches_client("chrome.exe", "Google Chrome", "Google Chrome"));
        assert!(browser_owner_matches_client("msedge.exe", "Microsoft Edge", "Microsoft Edge"));
        assert!(!browser_owner_matches_client("Safari", "com.google.Chrome", "Google Chrome"));

        let wins = vec![
            "GitHub - xiaoju-desk-app".to_string(),
            "Can GPT-6.3 Astra Animate Characters in Blender? - YouTube - Google Chrome".to_string(),
            "首页 - 哔哩哔哩".to_string(),
        ];
        assert_eq!(
            pick_best_browser_window_title(&wins, "Can GPT-6.3 Astra Animate Characters in Blender?"),
            "Can GPT-6.3 Astra Animate Characters in Blender? - YouTube - Google Chrome"
        );

        // Multiple unrelated video windows without matching media title -> do not guess
        let ambiguous = vec![
            "Foo - YouTube".to_string(),
            "Bar - 哔哩哔哩".to_string(),
        ];
        assert_eq!(pick_best_browser_window_title(&ambiguous, "Completely Different Video"), "");

        // Single unambiguous video platform window fallback
        let single_plat = vec![
            "GitHub".to_string(),
            "Watch - YouTube".to_string(),
        ];
        assert_eq!(pick_best_browser_window_title(&single_plat, "Short"), "Watch - YouTube");

        // Cached platform persists when user switches browser tabs while video keeps playing
        let mut cache = None;
        let active_tab = RawNowPlaying {
            client_name: "Google Chrome".into(),
            title: "Can GPT-6.3 Astra Animate Characters in Blender?".into(),
            artist: "Aidan Stanik".into(),
            window_title: "Can GPT-6.3 Astra Animate Characters in Blender? - YouTube".into(),
            ..Default::default()
        };
        assert_eq!(
            resolve_media_classification(&active_tab, Some((1280, 720)), &mut cache),
            ("video", "youtube")
        );

        let background_tab = RawNowPlaying {
            window_title: String::new(),
            ..active_tab.clone()
        };
        assert_eq!(
            resolve_media_classification(&background_tab, Some((1280, 720)), &mut cache),
            ("video", "youtube")
        );

        // Switching to a new video clears stale platform cache
        let next_video = RawNowPlaying {
            client_name: "Google Chrome".into(),
            title: "Another Video".into(),
            artist: "Other".into(),
            window_title: String::new(),
            ..Default::default()
        };
        assert_eq!(
            resolve_media_classification(&next_video, Some((1280, 720)), &mut cache),
            ("video", "video")
        );
    }

    #[test]
    fn test_parse_win_desktop_media_window_potplayer_and_others() {
        // PotPlayer playing a movie (with and without timecode prefix)
        assert_eq!(
            parse_win_desktop_media_window("potplayermini64.exe", "Interstellar.2014.4K.mkv - PotPlayer"),
            Some(("PotPlayer", "video", "Interstellar.2014.4K.mkv".into(), String::new()))
        );
        assert_eq!(
            parse_win_desktop_media_window("potplayer64.exe", "[00:12/02:49] Dune.Part.Two.mp4 - PotPlayer"),
            Some(("PotPlayer", "video", "Dune.Part.Two.mp4".into(), String::new()))
        );
        // Idle PotPlayer window should NOT trigger video mode
        assert_eq!(parse_win_desktop_media_window("potplayermini64.exe", "PotPlayer"), None);
        // Elevated PotPlayer where exe basename is unavailable -> fallback by window suffix
        assert_eq!(
            parse_win_desktop_media_window("", "Avatar.2009.mkv - PotPlayer"),
            Some(("PotPlayer", "video", "Avatar.2009.mkv".into(), String::new()))
        );

        // VLC & MPC-HC
        assert_eq!(
            parse_win_desktop_media_window("vlc.exe", "demo.mp4 - VLC media player"),
            Some(("VLC", "video", "demo.mp4".into(), String::new()))
        );
        assert_eq!(parse_win_desktop_media_window("vlc.exe", "VLC media player"), None);
        assert_eq!(
            parse_win_desktop_media_window("mpc-hc64.exe", "Episode01.mkv - MPC-HC"),
            Some(("MPC-HC", "video", "Episode01.mkv".into(), String::new()))
        );

        // Domestic desktop video clients
        assert_eq!(
            parse_win_desktop_media_window("bilibili.exe", "用废旧手机做桌宠_哔哩哔哩_bilibili"),
            Some(("哔哩哔哩", "video", "用废旧手机做桌宠".into(), String::new()))
        );
        assert_eq!(parse_win_desktop_media_window("qqlive.exe", "腾讯视频"), None);
        assert_eq!(
            parse_win_desktop_media_window("qqlive.exe", "三体 第1集 - 腾讯视频"),
            Some(("腾讯视频", "video", "三体 第1集".into(), String::new()))
        );

        // Music player still parsed properly
        assert_eq!(
            parse_win_desktop_media_window("cloudmusic.exe", "晴天 - 周杰伦 - 网易云音乐"),
            Some(("网易云音乐", "music", "晴天".into(), "周杰伦".into()))
        );

        // Verify classify_media maps PotPlayer to ("video", "cinema")
        let pot = RawNowPlaying {
            client_name: "PotPlayer".into(),
            client_bundle: "PotPlayer".into(),
            media_type: "video".into(),
            title: "Interstellar.2014.4K.mkv".into(),
            window_title: "Interstellar.2014.4K.mkv - PotPlayer".into(),
            ..Default::default()
        };
        assert_eq!(classify_media(&pot, None), ("video", "cinema"));
    }

    #[test]
    fn test_parse_macos_desktop_video_window() {
        assert_eq!(
            parse_macos_desktop_video_window("mpv", "Oppenheimer.2023.mkv - mpv"),
            Some(("mpv", "Oppenheimer.2023.mkv".into()))
        );
        assert_eq!(parse_macos_desktop_video_window("mpv", "No file - mpv"), None);
        assert_eq!(
            parse_macos_desktop_video_window("VLC", "demo.mp4 - VLC media player"),
            Some(("VLC", "demo.mp4".into()))
        );
        assert_eq!(parse_macos_desktop_video_window("VLC", "VLC media player"), None);
        assert_eq!(
            parse_macos_desktop_video_window("Movist Pro", "Blade.Runner.2049.mkv"),
            Some(("Movist", "Blade.Runner.2049.mkv".into()))
        );
        assert_eq!(
            parse_macos_desktop_video_window("腾讯视频", "庆余年 第2集 - 腾讯视频"),
            Some(("腾讯视频", "庆余年 第2集".into()))
        );
        assert_eq!(parse_macos_desktop_video_window("腾讯视频", "腾讯视频"), None);
        assert_eq!(
            parse_macos_desktop_video_window("Safari", "Anything - YouTube"),
            Some(("Safari", "Anything - YouTube".into()))
        );
        assert_eq!(
            parse_macos_desktop_video_window("Google Chrome", "桌面改造分享 - 小红书"),
            Some(("Google Chrome", "桌面改造分享 - 小红书".into()))
        );
        assert_eq!(
            parse_macos_desktop_video_window("Google Chrome", "GitHub - xiaoju-desk-app"),
            None
        );
        assert_eq!(
            parse_win_desktop_media_window("chrome.exe", "桌面改造分享 - 小红书 - Google Chrome"),
            Some(("Google Chrome", "video", "桌面改造分享 - 小红书".into(), String::new()))
        );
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
    fn output_switch_without_volume_keeps_last_reading() {
        let mut state = SystemVolumeState::default();
        let mut previous = None;
        let device = |name: &str, id: &str| {
            Some(OutputDevice {
                name: name.into(),
                id: Some(id.into()),
            })
        };
        assert_eq!(
            update_output(
                &mut state,
                &mut previous,
                device("Speaker", "a"),
                Some((37, true))
            ),
            (true, false)
        );
        assert_eq!(
            update_output(&mut state, &mut previous, device("HDMI", "b"), None),
            (true, true)
        );
        assert_eq!(
            (&*state.output_device, &*state.output_kind),
            ("HDMI", "hdmi")
        );
        assert_eq!((state.volume, state.muted), (37, true));
        assert_eq!(
            update_output(&mut state, &mut previous, device("HDMI", "b"), None),
            (false, false)
        );
        assert_eq!(
            update_output(&mut state, &mut previous, device("HDMI", "c"), None),
            (true, true)
        );
        assert_eq!(
            update_output(&mut state, &mut previous, None, Some((16, false))),
            (true, false)
        );
        assert_eq!(state.output_device, "HDMI");
        assert_eq!(
            update_output(
                &mut state,
                &mut previous,
                device("Speaker", "a"),
                Some((37, true))
            ),
            (true, true)
        );
        assert_eq!((state.volume, state.muted), (37, true));
    }

    #[test]
    fn fixed_level_output_is_detected_on_startup() {
        let mut state = SystemVolumeState::default();
        let mut previous = None;
        let d = OutputDevice {
            name: "Display".into(),
            id: None,
        };
        assert_eq!(
            update_output(&mut state, &mut previous, Some(d), None),
            (true, false)
        );
        assert_eq!(state.output_device, "Display");
        assert_eq!(state.output_kind, "hdmi");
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
        assert_eq!(classify_mic_app("com.tencent.meeting"), Some(("meeting", "腾讯会议")));
        assert_eq!(classify_mic_app("com.tencent.WeWorkMac"), Some(("meeting", "企业微信")));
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
        assert_eq!(classify_foreground_app("Microsoft PowerPoint", "com.microsoft.Powerpoint"), "reading");
        assert_eq!(classify_foreground_app("POWERPNT", "POWERPNT.EXE"), "reading");
        assert_eq!(classify_foreground_app("EXCEL", "EXCEL.EXE"), "reading");
        assert_eq!(classify_foreground_app("Keynote", "com.apple.iWork.Keynote"), "reading");
        assert_eq!(classify_foreground_app("wpp", "wpp.exe"), "reading");
        assert_eq!(classify_foreground_app("et", "et.exe"), "reading");
        assert_eq!(classify_foreground_app("XMind", "XMind.exe"), "reading");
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
            icon_key: "".into(),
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
