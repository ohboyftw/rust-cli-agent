use async_trait::async_trait;
use futures::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use super::{
    AIResponse, LLMClient, Message as LLMMessage, MessageRole, ModelInfo, StreamSender,
    StreamToken, ToolCall, ToolDefinition, ToolUseResponse,
};
use crate::error::AgentError;

pub struct ClaudeClient {
    api_key: String,
    http_client: Client,
    model: String,
}

#[derive(Serialize)]
struct ClaudeRequest {
    model: String,
    max_tokens: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    messages: Vec<ClaudeMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<ClaudeTool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<bool>,
}

#[derive(Serialize)]
struct ClaudeMessage {
    role: String,
    content: serde_json::Value,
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
            model: model.unwrap_or_else(|| "claude-sonnet-4-20250514".to_string()),
        }
    }

    async fn send_raw_request(&self, payload: ClaudeRequest) -> Result<ClaudeResponse, AgentError> {
        let response = self
            .http_client
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&payload)
            .send()
            .await?;

        let status = response.status().as_u16();
        if !response.status().is_success() {
            let error_body = response.text().await?;
            return Err(AgentError::LLMHttpError {
                status,
                message: format!("Claude API Error: {error_body}"),
            });
        }

        Ok(response.json().await?)
    }

    /// Convert multi-turn LLM messages into Claude's API format.
    /// Extracts System messages into the separate system param,
    /// and maps other roles to Claude's user/assistant with content blocks.
    fn convert_messages(messages: &[LLMMessage]) -> (Option<String>, Vec<ClaudeMessage>) {
        let mut system = None;
        let mut claude_msgs = Vec::new();

        for msg in messages {
            match msg.role {
                MessageRole::System => {
                    system = Some(msg.content.clone());
                }
                MessageRole::User => {
                    claude_msgs.push(ClaudeMessage {
                        role: "user".to_string(),
                        content: serde_json::Value::String(msg.content.clone()),
                    });
                }
                MessageRole::Assistant => {
                    if let Some(ref tc) = msg.tool_call {
                        // Assistant tool use -> content blocks array
                        let mut blocks = Vec::new();
                        if !msg.content.is_empty() && !msg.content.starts_with("tool_use:") {
                            blocks.push(serde_json::json!({
                                "type": "text",
                                "text": msg.content,
                            }));
                        }
                        blocks.push(serde_json::json!({
                            "type": "tool_use",
                            "id": tc.id.clone().unwrap_or_else(|| "tool_0".to_string()),
                            "name": tc.name,
                            "input": tc.arguments,
                        }));
                        claude_msgs.push(ClaudeMessage {
                            role: "assistant".to_string(),
                            content: serde_json::Value::Array(blocks),
                        });
                    } else {
                        claude_msgs.push(ClaudeMessage {
                            role: "assistant".to_string(),
                            content: serde_json::Value::String(msg.content.clone()),
                        });
                    }
                }
                MessageRole::ToolResult => {
                    let tool_use_id = msg
                        .tool_use_id
                        .clone()
                        .unwrap_or_else(|| "tool_0".to_string());
                    claude_msgs.push(ClaudeMessage {
                        role: "user".to_string(),
                        content: serde_json::json!([{
                            "type": "tool_result",
                            "tool_use_id": tool_use_id,
                            "content": msg.content,
                        }]),
                    });
                }
            }
        }

        (system, claude_msgs)
    }
}

#[async_trait]
impl LLMClient for ClaudeClient {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let messages = vec![LLMMessage::user(prompt)];
        self.generate_from_messages(&messages).await
    }

    async fn generate_from_messages(
        &self,
        messages: &[LLMMessage],
    ) -> Result<AIResponse, AgentError> {
        let (system, claude_msgs) = Self::convert_messages(messages);
        let payload = ClaudeRequest {
            model: self.model.clone(),
            max_tokens: 4096,
            system,
            messages: claude_msgs,
            tools: None,
            stream: None,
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
        let messages = vec![LLMMessage::user(prompt)];
        self.generate_with_tools_messages(&messages, tools).await
    }

    async fn generate_with_tools_messages(
        &self,
        messages: &[LLMMessage],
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

        let (system, claude_msgs) = Self::convert_messages(messages);
        let payload = ClaudeRequest {
            model: self.model.clone(),
            max_tokens: 4096,
            system,
            messages: claude_msgs,
            tools: Some(claude_tools),
            stream: None,
        };

        let response_data = self.send_raw_request(payload).await?;
        let input_tokens = response_data.usage.input_tokens;
        let output_tokens = response_data.usage.output_tokens;
        let cost = self.calculate_cost(input_tokens, output_tokens);

        let mut thinking = None;
        let mut tool_calls = Vec::new();
        let mut text_content = None;

        for block in response_data.content {
            match block.content_type.as_str() {
                "text" => {
                    if let Some(text) = block.text {
                        if tool_calls.is_empty() {
                            thinking = Some(text);
                        } else {
                            text_content = Some(text);
                        }
                    }
                }
                "tool_use" => {
                    tool_calls.push(ToolCall {
                        id: block.id,
                        name: block.name.unwrap_or_default(),
                        arguments: block.input.unwrap_or(serde_json::json!({})),
                    });
                }
                _ => {}
            }
        }

        if tool_calls.is_empty() && thinking.is_some() {
            text_content = thinking.take();
        }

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
            provider: "Claude".to_string(),
        })
    }

    async fn generate_with_tools_stream_messages(
        &self,
        messages: &[LLMMessage],
        tools: &[ToolDefinition],
        sender: StreamSender,
    ) -> Result<ToolUseResponse, AgentError> {
        let claude_tools: Vec<ClaudeTool> = tools
            .iter()
            .map(|t| ClaudeTool {
                name: t.name.clone(),
                description: t.description.clone(),
                input_schema: t.parameters.clone(),
            })
            .collect();

        let (system, claude_msgs) = Self::convert_messages(messages);
        let payload = ClaudeRequest {
            model: self.model.clone(),
            max_tokens: 4096,
            system,
            messages: claude_msgs,
            tools: Some(claude_tools),
            stream: Some(true),
        };

        let response = self
            .http_client
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", "2023-06-01")
            .json(&payload)
            .send()
            .await?;

        let status = response.status().as_u16();
        if !response.status().is_success() {
            let error_body = response.text().await?;
            return Err(AgentError::LLMHttpError {
                status,
                message: format!("Claude API Error: {error_body}"),
            });
        }

        // Parse SSE stream
        let mut thinking = String::new();
        let mut text_content = String::new();
        let mut tool_calls: Vec<ToolCall> = Vec::new();
        let mut current_tool_name = String::new();
        let mut current_tool_id = String::new();
        let mut current_tool_json = String::new();
        let mut input_tokens: u32 = 0;
        let mut output_tokens: u32 = 0;
        let mut in_tool_block = false;

        let mut stream = response.bytes_stream();
        let mut buffer = String::new();

        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            buffer.push_str(&String::from_utf8_lossy(&chunk));

            // Process complete SSE events from buffer
            while let Some(event_end) = buffer.find("\n\n") {
                let event_text = buffer[..event_end].to_string();
                buffer = buffer[event_end + 2..].to_string();

                // Parse event type and data
                let mut event_type = String::new();
                let mut data = String::new();
                for line in event_text.lines() {
                    if let Some(et) = line.strip_prefix("event: ") {
                        event_type = et.to_string();
                    } else if let Some(d) = line.strip_prefix("data: ") {
                        data = d.to_string();
                    }
                }

                if data.is_empty() {
                    continue;
                }

                let json: serde_json::Value = match serde_json::from_str(&data) {
                    Ok(v) => v,
                    Err(_) => continue,
                };

                match event_type.as_str() {
                    "content_block_start" => {
                        let block_type = json
                            .get("content_block")
                            .and_then(|b| b.get("type"))
                            .and_then(|t| t.as_str())
                            .unwrap_or("");
                        if block_type == "tool_use" {
                            in_tool_block = true;
                            current_tool_name = json
                                .get("content_block")
                                .and_then(|b| b.get("name"))
                                .and_then(|n| n.as_str())
                                .unwrap_or("")
                                .to_string();
                            current_tool_id = json
                                .get("content_block")
                                .and_then(|b| b.get("id"))
                                .and_then(|i| i.as_str())
                                .unwrap_or("")
                                .to_string();
                            current_tool_json.clear();
                        } else {
                            in_tool_block = false;
                        }
                    }
                    "content_block_delta" => {
                        let delta_type = json
                            .get("delta")
                            .and_then(|d| d.get("type"))
                            .and_then(|t| t.as_str())
                            .unwrap_or("");

                        match delta_type {
                            "text_delta" => {
                                if let Some(text) = json
                                    .get("delta")
                                    .and_then(|d| d.get("text"))
                                    .and_then(|t| t.as_str())
                                {
                                    if in_tool_block {
                                        // Text inside a tool block (shouldn't happen but handle)
                                    } else if tool_calls.is_empty() && !in_tool_block {
                                        thinking.push_str(text);
                                        let _ = sender
                                            .send(StreamToken::Thinking(text.to_string()))
                                            .await;
                                    } else {
                                        text_content.push_str(text);
                                        let _ =
                                            sender.send(StreamToken::Text(text.to_string())).await;
                                    }
                                }
                            }
                            "input_json_delta" => {
                                if let Some(partial) = json
                                    .get("delta")
                                    .and_then(|d| d.get("partial_json"))
                                    .and_then(|p| p.as_str())
                                {
                                    current_tool_json.push_str(partial);
                                }
                            }
                            _ => {}
                        }
                    }
                    "content_block_stop" => {
                        if in_tool_block {
                            let arguments: serde_json::Value =
                                serde_json::from_str(&current_tool_json)
                                    .unwrap_or(serde_json::json!({}));
                            let tc = ToolCall {
                                id: Some(current_tool_id.clone()),
                                name: current_tool_name.clone(),
                                arguments,
                            };
                            let _ = sender.send(StreamToken::ToolCallComplete(tc.clone())).await;
                            tool_calls.push(tc);
                            in_tool_block = false;
                        }
                    }
                    "message_delta" => {
                        if let Some(usage) = json.get("usage") {
                            output_tokens = usage
                                .get("output_tokens")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0) as u32;
                        }
                    }
                    "message_start" => {
                        if let Some(msg) = json.get("message") {
                            if let Some(usage) = msg.get("usage") {
                                input_tokens = usage
                                    .get("input_tokens")
                                    .and_then(|v| v.as_u64())
                                    .unwrap_or(0)
                                    as u32;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        let cost = self.calculate_cost(input_tokens, output_tokens);
        let _ = sender
            .send(StreamToken::Done {
                input_tokens,
                output_tokens,
                cost,
            })
            .await;

        let thinking_opt = if thinking.is_empty() {
            None
        } else {
            Some(thinking)
        };
        let text_opt = if text_content.is_empty() {
            None
        } else {
            Some(text_content)
        };

        // If no tool calls but we have thinking, move it to text_content
        let (thinking_opt, text_opt) = if tool_calls.is_empty() {
            (None, thinking_opt.or(text_opt))
        } else {
            (thinking_opt, text_opt)
        };

        let tool_call = tool_calls.first().cloned();
        Ok(ToolUseResponse {
            thinking: thinking_opt,
            tool_call,
            tool_calls,
            text_content: text_opt,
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
            input_cost_per_token: 0.000003,
            output_cost_per_token: 0.000015,
        }
    }

    fn calculate_cost(&self, input_tokens: u32, output_tokens: u32) -> f64 {
        let info = self.get_model_info();
        (input_tokens as f64 * info.input_cost_per_token)
            + (output_tokens as f64 * info.output_cost_per_token)
    }
}
