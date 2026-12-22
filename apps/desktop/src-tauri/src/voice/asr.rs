use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

use crate::state::{now_secs, AppState};
use crate::voice::model_manager::models_root_dir;

fn find_file_recursive_1(dir: &Path, name: &str) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for ent in entries.flatten() {
            let p = ent.path();
            if p.is_dir() {
                let nested = p.join(name);
                if nested.is_file() {
                    return Some(nested);
                }
            }
        }
    }
    None
}

pub fn find_sense_voice_model_files() -> Option<(PathBuf, PathBuf)> {
    let base = models_root_dir().join("asr-sense-voice-int8");
    let model = find_file_recursive_1(&base, "model.int8.onnx")?;
    let tokens = find_file_recursive_1(&base, "tokens.txt")?;
    Some((model, tokens))
}

pub fn find_sherpa_cli() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("XIAOJU_ASR_BIN") {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut candidates = Vec::new();
    if let Some(h) = dirs::home_dir() {
        candidates.push(h.join(".xiaoju-desk").join("bin").join("sherpa-onnx-offline"));
        candidates.push(h.join(".local").join("bin").join("sherpa-onnx-offline"));
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin/sherpa-onnx-offline"));
    candidates.push(PathBuf::from("/usr/local/bin/sherpa-onnx-offline"));
    candidates.into_iter().find(|p| p.is_file())
}

pub fn parse_sherpa_transcript(raw: &str) -> String {
    // sherpa-onnx-offline prints JSON lines like {"text":"..."} or plain transcript lines
    for line in raw.lines().rev() {
        let trimmed = line.trim();
        if trimmed.starts_with('{') {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
                if let Some(txt) = v.get("text").and_then(|s| s.as_str()) {
                    let clean = txt.trim();
                    if !clean.is_empty() {
                        return clean.to_string();
                    }
                }
            }
        }
    }
    raw.lines()
        .rev()
        .map(|l| l.trim())
        .find(|l| !l.is_empty() && !l.starts_with("----") && !l.contains("Elapsed"))
        .unwrap_or("")
        .to_string()
}

pub fn strip_wake_word(text: &str, wake_word: &str) -> (bool, String) {
    let trimmed = text.trim();
    let w = wake_word.trim();
    if w.is_empty() {
        return (true, trimmed.to_string());
    }
    if let Some(idx) = trimmed.find(w) {
        let after = trimmed[idx + w.len()..]
            .trim_start_matches(|c: char| {
                c.is_whitespace() || matches!(c, '子' | '，' | ',' | '。' | '！' | '!' | '：' | ':')
            })
            .trim();
        return (true, after.to_string());
    }
    (false, trimmed.to_string())
}

pub async fn transcribe_wav_offline(wav_bytes: &[u8]) -> Result<String, String> {
    let (model_path, tokens_path) = find_sense_voice_model_files()
        .ok_or("未检测到 SenseVoice 离线模型，请先在控制台下载")?;
    let cli = find_sherpa_cli()
        .ok_or("未检测到 sherpa-onnx-offline 可执行文件（可放入 ~/.xiaoju-desk/bin/ 或设置 XIAOJU_ASR_BIN）")?;

    let tmp_wav = std::env::temp_dir().join(format!(
        "xiaoju_asr_{}.wav",
        (now_secs() * 1000.0) as u64
    ));
    fs::write(&tmp_wav, wav_bytes).map_err(|e| format!("写入临时 WAV 失败: {}", e))?;

    let out = tokio::time::timeout(
        Duration::from_secs(20),
        Command::new(&cli)
            .args([
                &format!("--sense-voice-model={}", model_path.display()),
                &format!("--tokens={}", tokens_path.display()),
                "--num-threads=2",
                &tmp_wav.display().to_string(),
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output(),
    )
    .await;
    let _ = fs::remove_file(&tmp_wav);

    let output = out
        .map_err(|_| "离线转写超时".to_string())?
        .map_err(|e| format!("执行 sherpa-onnx-offline 失败: {}", e))?;

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let transcript = parse_sherpa_transcript(&combined);
    if transcript.is_empty() {
        Err("未识别到有效语音内容".into())
    } else {
        Ok(transcript)
    }
}

pub async fn transcribe_and_dispatch(state: AppState, wav_bytes: Vec<u8>) {
    let mut vs = state.get_voice_state();
    let in_followup = vs.status == "followup_window" && vs.followup_remaining_sec > 0;
    vs.status = "transcribing".into();
    vs.ts = now_secs();
    state.set_voice_state(vs);

    let cfg = crate::config::load_config().voice;
    match transcribe_wav_offline(&wav_bytes).await {
        Ok(raw_text) => {
            let (has_wake, command) = strip_wake_word(&raw_text, &cfg.wake_word);
            let pending_approval = state
                .inner
                .read()
                .ok()
                .and_then(|g| g.pending_approval.as_ref().map(|_| true))
                .unwrap_or(false);

            if has_wake || in_followup || pending_approval {
                let final_prompt = if command.is_empty() { raw_text } else { command };
                let _ = crate::voice::pipeline::handle_voice_utterance(state, final_prompt, true).await;
            } else {
                let mut idle = state.get_voice_state();
                idle.status = "idle".into();
                idle.last_transcript = raw_text;
                idle.ts = now_secs();
                state.set_voice_state(idle);
            }
        }
        Err(err) => {
            let mut idle = state.get_voice_state();
            idle.status = "idle".into();
            idle.last_reply = err;
            idle.ts = now_secs();
            state.set_voice_state(idle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_wake_word_and_parse_sherpa_output() {
        let json_out = "loading...\n{\"text\":\"小橘子，帮我切下一首歌\"}\n";
        let parsed = parse_sherpa_transcript(json_out);
        assert_eq!(parsed, "小橘子，帮我切下一首歌");

        let (matched, cmd) = strip_wake_word(&parsed, "小橘");
        assert!(matched);
        assert_eq!(cmd, "帮我切下一首歌");

        let (no_match, raw) = strip_wake_word("今天天气不错", "小橘");
        assert!(!no_match);
        assert_eq!(raw, "今天天气不错");
    }
}
