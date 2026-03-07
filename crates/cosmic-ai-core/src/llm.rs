use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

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
            claude_model: "claude-sonnet-4-20250514".into(),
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
        "max_tokens": 4096,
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
    let content = data["content"][0]["text"]
        .as_str()
        .unwrap_or("No response")
        .to_string();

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
