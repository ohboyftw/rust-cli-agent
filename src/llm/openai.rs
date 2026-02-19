use async_trait::async_trait;
use futures::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use super::{
    AIResponse, LLMClient, Message as LLMMessage, MessageRole, ModelInfo, StreamSender,
    StreamToken, ToolCall, ToolDefinition, ToolUseResponse,
};
use crate::error::AgentError;

pub struct OpenAIClient {
    api_key: String,
    http_client: Client,
    model: String,
    base_url: String,
}

#[derive(Serialize)]
struct OpenAIRequest {
    model: String,
    messages: Vec<OpenAIMessage>,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<OpenAITool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<bool>,
}

#[derive(Serialize)]
struct OpenAIMessage {
    role: String,
    content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<Vec<RequestToolCall>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<String>,
}

#[derive(Serialize)]
struct RequestToolCall {
    id: String,
    r#type: String,
    function: RequestFunction,
}

#[derive(Serialize)]
struct RequestFunction {
    name: String,
    arguments: String,
}

#[derive(Serialize)]
struct ResponseFormat {
    r#type: String,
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

impl OpenAIClient {
    pub fn new(api_key: String, model: Option<String>) -> Self {
        Self {
            api_key,
            http_client: Client::new(),
            model: model.unwrap_or_else(|| "gpt-4o".to_string()),
            base_url: "https://api.openai.com".to_string(),
        }
    }

    /// Create a client pointing at a custom base URL (for testing/proxies).
    #[allow(dead_code)]
    pub fn with_base_url(mut self, base_url: String) -> Self {
        self.base_url = base_url;
        self
    }

    async fn send_raw_request(&self, payload: OpenAIRequest) -> Result<OpenAIResponse, AgentError> {
        let response = self
            .http_client
            .post(format!("{}/v1/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&payload)
            .send()
            .await?;

        let status = response.status().as_u16();
        if !response.status().is_success() {
            let error_body = response.text().await?;
            return Err(AgentError::LLMHttpError {
                status,
                message: format!("OpenAI API Error: {error_body}"),
            });
        }

        Ok(response.json().await?)
    }

    /// Convert multi-turn LLM messages into OpenAI's format.
    fn convert_messages(messages: &[LLMMessage]) -> Vec<OpenAIMessage> {
        let mut openai_msgs = Vec::new();

        for msg in messages {
            match msg.role {
                MessageRole::System => {
                    openai_msgs.push(OpenAIMessage {
                        role: "system".to_string(),
                        content: Some(msg.content.clone()),
                        tool_calls: None,
                        tool_call_id: None,
                    });
                }
                MessageRole::User => {
                    openai_msgs.push(OpenAIMessage {
                        role: "user".to_string(),
                        content: Some(msg.content.clone()),
                        tool_calls: None,
                        tool_call_id: None,
                    });
                }
                MessageRole::Assistant => {
                    if let Some(ref tc) = msg.tool_call {
                        openai_msgs.push(OpenAIMessage {
                            role: "assistant".to_string(),
                            content: None,
                            tool_calls: Some(vec![RequestToolCall {
                                id: tc.id.clone().unwrap_or_else(|| "call_0".to_string()),
                                r#type: "function".to_string(),
                                function: RequestFunction {
                                    name: tc.name.clone(),
                                    arguments: serde_json::to_string(&tc.arguments)
                                        .unwrap_or_default(),
                                },
                            }]),
                            tool_call_id: None,
                        });
                    } else {
                        openai_msgs.push(OpenAIMessage {
                            role: "assistant".to_string(),
                            content: Some(msg.content.clone()),
                            tool_calls: None,
                            tool_call_id: None,
                        });
                    }
                }
                MessageRole::ToolResult => {
                    openai_msgs.push(OpenAIMessage {
                        role: "tool".to_string(),
                        content: Some(msg.content.clone()),
                        tool_calls: None,
                        tool_call_id: msg.tool_use_id.clone(),
                    });
                }
            }
        }

        openai_msgs
    }

    fn parse_tool_use_response(
        &self,
        response_data: OpenAIResponse,
    ) -> Result<ToolUseResponse, AgentError> {
        let input_tokens = response_data.usage.prompt_tokens;
        let output_tokens = response_data.usage.completion_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        let choice = response_data.choices.into_iter().next().ok_or_else(|| {
            AgentError::ResponseParseError("No choices in OpenAI response".to_string())
        })?;

        let text_content = choice.message.content;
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
            thinking: None,
            tool_call,
            tool_calls,
            text_content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: "OpenAI".to_string(),
        })
    }
}

#[async_trait]
impl LLMClient for OpenAIClient {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let messages = vec![LLMMessage::user(prompt)];
        self.generate_from_messages(&messages).await
    }

    async fn generate_from_messages(
        &self,
        messages: &[LLMMessage],
    ) -> Result<AIResponse, AgentError> {
        let payload = OpenAIRequest {
            model: self.model.clone(),
            messages: Self::convert_messages(messages),
            temperature: 0.2,
            response_format: None,
            tools: None,
            stream: None,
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
            model: self.model.clone(),
            messages: vec![OpenAIMessage {
                role: "user".to_string(),
                content: Some(prompt.to_string()),
                tool_calls: None,
                tool_call_id: None,
            }],
            temperature: 0.0,
            response_format: Some(ResponseFormat {
                r#type: "json_object".to_string(),
            }),
            tools: None,
            stream: None,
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
        let messages = vec![LLMMessage::user(prompt)];
        self.generate_with_tools_messages(&messages, tools).await
    }

    async fn generate_with_tools_messages(
        &self,
        messages: &[LLMMessage],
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
            model: self.model.clone(),
            messages: Self::convert_messages(messages),
            temperature: 0.2,
            response_format: None,
            tools: Some(openai_tools),
            stream: None,
        };

        let response_data = self.send_raw_request(payload).await?;
        self.parse_tool_use_response(response_data)
    }

    async fn generate_with_tools_stream_messages(
        &self,
        messages: &[LLMMessage],
        tools: &[ToolDefinition],
        sender: StreamSender,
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
            model: self.model.clone(),
            messages: Self::convert_messages(messages),
            temperature: 0.2,
            response_format: None,
            tools: Some(openai_tools),
            stream: Some(true),
        };

        let response = self
            .http_client
            .post(format!("{}/v1/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&payload)
            .send()
            .await?;

        let status = response.status().as_u16();
        if !response.status().is_success() {
            let error_body = response.text().await?;
            return Err(AgentError::LLMHttpError {
                status,
                message: format!("OpenAI API Error: {error_body}"),
            });
        }

        // Parse OpenAI SSE stream
        let mut text_content = String::new();
        // Track tool calls by index
        let mut tool_call_map: std::collections::BTreeMap<u32, (String, String, String)> =
            std::collections::BTreeMap::new(); // index -> (id, name, arguments_json)
        let mut input_tokens: u32 = 0;
        let mut output_tokens: u32 = 0;

        let mut stream = response.bytes_stream();
        let mut buffer = String::new();

        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            buffer.push_str(&String::from_utf8_lossy(&chunk));

            while let Some(line_end) = buffer.find('\n') {
                let line = buffer[..line_end].trim().to_string();
                buffer = buffer[line_end + 1..].to_string();

                if line.is_empty() || line.starts_with(':') {
                    continue;
                }

                let data = if let Some(d) = line.strip_prefix("data: ") {
                    d.trim()
                } else {
                    continue;
                };

                if data == "[DONE]" {
                    break;
                }

                let json: serde_json::Value = match serde_json::from_str(data) {
                    Ok(v) => v,
                    Err(_) => continue,
                };

                // Extract usage if present
                if let Some(usage) = json.get("usage") {
                    input_tokens = usage
                        .get("prompt_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(input_tokens as u64) as u32;
                    output_tokens = usage
                        .get("completion_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(output_tokens as u64) as u32;
                }

                if let Some(choice) = json.get("choices").and_then(|c| c.get(0)) {
                    let delta = match choice.get("delta") {
                        Some(d) => d,
                        None => continue,
                    };

                    // Text content delta
                    if let Some(content) = delta.get("content").and_then(|c| c.as_str()) {
                        text_content.push_str(content);
                        let _ = sender.send(StreamToken::Text(content.to_string())).await;
                    }

                    // Tool call deltas
                    if let Some(tool_calls) = delta.get("tool_calls").and_then(|t| t.as_array()) {
                        for tc in tool_calls {
                            let index =
                                tc.get("index").and_then(|i| i.as_u64()).unwrap_or(0) as u32;
                            let entry = tool_call_map
                                .entry(index)
                                .or_insert_with(|| (String::new(), String::new(), String::new()));

                            if let Some(id) = tc.get("id").and_then(|i| i.as_str()) {
                                entry.0 = id.to_string();
                            }
                            if let Some(func) = tc.get("function") {
                                if let Some(name) = func.get("name").and_then(|n| n.as_str()) {
                                    entry.1 = name.to_string();
                                }
                                if let Some(args) = func.get("arguments").and_then(|a| a.as_str()) {
                                    entry.2.push_str(args);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Build tool calls from accumulated data
        let tool_calls: Vec<ToolCall> = tool_call_map
            .into_values()
            .map(|(id, name, args_json)| {
                let arguments: serde_json::Value =
                    serde_json::from_str(&args_json).unwrap_or(serde_json::json!({}));
                let tc = ToolCall {
                    id: Some(id),
                    name,
                    arguments,
                };
                // Send completion for each tool call
                let sender = sender.clone();
                let tc_clone = tc.clone();
                tokio::spawn(async move {
                    let _ = sender.send(StreamToken::ToolCallComplete(tc_clone)).await;
                });
                tc
            })
            .collect();

        let cost = self.calculate_cost(input_tokens, output_tokens);
        let _ = sender
            .send(StreamToken::Done {
                input_tokens,
                output_tokens,
                cost,
            })
            .await;

        let text_opt = if text_content.is_empty() {
            None
        } else {
            Some(text_content)
        };
        let tool_call = tool_calls.first().cloned();

        Ok(ToolUseResponse {
            thinking: None,
            tool_call,
            tool_calls,
            text_content: text_opt,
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
