use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::process::Command;
use xiaoju_core::{VoiceConfig, VoicePipelineState};

use crate::state::{now_secs, AppState};
use crate::voice::model_manager::are_core_models_ready;

#[derive(Debug, PartialEq, Eq)]
pub enum VoiceIntent {
    ApprovalAllow,
    ApprovalDeny,
    MusicControl(&'static str),
    DispatchAgent { agent: &'static str, prompt: String },
    FollowupLast { prompt: String },
    StatusQuery,
}

/// Pure intent parser for offline low-latency voice commands before falling back to LLM ReAct.
pub fn parse_voice_intent(utterance: &str, has_pending_approval: bool) -> VoiceIntent {
    let text = utterance.trim();
    let lower = text.to_lowercase();

    if has_pending_approval {
        if ["放行", "同意", "允许", "可以", "通过", "确认", "yes", "allow"]
            .iter()
            .any(|k| lower.contains(k))
        {
            return VoiceIntent::ApprovalAllow;
        }
        if ["拒绝", "不行", "取消", "拦截", "不要", "no", "deny"]
            .iter()
            .any(|k| lower.contains(k))
        {
            return VoiceIntent::ApprovalDeny;
        }
    }

    if ["下一首", "切歌", "换一首", "next"].iter().any(|k| lower.contains(k)) {
        return VoiceIntent::MusicControl("next");
    }
    if ["上一首", "前一首", "prev"].iter().any(|k| lower.contains(k)) {
        return VoiceIntent::MusicControl("prev");
    }
    if ["暂停", "停一下", "继续播放", "播放音乐", "pause", "play"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return VoiceIntent::MusicControl("toggle");
    }

    if ["继续", "追问", "顺便", "再帮我"]
        .iter()
        .any(|k| text.starts_with(k))
    {
        return VoiceIntent::FollowupLast {
            prompt: text.to_string(),
        };
    }

    if lower.contains("claude") || text.contains("克劳德") {
        return VoiceIntent::DispatchAgent {
            agent: "claude",
            prompt: text.to_string(),
        };
    }
    if lower.contains("codex") {
        return VoiceIntent::DispatchAgent {
            agent: "codex",
            prompt: text.to_string(),
        };
    }
    if lower.contains("antigravity") || lower.contains("agy") || lower.contains("gemini") {
        return VoiceIntent::DispatchAgent {
            agent: "antigravity",
            prompt: text.to_string(),
        };
    }

    VoiceIntent::StatusQuery
}

static SPEAKING_DEPTH: AtomicUsize = AtomicUsize::new(0);
static SPEAKING_COOLDOWN_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn now_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn is_tts_speaking() -> bool {
    SPEAKING_DEPTH.load(Ordering::Relaxed) > 0
        || now_epoch_ms() < SPEAKING_COOLDOWN_UNTIL_MS.load(Ordering::Relaxed)
}

struct SpeakingGuard;
impl SpeakingGuard {
    fn enter() -> Self {
        SPEAKING_DEPTH.fetch_add(1, Ordering::Relaxed);
        Self
    }
}
impl Drop for SpeakingGuard {
    fn drop(&mut self) {
        SPEAKING_COOLDOWN_UNTIL_MS.store(now_epoch_ms().saturating_add(450), Ordering::Relaxed);
        SPEAKING_DEPTH.fetch_sub(1, Ordering::Relaxed);
    }
}

pub async fn speak_with_system_tts(text: &str, cfg: &VoiceConfig) {
    if text.trim().is_empty() {
        return;
    }
    let _guard = SpeakingGuard::enter();
    let engine = cfg.tts_engine.trim();
    if engine.is_empty() || engine == "edge_tts" {
        let voice = if cfg.tts_voice.trim().is_empty() || !cfg.tts_voice.contains('-') {
            "zh-CN-XiaoxiaoNeural"
        } else {
            cfg.tts_voice.trim()
        };
        if crate::voice::edge_tts::speak_edge_tts(text, voice).await.is_ok() {
            return;
        }
    }
    #[cfg(target_os = "macos")]
    {
        let voice = if cfg.tts_voice.trim().is_empty() || cfg.tts_voice.contains('-') {
            "Tingting"
        } else {
            cfg.tts_voice.trim()
        };
        let _ = Command::new("/usr/bin/say")
            .args(["-v", voice, text])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
    #[cfg(target_os = "windows")]
    {
        let safe = text.replace('\'', "''");
        let ps = format!(
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Speak('{}');",
            safe
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await;
    }
}

/// Process a recognized voice utterance, execute local fast-path or agent dispatch,
/// optionally speak TTS, and open the post-TTS follow-up window (default 6s).
pub async fn handle_voice_utterance(
    state: AppState,
    transcript: String,
    speak: bool,
) -> VoicePipelineState {
    handle_voice_utterance_ex(state, transcript, speak, false).await
}

pub async fn handle_voice_utterance_ex(
    state: AppState,
    transcript: String,
    speak: bool,
    sync_speak: bool,
) -> VoicePipelineState {
    let pending_id = state
        .inner
        .read()
        .ok()
        .and_then(|g| g.pending_approval.as_ref().map(|p| p.id.clone()));

    let intent = parse_voice_intent(&transcript, pending_id.is_some());
    let reply = match intent {
        VoiceIntent::ApprovalAllow => {
            if let Some(id) = pending_id {
                state.decide_approval(&id, "allow");
                "好的，已为你放行这次操作。".into()
            } else {
                "当前没有待审批的操作。".into()
            }
        }
        VoiceIntent::ApprovalDeny => {
            if let Some(id) = pending_id {
                state.decide_approval(&id, "deny");
                "好的，已拒绝这次操作。".into()
            } else {
                "当前没有待审批的操作。".into()
            }
        }
        VoiceIntent::MusicControl(action) => {
            let ok = crate::media::send_media_command(action);
            if ok {
                match action {
                    "next" => "已切到下一首。".into(),
                    "prev" => "已切回上一首。".into(),
                    _ => "已切换播放状态。".into(),
                }
            } else {
                "音乐控制未能送达当前播放器。".into()
            }
        }
        VoiceIntent::DispatchAgent { agent, prompt } => {
            match crate::dispatch::spawn_agent_dispatch(
                state.clone(),
                agent,
                prompt,
                None,
                String::new(),
                false,
            ) {
                Ok(_) => format!("已把任务派发给 {} 后台处理，完成后我再叫你。", agent),
                Err(e) => format!("派发失败：{}", e),
            }
        }
        VoiceIntent::FollowupLast { prompt } => {
            match crate::dispatch::followup_last_task(state.clone(), prompt) {
                Ok(_) => "已顺着上一轮会话继续追问。".into(),
                Err(e) => e,
            }
        }
        VoiceIntent::StatusQuery => {
            let busy = state.active_busy_state();
            let llm_cfg = crate::config::load_config().llm;
            if crate::llm::is_llm_configured(&llm_cfg) {
                match crate::llm::chat_react_loop(&state, &llm_cfg, &transcript, 4).await {
                    Ok(ans) => ans,
                    Err(_) => {
                        if busy.active {
                            format!("当前 {} 正在后台干活。", busy.apps.join("、"))
                        } else {
                            "目前所有 AI Agent 都空闲，随时可以吩咐我。".into()
                        }
                    }
                }
            } else if busy.active {
                format!("当前 {} 正在后台干活。", busy.apps.join("、"))
            } else {
                "目前所有 AI Agent 都空闲，随时可以吩咐我。".into()
            }
        }
    };

    let cfg = crate::config::load_config().voice;
    let window_sec = cfg.followup_window_sec.clamp(3, 15);
    let models_ready = are_core_models_ready();

    let mut vs = VoicePipelineState {
        status: if speak { "speaking".into() } else { "followup_window".into() },
        last_transcript: transcript,
        last_reply: reply.clone(),
        followup_remaining_sec: window_sec,
        models_ready,
        mic_level: state.get_mic_level(),
        ts: now_secs(),
    };
    state.set_voice_state(vs.clone());

    if sync_speak {
        if speak {
            speak_with_system_tts(&reply, &cfg).await;
        }
        vs.status = "followup_window".into();
        vs.ts = now_secs();
        state.set_voice_state(vs.clone());
        return vs;
    }

    let state_bg = state.clone();
    let reply_bg = reply;
    let vs_bg = vs.clone();
    tokio::spawn(async move {
        if speak {
            speak_with_system_tts(&reply_bg, &cfg).await;
        }
        for rem in (1..=window_sec).rev() {
            let mut tick = vs_bg.clone();
            tick.status = "followup_window".into();
            tick.followup_remaining_sec = rem;
            tick.ts = now_secs();
            state_bg.set_voice_state(tick);
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let mut done = vs_bg;
        done.status = if are_core_models_ready() {
            "listening_kws".into()
        } else {
            "idle".into()
        };
        done.followup_remaining_sec = 0;
        done.ts = now_secs();
        state_bg.set_voice_state(done);
    });

    if !speak {
        vs.status = "followup_window".into();
    }
    vs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_voice_route_approval_music_and_dispatch() {
        assert_eq!(parse_voice_intent("放行吧", true), VoiceIntent::ApprovalAllow);
        assert_eq!(parse_voice_intent("拒绝掉", true), VoiceIntent::ApprovalDeny);
        assert_eq!(
            parse_voice_intent("切歌下一首", false),
            VoiceIntent::MusicControl("next")
        );
        assert_eq!(
            parse_voice_intent("继续帮我跑一下测试", false),
            VoiceIntent::FollowupLast {
                prompt: "继续帮我跑一下测试".into()
            }
        );
        match parse_voice_intent("让 Claude 检查一下报错", false) {
            VoiceIntent::DispatchAgent { agent, .. } => assert_eq!(agent, "claude"),
            other => panic!("unexpected intent: {:?}", other),
        }
    }
}
