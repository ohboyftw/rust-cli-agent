use crate::error::AgentError;

#[derive(Debug)]
pub(crate) enum AgentAction {
    ToolCall {
        thought: String,
        tool_name: String,
        parameters: serde_json::Value,
        tool_use_id: Option<String>,
    },
    ParallelToolCalls {
        thought: String,
        calls: Vec<(String, serde_json::Value, Option<String>)>, // (name, params, tool_use_id)
    },
    Finish {
        thought: String,
        summary: String,
    },
}

impl super::ReactAgent {
    pub(crate) fn parse_action(&self, response: &str) -> Result<AgentAction, AgentError> {
        let cleaned = clean_json_response(response);
        let value: serde_json::Value = serde_json::from_str(&cleaned).map_err(|e| {
            AgentError::ResponseParseError(format!(
                "Invalid JSON: {}. Response: {}",
                e,
                &response[..response.len().min(200)]
            ))
        })?;

        let thought = value
            .get("thought")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let action = value
            .get("action")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        if action == "finish" {
            let summary = value
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or("Task completed")
                .to_string();
            Ok(AgentAction::Finish { thought, summary })
        } else if action.is_empty() {
            Err(AgentError::ResponseParseError(
                "Missing 'action' field in response".into(),
            ))
        } else {
            let parameters = value
                .get("parameters")
                .cloned()
                .unwrap_or(serde_json::json!({}));
            Ok(AgentAction::ToolCall {
                thought,
                tool_name: action,
                parameters,
                tool_use_id: None,
            })
        }
    }
}

/// Clean LLM response to extract JSON. Handles markdown fences and surrounding text.
pub fn clean_json_response(response: &str) -> String {
    let trimmed = response.trim();

    // Strip markdown fences
    let stripped = if trimmed.starts_with("```") {
        let after_first_newline = trimmed.find('\n').map(|i| i + 1).unwrap_or(0);
        let before_last_fence = trimmed.rfind("```").unwrap_or(trimmed.len());
        if before_last_fence > after_first_newline {
            &trimmed[after_first_newline..before_last_fence]
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    // Find JSON object boundaries
    if let (Some(start), Some(end)) = (stripped.find('{'), stripped.rfind('}')) {
        if end >= start {
            return stripped[start..=end].to_string();
        }
    }

    stripped.to_string()
}
