#[cfg(target_os = "macos")]
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
#[cfg(target_os = "macos")]
use tokio::process::Command;
use xiaoju_core::{VoiceConfig, VoicePipelineState};

use crate::state::{now_secs, AppState};
use crate::voice::model_manager::are_core_models_ready;

#[derive(Debug, PartialEq, Eq)]
pub enum VoiceIntent {
    ApprovalAllow,
    ApprovalDeny,
    ApprovalOption(String),
    DailyReportQuery,
    PetBondQuery,
    MusicControl(&'static str),
    DispatchAgent { agent: &'static str, prompt: String },
    FollowupLast { prompt: String },
    StatusQuery,
}

/// Match a voice utterance against custom approval options (by ordinal A/B/C/1/2/3 or substring).
fn match_approval_option(utterance: &str, options: &[String]) -> Option<String> {
    if options.len() < 2 {
        return None;
    }
    let lower = utterance.trim().to_lowercase();
    let idx_patterns: &[(&[&str], usize)] = &[
        (&["第一个", "选一", "选1", "方案一", "方案1", "方案a", "选a", "第一项"], 0),
        (&["第二个", "选二", "选2", "方案二", "方案2", "方案b", "选b", "第二项"], 1),
        (&["第三个", "选三", "选3", "方案三", "方案3", "方案c", "选c", "第三项"], 2),
        (&["第四个", "选四", "选4", "方案四", "方案4", "方案d", "选d", "第四项"], 3),
    ];
    for (keys, idx) in idx_patterns {
        if *idx < options.len() && keys.iter().any(|k| lower.contains(k)) {
            return Some(options[*idx].clone());
        }
    }
    for opt in options {
        let o_low = opt.trim().to_lowercase();
        if o_low.chars().count() >= 2 && lower.contains(&o_low) {
            return Some(opt.clone());
        }
    }
    None
}

/// Pure intent parser for offline low-latency voice commands before falling back to LLM ReAct.
pub fn parse_voice_intent(utterance: &str, has_pending_approval: bool) -> VoiceIntent {
    let text = utterance.trim();
    let lower = text.to_lowercase();

    if has_pending_approval {
        let has_word = |w: &str| {
            lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == w)
        };
        if ["放行", "同意", "允许", "可以", "通过", "确认"]
            .iter()
            .any(|k| lower.contains(k))
            || has_word("yes")
            || has_word("allow")
        {
            return VoiceIntent::ApprovalAllow;
        }
        if ["拒绝", "不行", "取消", "拦截", "不要"]
            .iter()
            .any(|k| lower.contains(k))
            || has_word("no")
            || has_word("deny")
        {
            return VoiceIntent::ApprovalDeny;
        }
    }

    if ["亲密度", "好感度", "亲密等级", "多少级", "心情怎么样", "我们的关系"]
        .iter()
        .any(|k| text.contains(k))
    {
        return VoiceIntent::PetBondQuery;
    }

    if ["战报", "日报", "今天干了多少", "打工统计", "工作统计", "今天工作总结", "收工", "下班了", "总结一下今天", "今天辛苦"]
        .iter()
        .any(|k| text.contains(k))
    {
        return VoiceIntent::DailyReportQuery;
    }

    if ["下一首", "切歌", "换一首", "next"].iter().any(|k| lower.contains(k)) {
        return VoiceIntent::MusicControl("next");
    }
    if ["上一首", "前一首", "prev"].iter().any(|k| lower.contains(k)) {
        return VoiceIntent::MusicControl("prev");
    }
    let is_timer_or_pomo = ["番茄", "计时", "倒计时", "定时", "提醒", "闹钟"]
        .iter()
        .any(|k| text.contains(k));
    if !is_timer_or_pomo {
        let exact_music_toggle = matches!(
            lower.as_str(),
            "暂停" | "停一下" | "暂停音乐" | "暂停播放" | "继续播放" | "播放音乐" | "继续放歌" | "pause" | "play"
        ) || text.ends_with("暂停音乐")
            || text.ends_with("暂停播放")
            || text.ends_with("继续播放");
        if exact_music_toggle {
            return VoiceIntent::MusicControl("toggle");
        }
    }

    let is_agent_query_not_dispatch = ["额度", "配额", "用量", "剩余", "忙吗", "在忙", "在干嘛", "状态", "几次", "多少", "是什么"]
        .iter()
        .any(|k| text.contains(k));
    let has_dispatch_verb = ["让", "叫", "派", "帮我", "去", "写", "改", "修", "查", "跑", "分析", "重构", "提交", "编译", "测试", "看看代码"]
        .iter()
        .any(|k| text.contains(k));

    if !is_agent_query_not_dispatch && has_dispatch_verb {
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
    }

    let is_everyday_topic = ["天气", "音乐", "歌", "番茄", "音量", "闹钟", "提醒", "倒计时", "灯", "空调", "窗帘", "温度", "时间", "几点"]
        .iter()
        .any(|k| text.contains(k));
    if !is_everyday_topic
        && (["追问", "继续刚才", "顺着刚才", "继续那个任务"]
            .iter()
            .any(|k| text.starts_with(k))
            || (["继续", "顺便", "再帮我"].iter().any(|k| text.starts_with(k)) && has_dispatch_verb))
    {
        return VoiceIntent::FollowupLast {
            prompt: text.to_string(),
        };
    }

    VoiceIntent::StatusQuery
}

static SPEAKING_DEPTH: AtomicUsize = AtomicUsize::new(0);
static SPEAKING_COOLDOWN_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
static TTS_SERIAL_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();

fn tts_serial_lock() -> &'static tokio::sync::Mutex<()> {
    TTS_SERIAL_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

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

async fn speak_tts_inner(text: &str, cfg: &VoiceConfig) {
    let _guard = SpeakingGuard::enter();
    let engine = cfg.tts_engine.trim();
    if engine == "custom_api" {
        let (base_url, api_key) = if cfg.tts_reuse_llm {
            let llm = crate::config::load_config().llm;
            (llm.base_url, llm.api_key)
        } else {
            (cfg.tts_base_url.clone(), cfg.tts_api_key.clone())
        };
        if crate::voice::edge_tts::speak_custom_tts(
            text,
            &base_url,
            &api_key,
            &cfg.tts_model,
            &cfg.tts_voice,
        )
        .await
        .is_ok()
        {
            return;
        }
    } else if engine.is_empty() || engine == "edge_tts" {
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
        let text = text.to_string();
        let _ = tokio::task::spawn_blocking(move || {
            crate::win_native::speak_text_sapi(&text);
        })
        .await;
    }
}

pub async fn speak_with_system_tts(text: &str, cfg: &VoiceConfig) {
    if text.trim().is_empty() {
        return;
    }
    let _serial = tts_serial_lock().lock().await;
    let max_secs = ((text.chars().count() as u64) / 3 + 12).clamp(15, 45);
    let _ = tokio::time::timeout(
        Duration::from_secs(max_secs),
        speak_tts_inner(text, cfg),
    )
    .await;
}

/// Speak proactively while syncing the OLED voice stage (speaking animation + subtitle),
/// then restore the idle/listening_kws state once finished.
pub async fn speak_with_stage(state: &AppState, text: &str, cfg: &VoiceConfig) {
    speak_with_stage_ex(state, text, cfg, false).await;
}

/// Speak proactively on the OLED voice stage and immediately open a wake-word-free
/// follow-up listening window so the user can give follow-up instructions right away.
pub async fn speak_with_stage_followup(state: &AppState, text: &str, cfg: &VoiceConfig) {
    speak_with_stage_ex(state, text, cfg, true).await;
}

async fn speak_with_stage_ex(
    state: &AppState,
    text: &str,
    cfg: &VoiceConfig,
    open_followup: bool,
) {
    let clean = text.trim();
    if clean.is_empty() {
        return;
    }
    let _serial = tts_serial_lock().lock().await;
    let prev = state.get_voice_state();
    let restore_status = if prev.status == "listening_kws" || prev.models_ready {
        "listening_kws".to_string()
    } else {
        "idle".to_string()
    };

    let mut speaking_vs = prev.clone();
    speaking_vs.status = "speaking".into();
    speaking_vs.last_reply = clean.to_string();
    speaking_vs.followup_remaining_sec = 0;
    speaking_vs.ts = now_secs();
    state.set_voice_state(speaking_vs);

    let max_secs = ((clean.chars().count() as u64) / 3 + 12).clamp(15, 45);
    let _ = tokio::time::timeout(
        Duration::from_secs(max_secs),
        speak_tts_inner(clean, cfg),
    )
    .await;

    let cur = state.get_voice_state();
    if cur.status != "speaking" {
        return;
    }
    if open_followup && !state.is_external_mic_busy() {
        let window_sec = cfg.followup_window_sec.clamp(3, 15);
        let mut fu_vs = cur;
        fu_vs.status = "followup_window".into();
        fu_vs.last_transcript = "继续说，我在听…".into();
        fu_vs.followup_remaining_sec = window_sec;
        fu_vs.ts = now_secs();
        state.set_voice_state(fu_vs);

        if crate::voice::native_engine::is_native_voice_running() {
            crate::voice::native_engine::request_followup_window();
            return;
        }
        // Fallback countdown if native voice engine is not running
        let state_bg = state.clone();
        let restore_bg = restore_status;
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(window_sec)).await;
            let now_vs = state_bg.get_voice_state();
            if now_vs.status == "followup_window" {
                let mut done = now_vs;
                done.status = restore_bg;
                done.followup_remaining_sec = 0;
                done.ts = now_secs();
                state_bg.set_voice_state(done);
            }
        });
        return;
    }

    let mut done_vs = cur;
    done_vs.status = restore_status;
    done_vs.followup_remaining_sec = 0;
    done_vs.ts = now_secs();
    state.set_voice_state(done_vs);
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
    crate::daily_report::record_voice_interaction();
    let (v_bond, v_lvl, v_gained) = crate::daily_report::record_bond_action("voice", 0, 0.0);
    if v_gained > 0 || v_lvl {
        if let Ok(mut v) = serde_json::to_value(&v_bond) {
            if let Some(obj) = v.as_object_mut() {
                obj.insert("leveled_up".into(), serde_json::Value::Bool(v_lvl));
                obj.insert("xp_gained".into(), serde_json::Value::from(v_gained));
            }
            state.broadcast("pet_bond", v);
        }
    }
    let current_ap = state.current_approval();
    let pending_id = current_ap.as_ref().map(|p| p.id.clone());

    let intent = if let Some(ref ap) = current_ap {
        if let Some(opt) = match_approval_option(&transcript, &ap.options) {
            VoiceIntent::ApprovalOption(opt)
        } else {
            parse_voice_intent(&transcript, true)
        }
    } else {
        parse_voice_intent(&transcript, false)
    };
    let is_llm_turn = matches!(intent, VoiceIntent::StatusQuery);
    let reply = match intent {
        VoiceIntent::ApprovalOption(choice) => {
            if let Some(id) = pending_id {
                state.decide_approval(&id, &choice);
                format!("好的，已为你拍板选择：{}。", choice)
            } else {
                "当前没有待审批的操作。".into()
            }
        }
        VoiceIntent::PetBondQuery => {
            let b = crate::daily_report::get_pet_bond();
            let remain = b.next_level_xp.saturating_sub(b.xp);
            let next_hint = if b.level >= 10 {
                "已经满级啦".to_string()
            } else {
                format!("距离下一级还差 {} 点经验", remain)
            };
            format!(
                "我们现在是 {} 级{}，亲密度 {} 点，心情 {} 分，已连续陪伴 {} 天，{}。",
                b.level, b.title, b.xp, b.mood, b.streak_days, next_hint
            )
        }
        VoiceIntent::DailyReportQuery => {
            let summary = crate::daily_report::format_spoken_summary();
            let (bond, leveled_up, gained) = crate::daily_report::record_bond_action("wrapup", 0, 0.0);
            if let Ok(mut v) = serde_json::to_value(&bond) {
                if let Some(obj) = v.as_object_mut() {
                    obj.insert("leveled_up".into(), serde_json::Value::Bool(leveled_up));
                    obj.insert("xp_gained".into(), serde_json::Value::from(gained));
                }
                state.broadcast("pet_bond", v);
            }
            let is_wrapup = ["收工", "下班", "辛苦"].iter().any(|k| transcript.contains(k));
            let title = if is_wrapup { "今日收工战报" } else { "今日 AI 协同战报" };
            state.set_dashboard_card(Some(xiaoju_core::DashboardCard {
                id: format!("report-{}", (now_secs() * 1000.0) as u64),
                title: title.into(),
                body: summary.clone(),
                level: "success".into(),
                progress: None,
                app: "xiaoju".into(),
                ts: now_secs(),
                ttl: 18.0,
            }));
            if is_wrapup {
                format!("{} 辛苦啦，好好休息哦。", summary)
            } else {
                summary
            }
        }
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
            if state.get_last_task().is_some() {
                match crate::dispatch::followup_last_task(state.clone(), prompt) {
                    Ok(_) => "已顺着上一轮会话继续追问。".into(),
                    Err(e) => e,
                }
            } else {
                let llm_cfg = crate::config::load_config().llm;
                if crate::llm::is_llm_configured(&llm_cfg) {
                    crate::llm::chat_react_loop(&state, &llm_cfg, &prompt, 4)
                        .await
                        .unwrap_or_else(|_| "目前还没有最近的后台编程任务可以追问。".into())
                } else {
                    "目前还没有最近的后台编程任务可以追问。".into()
                }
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
            } else {
                let asking_status = ["忙", "在干嘛", "状态", "空闲", "额度", "配额", "agent", "claude", "codex", "antigravity"]
                    .iter()
                    .any(|k| transcript.to_lowercase().contains(k));
                if asking_status {
                    if busy.active {
                        format!("当前 {} 正在后台干活。", busy.apps.join("、"))
                    } else {
                        "目前所有 AI Agent 都空闲，随时可以吩咐我。".into()
                    }
                } else {
                    "我听到啦，但你还没配置大模型，请在桌面端「大模型与工具」里填好 API Key 就能和我自由对话了。".into()
                }
            }
        }
    };
    if !is_llm_turn {
        state.push_voice_turn(&transcript, &reply);
    }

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
        assert_eq!(parse_voice_intent("暂停番茄钟", false), VoiceIntent::StatusQuery);
        assert_eq!(parse_voice_intent("播放周杰伦的晴天", false), VoiceIntent::StatusQuery);
        assert_eq!(parse_voice_intent("再帮我查一下天气", false), VoiceIntent::StatusQuery);
        assert_eq!(parse_voice_intent("Claude 额度还剩多少", false), VoiceIntent::StatusQuery);
    }
}
