use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::state::{now_secs, AppState};

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.as_bytes() {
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

async fn open_uri(uri: &str, background: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("/usr/bin/open");
        if background {
            cmd.arg("-g");
        }
        cmd.arg(uri)
            .output()
            .await
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    #[cfg(target_os = "windows")]
    {
        let _ = background;
        let uri_owned = uri.to_string();
        tokio::task::spawn_blocking(move || crate::win_native::open_shell_target(&uri_owned))
            .await
            .unwrap_or(false)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (uri, background);
        false
    }
}

async fn curl_json_get(url: &str, referer: Option<&str>) -> Option<Value> {
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let mut cmd = Command::new(curl_bin);
    cmd.args(["-fsSL", "--max-time", "6", "-A", "Mozilla/5.0"]);
    if let Some(r) = referer {
        cmd.args(["-H", &format!("Referer: {}", r)]);
    }
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.arg(url).output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

async fn curl_json_post(url: &str, body: &Value) -> Option<Value> {
    let curl_bin = if cfg!(target_os = "windows") { "curl.exe" } else { "/usr/bin/curl" };
    let mut cmd = Command::new(curl_bin);
    cmd.args([
        "-fsSL",
        "--max-time",
        "6",
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
        "-A",
        "Mozilla/5.0",
        "--data-binary",
        "@-",
        url,
    ])
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(body.to_string().as_bytes()).await;
    }
    let out = child.wait_with_output().await.ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DetectedMusicPlayer {
    pub id: String,
    pub label: String,
    pub installed: bool,
    pub is_web: bool,
}

#[cfg(target_os = "macos")]
fn has_macos_app(names: &[&str]) -> bool {
    let mut roots = vec![
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
    ];
    if let Some(h) = dirs::home_dir() {
        roots.push(h.join("Applications"));
    }
    for root in roots {
        for name in names {
            if root.join(name).exists() {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn win_registry_has_any_keyword(keywords: &[&str]) -> bool {
    use std::ffi::c_void;

    const HKEY_CURRENT_USER: *mut c_void = 0x8000_0001usize as *mut c_void;
    const HKEY_LOCAL_MACHINE: *mut c_void = 0x8000_0002usize as *mut c_void;
    const KEY_READ: u32 = 0x20019;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;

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

    unsafe fn read_reg_string(hkey: *mut c_void, val_name: &[u16]) -> Option<String> {
        let mut rtype: u32 = 0;
        let mut len: u32 = 0;
        if RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut rtype,
            std::ptr::null_mut(),
            &mut len,
        ) != 0
            || len < 2
            || len > 2048
            || (rtype != REG_SZ && rtype != REG_EXPAND_SZ)
        {
            return None;
        }
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        if RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut rtype,
            buf.as_mut_ptr() as *mut u8,
            &mut len,
        ) != 0
        {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }

    let roots: [(*mut c_void, &str); 4] = [
        (HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"Software\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"Software\Microsoft\Windows\CurrentVersion\App Paths"),
    ];
    let disp_w = to_wide("DisplayName");

    for (hive, sub) in roots {
        let sub_w = to_wide(sub);
        let mut hparent: *mut c_void = std::ptr::null_mut();
        let opened = unsafe { RegOpenKeyExW(hive, sub_w.as_ptr(), 0, KEY_READ, &mut hparent) };
        if opened != 0 || hparent.is_null() {
            continue;
        }
        let mut idx = 0u32;
        let mut name_buf = [0u16; 256];
        let mut found = false;
        loop {
            let mut nlen = name_buf.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    hparent,
                    idx,
                    name_buf.as_mut_ptr(),
                    &mut nlen,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc != 0 {
                break;
            }
            idx += 1;
            let key_name = String::from_utf16_lossy(&name_buf[..nlen as usize]);
            let key_low = key_name.to_lowercase();
            if keywords.iter().any(|k| key_low.contains(k)) {
                found = true;
                break;
            }
            let kw = to_wide(&key_name);
            let mut hsub: *mut c_void = std::ptr::null_mut();
            if unsafe { RegOpenKeyExW(hparent, kw.as_ptr(), 0, KEY_READ, &mut hsub) } == 0
                && !hsub.is_null()
            {
                if let Some(dn) = unsafe { read_reg_string(hsub, &disp_w) } {
                    let dn_low = dn.to_lowercase();
                    if keywords.iter().any(|k| dn_low.contains(k)) {
                        found = true;
                    }
                }
                unsafe { RegCloseKey(hsub) };
            }
            if found {
                break;
            }
        }
        unsafe { RegCloseKey(hparent) };
        if found {
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn win_has_any_path(rel_paths: &[&str]) -> bool {
    let mut bases: Vec<PathBuf> = Vec::new();
    for env_key in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA", "APPDATA"] {
        if let Ok(v) = std::env::var(env_key) {
            bases.push(PathBuf::from(v));
        }
    }
    bases.push(PathBuf::from(r"C:\"));
    bases.push(PathBuf::from(r"D:\"));
    for b in bases {
        for r in rel_paths {
            if b.join(r).exists() {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn win_has_msix_prefix(prefix: &str) -> bool {
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let pkgs = PathBuf::from(local).join("Packages");
        if let Ok(rd) = fs::read_dir(pkgs) {
            let p_low = prefix.to_lowercase();
            for ent in rd.flatten() {
                if let Some(name) = ent.file_name().to_str() {
                    if name.to_lowercase().starts_with(&p_low) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Detect which desktop players with true one-shot autoplay support are actually installed.
/// (Currently Apple Music via AppleScript & Metrolist via deep link on macOS; other players
/// are still automatically mirrored to OLED via system MediaRemote / SMTC when playing.)
pub fn detect_installed_music_players() -> Vec<DetectedMusicPlayer> {
    #[cfg(target_os = "macos")]
    {
        let mut list = vec![
            DetectedMusicPlayer {
                id: "apple_music".into(),
                label: "Apple Music".into(),
                installed: has_macos_app(&["Music.app"]),
                is_web: false,
            },
            DetectedMusicPlayer {
                id: "metrolist".into(),
                label: "Metrolist".into(),
                installed: has_macos_app(&["Metrolist.app"]),
                is_web: false,
            },
        ];
        list.retain(|p| p.installed);
        list
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

pub fn resolve_target_player(preferred: &str) -> &'static str {
    match preferred.trim().to_lowercase().as_str() {
        "apple_music" => return "apple_music",
        "spotify" => return "spotify",
        "netease" => return "netease",
        "qqmusic" => return "qqmusic",
        "metrolist" => return "metrolist",
        "youtube_music" => return "youtube_music",
        _ => {}
    }

    let detected = detect_installed_music_players();
    if let Some(first_native) = detected.first() {
        return match first_native.id.as_str() {
            "netease" => "netease",
            "qqmusic" => "qqmusic",
            "spotify" => "spotify",
            "apple_music" => "apple_music",
            "metrolist" => "metrolist",
            _ => "none",
        };
    }
    "none"
}

fn find_first_ytm_id(val: &Value, key: &str) -> Option<String> {
    match val {
        Value::Object(map) => {
            if let Some(s) = map.get(key).and_then(|v| v.as_str()) {
                if !s.is_empty() {
                    return Some(s.to_string());
                }
            }
            for v in map.values() {
                if let Some(found) = find_first_ytm_id(v, key) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_first_ytm_id(v, key) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

async fn search_ytm_url(query: &str, is_album: bool) -> Option<String> {
    let scheme = "https";
    let host = "music.youtube.com";
    let endpoint = format!("{}://{}/youtubei/v1/search?prettyPrint=false", scheme, host);
    let params = if is_album {
        "EgWKAQIYAWoMEAMQBBAJEAoQBRAV"
    } else {
        "EgWKAQIIAWoMEAMQBBAJEAoQBRAV"
    };
    let payload = json!({
        "context": {
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": "1.20241118.01.00",
                "hl": "zh-CN",
                "gl": "HK"
            }
        },
        "query": query,
        "params": params
    });
    let val = curl_json_post(&endpoint, &payload).await?;
    if is_album {
        if let Some(pid) = find_first_ytm_id(&val, "playlistId") {
            return Some(format!("{}://{}/playlist?list={}", scheme, host, url_encode(&pid)));
        }
        if let Some(bid) = find_first_ytm_id(&val, "browseId") {
            return Some(format!("{}://{}/browse/{}", scheme, host, url_encode(&bid)));
        }
    }
    if let Some(vid) = find_first_ytm_id(&val, "videoId") {
        return Some(format!("{}://{}/watch?v={}", scheme, host, url_encode(&vid)));
    }
    None
}

async fn play_netease(query: &str, is_album: bool) -> Value {
    let scheme = "https";
    let host = "music.163.com";
    let referer = format!("{}://{}/", scheme, host);
    let search_type = if is_album { 10 } else { 1 };
    let api = format!(
        "{}://{}/api/search/get/web?s={}&type={}&limit=3",
        scheme,
        host,
        url_encode(query),
        search_type
    );
    if let Some(val) = curl_json_get(&api, Some(&referer)).await {
        let arr_key = if is_album { "albums" } else { "songs" };
        if let Some(first) = val
            .get("result")
            .and_then(|r| r.get(arr_key))
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
        {
            if let Some(id) = first.get("id").and_then(|v| v.as_i64()) {
                let name = first.get("name").and_then(|v| v.as_str()).unwrap_or(query);
                let kind = if is_album { "album" } else { "song" };
                let deep = format!("orpheus://{}/{}", kind, id);
                if open_uri(&deep, false).await {
                    return json!({
                        "ok": true,
                        "player": "netease",
                        "kind": kind,
                        "title": name,
                        "message": format!("已在网易云音乐打开「{}」", name)
                    });
                }
                let web = format!("{}://{}/#/{}?id={}", scheme, host, kind, id);
                let _ = open_uri(&web, false).await;
                return json!({ "ok": true, "player": "netease", "title": name });
            }
        }
    }
    let fallback = format!("{}://{}/#/search/m/?s={}", scheme, host, url_encode(query));
    let _ = open_uri(&fallback, false).await;
    json!({ "ok": true, "player": "netease", "query": query, "message": "已为你打开网易云搜索页" })
}

async fn play_qqmusic(query: &str, is_album: bool) -> Value {
    let scheme = "https";
    let search_host = "c.y.qq.com";
    let web_host = "y.qq.com";
    let referer = format!("{}://{}/", scheme, web_host);
    let api = format!(
        "{}://{}/soso/fcgi-bin/client_search_cp?p=1&n=3&w={}&format=json",
        scheme,
        search_host,
        url_encode(query)
    );
    if let Some(val) = curl_json_get(&api, Some(&referer)).await {
        if let Some(first) = val
            .pointer("/data/song/list")
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
        {
            if is_album {
                if let Some(amid) = first.get("albummid").and_then(|v| v.as_str()) {
                    let aname = first.get("albumname").and_then(|v| v.as_str()).unwrap_or(query);
                    let web = format!("{}://{}/n/ryqq/albumDetail/{}", scheme, web_host, url_encode(amid));
                    let _ = open_uri(&web, false).await;
                    return json!({ "ok": true, "player": "qqmusic", "kind": "album", "title": aname });
                }
            }
            if let Some(smid) = first.get("songmid").and_then(|v| v.as_str()) {
                let sname = first.get("songname").and_then(|v| v.as_str()).unwrap_or(query);
                let web = format!("{}://{}/n/ryqq/songDetail/{}", scheme, web_host, url_encode(smid));
                let _ = open_uri(&web, false).await;
                return json!({ "ok": true, "player": "qqmusic", "kind": "song", "title": sname });
            }
        }
    }
    let fallback = format!("{}://{}/n/ryqq/search?w={}", scheme, web_host, url_encode(query));
    let _ = open_uri(&fallback, false).await;
    json!({ "ok": true, "player": "qqmusic", "query": query, "message": "已为你打开 QQ 音乐搜索页" })
}

async fn play_apple_music(query: &str, is_album: bool) -> Value {
    #[cfg(target_os = "macos")]
    {
        let safe_q = query.replace('"', "").replace('\\', "");
        let cond = if is_album {
            format!("album contains \"{q}\" or artist contains \"{q}\"", q = safe_q)
        } else {
            format!("name contains \"{q}\" or artist contains \"{q}\"", q = safe_q)
        };
        let script = format!(
            "tell application \"Music\"\n\
               set foundTracks to (every track of library playlist 1 whose {cond})\n\
               if (count of foundTracks) > 0 then\n\
                 play (item 1 of foundTracks)\n\
                 return name of (item 1 of foundTracks)\n\
               else\n\
                 return \"\"\n\
               end if\n\
             end tell",
            cond = cond
        );
        if let Ok(out) = Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .output()
            .await
        {
            let matched = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if out.status.success() && !matched.is_empty() {
                return json!({
                    "ok": true,
                    "player": "apple_music",
                    "title": matched,
                    "message": format!("已在 Apple Music 播放「{}」", matched)
                });
            }
        }
    }
    let scheme = "https";
    let host = "music.apple.com";
    let web = format!("{}://{}/search?term={}", scheme, host, url_encode(query));
    let _ = open_uri(&web, false).await;
    json!({ "ok": true, "player": "apple_music", "query": query, "message": "已在 Apple Music 打开搜索" })
}

/// Unified player adapter supporting Apple Music, Spotify, NetEase, QQ Music, Metrolist, and YouTube Music.
pub async fn play_music_query(preferred: &str, query: &str, is_album: bool) -> Value {
    let q = query.trim();
    if q.is_empty() {
        return json!({ "ok": false, "error": "请告诉我歌名、歌手或专辑名" });
    }
    let album_mode = is_album || q.contains("专辑") || q.to_lowercase().contains("album");
    let clean_q = q
        .replace("最新专辑", "")
        .replace("新专辑", "")
        .replace("整张专辑", "")
        .replace("专辑", "")
        .trim()
        .to_string();
    let effective_q = if clean_q.is_empty() { q } else { &clean_q };

    let player = resolve_target_player(preferred);
    match player {
        "apple_music" => play_apple_music(effective_q, album_mode).await,
        "netease" => play_netease(effective_q, album_mode).await,
        "qqmusic" => play_qqmusic(effective_q, album_mode).await,
        "spotify" => {
            let uri = format!("spotify:search:{}", url_encode(effective_q));
            if open_uri(&uri, false).await {
                json!({ "ok": true, "player": "spotify", "query": effective_q, "message": "已在 Spotify 打开搜索结果" })
            } else {
                let scheme = "https";
                let web = format!("{}://open.spotify.com/search/{}", scheme, url_encode(effective_q));
                let _ = open_uri(&web, false).await;
                json!({ "ok": true, "player": "spotify", "query": effective_q })
            }
        }
        "metrolist" => {
            if let Some(yt_url) = search_ytm_url(effective_q, album_mode).await {
                let deep = format!("metrolist://open?url={}", url_encode(&yt_url));
                if open_uri(&deep, true).await {
                    return json!({
                        "ok": true,
                        "player": "metrolist",
                        "kind": if album_mode { "album" } else { "song" },
                        "query": effective_q,
                        "message": format!("已在 Metrolist 播放「{}」", effective_q)
                    });
                }
                let _ = open_uri(&yt_url, false).await;
                return json!({ "ok": true, "player": "youtube_music", "query": effective_q });
            }
            let scheme = "https";
            let web = format!("{}://music.youtube.com/search?q={}", scheme, url_encode(effective_q));
            let _ = open_uri(&web, false).await;
            json!({ "ok": true, "player": "metrolist", "query": effective_q })
        }
        "none" => {
            json!({
                "ok": false,
                "error": "本机未检测到支持语音点歌的音乐软件，你可以手动打开播放器放歌，副屏会自动同屏展示。"
            })
        }
        _ => {
            if let Some(yt_url) = search_ytm_url(effective_q, album_mode).await {
                let _ = open_uri(&yt_url, false).await;
                return json!({ "ok": true, "player": "youtube_music", "query": effective_q });
            }
            let scheme = "https";
            let web = format!("{}://music.youtube.com/search?q={}", scheme, url_encode(effective_q));
            let _ = open_uri(&web, false).await;
            json!({ "ok": true, "player": "youtube_music", "query": effective_q })
        }
    }
}

fn favorites_file_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".xiaoju-desk")
        .join("favorites.json")
}

/// Cross-platform favorite/like action:
/// 1. Native Apple Music `loved = true` when Apple Music is active on macOS.
/// 2. Always records into XiaoJu's universal local favorites list (`~/.xiaoju-desk/favorites.json`).
pub async fn favorite_current_track(state: &AppState) -> Value {
    let m = state.get_music_state();
    let title = m.title.trim().to_string();
    let artist = m.artist.trim().to_string();
    let album = m.album.trim().to_string();
    if title.is_empty() {
        return json!({ "ok": false, "error": "当前没有正在播放的歌曲" });
    }

    let mut native_loved = false;
    #[cfg(target_os = "macos")]
    {
        let script = "tell application \"Music\" to if player state is playing then set loved of current track to true";
        if let Ok(out) = Command::new("/usr/bin/osascript")
            .args(["-e", script])
            .output()
            .await
        {
            native_loved = out.status.success();
        }
    }

    let path = favorites_file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut items: Vec<Value> = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let exists = items.iter().any(|x| {
        x.get("title").and_then(|v| v.as_str()) == Some(title.as_str())
            && x.get("artist").and_then(|v| v.as_str()) == Some(artist.as_str())
    });
    if !exists {
        items.push(json!({
            "title": title,
            "artist": artist,
            "album": album,
            "ts": now_secs() as u64
        }));
        let _ = fs::write(
            &path,
            serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".into()),
        );
    }

    json!({
        "ok": true,
        "title": title,
        "artist": artist,
        "album": album,
        "native_loved": native_loved,
        "total_favorites": items.len(),
        "message": if native_loved {
            format!("已红心喜欢「{}」并加入小橘收藏歌单", title)
        } else {
            format!("已将「{}」加入小橘本地红心歌单（共 {} 首）", title, items.len())
        }
    })
}
