use anyhow::Result;
use cosmic_ai_core::{
    llm::{LlmConfig, Message},
    router,
    system::SystemContext,
};
use zbus::interface;

pub struct CosmicAi {
    config: LlmConfig,
}

impl CosmicAi {
    pub async fn new() -> Result<Self> {
        let config = LlmConfig::load()?;
        Ok(Self { config })
    }
}

#[interface(name = "org.cosmicai.Daemon")]
impl CosmicAi {
    /// Ask a question with system context
    async fn ask(&self, question: &str) -> String {
        let context = SystemContext::gather().ok();
        let messages = vec![Message {
            role: "user".into(),
            content: question.into(),
        }];

        match router::query(&self.config, &messages, None, context.as_ref()).await {
            Ok(resp) => resp.content,
            Err(e) => format!("Error: {}", e),
        }
    }

    /// Get current system context summary
    async fn system_context(&self) -> String {
        match SystemContext::gather() {
            Ok(ctx) => ctx.as_prompt(),
            Err(e) => format!("Error gathering context: {}", e),
        }
    }

    /// Check which backends are available
    async fn available_backends(&self) -> String {
        let mut backends = Vec::new();

        if cosmic_ai_core::llm::ollama_available(&self.config).await {
            backends.push("ollama (local)");
        }
        if self.config.claude_api_key.is_some() {
            backends.push("claude");
        }
        if self.config.openai_api_key.is_some() {
            backends.push("openai");
        }

        if backends.is_empty() {
            "none".into()
        } else {
            backends.join(", ")
        }
    }
}
