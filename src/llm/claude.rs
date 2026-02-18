use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use super::{AIResponse, LLMClient, ModelInfo, ToolCall, ToolDefinition, ToolUseResponse};
use crate::error::AgentError;

pub struct ClaudeClient {
    api_key: String,
    http_client: Client,
    model: String,
}

#[derive(Serialize)]
struct ClaudeRequest<'a> {
    model: &'a str,
    max_tokens: u32,
    messages: Vec<Message<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<ClaudeTool>>,
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct ClaudeTool {
    name: String,
    description: String,
    input_schema: serde_json::Value,
}

#[derive(Deserialize)]
struct ClaudeResponse {
    content: Vec<ResponseContent>,
    usage: Usage,
}

#[derive(Deserialize)]
struct ResponseContent {
    #[serde(rename = "type")]
    content_type: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    input: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: u32,
    output_tokens: u32,
}

impl ClaudeClient {
    pub fn new(api_key: String, model: Option<String>) -> Self {
        Self {
            api_key,
            http_client: Client::new(),
            model: model.unwrap_or_else(|| "claude-3-opus-20240229".to_string()),
        }
    }

    async fn send_raw_request(
        &self,
        payload: ClaudeRequest<'_>,
    ) -> Result<ClaudeResponse, AgentError> {
        let response = self
            .http_client
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&payload)
            .send()
            .await?;

        if !response.status().is_success() {
            let error_body = response.text().await?;
            return Err(AgentError::LLMError(format!(
                "Claude API Error: {}",
                error_body
            )));
        }

        Ok(response.json().await?)
    }
}

#[async_trait]
impl LLMClient for ClaudeClient {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let payload = ClaudeRequest {
            model: &self.model,
            max_tokens: 4096,
            messages: vec![Message {
                role: "user",
                content: prompt,
            }],
            tools: None,
        };

        let response_data = self.send_raw_request(payload).await?;

        let content = response_data
            .content
            .into_iter()
            .find_map(|c| c.text)
            .ok_or_else(|| {
                AgentError::ResponseParseError("No text content in Claude response".to_string())
            })?;

        let input_tokens = response_data.usage.input_tokens;
        let output_tokens = response_data.usage.output_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        Ok(AIResponse {
            content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: "Claude".to_string(),
        })
    }

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.generate(prompt).await
    }

    fn supports_native_tools(&self) -> bool {
        true
    }

    async fn generate_with_tools(
        &self,
        prompt: &str,
        tools: &[ToolDefinition],
    ) -> Result<ToolUseResponse, AgentError> {
        let claude_tools: Vec<ClaudeTool> = tools
            .iter()
            .map(|t| ClaudeTool {
                name: t.name.clone(),
                description: t.description.clone(),
                input_schema: t.parameters.clone(),
            })
            .collect();

        let payload = ClaudeRequest {
            model: &self.model,
            max_tokens: 4096,
            messages: vec![Message {
                role: "user",
                content: prompt,
            }],
            tools: Some(claude_tools),
        };

        let response_data = self.send_raw_request(payload).await?;
        let input_tokens = response_data.usage.input_tokens;
        let output_tokens = response_data.usage.output_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        let mut thinking = None;
        let mut tool_call = None;
        let mut text_content = None;

        for block in response_data.content {
            match block.content_type.as_str() {
                "text" => {
                    if let Some(text) = block.text {
                        // If we have text before a tool_use, treat it as thinking
                        if tool_call.is_none() {
                            thinking = Some(text);
                        } else {
                            text_content = Some(text);
                        }
                    }
                }
                "tool_use" => {
                    tool_call = Some(ToolCall {
                        id: block.id,
                        name: block.name.unwrap_or_default(),
                        arguments: block.input.unwrap_or(serde_json::json!({})),
                    });
                }
                _ => {}
            }
        }

        // If we only got thinking text and no tool call, it's text_content
        if tool_call.is_none() && thinking.is_some() {
            text_content = thinking.take();
        }

        Ok(ToolUseResponse {
            thinking,
            tool_call,
            text_content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: "Claude".to_string(),
        })
    }

    fn get_model_info(&self) -> ModelInfo {
        ModelInfo {
            name: self.model.clone(),
            input_cost_per_token: 0.000015,
            output_cost_per_token: 0.000075,
        }
    }

    fn calculate_cost(&self, input_tokens: u32, output_tokens: u32) -> f64 {
        let info = self.get_model_info();
        (input_tokens as f64 * info.input_cost_per_token)
            + (output_tokens as f64 * info.output_cost_per_token)
    }
}
