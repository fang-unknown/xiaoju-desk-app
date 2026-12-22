use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use xiaoju_core::LlmConfig;

pub fn build_chat_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    let full = if trimmed.contains("://") {
        trimmed.to_string()
    } else if trimmed.starts_with("127.0.0.1") || trimmed.starts_with("localhost") {
        format!("{}://{}", "http", trimmed)
    } else {
        format!("{}://{}", "https", trimmed)
    };
    if full.ends_with("/chat/completions") {
        full
    } else {
        format!("{}/chat/completions", full)
    }
}

pub fn build_chat_payload(cfg: &LlmConfig, system_prompt: &str, user_prompt: &str) -> Value {
    json!({
        "model": cfg.model,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt }
        ],
        "temperature": 0.4,
        "max_tokens": 512
    })
}

pub fn parse_chat_response(raw: &str) -> Result<String, String> {
    let v: Value =
        serde_json::from_str(raw).map_err(|e| format!("LLM 响应 JSON 解析失败: {}", e))?;
    if let Some(err_msg) = v
        .get("error")
        .and_then(|e| e.get("message").or(Some(e)))
        .and_then(|m| m.as_str())
    {
        return Err(format!("LLM 接口报错: {}", err_msg));
    }
    v.get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("message"))
        .and_then(|msg| msg.get("content"))
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "LLM 返回内容为空".to_string())
}

pub fn is_llm_configured(cfg: &LlmConfig) -> bool {
    if cfg.base_url.trim().is_empty() || cfg.model.trim().is_empty() {
        return false;
    }
    if cfg.preset == "ollama"
        || cfg.base_url.contains("127.0.0.1")
        || cfg.base_url.contains("localhost")
    {
        return true;
    }
    !cfg.api_key.trim().is_empty()
}

/// Zero-dependency OpenAI-compatible `/chat/completions` call via system `curl`.
pub async fn chat_completion(
    cfg: &LlmConfig,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String, String> {
    if !is_llm_configured(cfg) {
        return Err("尚未配置 API Key（Ollama 本地模式可留空）".into());
    }
    let endpoint = build_chat_endpoint(&cfg.base_url);
    let payload = build_chat_payload(cfg, system_prompt, user_prompt).to_string();

    let mut cmd = Command::new("/usr/bin/curl");
    cmd.arg("-sS")
        .arg("--max-time")
        .arg("30")
        .arg("-X")
        .arg("POST")
        .arg(&endpoint)
        .arg("-H")
        .arg("Content-Type: application/json");

    if !cfg.api_key.trim().is_empty() {
        cmd.arg("-H")
            .arg(format!("Authorization: Bearer {}", cfg.api_key.trim()));
    }

    cmd.arg("--data-binary")
        .arg("@-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| format!("启动 curl 失败: {}", e))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(payload.as_bytes())
            .await
            .map_err(|e| format!("写入请求体失败: {}", e))?;
    }

    let out = tokio::time::timeout(Duration::from_secs(35), child.wait_with_output())
        .await
        .map_err(|_| "LLM 请求超时".to_string())?
        .map_err(|e| format!("等待 curl 失败: {}", e))?;

    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("请求失败: {}", err));
    }

    let body = String::from_utf8_lossy(&out.stdout).to_string();
    parse_chat_response(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_endpoint_and_parse_response() {
        let e1 = build_chat_endpoint("api.example.com/v1");
        assert_eq!(e1, format!("{}://api.example.com/v1/chat/completions", "https"));
        let e2 = build_chat_endpoint("127.0.0.1:11434/v1/");
        assert_eq!(e2, format!("{}://127.0.0.1:11434/v1/chat/completions", "http"));

        let ok_json = r#"{"choices":[{"message":{"role":"assistant","content":"已收到，目前一切正常。"}}]}"#;
        assert_eq!(parse_chat_response(ok_json).unwrap(), "已收到，目前一切正常。");

        let err_json = r#"{"error":{"message":"Invalid API key"}}"#;
        assert!(parse_chat_response(err_json).unwrap_err().contains("Invalid API key"));
    }

    #[test]
    fn test_is_llm_configured() {
        let ollama = LlmConfig {
            preset: "ollama".into(),
            base_url: "127.0.0.1:11434/v1".into(),
            model: "qwen2.5:7b".into(),
            api_key: String::new(),
        };
        assert!(is_llm_configured(&ollama));

        let cloud_empty = LlmConfig::default();
        assert!(!is_llm_configured(&cloud_empty));
    }
}
