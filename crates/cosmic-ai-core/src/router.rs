use anyhow::Result;
use tracing::{info, warn};

use crate::llm::{self, Backend, LlmConfig, LlmResponse, Message, StreamEvent};
use tokio::sync::mpsc;
use crate::system::SystemContext;

fn system_prompt(name: &str) -> String {
    format!(
        r#"You are {name}, a local AI assistant integrated into a Linux desktop system (COSMIC desktop on Tuxedo hardware).

You have direct knowledge of this system's current state, provided below. Use it to give accurate, actionable answers.

When helping with system problems:
- Be specific: give exact commands, file paths, and config changes
- Explain what each command does and why
- Warn about destructive operations
- If you suggest editing a file, show the exact change

When the problem is urgent (boot failure, network down, display broken):
- Lead with the fix, explain after
- Prefer simple solutions over complex ones
- Consider that the user may only have a text terminal

CURRENT SYSTEM STATE:
"#
    )
}

/// Route a query to the best available backend
pub async fn query(
    config: &LlmConfig,
    messages: &[Message],
    preferred: Option<Backend>,
    system_context: Option<&SystemContext>,
) -> Result<LlmResponse> {
    let base = system_prompt(&config.name);
    let system_prompt = match system_context {
        Some(ctx) => format!("{}{}", base, ctx.as_prompt()),
        None => base,
    };

    // If user specified a backend, try that first
    if let Some(backend) = preferred {
        match try_backend(config, backend, &system_prompt, messages).await {
            Ok(resp) => return Ok(resp),
            Err(e) => warn!("Preferred backend {:?} failed: {}", backend, e),
        }
    }

    // Auto-route: try local first, then cloud
    let backends = [Backend::Ollama, Backend::Claude, Backend::OpenAI];

    for backend in &backends {
        match try_backend(config, *backend, &system_prompt, messages).await {
            Ok(resp) => {
                info!("Using backend: {}", resp.backend);
                return Ok(resp);
            }
            Err(e) => {
                warn!("Backend {:?} unavailable: {}", backend, e);
                continue;
            }
        }
    }

    anyhow::bail!("No LLM backends available. Ensure ollama is running (systemctl start ollama)")
}

/// Route a streaming query to the best available backend
pub async fn query_stream(
    config: &LlmConfig,
    messages: &[Message],
    preferred: Option<Backend>,
    system_context: Option<&SystemContext>,
) -> Result<mpsc::Receiver<StreamEvent>> {
    let base = system_prompt(&config.name);
    let system_prompt = match system_context {
        Some(ctx) => format!("{}{}", base, ctx.as_prompt()),
        None => base,
    };

    if let Some(backend) = preferred {
        match try_stream_backend(config, backend, &system_prompt, messages).await {
            Ok(rx) => return Ok(rx),
            Err(e) => warn!("Preferred backend {:?} failed: {}", backend, e),
        }
    }

    let backends = [Backend::Ollama, Backend::Claude, Backend::OpenAI];
    for backend in &backends {
        match try_stream_backend(config, *backend, &system_prompt, messages).await {
            Ok(rx) => {
                info!("Streaming from backend: {:?}", backend);
                return Ok(rx);
            }
            Err(e) => {
                warn!("Backend {:?} unavailable: {}", backend, e);
                continue;
            }
        }
    }

    anyhow::bail!("No LLM backends available. Ensure ollama is running (systemctl start ollama)")
}

async fn try_stream_backend(
    config: &LlmConfig,
    backend: Backend,
    system_prompt: &str,
    messages: &[Message],
) -> Result<mpsc::Receiver<StreamEvent>> {
    match backend {
        Backend::Ollama => llm::stream_ollama(config, system_prompt, messages).await,
        Backend::Claude => llm::stream_claude(config, system_prompt, messages).await,
        Backend::OpenAI => llm::stream_openai(config, system_prompt, messages).await,
    }
}

async fn try_backend(
    config: &LlmConfig,
    backend: Backend,
    system_prompt: &str,
    messages: &[Message],
) -> Result<LlmResponse> {
    match backend {
        Backend::Ollama => {
            llm::query_ollama(config, system_prompt, messages).await
        }
        Backend::Claude => {
            llm::query_claude(config, system_prompt, messages).await
        }
        Backend::OpenAI => {
            llm::query_openai(config, system_prompt, messages).await
        }
    }
}
