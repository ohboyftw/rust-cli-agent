use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use super::{
    AIResponse, LLMClient, Message as LLMMessage, MessageRole, ModelInfo, ToolCall, ToolDefinition,
    ToolUseResponse,
};
use crate::error::AgentError;

pub struct OpenAICompatibleClient {
    api_key: String,
    http_client: Client,
    model: String,
    base_url: String,
    provider_name: String,
    input_cost_per_token: f64,
    output_cost_per_token: f64,
}

#[derive(Serialize)]
struct ChatRequest {
    model: String,
    messages: Vec<ChatMessage>,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<ToolDef>>,
}

#[derive(Serialize)]
struct ChatMessage {
    role: String,
    content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<RequestToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
}

#[derive(Serialize, Clone)]
struct RequestToolCall {
    id: String,
    r#type: String,
    function: RequestFunction,
}

#[derive(Serialize, Clone)]
struct RequestFunction {
    name: String,
    arguments: String,
}

#[derive(Serialize)]
struct ResponseFormat {
    r#type: String,
}

#[derive(Serialize)]
struct ToolDef {
    r#type: String,
    function: FunctionDef,
}

#[derive(Serialize)]
struct FunctionDef {
    name: String,
    description: String,
    parameters: serde_json::Value,
}

#[derive(Deserialize)]
struct ChatResponse {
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
    function: ResponseFn,
}

#[derive(Deserialize)]
struct ResponseFn {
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

impl OpenAICompatibleClient {
    pub fn new(
        api_key: String,
        model: String,
        base_url: String,
        provider_name: String,
        input_cost_per_token: f64,
        output_cost_per_token: f64,
        extra_headers: Vec<(String, String)>,
    ) -> Self {
        let mut builder = Client::builder();
        let mut headers = reqwest::header::HeaderMap::new();
        for (key, value) in &extra_headers {
            if let (Ok(name), Ok(val)) = (
                key.parse::<reqwest::header::HeaderName>(),
                value.parse::<reqwest::header::HeaderValue>(),
            ) {
                headers.insert(name, val);
            }
        }
        builder = builder.default_headers(headers);

        Self {
            api_key,
            http_client: builder.build().unwrap_or_else(|_| Client::new()),
            model,
            base_url,
            provider_name,
            input_cost_per_token,
            output_cost_per_token,
        }
    }

    async fn send_raw(&self, payload: ChatRequest) -> Result<ChatResponse, AgentError> {
        let response = self
            .http_client
            .post(&self.base_url)
            .bearer_auth(&self.api_key)
            .json(&payload)
            .send()
            .await?;

        let status = response.status().as_u16();
        if !response.status().is_success() {
            let error_body = response.text().await?;
            return Err(AgentError::LLMHttpError {
                status,
                message: format!("{} API Error: {error_body}", self.provider_name),
            });
        }

        Ok(response.json().await?)
    }

    fn convert_messages(messages: &[LLMMessage]) -> Vec<ChatMessage> {
        let mut result = Vec::new();
        for msg in messages {
            match msg.role {
                MessageRole::System => {
                    result.push(ChatMessage {
                        role: "system".to_string(),
                        content: Some(msg.content.clone()),
                        tool_calls: None,
                        tool_call_id: None,
                    });
                }
                MessageRole::User => {
                    result.push(ChatMessage {
                        role: "user".to_string(),
                        content: Some(msg.content.clone()),
                        tool_calls: None,
                        tool_call_id: None,
                    });
                }
                MessageRole::Assistant => {
                    if let Some(ref tc) = msg.tool_call {
                        let new_tc = RequestToolCall {
                            id: tc.id.clone().unwrap_or_else(|| "call_0".to_string()),
                            r#type: "function".to_string(),
                            function: RequestFunction {
                                name: tc.name.clone(),
                                arguments: serde_json::to_string(&tc.arguments).unwrap_or_default(),
                            },
                        };
                        // Preserve original text content alongside tool_calls.
                        // Providers like Minimax with <think> tags require the content
                        // field to be present alongside tool_calls for reasoning continuity.
                        let text_content = if msg.content.starts_with("tool_use:") {
                            // Synthetic placeholder — send None to avoid confusing the API
                            None
                        } else {
                            Some(msg.content.clone())
                        };
                        // Merge consecutive assistant tool_call messages into one
                        // (required by Minimax and strict OpenAI-compat providers)
                        let merged = result.last_mut().and_then(|last| {
                            if last.role == "assistant" {
                                if let Some(ref mut existing) = last.tool_calls {
                                    existing.push(new_tc.clone());
                                    return Some(());
                                }
                            }
                            None
                        });
                        if merged.is_none() {
                            result.push(ChatMessage {
                                role: "assistant".to_string(),
                                content: text_content,
                                tool_calls: Some(vec![new_tc]),
                                tool_call_id: None,
                            });
                        }
                    } else {
                        result.push(ChatMessage {
                            role: "assistant".to_string(),
                            content: Some(msg.content.clone()),
                            tool_calls: None,
                            tool_call_id: None,
                        });
                    }
                }
                MessageRole::ToolResult => {
                    result.push(ChatMessage {
                        role: "tool".to_string(),
                        content: Some(msg.content.clone()),
                        tool_calls: None,
                        tool_call_id: msg.tool_use_id.clone(),
                    });
                }
            }
        }
        result
    }
}

#[async_trait]
impl LLMClient for OpenAICompatibleClient {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let messages = vec![LLMMessage::user(prompt)];
        self.generate_from_messages(&messages).await
    }

    async fn generate_from_messages(
        &self,
        messages: &[LLMMessage],
    ) -> Result<AIResponse, AgentError> {
        let payload = ChatRequest {
            model: self.model.clone(),
            messages: Self::convert_messages(messages),
            temperature: 0.2,
            response_format: None,
            tools: None,
        };

        let data = self.send_raw(payload).await?;
        let content = data
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| {
                AgentError::ResponseParseError(format!(
                    "No content in {} response",
                    self.provider_name
                ))
            })?;

        let input_tokens = data.usage.prompt_tokens;
        let output_tokens = data.usage.completion_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        Ok(AIResponse {
            content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: self.provider_name.clone(),
        })
    }

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let payload = ChatRequest {
            model: self.model.clone(),
            messages: vec![ChatMessage {
                role: "user".to_string(),
                content: Some(prompt.to_string()),
                tool_calls: None,
                tool_call_id: None,
            }],
            temperature: 0.01, // Some providers (Minimax) require temperature > 0.0
            response_format: Some(ResponseFormat {
                r#type: "json_object".to_string(),
            }),
            tools: None,
        };

        let data = self.send_raw(payload).await?;
        let content = data
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .ok_or_else(|| {
                AgentError::ResponseParseError(format!(
                    "No content in {} response",
                    self.provider_name
                ))
            })?;

        let input_tokens = data.usage.prompt_tokens;
        let output_tokens = data.usage.completion_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        Ok(AIResponse {
            content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: self.provider_name.clone(),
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
        let messages = vec![LLMMessage::user(prompt)];
        self.generate_with_tools_messages(&messages, tools).await
    }

    async fn generate_with_tools_messages(
        &self,
        messages: &[LLMMessage],
        tools: &[ToolDefinition],
    ) -> Result<ToolUseResponse, AgentError> {
        let tool_defs: Vec<ToolDef> = tools
            .iter()
            .map(|t| ToolDef {
                r#type: "function".to_string(),
                function: FunctionDef {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    parameters: t.parameters.clone(),
                },
            })
            .collect();

        let payload = ChatRequest {
            model: self.model.clone(),
            messages: Self::convert_messages(messages),
            temperature: 0.2,
            response_format: None,
            tools: Some(tool_defs),
        };

        let data = self.send_raw(payload).await?;
        let input_tokens = data.usage.prompt_tokens;
        let output_tokens = data.usage.completion_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        let choice = data.choices.into_iter().next().ok_or_else(|| {
            AgentError::ResponseParseError(format!("No choices in {} response", self.provider_name))
        })?;

        let raw_content = choice.message.content;
        // Extract <think>...</think> tags as the thinking field (Minimax M2.5 interleaved thinking)
        let (thinking, text_content) = if let Some(ref content) = raw_content {
            let re_think = regex::Regex::new(r"(?s)<think>(.*?)</think>").ok();
            if let Some(ref re) = re_think {
                let think_text: String = re
                    .captures_iter(content)
                    .map(|c| c[1].to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                let thinking = if think_text.is_empty() {
                    None
                } else {
                    Some(think_text)
                };
                // Keep raw_content intact for message history (provider needs it back)
                (thinking, raw_content.clone())
            } else {
                (None, raw_content.clone())
            }
        } else {
            (None, None)
        };
        let tool_calls: Vec<ToolCall> = choice
            .message
            .tool_calls
            .unwrap_or_default()
            .into_iter()
            .map(|tc| {
                let arguments: serde_json::Value =
                    serde_json::from_str(&tc.function.arguments).unwrap_or(serde_json::json!({}));
                ToolCall {
                    id: Some(tc.id),
                    name: tc.function.name,
                    arguments,
                }
            })
            .collect();
        let tool_call = tool_calls.first().cloned();

        Ok(ToolUseResponse {
            thinking,
            tool_call,
            tool_calls,
            text_content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: self.provider_name.clone(),
        })
    }

    fn get_model_info(&self) -> ModelInfo {
        ModelInfo {
            name: self.model.clone(),
            input_cost_per_token: self.input_cost_per_token,
            output_cost_per_token: self.output_cost_per_token,
        }
    }

    fn calculate_cost(&self, input_tokens: u32, output_tokens: u32) -> f64 {
        (input_tokens as f64 * self.input_cost_per_token)
            + (output_tokens as f64 * self.output_cost_per_token)
    }
}
