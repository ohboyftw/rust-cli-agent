pub(crate) mod actions;
mod execute;
mod llm_calls;
mod prompt;

use log::info;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

use crate::{
    circuit_breaker::CircuitBreaker,
    config::{AppConfig, SharedHotConfig},
    context::ContextManager,
    cost_tracker::CostTracker,
    error::AgentError,
    event::{Event, EventKind, EventStream},
    llm::{LLMClient, StreamSender, ToolDefinition},
    safety::{ApprovalHandler, SafetyGuard},
    tools::ToolRegistry,
};

pub use actions::clean_json_response;
use actions::AgentAction;

pub struct ReactAgent {
    pub(crate) llm_client: Arc<dyn LLMClient>,
    pub(crate) tool_registry: ToolRegistry,
    pub(crate) safety_guard: SafetyGuard,
    pub(crate) context_manager: ContextManager,
    pub(crate) cost_tracker: Arc<CostTracker>,
    pub(crate) events: EventStream,
    pub(crate) config: Arc<AppConfig>,
    pub(crate) stream_sender: Option<StreamSender>,
    pub(crate) circuit_breaker: CircuitBreaker,
    pub(crate) approval_handler: Option<Arc<dyn ApprovalHandler>>,
    pub(crate) memory_content: Option<String>,
    pub(crate) hot_config: Option<SharedHotConfig>,
    pub(crate) agent_event_tx: Option<mpsc::Sender<AgentEvent>>,
}

/// Observable events emitted during agent execution.
/// Consumers (TUI, cppclaw, external tools) subscribe via an mpsc channel.
#[derive(Debug)]
pub enum AgentEvent {
    IterationStart {
        iteration: usize,
        max_iterations: usize,
    },
    Thinking {
        content: String,
    },
    ToolCallStart {
        tool_name: String,
        parameters: serde_json::Value,
    },
    ToolCallResult {
        tool_name: String,
        success: bool,
        output: String,
        duration_ms: u64,
    },
    ApprovalNeeded {
        tool_name: String,
        description: String,
        respond: oneshot::Sender<bool>,
    },
    LLMResponse {
        provider: String,
        input_tokens: u32,
        output_tokens: u32,
        cost: f64,
    },
    ContextCompaction {
        before_events: usize,
        after_events: usize,
    },
    VerificationAttempt {
        success: bool,
        output: String,
        attempt: usize,
    },
    CostUpdate {
        total_cost: f64,
    },
    Finished {
        success: bool,
        summary: String,
    },
    #[allow(dead_code)] // Part of public API for error reporting
    Error {
        message: String,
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
        let circuit_breaker = CircuitBreaker::new(
            config.circuit_breaker_max_failures,
            std::time::Duration::from_secs(config.circuit_breaker_timeout_secs),
        );
        Self {
            llm_client,
            tool_registry,
            safety_guard,
            context_manager: ContextManager::new(context_token_budget),
            cost_tracker,
            events: EventStream::new(),
            config,
            stream_sender: None,
            circuit_breaker,
            approval_handler: None,
            memory_content: None,
            hot_config: None,
            agent_event_tx: None,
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

    /// Attach an approval handler for interactive tool approval.
    pub fn with_approval_handler(mut self, handler: Arc<dyn ApprovalHandler>) -> Self {
        self.approval_handler = Some(handler);
        self
    }

    /// Attach session memory content to include in the system prompt.
    pub fn with_memory(mut self, content: String) -> Self {
        if !content.is_empty() {
            self.memory_content = Some(content);
        }
        self
    }

    pub fn with_hot_config(mut self, hot_config: SharedHotConfig) -> Self {
        self.hot_config = Some(hot_config);
        self
    }

    /// Attach an event channel for observable agent execution.
    pub fn with_event_sender(mut self, tx: mpsc::Sender<AgentEvent>) -> Self {
        self.agent_event_tx = Some(tx);
        self
    }

    /// Emit an event to the channel if one is attached. Non-blocking best-effort.
    pub(crate) async fn emit(&self, event: AgentEvent) {
        if let Some(ref tx) = self.agent_event_tx {
            let _ = tx.send(event).await;
        }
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
        info!("Starting ReAct loop for goal: {goal}");

        let use_native_tools = self.llm_client.supports_native_tools();
        let tool_defs = if use_native_tools {
            self.tool_definitions_with_finish()
        } else {
            Vec::new()
        };

        let mut verify_retries: usize = 0;

        let max_iterations = if let Some(ref hc) = self.hot_config {
            hc.read().await.max_iterations
        } else {
            self.config.max_iterations
        };

        for iteration in 0..max_iterations {
            let max_iter_display = if let Some(ref hc) = self.hot_config {
                hc.read().await.max_iterations
            } else {
                max_iterations
            };
            info!("Iteration {}/{}", iteration + 1, max_iter_display);
            self.emit(AgentEvent::IterationStart {
                iteration: iteration + 1,
                max_iterations: max_iter_display,
            })
            .await;

            // Circuit breaker check before LLM call
            self.circuit_breaker.check()?;

            // Build context as structured messages
            let system_prompt = self.build_system_prompt();
            let messages = self
                .context_manager
                .build_messages(&self.events, &system_prompt);

            // Call LLM — native tools (multi-turn) or JSON fallback, with retry
            let action = if use_native_tools {
                let response = match self.call_llm_with_retry(&messages, &tool_defs).await {
                    Ok(r) => r,
                    Err(e) => return Err(e),
                };
                self.cost_tracker.add_cost(response.cost);
                self.emit(AgentEvent::LLMResponse {
                    provider: response.provider.clone(),
                    input_tokens: response.input_tokens,
                    output_tokens: response.output_tokens,
                    cost: response.cost,
                })
                .await;
                self.emit(AgentEvent::CostUpdate {
                    total_cost: self.cost_tracker.get_total_cost(),
                })
                .await;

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
                // Check for parallel tool calls first
                if response.tool_calls.len() > 1 {
                    // Check if any call is "finish"
                    let finish_call = response.tool_calls.iter().find(|tc| tc.name == "finish");
                    if let Some(fc) = finish_call {
                        let summary = fc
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
                        let calls = response
                            .tool_calls
                            .into_iter()
                            .map(|tc| (tc.name, tc.arguments, tc.id))
                            .collect();
                        AgentAction::ParallelToolCalls {
                            thought: response.thinking.unwrap_or_default(),
                            calls,
                        }
                    }
                } else if let Some(tc) = response.tool_call {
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
                            tool_use_id: tc.id,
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
                // JSON fallback path — flatten messages to prompt, with retry
                let full_prompt = crate::llm::flatten_messages_to_prompt(&messages);
                let response = match self.call_llm_json_with_retry(&full_prompt).await {
                    Ok(r) => r,
                    Err(e) => return Err(e),
                };
                self.cost_tracker.add_cost(response.cost);
                self.emit(AgentEvent::LLMResponse {
                    provider: response.provider.clone(),
                    input_tokens: response.input_tokens,
                    output_tokens: response.output_tokens,
                    cost: response.cost,
                })
                .await;
                self.emit(AgentEvent::CostUpdate {
                    total_cost: self.cost_tracker.get_total_cost(),
                })
                .await;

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
                            .push(Event::error(format!("Failed to parse LLM response: {e}")));
                        continue;
                    }
                }
            };

            match action {
                AgentAction::Finish { thought, summary } => {
                    if let Some(result) = self
                        .handle_finish(thought, summary, &mut verify_retries)
                        .await
                    {
                        return result;
                    }
                    // None means verification failed, continue loop
                    continue;
                }
                AgentAction::ToolCall {
                    thought,
                    tool_name,
                    parameters,
                    tool_use_id,
                } => {
                    if self
                        .execute_single_tool_call(thought, tool_name, parameters, tool_use_id)
                        .await
                    {
                        continue;
                    }
                }
                AgentAction::ParallelToolCalls { thought, calls } => {
                    self.execute_parallel_tool_calls(thought, calls).await;
                }
            }
        }

        self.emit(AgentEvent::Finished {
            success: false,
            summary: format!("Max iterations ({max_iterations}) reached"),
        })
        .await;
        Err(AgentError::MaxIterationsReached(max_iterations))
    }
}

#[cfg(test)]
mod tests;
