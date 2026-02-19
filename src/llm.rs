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
pub mod openai;
mod openai_compat;

// --- Multi-turn message types ---

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum MessageRole {
    System,
    User,
    Assistant,
    ToolResult,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: MessageRole,
    pub content: String,
    pub tool_use_id: Option<String>,
    pub tool_call: Option<ToolCall>,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::System,
            content: content.into(),
            tool_use_id: None,
            tool_call: None,
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::User,
            content: content.into(),
            tool_use_id: None,
            tool_call: None,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::Assistant,
            content: content.into(),
            tool_use_id: None,
            tool_call: None,
        }
    }

    pub fn assistant_tool_call(tc: ToolCall) -> Self {
        let content = format!("tool_use: {}", tc.name);
        Self {
            role: MessageRole::Assistant,
            content,
            tool_use_id: None,
            tool_call: Some(tc),
        }
    }

    /// Create an assistant message with a tool call and the original LLM text content.
    /// Some providers (e.g. Minimax with `<think>` tags) require the content field
    /// to be preserved alongside tool_calls in the conversation history.
    pub fn assistant_tool_call_with_content(tc: ToolCall, text_content: String) -> Self {
        Self {
            role: MessageRole::Assistant,
            content: text_content,
            tool_use_id: None,
            tool_call: Some(tc),
        }
    }

    pub fn tool_result(tool_use_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: MessageRole::ToolResult,
            content: content.into(),
            tool_use_id: Some(tool_use_id.into()),
            tool_call: None,
        }
    }
}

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
    /// Single tool call (first in list). Use `tool_calls` for parallel execution.
    pub tool_call: Option<ToolCall>,
    /// All tool calls from the response (supports parallel tool calling).
    pub tool_calls: Vec<ToolCall>,
    pub text_content: Option<String>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub cost: f64,
    #[allow(dead_code)] // Part of response metadata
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
        #[allow(dead_code)]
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

    /// Primary multi-turn method. Default flattens messages to a single prompt.
    async fn generate_from_messages(&self, messages: &[Message]) -> Result<AIResponse, AgentError> {
        let prompt = flatten_messages_to_prompt(messages);
        self.generate(&prompt).await
    }

    /// Primary multi-turn method with tools. Default flattens messages to a single prompt.
    async fn generate_with_tools_messages(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<ToolUseResponse, AgentError> {
        let prompt = flatten_messages_to_prompt(messages);
        self.generate_with_tools(&prompt, tools).await
    }

    /// Streaming multi-turn method with tools. Default falls back to non-streaming.
    async fn generate_with_tools_stream_messages(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
        sender: StreamSender,
    ) -> Result<ToolUseResponse, AgentError> {
        let prompt = flatten_messages_to_prompt(messages);
        self.generate_with_tools_stream(&prompt, tools, sender)
            .await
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

        let tool_calls = tool_call.iter().cloned().collect();
        Ok(ToolUseResponse {
            thinking,
            tool_call,
            tool_calls,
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

/// Flatten a multi-turn message list into a single prompt string (for providers
/// that don't natively support multi-turn conversation).
pub fn flatten_messages_to_prompt(messages: &[Message]) -> String {
    let mut parts = Vec::new();
    for msg in messages {
        let prefix = match msg.role {
            MessageRole::System => "[SYSTEM]",
            MessageRole::User => "[USER]",
            MessageRole::Assistant => "[ASSISTANT]",
            MessageRole::ToolResult => "[TOOL_RESULT]",
        };
        parts.push(format!("{prefix} {}", msg.content));
    }
    parts.join("\n\n")
}

#[derive(ValueEnum, Clone, Debug, Copy, PartialEq, Eq)]
pub enum LLMProvider {
    OpenAI,
    Gemini,
    Claude,
    DeepSeek,
    Ollama,
    Minimax,
    Moonshot,
    Glm,
    OpenRouter,
}

impl fmt::Display for LLMProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LLMProvider::OpenAI => write!(f, "OpenAI"),
            LLMProvider::Gemini => write!(f, "Gemini"),
            LLMProvider::Claude => write!(f, "Claude"),
            LLMProvider::DeepSeek => write!(f, "DeepSeek"),
            LLMProvider::Ollama => write!(f, "Ollama"),
            LLMProvider::Minimax => write!(f, "Minimax"),
            LLMProvider::Moonshot => write!(f, "Moonshot"),
            LLMProvider::Glm => write!(f, "GLM"),
            LLMProvider::OpenRouter => write!(f, "OpenRouter"),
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
        LLMProvider::Minimax => {
            let api_key = config
                .minimax_api_key
                .clone()
                .ok_or_else(|| AgentError::ApiKeyMissing("Minimax".to_string()))?;
            let model = config
                .minimax_model
                .clone()
                .unwrap_or_else(|| "MiniMax-M2.5".to_string());
            Ok(Arc::new(openai_compat::OpenAICompatibleClient::new(
                api_key,
                model,
                "https://api.minimax.io/v1/chat/completions".to_string(),
                "Minimax".to_string(),
                0.0000012,
                0.0000012,
                vec![],
            )))
        }
        LLMProvider::Moonshot => {
            let api_key = config
                .moonshot_api_key
                .clone()
                .ok_or_else(|| AgentError::ApiKeyMissing("Moonshot".to_string()))?;
            let model = config
                .moonshot_model
                .clone()
                .unwrap_or_else(|| "moonshot-v1-8k".to_string());
            Ok(Arc::new(openai_compat::OpenAICompatibleClient::new(
                api_key,
                model,
                "https://api.moonshot.cn/v1/chat/completions".to_string(),
                "Moonshot".to_string(),
                0.0000012,
                0.0000012,
                vec![],
            )))
        }
        LLMProvider::Glm => {
            let api_key = config
                .glm_api_key
                .clone()
                .ok_or_else(|| AgentError::ApiKeyMissing("GLM".to_string()))?;
            let model = config
                .glm_model
                .clone()
                .unwrap_or_else(|| "glm-4".to_string());
            Ok(Arc::new(openai_compat::OpenAICompatibleClient::new(
                api_key,
                model,
                "https://open.bigmodel.cn/api/paas/v4/chat/completions".to_string(),
                "GLM".to_string(),
                0.0000014,
                0.0000014,
                vec![],
            )))
        }
        LLMProvider::OpenRouter => {
            let api_key = config
                .openrouter_api_key
                .clone()
                .ok_or_else(|| AgentError::ApiKeyMissing("OpenRouter".to_string()))?;
            let model = config
                .openrouter_model
                .clone()
                .unwrap_or_else(|| "anthropic/claude-3.5-sonnet".to_string());
            Ok(Arc::new(openai_compat::OpenAICompatibleClient::new(
                api_key,
                model,
                "https://openrouter.ai/api/v1/chat/completions".to_string(),
                "OpenRouter".to_string(),
                0.000003,
                0.000015,
                vec![(
                    "HTTP-Referer".to_string(),
                    "https://github.com/rust-cli-agent".to_string(),
                )],
            )))
        }
    }
}
