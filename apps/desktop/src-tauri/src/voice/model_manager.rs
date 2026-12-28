use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use futures_util::StreamExt;
use tokio::process::Command;
use xiaoju_core::VoiceModelInfo;

use crate::state::{now_secs, AppState};

#[derive(Clone)]
struct DownloadProgress {
    downloading: bool,
    progress_pct: u8,
    error: Option<String>,
}

fn progress_map() -> &'static Mutex<HashMap<String, DownloadProgress>> {
    static MAP: OnceLock<Mutex<HashMap<String, DownloadProgress>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn models_root_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".xiaoju-desk")
        .join("models")
}

struct ModelSpec {
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    size_mb: u32,
    archive_ext: &'static str,
    release_tag: &'static str,
    ms_repo: &'static str,
    ms_files: &'static [&'static str],
    artifact: &'static str,
    required_files: &'static [&'static str],
}

const MODEL_SPECS: &[ModelSpec] = &[
    ModelSpec {
        id: "kws-wenetspeech-3.3m",
        name: "唤醒词模型 (sherpa-onnx KWS 中文 3.3M)",
        kind: "kws",
        size_mb: 6,
        archive_ext: "tar.bz2",
        release_tag: "kws-models",
        ms_repo: "pkufool/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01",
        ms_files: &[
            "tokens.txt",
            "keywords.txt",
            "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
            "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
        ],
        artifact: "sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2",
        required_files: &["tokens.txt", "keywords.txt"],
    },
    ModelSpec {
        id: "asr-sense-voice-int8",
        name: "离线转写模型 (SenseVoice 多语种 Int8)",
        kind: "asr",
        size_mb: 228,
        archive_ext: "tar.bz2",
        release_tag: "asr-models",
        ms_repo: "fengge2024/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
        ms_files: &["tokens.txt", "model.int8.onnx"],
        artifact: "sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17.tar.bz2",
        required_files: &["model.int8.onnx", "tokens.txt"],
    },
    ModelSpec {
        id: "vad-silero",
        name: "语音端点检测 (Silero VAD)",
        kind: "vad",
        size_mb: 1,
        archive_ext: "onnx",
        release_tag: "asr-models",
        ms_repo: "",
        ms_files: &[],
        artifact: "silero_vad.onnx",
        required_files: &["silero_vad.onnx"],
    },
];

pub fn is_model_installed_in(dir: &Path, required_files: &[&str]) -> bool {
    if !dir.is_dir() {
        return false;
    }
    required_files.iter().all(|fname| {
        if dir.join(fname).is_file() {
            return true;
        }
        if let Ok(entries) = fs::read_dir(dir) {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() && p.join(fname).is_file() {
                    return true;
                }
            }
        }
        false
    })
}

/// Build ordered archive download endpoints (domestic gh-proxy + global GitHub Releases)
/// with optional user-provided LAN/NAS mirror base override.
pub fn build_source_urls(
    release_tag: &str,
    _hf_repo: &str,
    artifact: &str,
    use_cn_mirror: bool,
    custom_mirror_base: &str,
) -> Vec<String> {
    let primary = format!(
        "https://github.com/k2-fsa/sherpa-onnx/releases/download/{}/{}",
        release_tag, artifact
    );
    let cn_proxy = format!("https://gh-proxy.com/{}", primary);

    let mut urls = Vec::new();
    let custom = custom_mirror_base.trim().trim_end_matches('/');
    if !custom.is_empty() {
        urls.push(format!("{}/{}", custom, artifact));
    }
    if use_cn_mirror {
        urls.push(cn_proxy);
        urls.push(primary);
    } else {
        urls.push(primary);
        urls.push(cn_proxy);
    }
    urls
}

async fn download_file_stream(
    url: &str,
    dst: &Path,
    model_id: &str,
    pct_start: u8,
    pct_end: u8,
) -> Result<(), String> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .timeout(Duration::from_secs(600))
        .user_agent("Mozilla/5.0 XiaoJuDesk/1.0")
        .build()
        .map_err(|e| format!("创建下载客户端失败: {}", e))?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("请求失败: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }

    let total = resp.content_length().unwrap_or(0);
    let tmp_path = dst.with_extension("part");
    let mut file =
        fs::File::create(&tmp_path).map_err(|e| format!("创建临时文件失败: {}", e))?;

    let mut downloaded: u64 = 0;
    let mut last_pct = pct_start;
    set_progress(model_id, true, pct_start, None);

    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("下载中断: {}", e)
        })?;
        file.write_all(&chunk).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("写入失败: {}", e)
        })?;
        downloaded += chunk.len() as u64;
        if total > 0 {
            let span = (pct_end.saturating_sub(pct_start)) as f64;
            let pct = pct_start + ((downloaded as f64 / total as f64).min(1.0) * span) as u8;
            if pct > last_pct {
                last_pct = pct;
                set_progress(model_id, true, pct, None);
            }
        }
    }
    let _ = file.flush();
    drop(file);
    fs::rename(&tmp_path, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("保存文件失败: {}", e)
    })?;
    set_progress(model_id, true, pct_end, None);
    Ok(())
}

pub fn list_models() -> Vec<VoiceModelInfo> {
    let root = models_root_dir();
    let prog = progress_map().lock().ok();
    MODEL_SPECS
        .iter()
        .map(|spec| {
            let local_dir = root.join(spec.id);
            let installed = is_model_installed_in(&local_dir, spec.required_files);
            let st = prog.as_ref().and_then(|m| m.get(spec.id)).cloned();
            VoiceModelInfo {
                id: spec.id.into(),
                name: spec.name.into(),
                kind: spec.kind.into(),
                size_mb: spec.size_mb,
                artifact: spec.artifact.into(),
                local_dir: local_dir.display().to_string(),
                required_files: spec.required_files.iter().map(|s| (*s).into()).collect(),
                installed,
                downloading: st.as_ref().map(|p| p.downloading).unwrap_or(false),
                progress_pct: if installed {
                    100
                } else {
                    st.as_ref().map(|p| p.progress_pct).unwrap_or(0)
                },
                error: st.and_then(|p| p.error),
            }
        })
        .collect()
}

pub fn is_vad_model_ready() -> bool {
    let root = models_root_dir();
    MODEL_SPECS
        .iter()
        .find(|s| s.id == "vad-silero")
        .map(|spec| is_model_installed_in(&root.join(spec.id), spec.required_files))
        .unwrap_or(false)
}

/// Automatically download the lightweight 2MB Silero VAD model in the background if missing,
/// so every machine upgrades from RMS gate to neural VAD without manual clicks.
pub fn ensure_vad_model_background(state: AppState) {
    if is_vad_model_ready() {
        return;
    }
    static TRIGGERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if TRIGGERED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let use_cn = crate::config::load_config().voice.use_cn_mirror;
    let _ = spawn_download_model(state, "vad-silero".to_string(), use_cn);
}

pub fn are_core_models_ready() -> bool {
    let models = list_models();
    let has_kws = models.iter().any(|m| m.kind == "kws" && m.installed);
    let voice_cfg = crate::config::load_config().voice;
    if voice_cfg.asr_mode.trim() == "online" {
        return has_kws;
    }
    let has_asr = models.iter().any(|m| m.kind == "asr" && m.installed);
    has_kws && has_asr
}

fn set_progress(id: &str, downloading: bool, progress_pct: u8, error: Option<String>) {
    if let Ok(mut guard) = progress_map().lock() {
        guard.insert(
            id.to_string(),
            DownloadProgress {
                downloading,
                progress_pct,
                error,
            },
        );
    }
}

pub fn delete_model(model_id: &str) -> Result<String, String> {
    let spec = MODEL_SPECS
        .iter()
        .find(|s| s.id == model_id)
        .ok_or_else(|| format!("未知模型 ID: {}", model_id))?;
    let dir = models_root_dir().join(spec.id);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("删除模型目录失败: {}", e))?;
    }
    set_progress(spec.id, false, 0, None);
    Ok(format!("已清理本地模型 {}", spec.name))
}

pub fn spawn_download_model(
    state: AppState,
    model_id: String,
    use_cn_mirror: bool,
) -> Result<serde_json::Value, String> {
    let spec = MODEL_SPECS
        .iter()
        .find(|s| s.id == model_id)
        .ok_or_else(|| format!("未知模型 ID: {}", model_id))?;

    if let Ok(guard) = progress_map().lock() {
        if guard.get(spec.id).map(|p| p.downloading).unwrap_or(false) {
            return Err("该模型正在下载中".into());
        }
    }

    let cfg = crate::config::load_config().voice;
    let id_str = spec.id.to_string();
    let archive_ext = spec.archive_ext;
    let ms_repo = spec.ms_repo;
    let ms_files = spec.ms_files;
    let urls = build_source_urls(
        spec.release_tag,
        spec.ms_repo,
        spec.artifact,
        use_cn_mirror,
        &cfg.custom_mirror_base,
    );
    let target_dir = models_root_dir().join(spec.id);
    set_progress(&id_str, true, 2, None);

    let mut vs = state.get_voice_state();
    vs.status = "downloading".into();
    vs.ts = now_secs();
    state.set_voice_state(vs);

    tauri::async_runtime::spawn(async move {
        if let Err(e) = fs::create_dir_all(&target_dir) {
            set_progress(&id_str, false, 0, Some(format!("创建目录失败: {}", e)));
            return;
        }

        let mut last_err = String::new();
        let mut ready_via_direct = false;

        // 1. Domestic fast path: download only the slim required int8 files directly from
        // ModelScope (Alibaba Cloud CN CDN). Cuts SenseVoice from 1.04GB archive to ~228MB
        // and KWS from 32MB archive to ~6MB, with real streaming progress.
        if use_cn_mirror && !ms_repo.is_empty() && !ms_files.is_empty() {
            let n = ms_files.len();
            let mut all_ok = true;
            for (idx, fname) in ms_files.iter().enumerate() {
                let url = format!(
                    "https://modelscope.cn/models/{}/resolve/master/{}",
                    ms_repo, fname
                );
                let dst = target_dir.join(fname);
                let p0 = 5 + ((idx as u32 * 90) / (n as u32)) as u8;
                let p1 = 5 + (((idx as u32 + 1) * 90) / (n as u32)) as u8;
                if let Err(e) = download_file_stream(&url, &dst, &id_str, p0, p1).await {
                    last_err = format!("ModelScope ({}) {}", fname, e);
                    all_ok = false;
                    break;
                }
            }
            if all_ok {
                ready_via_direct = true;
            }
        }

        if !ready_via_direct {
            let download_target = if archive_ext == "onnx" {
                target_dir.join("silero_vad.onnx")
            } else {
                target_dir.join(format!("download.{}", archive_ext))
            };

            let mut downloaded = false;
            for url in urls.iter() {
                let end_pct = if archive_ext == "tar.bz2" { 82 } else { 95 };
                match download_file_stream(url, &download_target, &id_str, 5, end_pct).await {
                    Ok(()) if download_target.is_file() => {
                        downloaded = true;
                        break;
                    }
                    Ok(()) => {
                        last_err = "下载文件缺失".into();
                    }
                    Err(e) => {
                        last_err = e;
                    }
                }
            }

            if !downloaded {
                set_progress(
                    &id_str,
                    false,
                    0,
                    Some(format!("所有下载源均失败：{}", last_err)),
                );
                let mut vs = state.get_voice_state();
                vs.status = "idle".into();
                vs.models_ready = are_core_models_ready();
                vs.ts = now_secs();
                state.set_voice_state(vs);
                return;
            }

            if archive_ext == "tar.bz2" {
                set_progress(&id_str, true, 85, None);
                let tar_bin: PathBuf = {
                    #[cfg(target_os = "windows")]
                    {
                        let sys_tar = PathBuf::from(r"C:\Windows\System32\tar.exe");
                        if sys_tar.is_file() {
                            sys_tar
                        } else {
                            PathBuf::from("tar.exe")
                        }
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        PathBuf::from("/usr/bin/tar")
                    }
                };
                let mut tar_cmd = Command::new(&tar_bin);
                tar_cmd.args([
                    "-xjf",
                    &download_target.display().to_string(),
                    "-C",
                    &target_dir.display().to_string(),
                ]);
                #[cfg(target_os = "windows")]
                {
                    tar_cmd.creation_flags(0x08000000);
                }
                let untar = tar_cmd.output().await;
                let _ = fs::remove_file(&download_target);
                match untar {
                    Ok(o) if o.status.success() => {}
                    Ok(o) => {
                        let err_txt = String::from_utf8_lossy(&o.stderr).trim().to_string();
                        set_progress(
                            &id_str,
                            false,
                            0,
                            Some(format!(
                                "解压失败: {}",
                                if err_txt.is_empty() {
                                    format!("退出码 {:?}", o.status.code())
                                } else {
                                    err_txt
                                }
                            )),
                        );
                        return;
                    }
                    Err(e) => {
                        set_progress(&id_str, false, 0, Some(format!("解压失败: {}", e)));
                        return;
                    }
                }
            }
        }

        set_progress(&id_str, false, 100, None);
        let ready = are_core_models_ready();
        let mut vs = state.get_voice_state();
        vs.status = "idle".into();
        vs.models_ready = ready;
        vs.ts = now_secs();
        state.set_voice_state(vs);
        if ready {
            crate::voice::daemon::restart_voice_daemon(state.clone());
        }
    });

    Ok(serde_json::json!({
        "status": "downloading",
        "model_id": model_id,
        "use_cn_mirror": use_cn_mirror
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_model_catalog_and_source_order() {
        let list = list_models();
        assert_eq!(list.len(), 3);

        let cn = build_source_urls("asr-models", "org/repo", "a.tar.bz2", true, "");
        assert_eq!(cn.len(), 2);
        assert!(cn[0].contains("gh-proxy.com"));
        assert!(cn[1].contains("github.com"));

        let custom = build_source_urls("asr-models", "org/repo", "a.tar.bz2", false, "nas.local/models");
        assert_eq!(custom.len(), 3);
        assert_eq!(custom[0], "nas.local/models/a.tar.bz2");
        assert!(custom[1].contains("github"));
    }

    #[test]
    fn test_check_installed_files_in_temp_dir() {
        let base = std::env::temp_dir().join("xiaoju_voice_model_test");
        let nested = base.join("sherpa-onnx-sense-voice");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("model.int8.onnx"), b"fake").unwrap();
        fs::write(nested.join("tokens.txt"), b"fake").unwrap();

        assert!(is_model_installed_in(&base, &["model.int8.onnx", "tokens.txt"]));
        assert!(!is_model_installed_in(&base, &["missing.onnx"]));
        let _ = fs::remove_dir_all(&base);
    }
}
