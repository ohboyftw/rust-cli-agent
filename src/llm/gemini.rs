use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};

use super::{
    AIResponse, LLMClient, Message as LLMMessage, MessageRole, ModelInfo, ToolCall, ToolDefinition,
    ToolUseResponse,
};
use crate::error::AgentError;

pub struct GeminiClient {
    api_key: String,
    http_client: Client,
    model: String,
}

#[derive(Serialize)]
struct GeminiRequest {
    contents: Vec<Content>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<Vec<GeminiToolSet>>,
}

#[derive(Serialize)]
struct Content {
    parts: Vec<RequestPart>,
}

#[derive(Serialize)]
struct RequestPart {
    text: String,
}

#[derive(Serialize)]
struct GeminiToolSet {
    #[serde(rename = "functionDeclarations")]
    function_declarations: Vec<GeminiFunction>,
}

#[derive(Serialize)]
struct GeminiFunction {
    name: String,
    description: String,
    parameters: serde_json::Value,
}

#[derive(Deserialize)]
struct GeminiResponse {
    candidates: Vec<Candidate>,
    prompt_feedback: Option<PromptFeedback>,
    usage_metadata: Option<UsageMetadata>,
}

#[derive(Deserialize)]
struct Candidate {
    content: ResponseContent,
}

#[derive(Deserialize)]
struct ResponseContent {
    parts: Vec<ResponsePart>,
}

#[derive(Deserialize)]
struct ResponsePart {
    #[serde(default)]
    text: Option<String>,
    #[serde(default, rename = "functionCall")]
    function_call: Option<FunctionCallPart>,
}

#[derive(Deserialize)]
struct FunctionCallPart {
    name: String,
    args: serde_json::Value,
}

#[derive(Deserialize)]
struct PromptFeedback {
    block_reason: Option<String>,
}

#[derive(Deserialize)]
struct UsageMetadata {
    prompt_token_count: u32,
    candidates_token_count: u32,
    #[allow(dead_code)]
    total_token_count: u32,
}

impl GeminiClient {
    pub fn new(api_key: String, model: Option<String>) -> Self {
        Self {
            api_key,
            http_client: Client::new(),
            model: model.unwrap_or_else(|| "gemini-1.5-flash-2.5-pro".to_string()),
        }
    }

    fn api_url(&self) -> String {
        format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent?key={}",
            self.model, self.api_key
        )
    }

    async fn send_raw_request(&self, payload: GeminiRequest) -> Result<GeminiResponse, AgentError> {
        let response = self
            .http_client
            .post(self.api_url())
            .json(&payload)
            .send()
            .await?;

        let status = response.status().as_u16();
        if !response.status().is_success() {
            let error_body = response.text().await?;
            return Err(AgentError::LLMHttpError {
                status,
                message: format!("Gemini API Error: {error_body}"),
            });
        }

        let response_data: GeminiResponse = response.json().await?;

        if let Some(feedback) = &response_data.prompt_feedback {
            if let Some(reason) = &feedback.block_reason {
                return Err(AgentError::LLMError(format!(
                    "Gemini API blocked prompt: {reason}"
                )));
            }
        }

        Ok(response_data)
    }

    fn extract_usage(&self, response: &GeminiResponse) -> (u32, u32, f64) {
        let (input_tokens, output_tokens) = if let Some(usage) = &response.usage_metadata {
            (usage.prompt_token_count, usage.candidates_token_count)
        } else {
            (0, 0)
        };
        let cost = self.calculate_cost(input_tokens, output_tokens);
        (input_tokens, output_tokens, cost)
    }

    /// Convert multi-turn LLM messages into Gemini's contents format.
    /// Extracts system_instruction separately, maps user/assistant roles.
    fn convert_messages(messages: &[LLMMessage]) -> (Option<String>, Vec<Content>) {
        let mut system = None;
        let mut contents = Vec::new();

        for msg in messages {
            match msg.role {
                MessageRole::System => {
                    system = Some(msg.content.clone());
                }
                MessageRole::User | MessageRole::ToolResult => {
                    contents.push(Content {
                        parts: vec![RequestPart {
                            text: msg.content.clone(),
                        }],
                    });
                }
                MessageRole::Assistant => {
                    contents.push(Content {
                        parts: vec![RequestPart {
                            text: msg.content.clone(),
                        }],
                    });
                }
            }
        }

        (system, contents)
    }
}

#[async_trait]
impl LLMClient for GeminiClient {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let messages = vec![LLMMessage::user(prompt)];
        self.generate_from_messages(&messages).await
    }

    async fn generate_from_messages(
        &self,
        messages: &[LLMMessage],
    ) -> Result<AIResponse, AgentError> {
        let (_system, contents) = Self::convert_messages(messages);
        let payload = GeminiRequest {
            contents,
            tools: None,
        };

        let response_data = self.send_raw_request(payload).await?;
        let (input_tokens, output_tokens, cost) = self.extract_usage(&response_data);

        let content = response_data
            .candidates
            .into_iter()
            .next()
            .and_then(|c| c.content.parts.into_iter().next())
            .and_then(|p| p.text)
            .ok_or_else(|| {
                AgentError::ResponseParseError("No content in Gemini response".to_string())
            })?;

        Ok(AIResponse {
            content,
            input_tokens,
            output_tokens,
            cost,
            model: self.model.clone(),
            provider: "Gemini".to_string(),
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
        let gemini_tools = vec![GeminiToolSet {
            function_declarations: tools
                .iter()
                .map(|t| GeminiFunction {
                    name: t.name.clone(),
                    description: t.description.clone(),
                    parameters: t.parameters.clone(),
                })
                .collect(),
        }];

        let (_system, contents) = Self::convert_messages(messages);
        let payload = GeminiRequest {
            contents,
            tools: Some(gemini_tools),
        };

        let response_data = self.send_raw_request(payload).await?;
        let (input_tokens, output_tokens, cost) = self.extract_usage(&response_data);

        let mut text_content = None;
        let mut tool_calls = Vec::new();

        if let Some(candidate) = response_data.candidates.into_iter().next() {
            for part in candidate.content.parts {
                if let Some(fc) = part.function_call {
                    tool_calls.push(ToolCall {
                        id: None,
                        name: fc.name,
                        arguments: fc.args,
                    });
                } else if let Some(text) = part.text {
                    text_content = Some(text);
                }
            }
        }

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
            provider: "Gemini".to_string(),
        })
    }

    fn get_model_info(&self) -> ModelInfo {
        ModelInfo {
            name: self.model.clone(),
            input_cost_per_token: 0.00000035,
            output_cost_per_token: 0.00000105,
        }
    }

    fn calculate_cost(&self, input_tokens: u32, output_tokens: u32) -> f64 {
        let info = self.get_model_info();
        (input_tokens as f64 * info.input_cost_per_token)
            + (output_tokens as f64 * info.output_cost_per_token)
    }
}
