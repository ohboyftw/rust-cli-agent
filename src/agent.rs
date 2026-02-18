use log::info;
use std::sync::Arc;

use crate::{
    config::AppConfig,
    context::ContextManager,
    cost_tracker::CostTracker,
    error::AgentError,
    event::{Event, EventKind, EventStream},
    llm::{LLMClient, StreamSender, ToolDefinition},
    safety::{Approval, SafetyGuard},
    tools::ToolRegistry,
};

pub struct ReactAgent {
    llm_client: Arc<dyn LLMClient>,
    tool_registry: ToolRegistry,
    safety_guard: SafetyGuard,
    context_manager: ContextManager,
    cost_tracker: Arc<CostTracker>,
    events: EventStream,
    config: Arc<AppConfig>,
    stream_sender: Option<StreamSender>,
}

#[derive(Debug)]
enum AgentAction {
    ToolCall {
        thought: String,
        tool_name: String,
        parameters: serde_json::Value,
    },
    Finish {
        thought: String,
        summary: String,
    },
}

impl ReactAgent {
    pub fn new(
        llm_client: Arc<dyn LLMClient>,
        tool_registry: ToolRegistry,
        safety_guard: SafetyGuard,
        config: Arc<AppConfig>,
        cost_tracker: Arc<CostTracker>,
    ) -> Self {
        let context_token_budget = config.context_token_budget;
        Self {
            llm_client,
            tool_registry,
            safety_guard,
            context_manager: ContextManager::new(context_token_budget),
            cost_tracker,
            events: EventStream::new(),
            config,
            stream_sender: None,
        }
    }

    /// Resume from an existing event stream
    pub fn with_events(mut self, events: EventStream) -> Self {
        self.events = events;
        self
    }

    /// Attach a streaming sender for token-by-token output.
    pub fn with_stream(mut self, sender: StreamSender) -> Self {
        self.stream_sender = Some(sender);
        self
    }

    pub fn events(&self) -> &EventStream {
        &self.events
    }

    /// Build tool definitions including the "finish" pseudo-tool.
    fn tool_definitions_with_finish(&self) -> Vec<ToolDefinition> {
        let mut defs = self.tool_registry.tool_definitions();
        defs.push(ToolDefinition {
            name: "finish".to_string(),
            description: "Call this when the task is complete. Provide a summary of what was accomplished.".to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "summary": { "type": "string", "description": "Description of what was accomplished" }
                },
                "required": ["summary"]
            }),
        });
        defs
    }

    pub async fn run(&mut self, goal: &str) -> Result<String, AgentError> {
        self.events.push(Event::new(EventKind::UserGoal {
            goal: goal.to_string(),
        }));
        info!("Starting ReAct loop for goal: {}", goal);

        let use_native_tools = self.llm_client.supports_native_tools();
        let tool_defs = if use_native_tools {
            self.tool_definitions_with_finish()
        } else {
            Vec::new()
        };

        for iteration in 0..self.config.max_iterations {
            info!("Iteration {}/{}", iteration + 1, self.config.max_iterations);

            // Build context
            let system_prompt = self.build_system_prompt();
            let context = self
                .context_manager
                .build_context(&self.events, &system_prompt);
            let full_prompt = format!("{}\n\n## Conversation History\n{}", system_prompt, context);

            // Call LLM — native tools or JSON fallback
            let action = if use_native_tools {
                let response = if let Some(ref sender) = self.stream_sender {
                    self.llm_client
                        .generate_with_tools_stream(&full_prompt, &tool_defs, sender.clone())
                        .await?
                } else {
                    self.llm_client
                        .generate_with_tools(&full_prompt, &tool_defs)
                        .await?
                };
                self.cost_tracker.add_cost(response.cost);

                let content_for_log = response
                    .text_content
                    .clone()
                    .or_else(|| {
                        response
                            .tool_call
                            .as_ref()
                            .map(|tc| format!("tool_use: {}", tc.name))
                    })
                    .unwrap_or_default();

                self.events.push(Event::new(EventKind::LLMResponse {
                    provider: response.provider.clone(),
                    content: content_for_log,
                    input_tokens: response.input_tokens,
                    output_tokens: response.output_tokens,
                    cost: response.cost,
                }));

                // Convert ToolUseResponse to AgentAction
                if let Some(tc) = response.tool_call {
                    if tc.name == "finish" {
                        let summary = tc
                            .arguments
                            .get("summary")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Task completed")
                            .to_string();
                        AgentAction::Finish {
                            thought: response.thinking.unwrap_or_default(),
                            summary,
                        }
                    } else {
                        AgentAction::ToolCall {
                            thought: response.thinking.unwrap_or_default(),
                            tool_name: tc.name,
                            parameters: tc.arguments,
                        }
                    }
                } else if let Some(text) = response.text_content {
                    // Text-only response — try parsing as JSON fallback
                    match self.parse_action(&text) {
                        Ok(action) => action,
                        Err(_) => AgentAction::Finish {
                            thought: response.thinking.unwrap_or_default(),
                            summary: text,
                        },
                    }
                } else {
                    self.events.push(Event::error("Empty LLM response"));
                    continue;
                }
            } else {
                // JSON fallback path (existing behavior)
                let response = self.llm_client.generate_json(&full_prompt).await?;
                self.cost_tracker.add_cost(response.cost);

                self.events.push(Event::new(EventKind::LLMResponse {
                    provider: response.provider.clone(),
                    content: response.content.clone(),
                    input_tokens: response.input_tokens,
                    output_tokens: response.output_tokens,
                    cost: response.cost,
                }));

                match self.parse_action(&response.content) {
                    Ok(action) => action,
                    Err(e) => {
                        self.events
                            .push(Event::error(format!("Failed to parse LLM response: {}", e)));
                        continue;
                    }
                }
            };

            match action {
                AgentAction::Finish { thought, summary } => {
                    self.events.push(Event::thought(&thought));
                    self.events.push(Event::goal_complete(&summary));
                    info!("Goal complete: {}", summary);
                    return Ok(summary);
                }
                AgentAction::ToolCall {
                    thought,
                    tool_name,
                    parameters,
                } => {
                    self.events.push(Event::thought(&thought));
                    self.events
                        .push(Event::tool_call(&tool_name, parameters.clone()));

                    // Safety check
                    match self.safety_guard.check_tool_call(&tool_name, &parameters) {
                        Ok(Approval::AutoApproved) => {}
                        Ok(Approval::NeedsUserApproval {
                            tool_name: name,
                            description,
                        }) => {
                            self.events.push(Event::error(format!(
                                "Tool '{}' requires user approval: {}",
                                name, description
                            )));
                            continue;
                        }
                        Err(e) => {
                            self.events.push(Event::error(e.to_string()));
                            continue;
                        }
                    }

                    // Execute with timeout
                    let timeout = std::time::Duration::from_secs(self.config.tool_timeout_secs);
                    let result = tokio::time::timeout(
                        timeout,
                        self.tool_registry.execute(&tool_name, parameters),
                    )
                    .await;

                    match result {
                        Ok(Ok(output)) => {
                            info!("Tool {} succeeded", tool_name);
                            self.events
                                .push(Event::tool_result(&tool_name, true, &output.content));
                        }
                        Ok(Err(e)) => {
                            info!("Tool {} failed: {}", tool_name, e);
                            self.events
                                .push(Event::tool_result(&tool_name, false, e.to_string()));
                        }
                        Err(_) => {
                            let msg = format!(
                                "Tool timed out after {} seconds",
                                self.config.tool_timeout_secs
                            );
                            info!("{}", msg);
                            self.events
                                .push(Event::tool_result(&tool_name, false, &msg));
                        }
                    }

                    // Compact if needed
                    if self.context_manager.needs_compaction() {
                        info!(
                            "Context compaction triggered (zone: {})",
                            self.context_manager.zone()
                        );
                        self.events = self.context_manager.compact_events(&self.events);
                    }
                }
            }
        }

        Err(AgentError::MaxIterationsReached(self.config.max_iterations))
    }

    fn build_system_prompt(&self) -> String {
        let project_instructions = self
            .config
            .project_instructions
            .as_deref()
            .map(|p| format!("\n\n## Project Instructions\n{}", p))
            .unwrap_or_default();

        if self.llm_client.supports_native_tools() {
            // Simplified prompt for native tool-use providers — tool descriptions
            // are sent via the API's tools array, not embedded in the prompt.
            format!(
                r#"You are a coding agent that solves programming tasks by reasoning step-by-step and using tools.

Think before acting. Use the simplest approach possible. If a tool fails, try an alternative.
When done, call the "finish" tool with a summary.
{project_instructions}"#
            )
        } else {
            let tool_descriptions = self.tool_registry.tool_descriptions();
            format!(
                r#"You are a coding agent that solves programming tasks by reasoning step-by-step and using tools.

## Available Tools
{tool_descriptions}

## Response Format
You MUST respond with a JSON object in one of these two formats:

To use a tool:
{{"thought": "your reasoning about what to do next", "action": "ToolName", "parameters": {{...}}}}

To finish the task:
{{"thought": "your reasoning about why the task is complete", "action": "finish", "summary": "description of what was accomplished"}}

Important:
- Always think before acting
- Use the simplest approach possible
- If a tool fails, try an alternative approach
- When the task is done, use the "finish" action
{project_instructions}"#
            )
        }
    }

    fn parse_action(&self, response: &str) -> Result<AgentAction, AgentError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ApprovalMode;
    use crate::llm::{AIResponse, ModelInfo};
    use async_trait::async_trait;
    use std::sync::Mutex;

    struct MockLLMClient {
        responses: Mutex<Vec<String>>,
    }

    impl MockLLMClient {
        fn new(responses: Vec<&str>) -> Self {
            Self {
                responses: Mutex::new(responses.into_iter().map(String::from).collect()),
            }
        }
    }

    #[async_trait]
    impl LLMClient for MockLLMClient {
        async fn generate(&self, _prompt: &str) -> Result<AIResponse, AgentError> {
            let mut responses = self.responses.lock().unwrap();
            let content = if responses.is_empty() {
                r#"{"thought": "done", "action": "finish", "summary": "fallback finish"}"#
                    .to_string()
            } else {
                responses.remove(0)
            };
            Ok(AIResponse {
                content,
                input_tokens: 100,
                output_tokens: 50,
                cost: 0.001,
                model: "mock".to_string(),
                provider: "Mock".to_string(),
            })
        }

        async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
            self.generate(prompt).await
        }

        fn get_model_info(&self) -> ModelInfo {
            ModelInfo {
                name: "mock".to_string(),
                input_cost_per_token: 0.0,
                output_cost_per_token: 0.0,
            }
        }

        fn calculate_cost(&self, _input: u32, _output: u32) -> f64 {
            0.0
        }
    }

    fn make_test_agent(responses: Vec<&str>) -> ReactAgent {
        let config = Arc::new(AppConfig::test_config());
        let cost_tracker = Arc::new(CostTracker::new());
        let llm = Arc::new(MockLLMClient::new(responses));
        let registry = ToolRegistry::new(); // Empty registry for most tests
        let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

        ReactAgent::new(llm, registry, safety, config, cost_tracker)
    }

    fn make_agent_with_tools(responses: Vec<&str>) -> ReactAgent {
        make_agent_with_tools_in(responses, std::env::temp_dir())
    }

    fn make_agent_with_tools_in(
        responses: Vec<&str>,
        workspace: impl Into<std::path::PathBuf>,
    ) -> ReactAgent {
        let config = Arc::new(AppConfig::test_config());
        let cost_tracker = Arc::new(CostTracker::new());
        let llm = Arc::new(MockLLMClient::new(responses));
        let registry = crate::tools::create_default_registry(&config);
        let safety = SafetyGuard::new(ApprovalMode::FullAuto, workspace.into());

        ReactAgent::new(llm, registry, safety, config, cost_tracker)
    }

    #[tokio::test]
    async fn test_react_agent_finish_immediately() {
        let mut agent = make_test_agent(vec![
            r#"{"thought": "Nothing to do", "action": "finish", "summary": "Task completed"}"#,
        ]);
        let result = agent.run("say hello").await;
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), "Task completed");

        // Should have: UserGoal + LLMResponse + Thought + GoalComplete
        assert!(agent.events().len() >= 3);
    }

    #[tokio::test]
    async fn test_react_agent_single_tool_and_finish() {
        let dir = tempfile::TempDir::new().unwrap();
        let file_path = dir.path().join("test.txt");
        std::fs::write(&file_path, b"hello from file").unwrap();
        let path = file_path.to_str().unwrap();

        let mut agent = make_agent_with_tools_in(
            vec![
                &format!(
                    r#"{{"thought": "Read the file", "action": "ReadFile", "parameters": {{"path": "{}"}}}}"#,
                    path.replace('\\', "\\\\")
                ),
                r#"{"thought": "Done reading", "action": "finish", "summary": "Read the file successfully"}"#,
            ],
            dir.path(),
        );

        let result = agent.run("read the file").await;
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), "Read the file successfully");

        // Verify tool was called
        let tool_results = agent.events().filter_tool_results();
        assert_eq!(tool_results.len(), 1);
    }

    #[tokio::test]
    async fn test_react_agent_max_iterations() {
        // Agent that never finishes
        let responses: Vec<&str> = (0..15).map(|_| {
            r#"{"thought": "keep going", "action": "ListFiles", "parameters": {"path": "."}}"#
        }).collect();

        let mut agent = make_agent_with_tools(responses);
        let result = agent.run("infinite task").await;

        assert!(result.is_err());
        match result.unwrap_err() {
            AgentError::MaxIterationsReached(n) => assert_eq!(n, 10), // test_config has 10
            e => panic!("Expected MaxIterationsReached, got {:?}", e),
        }
    }

    #[tokio::test]
    async fn test_react_agent_tool_error_continues() {
        let dir = tempfile::TempDir::new().unwrap();
        let nonexistent = dir.path().join("nonexistent_agent_test_file.txt");
        let nonexistent_str = nonexistent.to_str().unwrap();

        let mut agent = make_agent_with_tools_in(
            vec![
                &format!(
                    r#"{{"thought": "Read nonexistent", "action": "ReadFile", "parameters": {{"path": "{}"}}}}"#,
                    nonexistent_str.replace('\\', "\\\\")
                ),
                r#"{"thought": "That failed, finish", "action": "finish", "summary": "Handled error gracefully"}"#,
            ],
            dir.path(),
        );

        let result = agent.run("handle errors").await;
        assert!(result.is_ok());

        // Should have an error in the tool results
        let tool_results = agent.events().filter_tool_results();
        assert_eq!(tool_results.len(), 1);
        match &tool_results[0].kind {
            EventKind::ToolResult { success, .. } => assert!(!success),
            _ => panic!("Expected ToolResult"),
        }
    }

    #[tokio::test]
    async fn test_react_agent_json_parsing_lenient() {
        let mut agent = make_test_agent(vec![
            "```json\n{\"thought\": \"in fences\", \"action\": \"finish\", \"summary\": \"parsed fences\"}\n```",
        ]);

        let result = agent.run("parse fences").await;
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), "parsed fences");
    }

    #[tokio::test]
    async fn test_react_agent_safety_blocks_unsafe_path() {
        let dir = tempfile::TempDir::new().unwrap();
        let config = Arc::new(AppConfig::test_config());
        let cost_tracker = Arc::new(CostTracker::new());
        let llm = Arc::new(MockLLMClient::new(vec![
            r#"{"thought": "Read shadow", "action": "ReadFile", "parameters": {"path": "/etc/shadow"}}"#,
            r#"{"thought": "Blocked, finish", "action": "finish", "summary": "Safety works"}"#,
        ]));
        let registry = crate::tools::create_default_registry(&config);
        let safety = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());

        let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker);
        let result = agent.run("test safety").await;
        assert!(result.is_ok());

        // Should have a safety error in events
        let errors = agent.events().filter_errors();
        assert!(!errors.is_empty());
    }

    #[tokio::test]
    async fn test_react_agent_cost_tracking() {
        let cost_tracker = Arc::new(CostTracker::new());
        let config = Arc::new(AppConfig::test_config());
        let llm = Arc::new(MockLLMClient::new(vec![
            r#"{"thought": "done", "action": "finish", "summary": "quick task"}"#,
        ]));
        let registry = ToolRegistry::new();
        let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

        let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker.clone());
        agent.run("track costs").await.unwrap();

        assert!(cost_tracker.get_total_cost() > 0.0);
    }

    #[test]
    fn test_clean_json_response_plain() {
        let input = r#"{"thought": "test", "action": "finish", "summary": "done"}"#;
        assert_eq!(clean_json_response(input), input);
    }

    #[test]
    fn test_clean_json_response_with_fences() {
        let input = "```json\n{\"thought\": \"test\", \"action\": \"finish\"}\n```";
        let cleaned = clean_json_response(input);
        assert!(cleaned.starts_with('{'));
        assert!(cleaned.ends_with('}'));
    }

    #[test]
    fn test_clean_json_response_with_surrounding_text() {
        let input = "Here is my response:\n{\"thought\": \"test\", \"action\": \"finish\"}\nDone!";
        let cleaned = clean_json_response(input);
        assert!(cleaned.starts_with('{'));
        assert!(cleaned.ends_with('}'));
    }
}
