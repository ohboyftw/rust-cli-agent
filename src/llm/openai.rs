use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use super::{AIResponse, LLMClient, ModelInfo, ToolCall, ToolDefinition, ToolUseResponse};
use crate::error::AgentError;

pub struct OpenAIClient {
    api_key: String,
    http_client: Client,
    model: String,
}

#[derive(Serialize)]
struct OpenAIRequest<'a> {
    model: &'a str,
    messages: Vec<Message<'a>>,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<OpenAITool>>,
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct ResponseFormat<'a> {
    r#type: &'a str,
}

#[derive(Serialize)]
struct OpenAITool {
    r#type: String,
    function: OpenAIFunction,
}

#[derive(Serialize)]
struct OpenAIFunction {
    name: String,
    description: String,
    parameters: serde_json::Value,
}

#[derive(Deserialize)]
struct OpenAIResponse {
    choices: Vec<Choice>,
    usage: Usage,
}

#[derive(Deserialize)]
struct Choice {
    message: ResponseMessage,
}

#[derive(Deserialize)]
struct ResponseMessage {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Option<Vec<ResponseToolCall>>,
}

#[derive(Deserialize)]
struct ResponseToolCall {
    id: String,
    function: ResponseFunction,
}

#[derive(Deserialize)]
struct ResponseFunction {
    name: String,
    arguments: String,
}

#[derive(Deserialize)]
struct Usage {
    prompt_tokens: u32,
    completion_tokens: u32,
    #[allow(dead_code)]
    total_tokens: u32,
}

impl OpenAIClient {
    pub fn new(api_key: String, model: Option<String>) -> Self {
        Self {
            api_key,
            http_client: Client::new(),
            model: model.unwrap_or_else(|| "gpt-4o".to_string()),
        }
    }

    async fn send_raw_request(
        &self,
        payload: OpenAIRequest<'_>,
    ) -> Result<OpenAIResponse, AgentError> {
        let response = self
            .http_client
            .post("https://api.openai.com/v1/chat/completions")
            .bearer_auth(&self.api_key)
            .json(&payload)
            .send()
            .await?;

        if !response.status().is_success() {
            let error_body = response.text().await?;
            return Err(AgentError::LLMError(format!(
                "OpenAI API Error: {}",
                error_body
            )));
        }

        Ok(response.json().await?)
    }
}

#[async_trait]
impl LLMClient for OpenAIClient {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let payload = OpenAIRequest {
            model: &self.model,
            messages: vec![Message {
                role: "user",
                content: prompt,
            }],
            temperature: 0.2,
            response_format: None,
            tools: None,
        };

        let response_data = self.send_raw_request(payload).await?;
        let content = response_data
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| {
                AgentError::ResponseParseError("No content in OpenAI response".to_string())
            })?;

        let input_tokens = response_data.usage.prompt_tokens;
        let output_tokens = response_data.usage.completion_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        Ok(AIResponse {
            content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: "OpenAI".to_string(),
        })
    }

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let payload = OpenAIRequest {
            model: &self.model,
            messages: vec![Message {
                role: "user",
                content: prompt,
            }],
            temperature: 0.0,
            response_format: Some(ResponseFormat {
                r#type: "json_object",
            }),
            tools: None,
        };

        let response_data = self.send_raw_request(payload).await?;
        let content = response_data
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| {
                AgentError::ResponseParseError("No content in OpenAI response".to_string())
            })?;

        let input_tokens = response_data.usage.prompt_tokens;
        let output_tokens = response_data.usage.completion_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        Ok(AIResponse {
            content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: "OpenAI".to_string(),
        })
    }

    fn supports_native_tools(&self) -> bool {
        true
    }

    async fn generate_with_tools(
        &self,
        prompt: &str,
        tools: &[ToolDefinition],
    ) -> Result<ToolUseResponse, AgentError> {
        let openai_tools: Vec<OpenAITool> = tools
            .iter()
            .map(|t| OpenAITool {
                r#type: "function".to_string(),
                function: OpenAIFunction {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    parameters: t.parameters.clone(),
                },
            })
            .collect();

        let payload = OpenAIRequest {
            model: &self.model,
            messages: vec![Message {
                role: "user",
                content: prompt,
            }],
            temperature: 0.2,
            response_format: None,
            tools: Some(openai_tools),
        };

        let response_data = self.send_raw_request(payload).await?;
        let input_tokens = response_data.usage.prompt_tokens;
        let output_tokens = response_data.usage.completion_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        let choice = response_data.choices.into_iter().next().ok_or_else(|| {
            AgentError::ResponseParseError("No choices in OpenAI response".to_string())
        })?;

        let text_content = choice.message.content;
        let tool_call = choice
            .message
            .tool_calls
            .and_then(|tcs| tcs.into_iter().next())
            .map(|tc| {
                let arguments: serde_json::Value =
                    serde_json::from_str(&tc.function.arguments).unwrap_or(serde_json::json!({}));
                ToolCall {
                    id: Some(tc.id),
                    name: tc.function.name,
                    arguments,
                }
            });

        Ok(ToolUseResponse {
            thinking: None,
            tool_call,
            text_content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: "OpenAI".to_string(),
        })
    }

    fn get_model_info(&self) -> ModelInfo {
        ModelInfo {
            name: self.model.clone(),
            input_cost_per_token: 0.000005,
            output_cost_per_token: 0.000015,
        }
    }

    fn calculate_cost(&self, input_tokens: u32, output_tokens: u32) -> f64 {
        let info = self.get_model_info();
        (input_tokens as f64 * info.input_cost_per_token)
            + (output_tokens as f64 * info.output_cost_per_token)
    }
}
