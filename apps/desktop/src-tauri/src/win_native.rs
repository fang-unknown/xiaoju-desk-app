//! Native Windows WinRT / Win32 implementations (zero PowerShell / zero external scripts).
//! Replaces `nowplaying_watch.ps1`, `sysbeat_watch.ps1`, and all `powershell.exe` calls
//! across `media.rs`, `sysmon.rs`, `llm.rs`, `music_adapter.rs`, `agents.rs`, and `voice/pipeline.rs`.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::core::{Interface, BOOL, PCWSTR, PWSTR};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as MediaSession,
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::Devices::Bluetooth::{
    BluetoothFindDeviceClose, BluetoothFindFirstDevice, BluetoothFindNextDevice,
    BLUETOOTH_DEVICE_INFO, BLUETOOTH_DEVICE_SEARCH_PARAMS,
};
use windows::Win32::Foundation::{FILETIME, HANDLE, HGLOBAL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject,
    GetDC, GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, AudioSessionStateActive, IAudioCaptureClient, IAudioClient,
    IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, MMDeviceEnumerator,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE,
};
use windows::Win32::Media::Speech::{ISpVoice, SpVoice};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetSystemTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, ShellExecuteW, Shell_NotifyIconW, NIF_INFO, NIF_TIP, NIIF_INFO, NIM_ADD,
    NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, DrawIconEx, EnumWindows, GetForegroundWindow, GetSystemMetrics, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, SetProcessDPIAware, DI_NORMAL,
    HICON, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL,
};
use xiaoju_core::LiveBeat;

use crate::media::RawNowPlaying;

const CF_UNICODETEXT: u32 = 13;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

#[derive(Clone)]
pub struct NativeNowPlayingSnapshot {
    pub raw: RawNowPlaying,
    pub art_bytes: Option<Vec<u8>>,
    pub target: Option<MediaTarget>,
}

// Keep the actual WinRT object. App IDs and titles can be shared by several tabs.
#[derive(Clone)]
pub struct MediaTarget {
    session: MediaSession,
    observed: Instant,
}

static DISPLAYED: Mutex<Option<MediaTarget>> = Mutex::new(None);
static MEDIA_COMMAND: Mutex<()> = Mutex::new(());

pub fn publish_music(target: Option<MediaTarget>, publish: impl FnOnce()) {
    // The watcher can be ahead of the UI. Bind only when committing MusicState.
    let mut displayed = DISPLAYED.lock().unwrap_or_else(|e| e.into_inner());
    *displayed = target;
    publish();
}

impl MediaTarget {
    fn new(session: MediaSession) -> Self {
        Self { session, observed: Instant::now() }
    }

    pub fn displayed() -> Option<Self> {
        DISPLAYED.lock().ok()?.clone().filter(|t| t.observed.elapsed() < Duration::from_secs(5))
    }

    pub fn command(&self, action: &str) -> bool {
        // Tauri may call on an STA, while WinRT async waits require an MTA.
        let session = self.session.clone();
        let action = action.trim().to_ascii_lowercase();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new().name("win-media-command".into()).spawn(move || {
            let Ok(_guard) = MEDIA_COMMAND.try_lock() else { return };
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                return;
            }
            let ok = Self::displayed().is_some_and(|current| current.session == session)
                && control_session(&session, &action).unwrap_or(false);
            drop(session);
            unsafe { windows::Win32::System::Com::CoUninitialize() };
            let _ = tx.send(ok);
        });
        worker.is_ok() && rx.recv_timeout(Duration::from_secs(3)).unwrap_or(false)
    }
}

fn control_session(session: &MediaSession, action: &str) -> windows::core::Result<bool> {
    use GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
    let info = session.GetPlaybackInfo()?;
    let status = info.PlaybackStatus()?;
    if status == Status::Closed {
        return Ok(false);
    }
    let controls = info.Controls()?;
    let op = match action {
        "play" | "resume" if status == Status::Playing => return Ok(true),
        "pause" if status == Status::Paused => return Ok(true),
        "stop" if status == Status::Stopped => return Ok(true),
        "play" | "resume" if controls.IsPlayEnabled()? => session.TryPlayAsync()?,
        "pause" if controls.IsPauseEnabled()? => session.TryPauseAsync()?,
        "auto_pause" if status == Status::Playing && controls.IsPauseEnabled()? => session.TryPauseAsync()?,
        "auto_resume" if status == Status::Paused && controls.IsPlayEnabled()? => session.TryPlayAsync()?,
        "toggle" | "play_pause" if controls.IsPlayPauseToggleEnabled()? => session.TryTogglePlayPauseAsync()?,
        "stop" if controls.IsStopEnabled()? => session.TryStopAsync()?,
        "next" if controls.IsNextEnabled()? => session.TrySkipNextAsync()?,
        "prev" | "previous" if controls.IsPreviousEnabled()? => session.TrySkipPreviousAsync()?,
        _ => return Ok(false),
    };
    let start = Instant::now();
    while op.Status()?.0 == 0 {
        if start.elapsed() > Duration::from_secs(2) {
            let _ = op.Cancel();
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    op.GetResults()
}

static LATEST_NOW_PLAYING: OnceLock<Mutex<Option<NativeNowPlayingSnapshot>>> = OnceLock::new();
static LATEST_LIVE_BEAT: OnceLock<Mutex<Option<LiveBeat>>> = OnceLock::new();
static NOWPLAYING_THREAD_STARTED: AtomicBool = AtomicBool::new(false);
static SYSBEAT_THREAD_STARTED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn now_secs() -> f64 {
    (now_ms() as f64) / 1000.0
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn latest_now_playing() -> Option<NativeNowPlayingSnapshot> {
    LATEST_NOW_PLAYING
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|g| g.clone())
}

pub fn latest_live_beat() -> Option<LiveBeat> {
    LATEST_LIVE_BEAT
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|g| g.clone())
}

fn set_latest_now_playing(snap: NativeNowPlayingSnapshot) {
    if let Ok(mut g) = LATEST_NOW_PLAYING.get_or_init(|| Mutex::new(None)).lock() {
        *g = Some(snap);
    }
}

fn set_latest_live_beat(beat: LiveBeat) {
    if let Ok(mut g) = LATEST_LIVE_BEAT.get_or_init(|| Mutex::new(None)).lock() {
        *g = Some(beat);
    }
}

fn fnv1a_hex16(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)
}

fn active_window_title() -> String {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 256];
        let len = GetWindowTextW(hwnd, &mut buf);
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
}

fn process_exe_basename(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        if ok.is_err() || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/']).next().map(|s| s.to_lowercase())
    }
}

struct MediaWindowCandidate {
    pid: u32,
    exe_name: String,
    client_name: String,
    media_type: &'static str,
    title: String,
    artist: String,
    raw_window_title: String,
}

/// Enumerates executable basenames (e.g. `wemeetapp.exe`) of processes that currently hold an
/// active WASAPI audio capture session (`eCapture`, `AudioSessionStateActive`) on ANY active
/// microphone/capture endpoint (including virtual cables like VB-Audio Cable).
/// Complements `CapabilityAccessManager` registry which can be empty for desktop/virtual-mic apps.
pub fn list_active_capture_process_names() -> Vec<String> {
    let mut names = Vec::new();
    let self_pid = std::process::id();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return names;
        };
        let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else {
            return names;
        };
        let Ok(dev_count) = collection.GetCount() else {
            return names;
        };
        for d_idx in 0..dev_count {
            let Ok(device) = collection.Item(d_idx) else {
                continue;
            };
            let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(sessions) = mgr.GetSessionEnumerator() else {
                continue;
            };
            let Ok(count) = sessions.GetCount() else {
                continue;
            };
            for i in 0..count {
                let Ok(ctrl) = sessions.GetSession(i) else {
                    continue;
                };
                if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                    continue;
                }
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = ctrl2.GetProcessId() else {
                    continue;
                };
                if pid == 0 || pid == self_pid {
                    continue;
                }
                if let Some(exe) = process_exe_basename(pid) {
                    if !names.iter().any(|n: &String| n.eq_ignore_ascii_case(&exe)) {
                        names.push(exe);
                    }
                }
            }
        }
    }
    names
}

/// Checks via WASAPI `IAudioSessionManager2` + `IAudioMeterInformation` across ALL active
/// render endpoints whether the specific player process (matched by PID or exe name) is
/// actively outputting audio right now.
/// Prevents TTS from `xiaoju-desk-app.exe`, system notifications, or browser sounds from
/// falsely marking a paused background player as playing.
fn is_media_candidate_audio_active(cand: &MediaWindowCandidate) -> bool {
    let target_exe = cand.exe_name.trim().to_lowercase();
    let target_pid = cand.pid;
    if target_exe.is_empty() && target_pid == 0 {
        return false;
    }
    let is_video = cand.media_type == "video";
    unsafe {
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return false;
        };
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return false;
        };
        let dev_count = collection.GetCount().unwrap_or(0);
        for d in 0..dev_count {
            let Ok(device) = collection.Item(d) else {
                continue;
            };
            let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(sessions) = mgr.GetSessionEnumerator() else {
                continue;
            };
            let Ok(count) = sessions.GetCount() else {
                continue;
            };
            for i in 0..count {
                let Ok(ctrl) = sessions.GetSession(i) else {
                    continue;
                };
                if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                    continue;
                }
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = ctrl2.GetProcessId() else {
                    continue;
                };
                if pid == 0 {
                    continue;
                }
                let pid_match = target_pid != 0 && pid == target_pid;
                let exe_match = !target_exe.is_empty()
                    && process_exe_basename(pid).as_deref() == Some(target_exe.as_str());
                if !pid_match && !exe_match {
                    continue;
                }
                if let Ok(meter) = ctrl.cast::<IAudioMeterInformation>() {
                    if let Ok(peak) = meter.GetPeakValue() {
                        if peak > 0.0005 {
                            return true;
                        }
                    }
                }
                // Some desktop video players (e.g. PotPlayer under certain audio renderers or
                // quiet movie scenes) keep their WASAPI session in AudioSessionStateActive only
                // while playing and transition to Inactive on pause, even when meter peak is 0.
                if is_video {
                    return true;
                }
            }
        }
        false
    }
}

unsafe extern "system" fn enum_media_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out = &mut *(lparam.0 as *mut Vec<MediaWindowCandidate>);
    let mut buf = [0u16; 512];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len <= 0 {
        return BOOL(1);
    }
    let raw_title = String::from_utf16_lossy(&buf[..len as usize]);
    let trimmed = raw_title.trim();
    if trimmed.is_empty() {
        return BOOL(1);
    }

    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return BOOL(1);
    }
    let exe = process_exe_basename(pid).unwrap_or_default();

    if let Some((client_name, media_type, title, artist)) =
        crate::media::parse_win_desktop_media_window(&exe, trimmed)
    {
        if !out
            .iter()
            .any(|c| c.pid == pid && c.client_name == client_name && c.title == title)
        {
            out.push(MediaWindowCandidate {
                pid,
                exe_name: exe,
                client_name: client_name.to_string(),
                media_type,
                title,
                artist,
                raw_window_title: trimmed.to_string(),
            });
        }
    }
    BOOL(1)
}

struct BrowserWindowEnumCtx<'a> {
    client: &'a str,
    candidates: Vec<String>,
}

unsafe extern "system" fn enum_browser_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut BrowserWindowEnumCtx);
    let mut buf = [0u16; 512];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&buf[..len as usize]);
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return BOOL(1);
    }
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return BOOL(1);
    }
    let Some(exe) = process_exe_basename(pid) else {
        return BOOL(1);
    };
    if crate::media::browser_owner_matches_client(&exe, ctx.client, ctx.client) {
        ctx.candidates.push(trimmed.to_string());
    }
    BOOL(1)
}

fn find_browser_window_title_for_media(client: &str, media_title: &str) -> String {
    let mut ctx = BrowserWindowEnumCtx {
        client,
        candidates: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_browser_windows_cb),
            LPARAM((&mut ctx as *mut BrowserWindowEnumCtx) as isize),
        );
    }
    crate::media::pick_best_browser_window_title(&ctx.candidates, media_title)
}

fn detect_media_candidates_from_windows() -> Vec<MediaWindowCandidate> {
    let mut found: Vec<MediaWindowCandidate> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(enum_media_windows_cb),
            LPARAM((&mut found as *mut Vec<MediaWindowCandidate>) as isize),
        );
    }
    found
}

/// Native Windows WinRT SMTC watcher + domestic player window-title fallback.
pub fn spawn_nowplaying_thread() {
    if NOWPLAYING_THREAD_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("win-smtc".into())
        .spawn(|| {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut mgr: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
            let mut last_art_key = String::new();
            let mut cached_art: Option<Vec<u8>> = None;
            let mut fb_track_key = String::new();
            let mut fb_elapsed: f64 = 0.0;
            let mut fb_last_tick = Instant::now();
            let mut fb_last_sound_at: Option<Instant> = None;
            let mut smtc_track_key = String::new();
            let mut smtc_elapsed: f64 = 0.0;
            let mut smtc_last_tick = Instant::now();
            let mut smtc_last_raw_pos: f64 = 0.0;

            loop {
                if mgr.is_none() {
                    if let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                        if let Ok(m) = op.join() {
                            mgr = Some(m);
                        }
                    }
                }

                let now = now_secs();
                let win_title = active_window_title();
                let mut smtc_snap: Option<NativeNowPlayingSnapshot> = None;

                if let Some(ref manager) = mgr {
                    // GetCurrentSession may return another COM wrapper after pause.
                    // Retain the displayed session only while the manager still lists it.
                    // A playing session always takes priority over a paused one.
                    let displayed = MediaTarget::displayed();
                    let mut chosen = None;
                    if let Ok(sessions) = manager.GetSessions() {
                        let count = sessions.Size().unwrap_or(0);
                        for i in 0..count {
                            if let Ok(s) = sessions.GetAt(i) {
                                if let Ok(pb) = s.GetPlaybackInfo() {
                                    use GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
                                    match pb.PlaybackStatus() {
                                        Ok(Status::Playing) => {
                                            chosen = Some(s);
                                            break;
                                        }
                                        Ok(Status::Paused)
                                            if displayed.as_ref().is_some_and(|t| t.session == s) =>
                                        {
                                            chosen = Some(s);
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                    if chosen.is_none() {
                        chosen = manager.GetCurrentSession().ok();
                    }

                    if let Some(session) = chosen {
                        let is_playing = session
                            .GetPlaybackInfo()
                            .ok()
                            .and_then(|pb| pb.PlaybackStatus().ok())
                            == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);

                        let playback_rate = session
                            .GetPlaybackInfo()
                            .ok()
                            .and_then(|pb| pb.PlaybackRate().ok())
                            .and_then(|r| r.Value().ok())
                            .unwrap_or(1.0)
                            .clamp(0.25, 4.0);

                        let (duration, raw_pos, adjusted_pos) = session
                            .GetTimelineProperties()
                            .ok()
                            .map(|tl| {
                                let end = tl
                                    .EndTime()
                                    .map(|t| (t.Duration as f64) / 10_000_000.0)
                                    .unwrap_or(0.0);
                                let pos = tl
                                    .Position()
                                    .map(|t| (t.Duration as f64) / 10_000_000.0)
                                    .unwrap_or(0.0);
                                // Windows SMTC only updates `Position` on state transitions (play/pause/seek);
                                // while playing, real position = Position + (Now - LastUpdatedTime) * rate.
                                let adj = if is_playing {
                                    let last_upd = tl
                                        .LastUpdatedTime()
                                        .map(|dt| dt.UniversalTime)
                                        .unwrap_or(0);
                                    if last_upd > 0 {
                                        let now_win_ticks =
                                            ((now + 11_644_473_600.0) * 10_000_000.0) as i64;
                                        let delta = ((now_win_ticks - last_upd) as f64
                                            / 10_000_000.0)
                                            .clamp(0.0, 3600.0);
                                        pos + delta * playback_rate
                                    } else {
                                        pos
                                    }
                                } else {
                                    pos
                                };
                                let clamped = if end > 0.0 {
                                    adj.clamp(0.0, end)
                                } else {
                                    adj.max(0.0)
                                };
                                (end.max(0.0), pos.max(0.0), clamped)
                            })
                            .unwrap_or((0.0, 0.0, 0.0));

                        let client = session
                            .SourceAppUserModelId()
                            .map(|h| h.to_string())
                            .unwrap_or_else(|_| "Windows Media".into());

                        if let Ok(op) = session.TryGetMediaPropertiesAsync() {
                            if let Ok(props) = op.join() {
                                let title = props.Title().map(|h| h.to_string()).unwrap_or_default();
                                let artist = props.Artist().map(|h| h.to_string()).unwrap_or_default();
                                let album = props.AlbumTitle().map(|h| h.to_string()).unwrap_or_default();

                                let mut art_hash = String::new();
                                let mut art_bytes: Option<Vec<u8>> = None;
                                if !title.trim().is_empty() {
                                    if let Ok(thumb) = props.Thumbnail() {
                                        let art_key = format!("{}|{}|{}", artist, title, album);
                                        if art_key == last_art_key && cached_art.is_some() {
                                            art_hash = fnv1a_hex16(&art_key);
                                            art_bytes = cached_art.clone();
                                        } else if let Ok(read_op) = thumb.OpenReadAsync() {
                                            if let Ok(stream) = read_op.join() {
                                                let sz = stream.Size().unwrap_or(0);
                                                if sz > 0 && sz < 5_242_880 {
                                                    if let Ok(reader) = DataReader::CreateDataReader(&stream) {
                                                        if let Ok(load_op) = reader.LoadAsync(sz as u32) {
                                                            if load_op.join().is_ok() {
                                                                let mut buf = vec![0u8; sz as usize];
                                                                if reader.ReadBytes(&mut buf).is_ok() && !buf.is_empty() {
                                                                    art_hash = fnv1a_hex16(&art_key);
                                                                    last_art_key = art_key;
                                                                    cached_art = Some(buf.clone());
                                                                    art_bytes = Some(buf);
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                if !title.trim().is_empty() || is_playing || duration > 0.0 {
                                    let effective_title = if !title.trim().is_empty() {
                                        title
                                    } else if !client.trim().is_empty() {
                                        client.clone()
                                    } else {
                                        "正在播放".into()
                                    };
                                    // Many Windows players (QQMusic / NetEase / Electron / web players) report
                                    // SMTC Position=0 while refreshing LastUpdatedTime every ~2-3s, causing
                                    // adjusted_pos to loop 0->1->2->3->0. Keep a local monotonic clock per track
                                    // and only snap to SMTC when raw Position genuinely moves to a non-zero seek.
                                    let cur_key = format!("{}|{}|{}", client, artist, effective_title);
                                    if cur_key != smtc_track_key {
                                        smtc_track_key = cur_key;
                                        smtc_elapsed = adjusted_pos;
                                        smtc_last_tick = Instant::now();
                                        smtc_last_raw_pos = raw_pos;
                                    } else {
                                        let dt = smtc_last_tick.elapsed().as_secs_f64().clamp(0.0, 10.0);
                                        smtc_last_tick = Instant::now();
                                        if is_playing {
                                            let local_est = smtc_elapsed + dt * playback_rate;
                                            let raw_seeked = raw_pos > 0.05
                                                && (raw_pos - smtc_last_raw_pos).abs() > 1.5;
                                            smtc_elapsed = if raw_seeked {
                                                adjusted_pos
                                            } else if raw_pos <= 0.05 {
                                                // Player leaves Position stuck at 0; never jump backwards.
                                                if smtc_elapsed > 1.5 && adjusted_pos + 1.0 < local_est {
                                                    local_est
                                                } else {
                                                    adjusted_pos.max(local_est)
                                                }
                                            } else if adjusted_pos + 1.5 < local_est {
                                                // Raw Position didn't change, but LastUpdatedTime refreshed.
                                                local_est
                                            } else if (adjusted_pos - local_est).abs() <= 2.5 {
                                                adjusted_pos
                                            } else {
                                                local_est
                                            };
                                            if duration > 0.0 {
                                                smtc_elapsed = smtc_elapsed.clamp(0.0, duration);
                                            }
                                        } else {
                                            if raw_pos > 0.05 {
                                                smtc_elapsed = if duration > 0.0 {
                                                    raw_pos.clamp(0.0, duration)
                                                } else {
                                                    raw_pos
                                                };
                                            }
                                        }
                                        smtc_last_raw_pos = raw_pos;
                                    }
                                    let elapsed = smtc_elapsed;
                                    let resolved_win_title =
                                        if crate::media::is_browser_client(&client, &client) {
                                            let matched =
                                                find_browser_window_title_for_media(&client, &effective_title);
                                            if !matched.is_empty() {
                                                matched
                                            } else {
                                                win_title.clone()
                                            }
                                        } else {
                                            win_title.clone()
                                        };
                                    smtc_snap = Some(NativeNowPlayingSnapshot {
                                        raw: RawNowPlaying {
                                            is_playing,
                                            title: effective_title,
                                            artist,
                                            album,
                                            duration,
                                            elapsed,
                                            rate: if is_playing { playback_rate } else { 0.0 },
                                            ts: now,
                                            art_hash,
                                            client_bundle: client.clone(),
                                            client_name: client,
                                            media_type: String::new(),
                                            window_title: resolved_win_title,
                                            updated_at: now,
                                        },
                                        art_bytes,
                                        target: Some(MediaTarget::new(session)),
                                    });
                                }
                            }
                        }
                    }
                }

                // Fallback for desktop music & video players (PotPlayer, VLC, mpv, MPC-HC/BE,
                // NetEase CloudMusic, QQMusic, Bilibili/Tencent/iQIYI desktop apps, etc.)
                // that don't always publish to Windows SMTC.
                let smtc_playing = smtc_snap.as_ref().map(|s| s.raw.is_playing).unwrap_or(false);
                if !smtc_playing {
                    let candidates = detect_media_candidates_from_windows();
                    let picked = candidates
                        .iter()
                        .find(|c| is_media_candidate_audio_active(c))
                        .map(|c| (c, true))
                        .or_else(|| {
                            candidates
                                .iter()
                                .find(|c| !crate::media::is_browser_client(&c.client_name, &c.exe_name))
                                .map(|c| (c, false))
                        });

                    if let Some((cand, raw_active)) = picked {
                        let cur_key = format!("{}|{}|{}", cand.client_name, cand.artist, cand.title);
                        if cur_key != fb_track_key {
                            fb_track_key = cur_key;
                            fb_elapsed = 0.0;
                            fb_last_sound_at = if raw_active { Some(Instant::now()) } else { None };
                        } else if raw_active {
                            fb_last_sound_at = Some(Instant::now());
                        }
                        // Video dialogue often has 1-3s quiet pauses; keep active for 3.5s after last audio peak
                        // so the CRT video stage doesn't flicker back to idle during quiet movie scenes.
                        let active = if raw_active {
                            true
                        } else if cand.media_type == "video" {
                            fb_last_sound_at
                                .map(|t0| t0.elapsed() < Duration::from_millis(3500))
                                .unwrap_or(false)
                        } else {
                            false
                        };
                        if active || smtc_snap.is_none() {
                            let dt = fb_last_tick.elapsed().as_secs_f64().clamp(0.0, 3.0);
                            fb_last_tick = Instant::now();
                            if active {
                                fb_elapsed += dt;
                            }
                            smtc_snap = Some(NativeNowPlayingSnapshot {
                                raw: RawNowPlaying {
                                    is_playing: active,
                                    title: cand.title.clone(),
                                    artist: cand.artist.clone(),
                                    album: String::new(),
                                    duration: 0.0,
                                    elapsed: fb_elapsed,
                                    rate: if active { 1.0 } else { 0.0 },
                                    ts: now,
                                    art_hash: String::new(),
                                    client_bundle: cand.client_name.clone(),
                                    client_name: cand.client_name.clone(),
                                    media_type: cand.media_type.into(),
                                    window_title: cand.raw_window_title.clone(),
                                    updated_at: now,
                                },
                                art_bytes: None,
                                target: None,
                            });
                        }
                    } else {
                        fb_last_sound_at = None;
                        fb_last_tick = Instant::now();
                    }
                } else {
                    fb_track_key.clear();
                    fb_elapsed = 0.0;
                    fb_last_sound_at = None;
                    fb_last_tick = Instant::now();
                }

                let final_snap = smtc_snap.unwrap_or_else(|| NativeNowPlayingSnapshot {
                    raw: RawNowPlaying {
                        is_playing: false,
                        title: String::new(),
                        artist: String::new(),
                        album: String::new(),
                        duration: 0.0,
                        elapsed: 0.0,
                        rate: 0.0,
                        ts: now,
                        art_hash: String::new(),
                        client_bundle: String::new(),
                        client_name: String::new(),
                        media_type: String::new(),
                        window_title: win_title,
                        updated_at: now,
                    },
                    art_bytes: None,
                    target: None,
                });
                set_latest_now_playing(final_snap);

                std::thread::sleep(Duration::from_millis(800));
            }
        });
}

/// Native Windows WASAPI Loopback audio beat/spectrum watcher (zero PowerShell / zero csc.exe).
pub fn spawn_sysbeat_thread() {
    if SYSBEAT_THREAD_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("win-wasapi-beat".into())
        .spawn(|| {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            loop {
                let _ = run_wasapi_loopback_session();
                std::thread::sleep(Duration::from_secs(2));
            }
        });
}

fn run_wasapi_loopback_session() -> windows::core::Result<()> {
    const N: usize = 1024;
    const BAND_FREQS: [f64; 18] = [
        45.0, 75.0, 115.0, 170.0, 240.0, 340.0, 480.0, 680.0, 960.0, 1350.0, 1900.0, 2650.0,
        3700.0, 5100.0, 6900.0, 9200.0, 12200.0, 15800.0,
    ];

    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let audio_client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix_fmt_ptr = audio_client.GetMixFormat()?;
        if mix_fmt_ptr.is_null() {
            return Ok(());
        }
        let sr = ((*mix_fmt_ptr).nSamplesPerSec as f64).max(8000.0);
        let channels = ((*mix_fmt_ptr).nChannels as usize).max(1);
        let bits = (*mix_fmt_ptr).wBitsPerSample as usize;
        let stride = (bits / 8) * channels;

        let init_res = audio_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            1_000_000,
            0,
            mix_fmt_ptr,
            None,
        );
        CoTaskMemFree(Some(mix_fmt_ptr as *const _));
        init_res?;

        let capture: IAudioCaptureClient = audio_client.GetService()?;
        audio_client.Start()?;

        let mut win = [0.0f64; N];
        for (i, w) in win.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - (2.0 * std::f64::consts::PI * (i as f64) / ((N - 1) as f64)).cos());
        }
        let mut coeffs = [0.0f64; 18];
        for (b, &freq) in BAND_FREQS.iter().enumerate() {
            let k = (0.5 + (N as f64) * freq / sr).floor();
            let omega = (2.0 * std::f64::consts::PI * k) / (N as f64);
            coeffs[b] = 2.0 * omega.cos();
        }

        let mut ring = [0.0f64; N];
        let mut ring_pos: usize = 0;
        let mut samples = [0.0f64; N];
        let mut band_peak = [0.08f64; 9];
        let mut band_smooth = [0.0f64; 9];
        let mut bass_avg = 0.0f64;
        let mut last_emit = Instant::now();

        loop {
            let mut packet_len = capture.GetNextPacketSize()?;
            while packet_len > 0 {
                let mut data_ptr = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                capture.GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)?;
                let silent = (flags & 0x2) != 0;
                for f in 0..(num_frames as usize) {
                    let sample = if !silent && !data_ptr.is_null() && stride > 0 {
                        let ptr = data_ptr.add(f * stride);
                        if bits == 32 {
                            *(ptr as *const f32) as f64
                        } else if bits == 16 {
                            (*(ptr as *const i16) as f64) / 32768.0
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    };
                    ring[ring_pos] = sample;
                    ring_pos = (ring_pos + 1) % N;
                }
                capture.ReleaseBuffer(num_frames)?;
                packet_len = capture.GetNextPacketSize()?;
            }

            if last_emit.elapsed() >= Duration::from_millis(40) {
                last_emit = Instant::now();
                let mut rms_sum = 0.0f64;
                for i in 0..N {
                    let v = ring[(ring_pos + i) % N];
                    rms_sum += v * v;
                    samples[i] = v * win[i];
                }
                let rms = (rms_sum / (N as f64)).sqrt();

                // Compute 18 Goertzel magnitudes and fold into 9 perceptual bands with
                // per-band adaptive peak AGC (matches macOS sysbeat_watch.swift dynamic range).
                let mut mag18 = [0.0f64; 18];
                for b in 0..18 {
                    let c = coeffs[b];
                    let (mut s1, mut s2) = (0.0f64, 0.0f64);
                    for &x in &samples {
                        let s0 = x + c * s1 - s2;
                        s2 = s1;
                        s1 = s0;
                    }
                    let power = (s1 * s1 + s2 * s2 - c * s1 * s2).max(0.0);
                    // Scale up slightly for higher frequencies (pink-noise compensation)
                    let tilt = 1.0 + (b as f64) * 0.14;
                    mag18[b] = (power.sqrt() / ((N as f64) * 0.055)) * tilt;
                }

                let mut bands = Vec::with_capacity(9);
                let mut raw_bass = 0.0f64;
                let mut band_sum = 0.0f64;
                for bi in 0..9 {
                    let val = ((mag18[bi * 2] + mag18[bi * 2 + 1]) * 0.5 * 1.4).ln_1p();
                    if bi <= 1 {
                        raw_bass += val;
                    }
                    if val > band_peak[bi] {
                        band_peak[bi] = band_peak[bi] * 0.65 + val * 0.35;
                    } else {
                        band_peak[bi] = (band_peak[bi] * 0.992).max(0.08);
                    }
                    let norm = if rms < 0.0005 {
                        0.0
                    } else {
                        (val / band_peak[bi].max(0.08)).clamp(0.0, 1.0)
                    };
                    band_smooth[bi] = band_smooth[bi] * 0.35 + norm * 0.65;
                    let b_val = (band_smooth[bi] * 99.0).clamp(0.0, 99.0).floor();
                    band_sum += b_val;
                    bands.push(b_val);
                }

                let bass_val = raw_bass * 0.5;
                bass_avg = bass_avg * 0.85 + bass_val * 0.15;
                let beat_val = (((bass_val - bass_avg * 1.05) / (bass_avg * 0.55).max(0.15)) * 100.0)
                    .clamp(0.0, 100.0)
                    .floor();
                let energy_val = (band_sum / 9.0).clamp(0.0, 99.0).floor();

                set_latest_live_beat(LiveBeat {
                    energy: energy_val,
                    beat: beat_val,
                    bands,
                    ts: now_secs(),
                });
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

/// Native Win32 CPU + RAM + System-Drive Disk sampler (zero PowerShell / zero WMI).
pub fn sample_cpu_mem_disk() -> (u64, f64, f64, u64, u64, f64) {
    static PREV_CPU: OnceLock<Mutex<Option<(u64, u64, u64)>>> = OnceLock::new();

    let filetime_to_u64 = |ft: FILETIME| -> u64 {
        ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
    };

    let cpu_pct = unsafe {
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_ok() {
            let cur = (
                filetime_to_u64(idle),
                filetime_to_u64(kernel),
                filetime_to_u64(user),
            );
            let lock = PREV_CPU.get_or_init(|| Mutex::new(None));
            if let Ok(mut prev) = lock.lock() {
                let pct = if let Some((pi, pk, pu)) = *prev {
                    let di = cur.0.saturating_sub(pi);
                    let dk = cur.1.saturating_sub(pk);
                    let du = cur.2.saturating_sub(pu);
                    let total = dk.saturating_add(du);
                    if total > 0 {
                        let busy = total.saturating_sub(di);
                        (((busy as f64) / (total as f64)) * 100.0)
                            .clamp(0.0, 100.0)
                            .round() as u64
                    } else {
                        0
                    }
                } else {
                    0
                };
                *prev = Some(cur);
                pct
            } else {
                0
            }
        } else {
            0
        }
    };

    let (mem_used_gb, mem_tot_gb) = unsafe {
        let mut ms = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        if GlobalMemoryStatusEx(&mut ms).is_ok() && ms.ullTotalPhys > 0 {
            let tot = (ms.ullTotalPhys as f64) / (1024.0 * 1024.0 * 1024.0);
            let avail = (ms.ullAvailPhys as f64) / (1024.0 * 1024.0 * 1024.0);
            let used = (tot - avail).max(0.0);
            ((used * 10.0).round() / 10.0, (tot * 10.0).round() / 10.0)
        } else {
            (0.0, 16.0)
        }
    };

    let (disk_pct, free_gb) = unsafe {
        let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let root = if sys_drive.ends_with('\\') {
            sys_drive
        } else {
            format!("{}\\", sys_drive)
        };
        let wide = to_wide_null(&root);
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        if GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut avail),
            Some(&mut total),
            Some(&mut free),
        )
        .is_ok()
            && total > 0
        {
            let free_g = free / (1024 * 1024 * 1024);
            let pct = (((total.saturating_sub(free)) as f64 / (total as f64)) * 100.0)
                .clamp(0.0, 100.0)
                .round() as u64;
            (pct, free_g)
        } else {
            (0, 0)
        }
    };

    (
        cpu_pct,
        mem_used_gb,
        mem_tot_gb,
        disk_pct,
        free_gb,
        (cpu_pct as f64) / 25.0,
    )
}

/// Native Win32 network byte counters via IP Helper `GetIfTable2`.
pub fn sample_net_bytes() -> (u64, u64) {
    unsafe {
        let mut table_ptr: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table_ptr).0 != 0 || table_ptr.is_null() {
            return (0, 0);
        }
        let num = (*table_ptr).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table_ptr).Table.as_ptr(), num);
        let mut rx: u64 = 0;
        let mut tx: u64 = 0;
        for row in rows {
            if row.Type == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            rx = rx.saturating_add(row.InOctets);
            tx = tx.saturating_add(row.OutOctets);
        }
        FreeMibTable(table_ptr as *const _);
        (rx, tx)
    }
}

/// Native Win32 connected Bluetooth device enumeration (zero PowerShell).
pub fn sample_bluetooth_device_names() -> Vec<String> {
    let mut names = Vec::new();
    unsafe {
        let params = BLUETOOTH_DEVICE_SEARCH_PARAMS {
            dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
            fReturnAuthenticated: BOOL(1),
            fReturnRemembered: BOOL(1),
            fReturnUnknown: BOOL(0),
            fReturnConnected: BOOL(1),
            fIssueInquiry: BOOL(0),
            cTimeoutMultiplier: 0,
            hRadio: HANDLE::default(),
        };
        let mut info = BLUETOOTH_DEVICE_INFO {
            dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32,
            ..Default::default()
        };
        if let Ok(hfind) = BluetoothFindFirstDevice(&params, &mut info) {
            loop {
                if info.fConnected.as_bool() {
                    let end = info
                        .szName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(info.szName.len());
                    let name = String::from_utf16_lossy(&info.szName[..end]).trim().to_string();
                    if !name.is_empty() && !names.contains(&name) {
                        names.push(name);
                    }
                }
                if BluetoothFindNextDevice(hfind, &mut info).is_err() {
                    break;
                }
            }
            let _ = BluetoothFindDeviceClose(hfind);
        }
    }
    names
}

/// Native Win32 `ShellExecuteW` to open an app, file, or URL (replaces `Start-Process`).
pub fn open_shell_target(target: &str) -> bool {
    let verb = to_wide_null("open");
    let file = to_wide_null(target);
    unsafe {
        let res = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        (res.0 as isize) > 32
    }
}

/// Native Win32 Unicode clipboard reader (replaces `Get-Clipboard`).
pub fn read_clipboard_text(max_chars: usize) -> String {
    unsafe {
        if OpenClipboard(None).is_err() {
            return String::new();
        }
        let mut out = String::new();
        if let Ok(handle) = GetClipboardData(CF_UNICODETEXT) {
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if !ptr.is_null() {
                let mut len = 0usize;
                while len < max_chars.saturating_mul(2).max(2048) && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                out = String::from_utf16_lossy(slice)
                    .chars()
                    .take(max_chars)
                    .collect();
                let _ = GlobalUnlock(hglobal);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// Native Win32 Unicode clipboard writer (replaces `Set-Clipboard`).
pub fn write_clipboard_text(text: &str) -> bool {
    let wide = to_wide_null(text);
    let bytes_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = match GlobalAlloc(GMEM_MOVEABLE, bytes_len) {
            Ok(hmem) => {
                let ptr = GlobalLock(hmem) as *mut u16;
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                    let _ = GlobalUnlock(hmem);
                    SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_ok()
                } else {
                    false
                }
            }
            Err(_) => false,
        };
        let _ = CloseClipboard();
        ok
    }
}

/// Native Win32 GDI primary screen capture + Rust JPEG encoding (replaces PowerShell System.Drawing).
pub fn capture_primary_screen_jpeg(max_w: u32) -> Result<Vec<u8>, String> {
    unsafe {
        let _ = SetProcessDPIAware();
        let w = GetSystemMetrics(SM_CXSCREEN);
        let h = GetSystemMetrics(SM_CYSCREEN);
        if w <= 0 || h <= 0 {
            return Err("无法获取屏幕尺寸".into());
        }
        let hdc_screen = GetDC(None);
        if hdc_screen.is_invalid() {
            return Err("GetDC 失败".into());
        }
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        let hbm = CreateCompatibleBitmap(hdc_screen, w, h);
        let old = SelectObject(hdc_mem, hbm.into());
        let bitblt_ok = BitBlt(hdc_mem, 0, 0, w, h, Some(hdc_screen), 0, 0, SRCCOPY).is_ok();

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = if bitblt_ok {
            GetDIBits(
                hdc_mem,
                hbm,
                0,
                h as u32,
                Some(bgra.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(None, hdc_screen);

        if lines == 0 {
            return Err("Windows GDI 截屏失败".into());
        }

        let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
        for chunk in bgra.chunks_exact(4) {
            rgb.push(chunk[2]); // R
            rgb.push(chunk[1]); // G
            rgb.push(chunk[0]); // B
        }

        let img = image::RgbImage::from_raw(w as u32, h as u32, rgb)
            .ok_or_else(|| "截屏图像构造失败".to_string())?;
        let final_img = if (w as u32) > max_w && max_w > 0 {
            let new_h = (((h as u64) * (max_w as u64)) / (w as u64)).max(1) as u32;
            image::imageops::resize(&img, max_w, new_h, image::imageops::FilterType::Triangle)
        } else {
            img
        };

        let mut out = Vec::new();
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
        enc.encode_image(&final_img)
            .map_err(|e| format!("JPEG 编码失败: {}", e))?;
        Ok(out)
    }
}

/// Native Windows SAPI COM speech synthesizer (replaces PowerShell System.Speech).
pub fn speak_text_sapi(text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let wide = to_wide_null(trimmed);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Ok(voice) = CoCreateInstance::<_, ISpVoice>(&SpVoice, None, CLSCTX_ALL) {
            let _ = voice.Speak(PCWSTR(wide.as_ptr()), 0, None);
        }
    }
}

/// Native Win32 tray balloon notification (replaces PowerShell Windows.Forms.NotifyIcon).
pub fn show_balloon_notification(title: &str, body: &str) {
    let title = title.to_string();
    let body = body.to_string();
    let _ = std::thread::Builder::new()
        .name("win-notify".into())
        .spawn(move || unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                uID: 0x584A,
                uFlags: NIF_INFO | NIF_TIP,
                dwInfoFlags: NIIF_INFO,
                ..Default::default()
            };
            let copy_w = |dst: &mut [u16], src: &str| {
                let encoded: Vec<u16> = OsStr::new(src).encode_wide().collect();
                let n = encoded.len().min(dst.len().saturating_sub(1));
                dst[..n].copy_from_slice(&encoded[..n]);
                dst[n] = 0;
            };
            copy_w(&mut nid.szTip, "XiaoJu Desk");
            copy_w(&mut nid.szInfoTitle, &title);
            copy_w(&mut nid.szInfo, &body);
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
            std::thread::sleep(Duration::from_secs(6));
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        });
}

/// Native Win32 `.exe` icon extractor (zero PowerShell): extracts the primary icon
/// from a Windows executable and saves a 64x64 RGBA PNG to `out_png`.
pub fn extract_exe_icon_png(exe_path: &std::path::Path, out_png: &std::path::Path) -> bool {
    let Some(path_str) = exe_path.to_str() else {
        return false;
    };
    let wide = to_wide_null(path_str);
    unsafe {
        let mut large_icon = HICON::default();
        let count = ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&mut large_icon), None, 1);
        if count == 0 || large_icon.0.is_null() {
            return false;
        }
        let size: i32 = 64;
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let hdc_screen = GetDC(None);
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbmp = match CreateDIBSection(
            Some(hdc_mem),
            &bmi,
            DIB_RGB_COLORS,
            &mut bits_ptr,
            None,
            0,
        ) {
            Ok(b) => b,
            Err(_) => {
                let _ = DeleteDC(hdc_mem);
                let _ = ReleaseDC(None, hdc_screen);
                let _ = DestroyIcon(large_icon);
                return false;
            }
        };
        let old = SelectObject(hdc_mem, hbmp.into());
        let pixel_bytes = (size * size * 4) as usize;
        if !bits_ptr.is_null() {
            std::ptr::write_bytes(bits_ptr as *mut u8, 0, pixel_bytes);
        }
        let draw_ok = DrawIconEx(
            hdc_mem,
            0,
            0,
            large_icon,
            size,
            size,
            0,
            None,
            DI_NORMAL,
        )
        .is_ok();

        let mut ok = false;
        if draw_ok && !bits_ptr.is_null() {
            let bgra = std::slice::from_raw_parts(bits_ptr as *const u8, pixel_bytes);
            let mut rgba = vec![0u8; pixel_bytes];
            for (src, dst) in bgra.chunks_exact(4).zip(rgba.chunks_exact_mut(4)) {
                dst[0] = src[2];
                dst[1] = src[1];
                dst[2] = src[0];
                dst[3] = src[3];
            }
            if let Some(img) = image::RgbaImage::from_raw(size as u32, size as u32, rgba) {
                ok = img.save_with_format(out_png, image::ImageFormat::Png).is_ok();
            }
        }

        SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbmp.into());
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(None, hdc_screen);
        let _ = DestroyIcon(large_icon);
        ok
    }
}

// =============================================================================
// Native Windows IM New-Message Detector (WeChat 3.x/4.0, QQ, WeCom, Feishu, DingTalk)
// =============================================================================
// Windows desktop WeChat (`WeChat.exe` / `Weixin.exe`) never puts `(3)` in its window title
// and hides to the system tray. We monitor per-process WASAPI audio peaks every 400ms:
// when a background IM process (not in foreground and not actively using the microphone)
// plays a notification chime, we increment its unread badge until the user switches to that IM.

static IM_UNREAD_THREAD_STARTED: AtomicBool = AtomicBool::new(false);
static IM_UNREAD_MAP: OnceLock<Mutex<std::collections::HashMap<&'static str, (u32, &'static str)>>> =
    OnceLock::new();

fn im_unread_store() -> &'static Mutex<std::collections::HashMap<&'static str, (u32, &'static str)>>
{
    IM_UNREAD_MAP.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

fn classify_win_im_exe(exe_lower: &str) -> Option<(&'static str, &'static str)> {
    match exe_lower {
        "wechat.exe" | "weixin.exe" | "wechatappex.exe" => Some(("微信", "#22c55e")),
        "qq.exe" | "qqnt.exe" | "tim.exe" => Some(("QQ", "#38bdf8")),
        "wxwork.exe" | "wxworkweb.exe" => Some(("企微", "#60a5fa")),
        "feishu.exe" | "lark.exe" => Some(("飞书", "#38bdf8")),
        "dingtalk.exe" | "dingtalklauncher.exe" => Some(("钉钉", "#3b82f6")),
        "slack.exe" => Some(("Slack", "#e879f9")),
        "teams.exe" | "ms-teams.exe" => Some(("Teams", "#818cf8")),
        _ => None,
    }
}

fn foreground_exe_basename() -> Option<String> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        process_exe_basename(pid)
    }
}

/// Returns `(label, color, peak)` for every IM process that currently has an
/// `AudioSessionStateActive` WASAPI render session on any active output endpoint.
fn active_im_audio_sessions() -> Vec<(&'static str, &'static str, f32)> {
    let mut found: Vec<(&'static str, &'static str, f32)> = Vec::new();
    unsafe {
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return found;
        };
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return found;
        };
        let dev_count = collection.GetCount().unwrap_or(0);
        for d in 0..dev_count {
            let Ok(device) = collection.Item(d) else {
                continue;
            };
            let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(sessions) = mgr.GetSessionEnumerator() else {
                continue;
            };
            let Ok(count) = sessions.GetCount() else {
                continue;
            };
            for i in 0..count {
                let Ok(ctrl) = sessions.GetSession(i) else {
                    continue;
                };
                if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                    continue;
                }
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let Ok(pid) = ctrl2.GetProcessId() else {
                    continue;
                };
                if pid == 0 {
                    continue;
                }
                let Some(exe) = process_exe_basename(pid) else {
                    continue;
                };
                let Some((label, color)) = classify_win_im_exe(&exe) else {
                    continue;
                };
                let peak = ctrl
                    .cast::<IAudioMeterInformation>()
                    .ok()
                    .and_then(|m| m.GetPeakValue().ok())
                    .unwrap_or(0.0);
                if let Some(existing) = found.iter_mut().find(|(l, _, _)| *l == label) {
                    if peak > existing.2 {
                        existing.2 = peak;
                    }
                } else {
                    found.push((label, color, peak));
                }
            }
        }
    }
    found
}

pub fn spawn_im_unread_thread() {
    if IM_UNREAD_THREAD_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("win-im-unread".into())
        .spawn(|| {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let mut last_chime: std::collections::HashMap<&'static str, Instant> =
                std::collections::HashMap::new();
            let mut prev_active_labels: std::collections::HashSet<&'static str> =
                std::collections::HashSet::new();
            loop {
                let fg_label = foreground_exe_basename()
                    .and_then(|e| classify_win_im_exe(&e))
                    .map(|(l, _)| l);

                // Clear unread count as soon as the user switches to that IM window
                if let Some(fg) = fg_label {
                    if let Ok(mut map) = im_unread_store().lock() {
                        map.remove(fg);
                    }
                }

                // Skip chime detection if user is currently in a mic call with that IM
                let mic_exes = list_active_capture_process_names();
                let mic_labels: Vec<&'static str> = mic_exes
                    .iter()
                    .filter_map(|e| classify_win_im_exe(e).map(|(l, _)| l))
                    .collect();

                let sessions = active_im_audio_sessions();
                let mut cur_active_labels: std::collections::HashSet<&'static str> =
                    std::collections::HashSet::new();

                for (label, color, peak) in sessions {
                    cur_active_labels.insert(label);
                    if Some(label) == fg_label || mic_labels.contains(&label) {
                        continue;
                    }
                    // Trigger on either:
                    // 1. Fresh Inactive -> Active WASAPI session edge (never misses short 200ms chimes)
                    // 2. Audible peak (> 0.0003) while session stays Active for back-to-back messages
                    let newly_active = !prev_active_labels.contains(label);
                    let has_sound = peak > 0.0003;
                    if !newly_active && !has_sound {
                        continue;
                    }
                    let cooled = last_chime
                        .get(label)
                        .map(|t0| t0.elapsed() >= Duration::from_millis(1800))
                        .unwrap_or(true);
                    if cooled {
                        last_chime.insert(label, Instant::now());
                        if let Ok(mut map) = im_unread_store().lock() {
                            let entry = map.entry(label).or_insert((0, color));
                            entry.0 = (entry.0 + 1).min(99);
                        }
                    }
                }
                prev_active_labels = cur_active_labels;

                std::thread::sleep(Duration::from_millis(150));
            }
        });
}

pub fn latest_im_unread_counts() -> Vec<(&'static str, u32, &'static str)> {
    im_unread_store()
        .lock()
        .map(|m| {
            m.iter()
                .filter(|(_, (c, _))| *c > 0)
                .map(|(label, (c, color))| (*label, *c, *color))
                .collect()
        })
        .unwrap_or_default()
}

struct ImWindowScanCtx {
    fg_hwnd: HWND,
    fg_label: Option<&'static str>,
    scr_w: i32,
    scr_h: i32,
    titles: Vec<String>,
    popup_hits: Vec<(&'static str, &'static str)>,
}

unsafe extern "system" fn enum_im_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut ImWindowScanCtx);
    let mut buf = [0u16; 256];
    let len = GetWindowTextW(hwnd, &mut buf);
    if len > 0 {
        let title = String::from_utf16_lossy(&buf[..len as usize]);
        ctx.titles.push(title);
    }

    // Zero-overhead muted fallback: detect visible bottom-right IM toast/bubble popups
    // (small floating windows owned by WeChat/QQ/Feishu/DingTalk/WeCom when not foreground).
    if hwnd != ctx.fg_hwnd && IsWindowVisible(hwnd).as_bool() && ctx.scr_w > 0 && ctx.scr_h > 0 {
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_ok() {
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            let is_corner_popup = (160..=520).contains(&w)
                && (48..=280).contains(&h)
                && rect.left >= ctx.scr_w / 2
                && rect.top >= ctx.scr_h / 2;
            if is_corner_popup {
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid != 0 {
                    if let Some(exe) = process_exe_basename(pid) {
                        if let Some((label, color)) = classify_win_im_exe(&exe) {
                            if Some(label) != ctx.fg_label
                                && !ctx.popup_hits.iter().any(|(l, _)| *l == label)
                            {
                                ctx.popup_hits.push((label, color));
                            }
                        }
                    }
                }
            }
        }
    }
    BOOL(1)
}

/// Single-pass `EnumWindows` scan returning `(all_window_titles, bottom_right_im_popups)`.
/// Also records any detected muted IM popups into `im_unread_store()` so they persist
/// until the user switches to that IM window.
pub fn scan_im_windows_single_pass() -> Vec<String> {
    let fg_hwnd = unsafe { GetForegroundWindow() };
    let fg_label = foreground_exe_basename()
        .and_then(|e| classify_win_im_exe(&e))
        .map(|(l, _)| l);
    let (scr_w, scr_h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let mut ctx = ImWindowScanCtx {
        fg_hwnd,
        fg_label,
        scr_w,
        scr_h,
        titles: Vec::new(),
        popup_hits: Vec::new(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_im_windows_cb),
            LPARAM((&mut ctx as *mut ImWindowScanCtx) as isize),
        );
    }
    if !ctx.popup_hits.is_empty() {
        if let Ok(mut map) = im_unread_store().lock() {
            for (label, color) in ctx.popup_hits {
                let entry = map.entry(label).or_insert((0, color));
                if entry.0 == 0 {
                    entry.0 = 1;
                }
            }
        }
    }
    ctx.titles
}
