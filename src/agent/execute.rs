use log::info;

use crate::{
    error::AgentError,
    event::Event,
    safety::{Approval, ApprovalDecision},
};

use super::AgentEvent;

/// Output from running a verification command.
pub(crate) struct VerifyOutput {
    pub status: bool,
    pub output: String,
}

/// Run a shell verification command and return its output.
pub(crate) async fn run_verify_command(command: &str) -> VerifyOutput {
    let result = if cfg!(target_os = "windows") {
        tokio::process::Command::new("cmd")
            .args(["/C", command])
            .output()
            .await
    } else {
        tokio::process::Command::new("sh")
            .args(["-c", command])
            .output()
            .await
    };

    match result {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            let combined = if stderr.is_empty() {
                stdout
            } else {
                format!("{stdout}\n{stderr}")
            };
            VerifyOutput {
                status: output.status.success(),
                output: combined,
            }
        }
        Err(e) => VerifyOutput {
            status: false,
            output: format!("Failed to execute verify command: {e}"),
        },
    }
}

impl super::ReactAgent {
    /// Execute a single tool call with safety check, timeout, and event emission.
    ///
    /// Returns `true` if the caller should `continue` the main loop (i.e. the tool was
    /// denied / blocked / errored in a way that skips the rest of the iteration).
    pub(crate) async fn execute_single_tool_call(
        &mut self,
        thought: String,
        tool_name: String,
        parameters: serde_json::Value,
        tool_use_id: Option<String>,
    ) -> bool {
        self.events.push(Event::thought(&thought));
        self.emit(AgentEvent::Thinking {
            content: thought.clone(),
        })
        .await;
        let call_id = tool_use_id.unwrap_or_else(|| format!("call_{}", uuid::Uuid::new_v4()));
        self.events.push(Event::tool_call_with_id(
            &tool_name,
            parameters.clone(),
            call_id.clone(),
        ));

        // Safety check
        match self.safety_guard.check_tool_call(&tool_name, &parameters) {
            Ok(Approval::AutoApproved) => {}
            Ok(Approval::NeedsUserApproval {
                tool_name: name,
                description,
            }) => {
                if let Some(ref handler) = self.approval_handler {
                    match handler.request_approval(&name, &description).await {
                        ApprovalDecision::Allow | ApprovalDecision::AlwaysAllow => {
                            // Proceed with tool execution
                        }
                        ApprovalDecision::Deny => {
                            self.events
                                .push(Event::error(format!("Tool '{name}' denied by user")));
                            return true; // continue
                        }
                        ApprovalDecision::Timeout => {
                            self.events.push(Event::error(format!(
                                "Approval timed out for tool '{name}'"
                            )));
                            return true; // continue
                        }
                    }
                } else {
                    self.events.push(Event::error(format!(
                        "Tool '{name}' requires user approval: {description}"
                    )));
                    return true; // continue
                }
            }
            Err(e) => {
                self.events.push(Event::error(e.to_string()));
                return true; // continue
            }
        }

        // Execute with timeout
        self.emit(AgentEvent::ToolCallStart {
            tool_name: tool_name.clone(),
            parameters: parameters.clone(),
        })
        .await;
        let start_time = std::time::Instant::now();
        let timeout = std::time::Duration::from_secs(self.config.tool_timeout_secs);
        let result =
            tokio::time::timeout(timeout, self.tool_registry.execute(&tool_name, parameters)).await;
        let duration_ms = start_time.elapsed().as_millis() as u64;

        match result {
            Ok(Ok(output)) => {
                info!("Tool {tool_name} succeeded");
                self.events.push(Event::tool_result_with_id(
                    &tool_name,
                    true,
                    &output.content,
                    call_id.clone(),
                ));
                self.emit(AgentEvent::ToolCallResult {
                    tool_name: tool_name.clone(),
                    success: true,
                    output: output.content.chars().take(500).collect(),
                    duration_ms,
                })
                .await;
            }
            Ok(Err(e)) => {
                let err_msg = e.to_string();
                info!("Tool {tool_name} failed: {err_msg}");
                self.events.push(Event::tool_result_with_id(
                    &tool_name,
                    false,
                    &err_msg,
                    call_id.clone(),
                ));
                self.emit(AgentEvent::ToolCallResult {
                    tool_name: tool_name.clone(),
                    success: false,
                    output: err_msg,
                    duration_ms,
                })
                .await;
            }
            Err(_) => {
                let msg = format!(
                    "Tool timed out after {} seconds",
                    self.config.tool_timeout_secs
                );
                info!("{msg}");
                self.events.push(Event::tool_result_with_id(
                    &tool_name,
                    false,
                    &msg,
                    call_id.clone(),
                ));
                self.emit(AgentEvent::ToolCallResult {
                    tool_name: tool_name.clone(),
                    success: false,
                    output: msg,
                    duration_ms,
                })
                .await;
            }
        }

        // Compact if needed
        self.maybe_compact().await;

        false // do not continue
    }

    /// Execute multiple tool calls in parallel with safety checks and event emission.
    pub(crate) async fn execute_parallel_tool_calls(
        &mut self,
        thought: String,
        calls: Vec<(String, serde_json::Value, Option<String>)>,
    ) {
        self.events.push(Event::thought(&thought));
        self.emit(AgentEvent::Thinking {
            content: thought.clone(),
        })
        .await;

        // Safety-check each call and collect approved ones
        let mut approved_calls = Vec::new();
        for (tool_name, parameters, tool_use_id) in &calls {
            if let Some(ref id) = tool_use_id {
                self.events.push(Event::tool_call_with_id(
                    tool_name,
                    parameters.clone(),
                    id.clone(),
                ));
            } else {
                let gen_id = format!("call_{}", uuid::Uuid::new_v4());
                self.events.push(Event::tool_call_with_id(
                    tool_name,
                    parameters.clone(),
                    gen_id,
                ));
            }

            match self.safety_guard.check_tool_call(tool_name, parameters) {
                Ok(Approval::AutoApproved) => {
                    approved_calls.push((
                        tool_name.clone(),
                        parameters.clone(),
                        tool_use_id.clone(),
                    ));
                }
                Ok(Approval::NeedsUserApproval {
                    tool_name: name,
                    description,
                }) => {
                    if let Some(ref handler) = self.approval_handler {
                        match handler.request_approval(&name, &description).await {
                            ApprovalDecision::Allow | ApprovalDecision::AlwaysAllow => {
                                approved_calls.push((
                                    tool_name.clone(),
                                    parameters.clone(),
                                    tool_use_id.clone(),
                                ));
                            }
                            ApprovalDecision::Deny => {
                                self.events
                                    .push(Event::error(format!("Tool '{name}' denied by user")));
                            }
                            ApprovalDecision::Timeout => {
                                self.events.push(Event::error(format!(
                                    "Approval timed out for tool '{name}'"
                                )));
                            }
                        }
                    } else {
                        self.events.push(Event::error(format!(
                            "Tool '{name}' requires user approval: {description}"
                        )));
                    }
                }
                Err(e) => {
                    self.events.push(Event::error(e.to_string()));
                }
            }
        }

        // Execute approved calls in parallel
        for (name, params, _) in &approved_calls {
            self.emit(AgentEvent::ToolCallStart {
                tool_name: name.clone(),
                parameters: params.clone(),
            })
            .await;
        }
        let start_time = std::time::Instant::now();
        let timeout = std::time::Duration::from_secs(self.config.tool_timeout_secs);
        let registry = &self.tool_registry;
        let futures: Vec<_> = approved_calls
            .iter()
            .map(|(name, params, id)| {
                let name = name.clone();
                let params = params.clone();
                let id = id.clone();
                async move {
                    let result =
                        tokio::time::timeout(timeout, registry.execute(&name, params)).await;
                    (name, id, result)
                }
            })
            .collect();

        let results = futures::future::join_all(futures).await;
        let duration_ms = start_time.elapsed().as_millis() as u64;

        for (tool_name, tool_id, result) in results {
            let id = tool_id.unwrap_or_else(|| tool_name.clone());
            match result {
                Ok(Ok(output)) => {
                    info!("Tool {tool_name} succeeded (parallel)");
                    self.events.push(Event::tool_result_with_id(
                        &tool_name,
                        true,
                        &output.content,
                        id,
                    ));
                    self.emit(AgentEvent::ToolCallResult {
                        tool_name: tool_name.clone(),
                        success: true,
                        output: output.content.chars().take(500).collect(),
                        duration_ms,
                    })
                    .await;
                }
                Ok(Err(e)) => {
                    let err_msg = e.to_string();
                    info!("Tool {tool_name} failed (parallel): {err_msg}");
                    self.events
                        .push(Event::tool_result_with_id(&tool_name, false, &err_msg, id));
                    self.emit(AgentEvent::ToolCallResult {
                        tool_name: tool_name.clone(),
                        success: false,
                        output: err_msg,
                        duration_ms,
                    })
                    .await;
                }
                Err(_) => {
                    let msg = format!(
                        "Tool timed out after {} seconds",
                        self.config.tool_timeout_secs
                    );
                    info!("{msg}");
                    self.events
                        .push(Event::tool_result_with_id(&tool_name, false, &msg, id));
                    self.emit(AgentEvent::ToolCallResult {
                        tool_name: tool_name.clone(),
                        success: false,
                        output: msg,
                        duration_ms,
                    })
                    .await;
                }
            }
        }

        // Compact if needed
        self.maybe_compact().await;
    }

    /// Check if context compaction is needed and perform it.
    pub(crate) async fn maybe_compact(&mut self) {
        if self.context_manager.needs_compaction() {
            let before = self.events.len();
            info!(
                "Context compaction triggered (zone: {})",
                self.context_manager.zone()
            );
            self.events = self.context_manager.compact_events(&self.events);
            self.emit(AgentEvent::ContextCompaction {
                before_events: before,
                after_events: self.events.len(),
            })
            .await;
        }
    }

    /// Handle the Finish action, including verification loop.
    /// Returns `Some(result)` if we should return from `run()`, or `None` if the loop should continue.
    pub(crate) async fn handle_finish(
        &mut self,
        thought: String,
        summary: String,
        verify_retries: &mut usize,
    ) -> Option<Result<String, AgentError>> {
        self.events.push(Event::thought(&thought));
        self.emit(AgentEvent::Thinking {
            content: thought.clone(),
        })
        .await;

        // Verification loop
        if let Some(ref verify_cmd) = self.config.verify_command {
            if *verify_retries < self.config.max_verify_retries {
                *verify_retries += 1;
                info!(
                    "Running verification command (attempt {}/{}): {}",
                    verify_retries, self.config.max_verify_retries, verify_cmd
                );

                let cmd_output = run_verify_command(verify_cmd).await;
                let success = cmd_output.status;
                let output_text = cmd_output.output;

                self.events
                    .push(Event::new(crate::event::EventKind::VerificationAttempt {
                        command: verify_cmd.clone(),
                        success,
                        output: output_text.clone(),
                        attempt: *verify_retries,
                    }));
                self.emit(AgentEvent::VerificationAttempt {
                    success,
                    output: output_text.clone(),
                    attempt: *verify_retries,
                })
                .await;

                if success {
                    self.events.push(Event::goal_complete(&summary));
                    self.emit(AgentEvent::Finished {
                        success: true,
                        summary: summary.clone(),
                    })
                    .await;
                    info!("Verification passed. Goal complete: {summary}");
                    Some(Ok(summary))
                } else {
                    self.events.push(Event::error(format!(
                        "Verification failed (attempt {verify_retries}): {output_text}"
                    )));
                    info!("Verification failed, continuing ReAct loop");
                    None // continue loop
                }
            } else {
                info!(
                    "Max verify retries ({}) exhausted, finishing with warning",
                    self.config.max_verify_retries
                );
                let warning = format!(
                    "{} (warning: verification command failed after {} retries)",
                    summary, self.config.max_verify_retries
                );
                self.events.push(Event::goal_complete(&warning));
                self.emit(AgentEvent::Finished {
                    success: true,
                    summary: warning.clone(),
                })
                .await;
                Some(Ok(warning))
            }
        } else {
            self.events.push(Event::goal_complete(&summary));
            self.emit(AgentEvent::Finished {
                success: true,
                summary: summary.clone(),
            })
            .await;
            info!("Goal complete: {summary}");
            Some(Ok(summary))
        }
    }
}
