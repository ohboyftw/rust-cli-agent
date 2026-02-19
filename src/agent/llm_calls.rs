use log::info;

use crate::{
    error::AgentError,
    llm::{Message, ToolDefinition},
};

impl super::ReactAgent {
    /// Call LLM with structured multi-turn messages (single attempt).
    pub(crate) async fn call_llm_with_messages(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<crate::llm::ToolUseResponse, AgentError> {
        if let Some(ref sender) = self.stream_sender {
            self.llm_client
                .generate_with_tools_stream_messages(messages, tools, sender.clone())
                .await
        } else {
            self.llm_client
                .generate_with_tools_messages(messages, tools)
                .await
        }
    }

    /// Call LLM with retry and exponential backoff for transient errors.
    pub(crate) async fn call_llm_with_retry(
        &self,
        messages: &[Message],
        tools: &[ToolDefinition],
    ) -> Result<crate::llm::ToolUseResponse, AgentError> {
        let (max_retries, initial_backoff_ms) = if let Some(ref hc) = self.hot_config {
            let hc = hc.read().await;
            (hc.max_retries, hc.initial_backoff_ms)
        } else {
            (self.config.max_retries, self.config.initial_backoff_ms)
        };

        let mut last_error = None;

        for attempt in 0..=max_retries {
            match self.call_llm_with_messages(messages, tools).await {
                Ok(response) => {
                    self.circuit_breaker.record_success();
                    return Ok(response);
                }
                Err(e) => {
                    self.circuit_breaker.record_failure();

                    if !e.is_retryable() || attempt == max_retries {
                        return Err(e);
                    }

                    let backoff_ms = initial_backoff_ms * 2u64.pow(attempt);
                    info!(
                        "Retryable error (attempt {}/{}), backing off {}ms: {}",
                        attempt + 1,
                        max_retries,
                        backoff_ms,
                        e
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| AgentError::LLMError("Retry exhausted".into())))
    }

    /// Call LLM JSON fallback with retry and exponential backoff.
    pub(crate) async fn call_llm_json_with_retry(
        &self,
        prompt: &str,
    ) -> Result<crate::llm::AIResponse, AgentError> {
        let (max_retries, initial_backoff_ms) = if let Some(ref hc) = self.hot_config {
            let hc = hc.read().await;
            (hc.max_retries, hc.initial_backoff_ms)
        } else {
            (self.config.max_retries, self.config.initial_backoff_ms)
        };

        let mut last_error = None;

        for attempt in 0..=max_retries {
            match self.llm_client.generate_json(prompt).await {
                Ok(response) => {
                    self.circuit_breaker.record_success();
                    return Ok(response);
                }
                Err(e) => {
                    self.circuit_breaker.record_failure();

                    if !e.is_retryable() || attempt == max_retries {
                        return Err(e);
                    }

                    let backoff_ms = initial_backoff_ms * 2u64.pow(attempt);
                    info!(
                        "Retryable JSON error (attempt {}/{}), backing off {}ms: {}",
                        attempt + 1,
                        max_retries,
                        backoff_ms,
                        e
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| AgentError::LLMError("Retry exhausted".into())))
    }
}
