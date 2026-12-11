use anyhow::{Result, bail};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// A message in a conversation
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

/// Response from any LLM backend
#[derive(Debug)]
pub struct LlmResponse {
    pub content: String,
    pub backend: Backend,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Backend {
    Ollama,
    Claude,
    OpenAI,
}

impl std::fmt::Display for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Backend::Ollama => write!(f, "ollama (local)"),
            Backend::Claude => write!(f, "claude"),
            Backend::OpenAI => write!(f, "openai"),
        }
    }
}

/// Configuration for LLM backends
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    /// The assistant's name
    #[serde(default = "default_name")]
    pub name: String,
    pub ollama_url: String,
    pub ollama_model: String,
    pub claude_api_key: Option<String>,
    pub claude_model: String,
    pub openai_api_key: Option<String>,
    pub openai_model: String,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            name: "ai".into(),
            ollama_url: "http://localhost:11434".into(),
            ollama_model: "qwen2".into(),
            claude_api_key: None,
            claude_model: "claude-opus-5-5".into(),
            openai_api_key: None,
            openai_model: "gpt-4o".into(),
        }
    }
}

impl LlmConfig {
    /// Load config from ~/.config/cosmic-ai/config.json, or return None if first run
    pub fn load() -> Result<Self> {
        let config_dir = dirs_path();
        let config_file = config_dir.join("config.json");

        if config_file.exists() {
            let content = std::fs::read_to_string(&config_file)?;
            Ok(serde_json::from_str(&content)?)
        } else {
            Ok(Self::default())
        }
    }

    /// Check if config file exists (i.e. setup has been done)
    pub fn exists() -> bool {
        dirs_path().join("config.json").exists()
    }

    /// Save config to disk
    pub fn save(&self) -> Result<()> {
        let config_dir = dirs_path();
        let config_file = config_dir.join("config.json");
        std::fs::create_dir_all(&config_dir)?;
        std::fs::write(&config_file, serde_json::to_string_pretty(self)?)?;
        // The file holds API keys: readable by the owner only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&config_file, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }
}

fn default_name() -> String {
    "ai".into()
}

fn dirs_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/root".into());
    std::path::PathBuf::from(home).join(".config/cosmic-ai")
}

/// Query ollama (local, always available if ollama is running)
pub async fn query_ollama(config: &LlmConfig, system: &str, messages: &[Message]) -> Result<LlmResponse> {
    let client = reqwest::Client::new();

    let mut ollama_messages: Vec<serde_json::Value> = vec![
        serde_json::json!({"role": "system", "content": system}),
    ];
    for msg in messages {
        ollama_messages.push(serde_json::json!({"role": &msg.role, "content": &msg.content}));
    }

    let body = serde_json::json!({
        "model": config.ollama_model,
        "messages": ollama_messages,
        "stream": false,
    });

    let resp = client
        .post(format!("{}/api/chat", config.ollama_url))
        .json(&body)
        .timeout(std::time::Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("Ollama request failed: {} (is_connect: {}, is_timeout: {}, is_request: {})",
            e, e.is_connect(), e.is_timeout(), e.is_request()))?;

    let status = resp.status();
    let text = resp.text().await?;
    let data: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| anyhow::anyhow!("Ollama response parse error (status {}): {} — body: {}", status, e, &text[..text.len().min(200)]))?;
    let content = data["message"]["content"]
        .as_str()
        .unwrap_or("No response")
        .to_string();

    Ok(LlmResponse { content, backend: Backend::Ollama })
}

/// Query Claude API
pub async fn query_claude(config: &LlmConfig, system: &str, messages: &[Message]) -> Result<LlmResponse> {
    let api_key = config.claude_api_key.as_deref()
        .ok_or_else(|| anyhow::anyhow!("No Claude API key configured"))?;

    let client = reqwest::Client::new();

    let api_messages: Vec<serde_json::Value> = messages.iter()
        .map(|m| serde_json::json!({"role": &m.role, "content": &m.content}))
        .collect();

    let body = serde_json::json!({
        "model": config.claude_model,
        // Current models think before answering, and that thinking counts
        // towards this limit, so leave room for it.
        "max_tokens": 16000,
        "system": system,
        "messages": api_messages,
    });

    let resp = client
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .json(&body)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await?;
        bail!("Claude API error {}: {}", status, text);
    }

    let data: serde_json::Value = resp.json().await?;
    // The reply is a list of blocks. Current models put a thinking block
    // first, so join the text blocks rather than reading the first block.
    let content: String = data["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect()
        })
        .unwrap_or_default();
    let content = if content.is_empty() {
        match data["stop_reason"].as_str() {
            Some("refusal") => "Claude declined to answer this request.".to_string(),
            Some("max_tokens") => "Claude ran out of room before answering.".to_string(),
            _ => "No response".to_string(),
        }
    } else {
        content
    };

    Ok(LlmResponse { content, backend: Backend::Claude })
}

/// Query OpenAI API
pub async fn query_openai(config: &LlmConfig, system: &str, messages: &[Message]) -> Result<LlmResponse> {
    let api_key = config.openai_api_key.as_deref()
        .ok_or_else(|| anyhow::anyhow!("No OpenAI API key configured"))?;

    let client = reqwest::Client::new();

    let mut api_messages: Vec<serde_json::Value> = vec![
        serde_json::json!({"role": "system", "content": system}),
    ];
    for msg in messages {
        api_messages.push(serde_json::json!({"role": &msg.role, "content": &msg.content}));
    }

    let body = serde_json::json!({
        "model": config.openai_model,
        "messages": api_messages,
    });

    let resp = client
        .post("https://api.openai.com/v1/chat/completions")
        .header("Authorization", format!("Bearer {}", api_key))
        .header("content-type", "application/json")
        .json(&body)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await?;
        bail!("OpenAI API error {}: {}", status, text);
    }

    let data: serde_json::Value = resp.json().await?;
    let content = data["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or("No response")
        .to_string();

    Ok(LlmResponse { content, backend: Backend::OpenAI })
}

/// Streaming event from an LLM backend
#[derive(Debug, Clone)]
pub enum StreamEvent {
    /// A chunk of text from the response
    Token(String),
    /// The response is complete, includes the backend used
    Done(Backend),
    /// An error occurred
    Error(String),
}

/// Stream ollama response token by token
pub async fn stream_ollama(
    config: &LlmConfig,
    system: &str,
    messages: &[Message],
) -> Result<mpsc::Receiver<StreamEvent>> {
    let client = reqwest::Client::new();

    let mut ollama_messages: Vec<serde_json::Value> = vec![
        serde_json::json!({"role": "system", "content": system}),
    ];
    for msg in messages {
        ollama_messages.push(serde_json::json!({"role": &msg.role, "content": &msg.content}));
    }

    let body = serde_json::json!({
        "model": config.ollama_model,
        "messages": ollama_messages,
        "stream": true,
    });

    let resp = client
        .post(format!("{}/api/chat", config.ollama_url))
        .json(&body)
        .timeout(std::time::Duration::from_secs(600))
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("Ollama request failed: {}", e))?;

    if !resp.status().is_success() {
        bail!("Ollama error: {}", resp.status());
    }

    let (tx, rx) = mpsc::channel(256);
    let mut stream = resp.bytes_stream();

    tokio::spawn(async move {
        let mut buffer = String::new();
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => {
                    buffer.push_str(&String::from_utf8_lossy(&bytes));
                    // Process complete JSON lines
                    while let Some(newline_pos) = buffer.find('\n') {
                        let line = buffer[..newline_pos].to_string();
                        buffer = buffer[newline_pos + 1..].to_string();
                        if line.trim().is_empty() {
                            continue;
                        }
                        if let Ok(data) = serde_json::from_str::<serde_json::Value>(&line) {
                            if let Some(content) = data["message"]["content"].as_str() {
                                if !content.is_empty() {
                                    let _ = tx.send(StreamEvent::Token(content.to_string())).await;
                                }
                            }
                            if data["done"].as_bool() == Some(true) {
                                let _ = tx.send(StreamEvent::Done(Backend::Ollama)).await;
                                return;
                            }
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(StreamEvent::Error(e.to_string())).await;
                    return;
                }
            }
        }
        let _ = tx.send(StreamEvent::Done(Backend::Ollama)).await;
    });

    Ok(rx)
}

/// Stream Claude API response
pub async fn stream_claude(
    config: &LlmConfig,
    system: &str,
    messages: &[Message],
) -> Result<mpsc::Receiver<StreamEvent>> {
    let api_key = config.claude_api_key.as_deref()
        .ok_or_else(|| anyhow::anyhow!("No Claude API key configured"))?;

    let client = reqwest::Client::new();

    let api_messages: Vec<serde_json::Value> = messages.iter()
        .map(|m| serde_json::json!({"role": &m.role, "content": &m.content}))
        .collect();

    let body = serde_json::json!({
        "model": config.claude_model,
        // Current models think before answering, and that thinking counts
        // towards this limit, so leave room for it.
        "max_tokens": 16000,
        "system": system,
        "messages": api_messages,
        "stream": true,
    });

    let resp = client
        .post("https://api.anthropic.com/v1/messages")
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .json(&body)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await?;
        bail!("Claude API error {}: {}", status, text);
    }

    let (tx, rx) = mpsc::channel(256);
    let mut stream = resp.bytes_stream();

    tokio::spawn(async move {
        let mut buffer = String::new();
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => {
                    buffer.push_str(&String::from_utf8_lossy(&bytes));
                    while let Some(newline_pos) = buffer.find('\n') {
                        let line = buffer[..newline_pos].to_string();
                        buffer = buffer[newline_pos + 1..].to_string();
                        let line = line.trim();
                        if line.is_empty() || !line.starts_with("data: ") {
                            continue;
                        }
                        let json_str = &line[6..];
                        if json_str == "[DONE]" {
                            let _ = tx.send(StreamEvent::Done(Backend::Claude)).await;
                            return;
                        }
                        if let Ok(data) = serde_json::from_str::<serde_json::Value>(json_str) {
                            let event_type = data["type"].as_str().unwrap_or("");
                            match event_type {
                                "content_block_delta" => {
                                    if let Some(text) = data["delta"]["text"].as_str() {
                                        if !text.is_empty() {
                                            let _ = tx.send(StreamEvent::Token(text.to_string())).await;
                                        }
                                    }
                                }
                                "message_stop" => {
                                    let _ = tx.send(StreamEvent::Done(Backend::Claude)).await;
                                    return;
                                }
                                _ => {}
                            }
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(StreamEvent::Error(e.to_string())).await;
                    return;
                }
            }
        }
        let _ = tx.send(StreamEvent::Done(Backend::Claude)).await;
    });

    Ok(rx)
}

/// Stream OpenAI API response
pub async fn stream_openai(
    config: &LlmConfig,
    system: &str,
    messages: &[Message],
) -> Result<mpsc::Receiver<StreamEvent>> {
    let api_key = config.openai_api_key.as_deref()
        .ok_or_else(|| anyhow::anyhow!("No OpenAI API key configured"))?;

    let client = reqwest::Client::new();

    let mut api_messages: Vec<serde_json::Value> = vec![
        serde_json::json!({"role": "system", "content": system}),
    ];
    for msg in messages {
        api_messages.push(serde_json::json!({"role": &msg.role, "content": &msg.content}));
    }

    let body = serde_json::json!({
        "model": config.openai_model,
        "messages": api_messages,
        "stream": true,
    });

    let resp = client
        .post("https://api.openai.com/v1/chat/completions")
        .header("Authorization", format!("Bearer {}", api_key))
        .header("content-type", "application/json")
        .json(&body)
        .timeout(std::time::Duration::from_secs(120))
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await?;
        bail!("OpenAI API error {}: {}", status, text);
    }

    let (tx, rx) = mpsc::channel(256);
    let mut stream = resp.bytes_stream();

    tokio::spawn(async move {
        let mut buffer = String::new();
        while let Some(chunk) = stream.next().await {
            match chunk {
                Ok(bytes) => {
                    buffer.push_str(&String::from_utf8_lossy(&bytes));
                    while let Some(newline_pos) = buffer.find('\n') {
                        let line = buffer[..newline_pos].to_string();
                        buffer = buffer[newline_pos + 1..].to_string();
                        let line = line.trim();
                        if line.is_empty() || !line.starts_with("data: ") {
                            continue;
                        }
                        let json_str = &line[6..];
                        if json_str == "[DONE]" {
                            let _ = tx.send(StreamEvent::Done(Backend::OpenAI)).await;
                            return;
                        }
                        if let Ok(data) = serde_json::from_str::<serde_json::Value>(json_str) {
                            if let Some(content) = data["choices"][0]["delta"]["content"].as_str() {
                                if !content.is_empty() {
                                    let _ = tx.send(StreamEvent::Token(content.to_string())).await;
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(StreamEvent::Error(e.to_string())).await;
                    return;
                }
            }
        }
        let _ = tx.send(StreamEvent::Done(Backend::OpenAI)).await;
    });

    Ok(rx)
}

/// Check if ollama is reachable, retrying up to 20 times at 1s intervals
pub async fn ollama_available(config: &LlmConfig) -> bool {
    let client = reqwest::Client::new();
    for _ in 0..20 {
        if client
            .get(format!("{}/api/tags", config.ollama_url))
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
            .is_ok()
        {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    false
}
