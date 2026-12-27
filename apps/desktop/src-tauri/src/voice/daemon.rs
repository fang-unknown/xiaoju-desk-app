#[cfg(not(has_native_sherpa))]
use std::fs;
#[cfg(not(has_native_sherpa))]
use std::path::PathBuf;
use std::process::Child;
#[cfg(not(has_native_sherpa))]
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use crate::state::AppState;
#[cfg(not(has_native_sherpa))]
use crate::state::now_secs;
#[cfg(not(has_native_sherpa))]
use crate::voice::model_manager::{are_core_models_ready, models_root_dir};

#[cfg(not(has_native_sherpa))]
const DAEMON_SCRIPT: &str = include_str!("voice_daemon.py");

fn child_slot() -> &'static Mutex<Option<Child>> {
    static SLOT: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

#[cfg(not(has_native_sherpa))]
fn daemon_script_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".xiaoju-desk")
        .join("bin")
        .join("voice_daemon.py")
}

#[cfg(not(has_native_sherpa))]
fn find_sherpa_python() -> Option<PathBuf> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    #[cfg(target_os = "windows")]
    let mut candidates = vec![
        home.join(".xiaoju-desk").join("venv").join("Scripts").join("python.exe"),
        home.join("workspace").join("xiaoju-desk").join(".venv").join("Scripts").join("python.exe"),
    ];
    #[cfg(target_os = "windows")]
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            candidates.push(dir.join("python.exe"));
            candidates.push(dir.join("python3.exe"));
        }
    }
    #[cfg(not(target_os = "windows"))]
    let candidates = [
        home.join(".xiaoju-desk/venv/bin/python3"),
        home.join("workspace/xiaoju-desk/.venv/bin/python3"),
        PathBuf::from("/opt/homebrew/bin/python3"),
        PathBuf::from("/usr/local/bin/python3"),
        PathBuf::from("/usr/bin/python3"),
    ];
    for cand in candidates {
        if !cand.is_file() {
            continue;
        }
        let mut cmd = Command::new(&cand);
        cmd.args(["-c", "import sherpa_onnx"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let ok = cmd.status().map(|s| s.success()).unwrap_or(false);
        if ok {
            return Some(cand);
        }
    }
    None
}

pub fn stop_voice_daemon() {
    #[cfg(has_native_sherpa)]
    {
        crate::voice::native_engine::stop_native_voice();
    }
    if let Ok(mut guard) = child_slot().lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub fn restart_voice_daemon(state: AppState) {
    #[cfg(has_native_sherpa)]
    {
        stop_voice_daemon();
        crate::voice::native_engine::restart_native_voice(state);
        return;
    }

    #[cfg(not(has_native_sherpa))]
    {
        stop_voice_daemon();

    if !are_core_models_ready() {
        let mut vs = state.get_voice_state();
        vs.models_ready = false;
        vs.status = "idle".into();
        vs.ts = now_secs();
        state.set_voice_state(vs);
        return;
    }

    let cfg = crate::config::load_config().voice;
    let wake_word = if cfg.wake_word.trim().is_empty() {
        "小橘".to_string()
    } else {
        cfg.wake_word.trim().to_string()
    };
    let followup_sec = cfg.followup_window_sec.clamp(3, 15);
    let host = if state.lan_ip.trim().is_empty() {
        "127.0.0.1".to_string()
    } else {
        state.lan_ip.trim().to_string()
    };
    let port = state.port;
    let models_dir = models_root_dir();

    std::thread::spawn(move || {
        let Some(python_bin) = find_sherpa_python() else {
            let mut vs = state.get_voice_state();
            vs.models_ready = true;
            vs.status = "error".into();
            vs.last_reply = "未找到安装 sherpa-onnx 的 Python3 环境".into();
            vs.ts = now_secs();
            state.set_voice_state(vs);
            return;
        };

        let script_path = daemon_script_path();
        if let Some(parent) = script_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Err(e) = fs::write(&script_path, DAEMON_SCRIPT) {
            let mut vs = state.get_voice_state();
            vs.models_ready = true;
            vs.status = "error".into();
            vs.last_reply = format!("写入语音守护脚本失败: {}", e);
            vs.ts = now_secs();
            state.set_voice_state(vs);
            return;
        }

        let log_path = dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".xiaoju-desk")
            .join("runtime")
            .join("voice_daemon.log");
        if let Some(parent) = log_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let stderr_cfg = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
            .map(Stdio::from)
            .unwrap_or_else(|_| Stdio::null());

        let mut cmd = Command::new(&python_bin);
        cmd.args([
            "-u",
            &script_path.display().to_string(),
            "--host",
            &host,
            "--port",
            &port.to_string(),
            "--wake-word",
            &wake_word,
            "--models-dir",
            &models_dir.display().to_string(),
            "--followup-sec",
            &followup_sec.to_string(),
        ])
        .stdout(Stdio::null())
        .stderr(stderr_cfg);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let spawn_res = cmd.spawn();

        match spawn_res {
            Ok(child) => {
                if let Ok(mut guard) = child_slot().lock() {
                    if let Some(mut old) = guard.replace(child) {
                        let _ = old.kill();
                        let _ = old.wait();
                    }
                }
                let mut vs = state.get_voice_state();
                vs.models_ready = true;
                vs.status = "listening_kws".into();
                vs.ts = now_secs();
                state.set_voice_state(vs);
            }
            Err(e) => {
                let mut vs = state.get_voice_state();
                vs.models_ready = true;
                vs.status = "error".into();
                vs.last_reply = format!("启动麦克风监听失败: {}", e);
                vs.ts = now_secs();
                state.set_voice_state(vs);
            }
        }
    });
    }
}
