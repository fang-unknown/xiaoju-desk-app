use serde_json::Value;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;
use xiaoju_core::{ActiveDispatchTask, FollowupHint, LastAgentTask};

use crate::state::{now_secs, AppState};

const DISPATCH_MAX_TIMEOUT_SECS: u64 = 30 * 60;
static DISPATCH_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_dispatch_id() -> String {
    let seq = DISPATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("disp-{}-{}", now_secs() as u64, seq)
}

/// Strip ANSI escape sequences and collapse whitespace for compact OLED capsule display.
fn sanitize_progress_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if let Some(&next) = chars.peek() {
                if next == '[' {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                    continue;
                }
            }
            continue;
        }
        if c.is_control() && c != '\t' {
            continue;
        }
        out.push(if c == '\t' { ' ' } else { c });
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_meaningful_progress_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() || t.len() < 2 {
        return false;
    }
    // Skip raw JSON wrapper lines or pure punctuation/dividers
    if t == "{" || t == "}" || t == "[" || t == "]" || t.chars().all(|c| "─━═-_=~*·.".contains(c)) {
        return false;
    }
    true
}

pub fn normalize_agent(agent: &str) -> (&'static str, &'static str) {
    match agent.trim().to_lowercase().as_str() {
        "claude" | "claude-code" => ("claude", "claude"),
        "codex" => ("codex", "codex"),
        "agy" | "antigravity" | "gemini" => ("agy", "antigravity"),
        _ => ("claude", "claude"),
    }
}

#[cfg(target_os = "windows")]
fn strip_windows_verbatim_prefix(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{}", rest))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

fn find_cli(bin_name: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "windows")]
    {
        let exts = ["exe", "cmd", "bat"];
        if let Some(h) = dirs::home_dir() {
            for sub in [".local\\bin", ".cargo\\bin"] {
                for ext in exts {
                    candidates.push(h.join(sub).join(format!("{}.{}", bin_name, ext)));
                }
            }
        }
        if let Ok(appdata) = std::env::var("APPDATA") {
            let npm_dir = PathBuf::from(&appdata).join("npm");
            for ext in exts {
                candidates.push(npm_dir.join(format!("{}.{}", bin_name, ext)));
            }
        }
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for ext in exts {
                    candidates.push(dir.join(format!("{}.{}", bin_name, ext)));
                }
            }
        }
        for p in candidates {
            if p.is_file() {
                return Some(p);
            }
        }
        return Some(PathBuf::from(bin_name));
    }
    #[cfg(not(target_os = "windows"))]
    {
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
                vec![
                    "exec".into(),
                    "resume".into(),
                    "--last".into(),
                    "--skip-git-repo-check".into(),
                    prompt.into(),
                ]
            } else {
                vec![
                    "exec".into(),
                    "--skip-git-repo-check".into(),
                    prompt.into(),
                ]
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

fn strip_markdown_noise(raw: &str) -> String {
    let clean = sanitize_progress_line(raw);
    let trimmed = clean
        .trim_start_matches(|c: char| matches!(c, '#' | '>' | '-' | '*' | '•' | ' '))
        .trim();
    trimmed
        .replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim()
        .to_string()
}

fn is_skippable_summary_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() || t.chars().count() < 3 {
        return true;
    }
    let low = t.to_lowercase();
    if low.starts_with("root agent idle")
        || low.contains("waiting for ") && low.contains("background task")
        || low.starts_with("```")
        || t.starts_with('|')
        || t.chars().all(|c| "─━═-_=~*·.|+: ".contains(c))
    {
        return true;
    }
    false
}

fn extract_conclusion_line(out: &str) -> Option<String> {
    // Prefer the last meaningful non-table, non-noise line so streaming preambles are skipped.
    for raw in out.lines().rev() {
        let t = raw.trim();
        if is_skippable_summary_line(t) {
            continue;
        }
        let cleaned = strip_markdown_noise(t);
        if cleaned.chars().count() >= 4 {
            return Some(cleaned);
        }
    }
    out.lines()
        .map(strip_markdown_noise)
        .find(|l| !l.is_empty())
}

fn summarize_brief(agent_key: &str, out: &str, ok: bool) -> String {
    let line = extract_conclusion_line(out)
        .unwrap_or_else(|| if ok { "任务已完成".into() } else { "执行失败".into() });
    let clipped: String = line.chars().take(60).collect();
    if ok {
        format!("{} 完成：{}", agent_key, clipped)
    } else {
        format!("{} 异常：{}", agent_key, clipped)
    }
}

async fn summarize_for_speech(
    title: &str,
    prompt: &str,
    raw_tail: &str,
    fallback_summary: &str,
    ok: bool,
) -> String {
    let cfg = crate::config::load_config();
    if ok && crate::llm::is_llm_configured(&cfg.llm) && raw_tail.trim().chars().count() >= 12 {
        let sys = "你是桌面语音助手小橘子。请根据后台 Agent 的执行输出，用 1 到 2 句自然纯口语中文向主人汇报最终核心结果与关键数据。禁止使用 Markdown、列表符号、代码块或复述过程，总字数控制在 75 字以内。";
        let user_msg = format!(
            "原任务：{}\n\nAgent 输出结果：\n{}",
            prompt.trim(),
            raw_tail.trim()
        );
        if let Ok(Ok(reply)) = tokio::time::timeout(
            Duration::from_secs(12),
            crate::llm::chat_completion(&cfg.llm, sys, &user_msg),
        )
        .await
        {
            let clean = strip_markdown_noise(&reply);
            if clean.chars().count() >= 4 {
                return clean.chars().take(120).collect();
            }
        }
    }
    format!(
        "{} 后台任务{}。{}",
        title,
        if ok { "已完成" } else { "执行异常" },
        fallback_summary
    )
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

    let cfg = crate::config::load_config();
    let default_root = if PathBuf::from(&cfg.workspace_root).is_dir() {
        PathBuf::from(&cfg.workspace_root)
    } else {
        dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
    };
    let root_canon = std::fs::canonicalize(&default_root).unwrap_or_else(|_| default_root.clone());

    let dir = match workdir.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()) {
        Some(requested) => {
            let req_path = PathBuf::from(&requested);
            if !req_path.is_dir() {
                return Err("指定的工作目录不存在".into());
            }
            let req_canon = std::fs::canonicalize(&req_path)
                .map_err(|_| "无法解析指定的工作目录".to_string())?;
            if !req_canon.starts_with(&root_canon) {
                return Err("工作目录必须位于已配置的工作区根目录内".into());
            }
            #[cfg(target_os = "windows")]
            let req_canon = strip_windows_verbatim_prefix(req_canon);
            req_canon.display().to_string()
        }
        None => {
            #[cfg(target_os = "windows")]
            let root_clean = strip_windows_verbatim_prefix(root_canon);
            #[cfg(not(target_os = "windows"))]
            let root_clean = root_canon;
            root_clean.display().to_string()
        }
    };

    let prev_ctx = if is_followup && agent_key == "agy" {
        state.get_last_task().map(|t| (t.prompt, t.raw_tail))
    } else {
        None
    };

    #[allow(unused_mut)]
    let mut args = build_agent_args(
        agent_key,
        &prompt,
        &resume_session_id,
        is_followup,
        prev_ctx.as_ref().map(|(p, o)| (p.as_str(), o.as_str())),
    );
    #[cfg(target_os = "windows")]
    {
        // Rust rejects embedded CR/LF in arguments passed to .cmd/.bat shims (CVE-2024-24576).
        let is_batch = cli
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
            .unwrap_or(false);
        if is_batch {
            for a in &mut args {
                if a.contains('\n') || a.contains('\r') {
                    *a = a.replace("\r\n", " ").replace(['\r', '\n'], " ");
                }
            }
        }
    }

    let dir_clone = dir.clone();
    let prompt_clone = prompt.clone();
    let task_id = next_dispatch_id();
    let task_id_ret = task_id.clone();
    let started_at = now_secs();
    let initial_progress: String = prompt.trim().chars().take(42).collect();
    state.set_active_dispatch(Some(ActiveDispatchTask {
        id: task_id.clone(),
        agent: agent_key.into(),
        app: busy_app.into(),
        prompt: prompt.chars().take(120).collect(),
        progress: if initial_progress.is_empty() {
            "正在启动...".into()
        } else {
            initial_progress
        },
        started_at,
        updated_at: started_at,
    }));
    let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
    state.register_dispatch_cancel(task_id.clone(), cancel_tx);

    crate::daily_report::record_task_dispatch();
    tauri::async_runtime::spawn(async move {
        state.set_app_busy(busy_app, true, 60.0);
        let mut cmd = Command::new(&cli);
        cmd.args(&args)
            .current_dir(&dir_clone)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(0x08000000);
        }

        let mut cancelled_by_user = false;
        let (ok, mut session_id, output_text) = match cmd.spawn() {
            Ok(mut child) => {
                let child_pid = child.id();
                if let Some(pid) = child_pid {
                    crate::lifecycle::register_child_pid(pid);
                }

                let (line_tx, mut line_rx) = mpsc::unbounded_channel::<(bool, String)>();
                if let Some(stdout) = child.stdout.take() {
                    let tx = line_tx.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(stdout).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            let _ = tx.send((false, line));
                        }
                    });
                }
                if let Some(stderr) = child.stderr.take() {
                    let tx = line_tx.clone();
                    tokio::spawn(async move {
                        let mut lines = BufReader::new(stderr).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            let _ = tx.send((true, line));
                        }
                    });
                }
                drop(line_tx);

                let mut stdout_buf = String::new();
                let mut stderr_buf = String::new();
                let mut last_progress_push = Instant::now() - Duration::from_secs(1);
                let mut heartbeat = tokio::time::interval(Duration::from_secs(15));
                heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                let deadline = tokio::time::sleep(Duration::from_secs(DISPATCH_MAX_TIMEOUT_SECS));
                tokio::pin!(deadline);

                let exit_outcome: Result<std::process::ExitStatus, String> = loop {
                    tokio::select! {
                        biased;
                        _ = &mut cancel_rx => {
                            cancelled_by_user = true;
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                            break Err("已手动取消后台任务".into());
                        }
                        _ = &mut deadline => {
                            let _ = child.kill().await;
                            let _ = child.wait().await;
                            break Err("任务执行超过 30 分钟极限上限已自动中止".into());
                        }
                        _ = heartbeat.tick() => {
                            state.set_app_busy(busy_app, true, 60.0);
                        }
                        maybe_line = line_rx.recv() => {
                            if let Some((is_err, line)) = maybe_line {
                                let target = if is_err { &mut stderr_buf } else { &mut stdout_buf };
                                if target.len() < 128 * 1024 {
                                    if !target.is_empty() {
                                        target.push('\n');
                                    }
                                    target.push_str(&line);
                                }
                                let clean = sanitize_progress_line(&line);
                                if is_meaningful_progress_line(&clean)
                                    && last_progress_push.elapsed() >= Duration::from_millis(250)
                                {
                                    let clipped: String = clean.chars().take(64).collect();
                                    state.update_active_dispatch_progress(&task_id, clipped.clone());
                                    state.push_agent_log(busy_app, "tool", &clipped);
                                    last_progress_push = Instant::now();
                                }
                            } else {
                                // Both stdout & stderr closed; wait for process exit status
                                break match child.wait().await {
                                    Ok(st) => Ok(st),
                                    Err(e) => Err(format!("执行失败: {}", e)),
                                };
                            }
                        }
                        status = child.wait() => {
                            // Drain any remaining buffered lines quickly
                            while let Ok((is_err, line)) = line_rx.try_recv() {
                                let target = if is_err { &mut stderr_buf } else { &mut stdout_buf };
                                if target.len() < 128 * 1024 {
                                    if !target.is_empty() {
                                        target.push('\n');
                                    }
                                    target.push_str(&line);
                                }
                            }
                            break match status {
                                Ok(st) => Ok(st),
                                Err(e) => Err(format!("执行失败: {}", e)),
                            };
                        }
                    }
                };

                if let Some(pid) = child_pid {
                    crate::lifecycle::unregister_child_pid(pid);
                }

                match exit_outcome {
                    Ok(status) => {
                        let (sid, mut body) = if agent_key == "claude" {
                            parse_claude_json_output(&stdout_buf)
                        } else {
                            (String::new(), stdout_buf)
                        };
                        if !stderr_buf.trim().is_empty() {
                            body = format!("{}\n{}", body, stderr_buf).trim().to_string();
                        }
                        (status.success(), sid, body)
                    }
                    Err(msg) => (false, String::new(), msg),
                }
            }
            Err(e) => (false, String::new(), format!("启动失败: {}", e)),
        };

        state.unregister_dispatch_cancel(&task_id);
        state.clear_active_dispatch_if(&task_id);

        if session_id.is_empty() {
            session_id = resume_session_id;
        }
        state.set_app_busy(busy_app, false, 180.0);

        if cancelled_by_user {
            state.push_agent_log(busy_app, "done", "已手动中止后台任务");
            return;
        }

        let title = match busy_app {
            "claude" => "Claude Code",
            "codex" => "Codex",
            _ => "Antigravity",
        };
        let fallback_summary = summarize_brief(agent_key, &output_text, ok);
        let raw_tail: String = output_text
            .chars()
            .rev()
            .take(1500)
            .collect::<String>()
            .chars()
            .rev()
            .collect();

        let speak_msg =
            summarize_for_speech(title, &prompt_clone, &raw_tail, &fallback_summary, ok).await;
        let display_summary = if ok && !speak_msg.is_empty() {
            speak_msg.chars().take(72).collect()
        } else {
            fallback_summary.clone()
        };

        state.set_last_task(LastAgentTask {
            agent: agent_key.into(),
            app: busy_app.into(),
            workdir: dir_clone,
            session_id,
            prompt: prompt_clone.chars().take(500).collect(),
            summary: display_summary.clone(),
            raw_tail,
            ok,
            finished_at: now_secs(),
        });

        state.set_followup_hint(FollowupHint {
            active: true,
            app: busy_app.into(),
            summary: display_summary.clone(),
            ts: now_secs(),
        });

        state.push_voice_turn(&prompt_clone, &speak_msg);
        state.push_task_flash(busy_app, title, ok, &display_summary);
        let cfg = crate::config::load_config().voice;
        crate::voice::pipeline::speak_with_stage_followup(&state, &speak_msg, &cfg).await;
    });

    Ok(serde_json::json!({
        "status": "dispatched",
        "id": task_id_ret,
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

        let codex_init = build_agent_args("codex", "检查磁盘", "", false, None);
        assert_eq!(codex_init, vec!["exec", "--skip-git-repo-check", "检查磁盘"]);

        let codex_args = build_agent_args("codex", "再优化一下", "", true, None);
        assert_eq!(
            codex_args,
            vec!["exec", "resume", "--last", "--skip-git-repo-check", "再优化一下"]
        );
    }

    #[test]
    fn test_sanitize_progress_line_and_cancel_state() {
        let cleaned = sanitize_progress_line("\x1b[32mRunning\x1b[0m   du -sh ~/*\r\n");
        assert_eq!(cleaned, "Running du -sh ~/*");
        assert!(is_meaningful_progress_line(&cleaned));
        assert!(!is_meaningful_progress_line("───────"));

        let st = AppState::new(8089, "127.0.0.1".into());
        let (tx, mut rx) = tokio::sync::oneshot::channel();
        st.set_active_dispatch(Some(ActiveDispatchTask {
            id: "disp-test-1".into(),
            agent: "agy".into(),
            app: "antigravity".into(),
            prompt: "检查磁盘".into(),
            progress: "正在扫描...".into(),
            started_at: 100.0,
            updated_at: 100.0,
        }));
        st.register_dispatch_cancel("disp-test-1".into(), tx);
        st.update_active_dispatch_progress("disp-test-1", "扫描 /Users".into());
        assert_eq!(
            st.get_active_dispatch().unwrap().progress,
            "扫描 /Users"
        );
        assert!(st.cancel_active_dispatch(Some("disp-test-1")));
        assert!(rx.try_recv().is_ok());
        assert!(st.get_active_dispatch().is_none());

        let sample_out = "正在统计用户主目录大小，完成后立即为你汇总。\n\
            | 目录 | 大小 |\n\
            | :--- | :---: |\n\
            ### 结论\n\
            本机主磁盘剩余空间约 **16 GiB**，使用率已达 93%。\n\
            root agent idle; waiting for 1 background task(s) to finish\n";
        let brief = summarize_brief("agy", sample_out, true);
        assert!(brief.contains("16 GiB"), "unexpected brief: {}", brief);
        assert!(!brief.contains("正在统计"), "should skip preamble: {}", brief);
    }
}
