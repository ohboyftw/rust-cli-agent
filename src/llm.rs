use async_trait::async_trait;
use clap::ValueEnum;
use serde::{Deserialize, Serialize};
use std::{fmt, sync::Arc};
use tokio::sync::mpsc;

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

// --- Native tool-use types ---

/// Tool definition sent to the LLM API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// A tool call parsed from the LLM response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: Option<String>,
    pub name: String,
    pub arguments: serde_json::Value,
}

/// Response from `generate_with_tools` — structured tool invocation or text.
#[derive(Debug, Clone)]
pub struct ToolUseResponse {
    pub thinking: Option<String>,
    pub tool_call: Option<ToolCall>,
    pub text_content: Option<String>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cost: f64,
    pub model: String,
    pub provider: String,
}

// --- Streaming types ---

/// Tokens emitted during streaming generation.
#[derive(Debug, Clone)]
pub enum StreamToken {
    Text(String),
    Thinking(String),
    ToolCallComplete(ToolCall),
    Done {
        input_tokens: u32,
        output_tokens: u32,
        cost: f64,
    },
}

pub type StreamSender = mpsc::Sender<StreamToken>;

#[async_trait]
pub trait LLMClient: Send + Sync {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError>;

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.generate(prompt).await
    }

    /// Returns model info. Synchronous because it returns hardcoded values.
    fn get_model_info(&self) -> ModelInfo;

    fn calculate_cost(&self, input_tokens: u32, output_tokens: u32) -> f64;

    /// Whether this provider supports native tool-use APIs.
    fn supports_native_tools(&self) -> bool {
        false
    }

    /// Generate a response with tool definitions. Default fallback embeds tool
    /// descriptions in the prompt and parses the JSON response (current behavior).
    async fn generate_with_tools(
        &self,
        prompt: &str,
        _tools: &[ToolDefinition],
    ) -> Result<ToolUseResponse, AgentError> {
        // Fallback: use generate_json and parse the response as a tool call
        let response = self.generate_json(prompt).await?;
        let cleaned = crate::agent::clean_json_response(&response.content);
        let value: serde_json::Value = serde_json::from_str(&cleaned).unwrap_or_default();

        let thinking = value
            .get("thought")
            .and_then(|v| v.as_str())
            .map(String::from);
        let action = value
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let (tool_call, text_content) = if action == "finish" {
            let summary = value
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or("Task completed")
                .to_string();
            (None, Some(summary))
        } else if !action.is_empty() {
            let parameters = value
                .get("parameters")
                .cloned()
                .unwrap_or(serde_json::json!({}));
            (
                Some(ToolCall {
                    id: None,
                    name: action,
                    arguments: parameters,
                }),
                None,
            )
        } else {
            (None, Some(response.content.clone()))
        };

        Ok(ToolUseResponse {
            thinking,
            tool_call,
            text_content,
            input_tokens: response.input_tokens,
            output_tokens: response.output_tokens,
            cost: response.cost,
            model: response.model,
            provider: response.provider,
        })
    }

    /// Streaming generation with tools. Default falls back to non-streaming.
    async fn generate_with_tools_stream(
        &self,
        prompt: &str,
        tools: &[ToolDefinition],
        sender: StreamSender,
    ) -> Result<ToolUseResponse, AgentError> {
        let response = self.generate_with_tools(prompt, tools).await?;

        // Send complete result as stream tokens
        if let Some(ref thinking) = response.thinking {
            let _ = sender.send(StreamToken::Thinking(thinking.clone())).await;
        }
        if let Some(ref text) = response.text_content {
            let _ = sender.send(StreamToken::Text(text.clone())).await;
        }
        if let Some(ref tc) = response.tool_call {
            let _ = sender.send(StreamToken::ToolCallComplete(tc.clone())).await;
        }
        let _ = sender
            .send(StreamToken::Done {
                input_tokens: response.input_tokens,
                output_tokens: response.output_tokens,
                cost: response.cost,
            })
            .await;

        Ok(response)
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
