use async_trait::async_trait;
use clap::ValueEnum;
use std::{fmt, sync::Arc};

use crate::{config::AppConfig, error::AgentError};

mod claude;
mod deepseek;
mod gemini;
mod ollama;
mod openai;

#[derive(Debug, Clone)]
pub struct AIResponse {
    pub content: String,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cost: f64,
    pub model: String,
    pub provider: String,
}

pub struct ModelInfo {
    pub name: String,
    pub input_cost_per_token: f64,
    pub output_cost_per_token: f64,
}

#[async_trait]
pub trait LLMClient: Send + Sync {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError>;

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.generate(prompt).await
    }

    /// Returns model info. Synchronous because it returns hardcoded values.
    fn get_model_info(&self) -> ModelInfo;

    fn calculate_cost(&self, input_tokens: u32, output_tokens: u32) -> f64;

    /// Streaming generation. Default falls back to non-streaming.
    async fn generate_stream(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.generate(prompt).await
    }
}

#[derive(ValueEnum, Clone, Debug, Copy, PartialEq, Eq)]
pub enum LLMProvider {
    OpenAI,
    Gemini,
    Claude,
    DeepSeek,
    Ollama,
}

impl fmt::Display for LLMProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LLMProvider::OpenAI => write!(f, "OpenAI"),
            LLMProvider::Gemini => write!(f, "Gemini"),
            LLMProvider::Claude => write!(f, "Claude"),
            LLMProvider::DeepSeek => write!(f, "DeepSeek"),
            LLMProvider::Ollama => write!(f, "Ollama"),
        }
    }
}

pub fn create_llm_client(
    provider: LLMProvider,
    config: Arc<AppConfig>,
) -> Result<Arc<dyn LLMClient>, AgentError> {
    match provider {
        LLMProvider::OpenAI => {
            let api_key = config
                .openai_api_key
                .clone()
                .ok_or_else(|| AgentError::ApiKeyMissing("OpenAI".to_string()))?;
            Ok(Arc::new(openai::OpenAIClient::new(
                api_key,
                config.openai_model.clone(),
            )))
        }
        LLMProvider::Gemini => {
            let api_key = config
                .google_api_key
                .clone()
                .ok_or_else(|| AgentError::ApiKeyMissing("Google Gemini".to_string()))?;
            Ok(Arc::new(gemini::GeminiClient::new(
                api_key,
                config.google_model.clone(),
            )))
        }
        LLMProvider::Claude => {
            let api_key = config
                .anthropic_api_key
                .clone()
                .ok_or_else(|| AgentError::ApiKeyMissing("Anthropic Claude".to_string()))?;
            Ok(Arc::new(claude::ClaudeClient::new(
                api_key,
                config.anthropic_model.clone(),
            )))
        }
        LLMProvider::DeepSeek => {
            let api_key = config
                .deepseek_api_key
                .clone()
                .ok_or_else(|| AgentError::ApiKeyMissing("DeepSeek".to_string()))?;
            Ok(Arc::new(deepseek::DeepSeekClient::new(
                api_key,
                config.deepseek_model.clone(),
            )))
        }
        LLMProvider::Ollama => Ok(Arc::new(ollama::OllamaClient::new(
            &config.ollama_base_url,
            &config.ollama_model,
        ))),
    }
}
