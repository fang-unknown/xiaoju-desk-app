use serde_json::Value;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::process::Command;
use xiaoju_core::{FollowupHint, LastAgentTask};

use crate::state::{now_secs, AppState};

pub fn normalize_agent(agent: &str) -> (&'static str, &'static str) {
    match agent.trim().to_lowercase().as_str() {
        "claude" | "claude-code" => ("claude", "claude"),
        "codex" => ("codex", "codex"),
        "agy" | "antigravity" | "gemini" => ("agy", "antigravity"),
        _ => ("claude", "claude"),
    }
}

fn find_cli(bin_name: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(h) = dirs::home_dir() {
        candidates.push(h.join(".local").join("bin").join(bin_name));
    }
    candidates.push(PathBuf::from("/opt/homebrew/bin").join(bin_name));
    candidates.push(PathBuf::from("/usr/local/bin").join(bin_name));
    for p in candidates {
        if p.exists() {
            return Some(p);
        }
    }
    Some(PathBuf::from(bin_name))
}

pub fn build_agent_args(
    agent_key: &str,
    prompt: &str,
    resume_session_id: &str,
    is_followup: bool,
    prev_context: Option<(&str, &str)>,
) -> Vec<String> {
    match agent_key {
        "claude" => {
            if !resume_session_id.is_empty() {
                vec![
                    "--resume".into(),
                    resume_session_id.into(),
                    "-p".into(),
                    prompt.into(),
                    "--output-format".into(),
                    "json".into(),
                ]
            } else {
                vec![
                    "-p".into(),
                    prompt.into(),
                    "--output-format".into(),
                    "json".into(),
                ]
            }
        }
        "codex" => {
            if is_followup {
                vec!["exec".into(), "resume".into(), "--last".into(), prompt.into()]
            } else {
                vec!["exec".into(), prompt.into()]
            }
        }
        _ => {
            let full = if is_followup {
                if let Some((prev_p, prev_o)) = prev_context {
                    format!(
                        "上一轮任务：{}\n上一轮输出摘要：{}\n\n继续追问与指令：{}",
                        prev_p, prev_o, prompt
                    )
                } else {
                    prompt.to_string()
                }
            } else {
                prompt.to_string()
            };
            vec!["-p".into(), full, "--mode".into(), "accept-edits".into()]
        }
    }
}

pub fn parse_claude_json_output(stdout: &str) -> (String, String) {
    let trimmed = stdout.trim();
    if trimmed.starts_with('{') {
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            let sid = v
                .get("session_id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let res = v
                .get("result")
                .and_then(|x| x.as_str())
                .unwrap_or(trimmed)
                .to_string();
            return (sid, res);
        }
    }
    (String::new(), trimmed.to_string())
}

fn summarize_brief(agent_key: &str, out: &str, ok: bool) -> String {
    let first_line = out
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or(if ok { "任务已完成" } else { "执行失败" });
    let clipped: String = first_line.chars().take(48).collect();
    if ok {
        format!("{} 完成：{}", agent_key, clipped)
    } else {
        format!("{} 异常：{}", agent_key, clipped)
    }
}

pub fn spawn_agent_dispatch(
    state: AppState,
    agent: &str,
    prompt: String,
    workdir: Option<String>,
    resume_session_id: String,
    is_followup: bool,
) -> Result<serde_json::Value, String> {
    if prompt.trim().is_empty() {
        return Err("任务指令不能为空".into());
    }
    let (agent_key, busy_app) = normalize_agent(agent);
    let cli = find_cli(agent_key).ok_or_else(|| format!("未找到 {} CLI", agent_key))?;

    let dir = workdir
        .filter(|d| !d.trim().is_empty() && PathBuf::from(d).is_dir())
        .unwrap_or_else(|| {
            let cfg = crate::config::load_config();
            if PathBuf::from(&cfg.workspace_root).is_dir() {
                cfg.workspace_root
            } else {
                dirs::home_dir()
                    .map(|h| h.display().to_string())
                    .unwrap_or_else(|| ".".into())
            }
        });

    let prev_ctx = if is_followup && agent_key == "agy" {
        state.get_last_task().map(|t| (t.prompt, t.raw_tail))
    } else {
        None
    };

    let args = build_agent_args(
        agent_key,
        &prompt,
        &resume_session_id,
        is_followup,
        prev_ctx.as_ref().map(|(p, o)| (p.as_str(), o.as_str())),
    );

    let dir_clone = dir.clone();
    let prompt_clone = prompt.clone();
    tauri::async_runtime::spawn(async move {
        state.set_app_busy(busy_app, true, 200.0);
        let mut cmd = Command::new(&cli);
        cmd.args(&args)
            .current_dir(&dir_clone)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let (ok, mut session_id, output_text) = match tokio::time::timeout(
            std::time::Duration::from_secs(180),
            cmd.output(),
        )
        .await
        {
            Ok(Ok(res)) => {
                let stdout_s = String::from_utf8_lossy(&res.stdout).to_string();
                let stderr_s = String::from_utf8_lossy(&res.stderr).to_string();
                let (sid, mut body) = if agent_key == "claude" {
                    parse_claude_json_output(&stdout_s)
                } else {
                    (String::new(), stdout_s)
                };
                if !stderr_s.trim().is_empty() {
                    body = format!("{}\n{}", body, stderr_s).trim().to_string();
                }
                (res.status.success(), sid, body)
            }
            Ok(Err(e)) => (false, String::new(), format!("启动失败: {}", e)),
            Err(_) => (false, String::new(), "任务执行超过 3 分钟超时".into()),
        };

        if session_id.is_empty() {
            session_id = resume_session_id;
        }
        state.set_app_busy(busy_app, false, 180.0);

        let summary = summarize_brief(agent_key, &output_text, ok);
        let raw_tail: String = output_text
            .chars()
            .rev()
            .take(1500)
            .collect::<String>()
            .chars()
            .rev()
            .collect();

        state.set_last_task(LastAgentTask {
            agent: agent_key.into(),
            app: busy_app.into(),
            workdir: dir_clone,
            session_id,
            prompt: prompt_clone.chars().take(500).collect(),
            summary: summary.clone(),
            raw_tail,
            ok,
            finished_at: now_secs(),
        });

        state.set_followup_hint(FollowupHint {
            active: true,
            app: busy_app.into(),
            summary: summary.clone(),
            ts: now_secs(),
        });

        let title = match busy_app {
            "claude" => "Claude Code",
            "codex" => "Codex",
            _ => "Antigravity",
        };
        state.push_task_flash(busy_app, title, ok, &summary);
        let speak_msg = format!("{} 后台任务{}。{}", title, if ok { "已完成" } else { "执行异常" }, summary);
        let cfg = crate::config::load_config().voice;
        let voice = if cfg.tts_voice.trim().is_empty() || !cfg.tts_voice.contains('-') {
            "zh-CN-XiaoxiaoNeural".to_string()
        } else {
            cfg.tts_voice.trim().to_string()
        };
        if cfg.tts_engine != "macos_say" {
            let _ = crate::voice::edge_tts::speak_edge_tts(&speak_msg, &voice).await;
        }
    });

    Ok(serde_json::json!({
        "status": "dispatched",
        "agent": agent_key,
        "workdir": dir,
        "followup": is_followup
    }))
}

pub fn followup_last_task(state: AppState, prompt: String) -> Result<serde_json::Value, String> {
    let last = state
        .get_last_task()
        .ok_or("目前还没有最近的后台编程任务可以追问")?;
    spawn_agent_dispatch(
        state,
        &last.agent,
        prompt,
        Some(last.workdir),
        last.session_id,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_claude_json_parse_and_resume_args() {
        let raw = r#"{"session_id":"sess-abc-123","result":"已完成修复并提交"}"#;
        let (sid, body) = parse_claude_json_output(raw);
        assert_eq!(sid, "sess-abc-123");
        assert_eq!(body, "已完成修复并提交");

        let args = build_agent_args("claude", "顺手跑一下测试", &sid, true, None);
        assert_eq!(args[0], "--resume");
        assert_eq!(args[1], "sess-abc-123");

        let codex_args = build_agent_args("codex", "再优化一下", "", true, None);
        assert_eq!(codex_args[0], "exec");
        assert_eq!(codex_args[1], "resume");
        assert_eq!(codex_args[2], "--last");
    }
}
