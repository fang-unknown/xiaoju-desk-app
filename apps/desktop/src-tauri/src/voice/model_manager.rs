use futures_util::StreamExt;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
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

const KWS_FILES: &[&str] = &[
    "tokens.txt",
    "keywords.txt",
    "decoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
    "joiner-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
    "encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx",
];

const MODEL_SPECS: &[ModelSpec] = &[
    ModelSpec {
        id: "kws-wenetspeech-3.3m",
        name: "唤醒词模型 (sherpa-onnx KWS 中文 3.3M)",
        kind: "kws",
        size_mb: 6,
        archive_ext: "tar.bz2",
        release_tag: "kws-models",
        ms_repo: "pkufool/sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01",
        ms_files: KWS_FILES,
        artifact: "sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01.tar.bz2",
        required_files: KWS_FILES,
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

// Support older full-precision packages, but never mix different epochs.
pub fn kws_weights(dir: &Path) -> Option<[PathBuf; 3]> {
    let mut suffixes: Vec<_> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|f| {
            f.file_name()
                .to_str()?
                .strip_prefix("encoder")
                .map(str::to_owned)
        })
        .filter(|s| s.ends_with(".onnx"))
        .collect();
    suffixes.sort_by_key(|s| (!s.ends_with(".int8.onnx"), s.clone()));
    suffixes.into_iter().find_map(|suffix| {
        let files =
            ["encoder", "decoder", "joiner"].map(|role| dir.join(format!("{role}{suffix}")));
        files
            .iter()
            .all(|p| p.metadata().is_ok_and(|m| m.is_file() && m.len() > 4096))
            .then_some(files)
    })
}

// A failed direct download can leave a partial set above a complete archive.
// Resolve all files together so neither the engine nor LAN transfer mixes them.
fn complete_dir(dir: &Path, required: &[&str]) -> Option<PathBuf> {
    let complete = |d: &Path| {
        let required = if required == KWS_FILES {
            if kws_weights(d).is_none() {
                return false;
            }
            &required[..2]
        } else {
            required
        };
        required.iter().all(|name| {
            let min = match *name {
                "model.int8.onnx" => 50_000_000,
                "tokens.txt" => 1024,
                n if n.ends_with(".onnx") => 4096,
                _ => 0,
            };
            d.join(name)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() > min)
        })
    };
    if complete(dir) {
        return Some(dir.to_owned());
    }
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|d| d.is_dir() && complete(d))
}

pub fn installed_dir(id: &str) -> Option<PathBuf> {
    let spec = MODEL_SPECS.iter().find(|s| s.id == id)?;
    let root = models_root_dir();
    let dir = root.join(id);
    if !dir.exists() {
        // A process can exit between the two same-volume renames.
        return complete_dir(&root.join(format!(".{id}.previous")), spec.required_files);
    }
    complete_dir(&dir, spec.required_files)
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
    let mut file = fs::File::create(&tmp_path).map_err(|e| format!("创建临时文件失败: {}", e))?;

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
    file.flush().map_err(|e| format!("写入模型文件失败: {e}"))?;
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
            let installed = installed_dir(spec.id).is_some();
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
                progress_pct: if installed && !st.as_ref().is_some_and(|p| p.downloading) {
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
    installed_dir("vad-silero").is_some()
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
    let mut guard = progress_map().lock().map_err(|_| "无法读取下载状态")?;
    if guard.get(spec.id).is_some_and(|p| p.downloading) {
        return Err("请等待模型下载结束后再删除".into());
    }
    let root = models_root_dir();
    for dir in [
        root.join(format!(".{}.previous", spec.id)),
        root.join(spec.id),
    ] {
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| format!("删除模型目录失败: {}", e))?;
        }
    }
    guard.remove(spec.id);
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

    {
        let mut guard = progress_map().lock().map_err(|_| "无法读取下载状态")?;
        if guard.get(spec.id).is_some_and(|p| p.downloading) {
            return Err("该模型正在下载中".into());
        }
        guard.insert(
            spec.id.into(),
            DownloadProgress {
                downloading: true,
                progress_pct: 2,
                error: None,
            },
        );
    }
    let mut vs = state.get_voice_state();
    vs.status = "downloading".into();
    vs.ts = now_secs();
    state.set_voice_state(vs);
    tauri::async_runtime::spawn(async move {
        let result = install_model(spec, use_cn_mirror).await;
        let success = result.is_ok();
        set_progress(spec.id, false, if success { 100 } else { 0 }, result.err());
        let models = list_models();
        let mut vs = state.get_voice_state();
        let pending = models.iter().any(|m| m.downloading);
        vs.status = if pending { "downloading" } else { "idle" }.into();
        vs.models_ready = are_core_models_ready();
        vs.ts = now_secs();
        let ready = vs.models_ready;
        state.set_voice_state(vs);
        if ready && !pending {
            crate::voice::daemon::restart_voice_daemon(state);
        }
    });
    Ok(serde_json::json!({
        "status": "downloading", "model_id": model_id, "use_cn_mirror": use_cn_mirror
    }))
}

async fn install_model(spec: &ModelSpec, use_cn_mirror: bool) -> Result<(), String> {
    let cfg = crate::config::load_config().voice;
    let id_str = spec.id.to_string();

    let ms_repo = spec.ms_repo;
    let ms_files = spec.ms_files;
    let urls = build_source_urls(
        spec.release_tag,
        spec.ms_repo,
        spec.artifact,
        use_cn_mirror,
        &cfg.custom_mirror_base,
    );
    let root = models_root_dir();
    fs::create_dir_all(&root).map_err(|e| format!("创建模型目录失败: {e}"))?;
    let stage = tempfile::tempdir_in(&root).map_err(|e| format!("创建下载目录失败: {e}"))?;
    let mut target_dir = stage.path().join("direct");
    fs::create_dir(&target_dir).map_err(|e| e.to_string())?;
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
        if all_ok && complete_dir(&target_dir, spec.required_files).is_some() {
            ready_via_direct = true;
        }
    }

    if !ready_via_direct {
        for url in urls {
            let attempt = tempfile::tempdir_in(stage.path()).map_err(|e| e.to_string())?;
            match download_archive(&url, spec, attempt.path()).await {
                Ok(()) => {
                    target_dir = attempt.keep();
                    break;
                }
                Err(e) => last_err = e,
            }
        }
        if complete_dir(&target_dir, spec.required_files).is_none() {
            return Err(format!("所有下载源均失败：{last_err}"));
        }
    }
    replace_model(&root, &target_dir, spec)
}

fn replace_model(root: &Path, target_dir: &Path, spec: &ModelSpec) -> Result<(), String> {
    complete_dir(target_dir, spec.required_files).ok_or("模型文件缺失或不完整")?;
    let dest = root.join(spec.id);
    let previous = root.join(format!(".{}.previous", spec.id));
    if previous.exists() {
        if !dest.exists() {
            fs::rename(&previous, &dest).map_err(|e| e.to_string())?;
        } else {
            fs::remove_dir_all(&previous).map_err(|e| e.to_string())?;
        }
    }
    if dest.exists() {
        fs::rename(&dest, &previous).map_err(|e| format!("备份旧模型失败: {e}"))?;
    }
    if let Err(e) = fs::rename(target_dir, &dest) {
        if previous.exists() {
            fs::rename(&previous, &dest).map_err(|err| format!("恢复模型失败: {err}"))?;
        }
        return Err(format!("保存模型失败: {e}"));
    }
    if previous.exists() {
        let _ = fs::remove_dir_all(previous);
    }
    Ok(())
}

async fn download_archive(url: &str, spec: &ModelSpec, dir: &Path) -> Result<(), String> {
    let file = dir.join(spec.artifact);
    download_file_stream(url, &file, spec.id, 5, 82).await?;
    if spec.archive_ext == "tar.bz2" {
        set_progress(spec.id, true, 85, None);
        #[cfg(target_os = "windows")]
        let mut cmd = Command::new(
            std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
                .join("System32")
                .join("tar.exe"),
        );
        #[cfg(target_os = "windows")]
        cmd.creation_flags(0x08000000);
        #[cfg(not(target_os = "windows"))]
        let mut cmd = Command::new("/usr/bin/tar");
        let out = cmd
            .arg("-xjf")
            .arg(&file)
            .arg("-C")
            .arg(dir)
            .output()
            .await
            .map_err(|e| format!("解压失败: {e}"))?;
        if !out.status.success() {
            return Err("模型压缩包无效，解压失败".into());
        }
        fs::remove_file(file).map_err(|e| e.to_string())?;
    }
    complete_dir(dir, spec.required_files).ok_or("模型文件缺失或不完整")?;
    Ok(())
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

        let custom = build_source_urls(
            "asr-models",
            "org/repo",
            "a.tar.bz2",
            false,
            "nas.local/models",
        );
        assert_eq!(custom.len(), 3);
        assert_eq!(custom[0], "nas.local/models/a.tar.bz2");
        assert!(custom[1].contains("github"));
    }

    #[test]
    fn replacement_is_all_or_nothing() {
        let root = tempfile::tempdir().unwrap();
        let spec = &MODEL_SPECS[2];
        let current = root.path().join(spec.id);
        let staged = root.path().join("stage");
        fs::create_dir(&current).unwrap();
        fs::create_dir(&staged).unwrap();
        let model = current.join(spec.artifact);
        fs::write(&model, [1; 8192]).unwrap();
        fs::write(staged.join(spec.artifact), b"not a model").unwrap();
        assert!(replace_model(root.path(), &staged, spec).is_err());
        assert_eq!(fs::read(&model).unwrap(), vec![1; 8192]);
        fs::write(staged.join(spec.artifact), [2; 8192]).unwrap();
        replace_model(root.path(), &staged, spec).unwrap();
        assert_eq!(fs::read(&model).unwrap(), vec![2; 8192]);
        assert!(!root.path().join(".vad-silero.previous").exists());
    }

    #[test]
    fn test_check_installed_files_in_temp_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let nested = base.join("sherpa");
        fs::create_dir(&nested).unwrap();
        let spec = &MODEL_SPECS[0];
        for file in &spec.required_files[..2] {
            fs::write(base.join(file), [1; 2048]).unwrap();
        }
        assert!(complete_dir(base, spec.required_files).is_none());
        for file in &spec.required_files[2..] {
            fs::write(nested.join(file), [1; 8192]).unwrap();
        }
        assert!(complete_dir(base, spec.required_files).is_none());
        for file in &spec.required_files[..2] {
            fs::write(nested.join(file), [1; 2048]).unwrap();
        }
        assert_eq!(
            complete_dir(base, spec.required_files),
            Some(nested.clone())
        );
        fs::write(nested.join(spec.required_files[3]), []).unwrap();
        assert!(complete_dir(base, spec.required_files).is_none());
    }
}
