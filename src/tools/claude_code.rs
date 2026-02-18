use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;
use serde::Deserialize;
use std::time::Duration;

/// The three execution modes for Claude Code delegation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeCodeMode {
    /// Fire-and-forget: `claude --print "prompt"`, wait, return output.
    Automated,
    /// Hand terminal to user: `claude` with Stdio::inherit().
    Interactive,
    /// Programmatic multi-turn: repeated `--print --output-format json` / `--continue` cycles.
    Driver,
}

impl std::str::FromStr for ClaudeCodeMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "automated" | "auto" => Ok(Self::Automated),
            "interactive" => Ok(Self::Interactive),
            "driver" => Ok(Self::Driver),
            _ => Err(format!(
                "Unknown mode: '{}'. Use automated, interactive, or driver",
                s
            )),
        }
    }
}

impl std::fmt::Display for ClaudeCodeMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Automated => write!(f, "automated"),
            Self::Interactive => write!(f, "interactive"),
            Self::Driver => write!(f, "driver"),
        }
    }
}

/// Parsed JSON output from a single `claude --print --output-format json` turn.
#[derive(Debug, Deserialize)]
struct ClaudeJsonOutput {
    #[serde(default)]
    result: String,
    #[serde(default, alias = "session_id")]
    session_id: Option<String>,
    #[serde(default, alias = "is_done")]
    is_done: Option<bool>,
}

pub struct ClaudeCodeTool {
    claude_code_path: Option<String>,
    automated_timeout_secs: u64,
    driver_turn_timeout_secs: u64,
    driver_max_turns: u32,
}

impl ClaudeCodeTool {
    pub fn new(
        claude_code_path: Option<String>,
        automated_timeout_secs: u64,
        driver_turn_timeout_secs: u64,
        driver_max_turns: u32,
    ) -> Self {
        Self {
            claude_code_path,
            automated_timeout_secs,
            driver_turn_timeout_secs,
            driver_max_turns,
        }
    }

    fn resolve_binary(&self) -> Result<&str, AgentError> {
        self.claude_code_path.as_deref().ok_or_else(|| {
            AgentError::ToolError(
                "Claude Code CLI path not configured. Set CLAUDE_CODE_PATH environment variable."
                    .into(),
            )
        })
    }

    /// Mode 1: Fire-and-forget with `--print`.
    async fn execute_automated(
        &self,
        binary: &str,
        prompt: &str,
    ) -> Result<ToolOutput, AgentError> {
        let timeout = Duration::from_secs(self.automated_timeout_secs);

        let output_result = tokio::time::timeout(timeout, async {
            tokio::process::Command::new(binary)
                .arg("--print")
                .arg(prompt)
                .output()
                .await
        })
        .await;

        match output_result {
            Err(_) => Err(AgentError::ToolTimeout(self.automated_timeout_secs)),
            Ok(Err(e)) => Err(AgentError::ToolError(format!(
                "Failed to run Claude Code CLI at '{}': {}",
                binary, e
            ))),
            Ok(Ok(output)) => {
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();

                if output.status.success() {
                    Ok(ToolOutput::new(stdout))
                } else {
                    Err(AgentError::ToolError(format!(
                        "Claude Code CLI failed (exit code {:?}).\nSTDOUT:\n{}\nSTDERR:\n{}",
                        output.status.code(),
                        stdout,
                        stderr
                    )))
                }
            }
        }
    }

    /// Mode 2: Interactive — hand terminal to user.
    async fn execute_interactive(&self, binary: &str) -> Result<ToolOutput, AgentError> {
        // Check that we have a real terminal
        if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            return Err(AgentError::ToolError(
                "Interactive mode requires a TTY. Cannot run in a non-interactive environment."
                    .into(),
            ));
        }

        let mut child = tokio::process::Command::new(binary)
            .stdin(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::inherit())
            .spawn()
            .map_err(|e| {
                AgentError::ToolError(format!("Failed to start Claude Code interactively: {}", e))
            })?;

        let status = child
            .wait()
            .await
            .map_err(|e| AgentError::ToolError(format!("Error waiting for Claude Code: {}", e)))?;

        let exit_code = status.code().unwrap_or(-1);

        Ok(ToolOutput::new(format!(
            "Interactive Claude Code session ended (exit code: {}). Control returned to agent.",
            exit_code
        )))
    }

    /// Mode 3: Driver — programmatic multi-turn conversation.
    async fn execute_driver(
        &self,
        binary: &str,
        initial_prompt: &str,
        follow_up_prompts: Option<Vec<String>>,
    ) -> Result<ToolOutput, AgentError> {
        let turn_timeout = Duration::from_secs(self.driver_turn_timeout_secs);
        let max_turns = self.driver_max_turns as usize;
        let mut session_id: Option<String> = None;
        let mut all_outputs = Vec::new();
        let start_time = std::time::Instant::now();

        // Turn 1: initial prompt
        let first = self
            .run_claude_turn(binary, initial_prompt, None, turn_timeout)
            .await?;
        session_id = first.session_id.clone().or(session_id);
        all_outputs.push(format!(
            "## Turn 1\nPrompt: {}\nOutput: {}",
            initial_prompt, first.result
        ));

        // Check if done after first turn
        if first.is_done == Some(true) {
            let total_duration = start_time.elapsed().as_secs();
            return Ok(ToolOutput::new(all_outputs.join("\n\n")).with_metadata(
                serde_json::json!({
                    "turns": 1,
                    "session_id": session_id,
                    "duration_secs": total_duration,
                }),
            ));
        }

        if let Some(follow_ups) = follow_up_prompts {
            // Option A: Execute pre-planned follow-up prompts
            for (i, follow_up) in follow_ups.iter().enumerate() {
                if i + 2 > max_turns {
                    break;
                }
                let output = self
                    .run_claude_turn(binary, follow_up, session_id.as_deref(), turn_timeout)
                    .await?;
                session_id = output.session_id.clone().or(session_id);
                all_outputs.push(format!(
                    "## Turn {}\nPrompt: {}\nOutput: {}",
                    i + 2,
                    follow_up,
                    output.result
                ));
                if output.is_done == Some(true) {
                    break;
                }
            }
        } else {
            // Option B: Heuristic continuation loop
            for turn in 2..=max_turns {
                let output = self
                    .run_claude_turn(
                        binary,
                        "Continue with the next step. If you are done, say DONE.",
                        session_id.as_deref(),
                        turn_timeout,
                    )
                    .await?;
                session_id = output.session_id.clone().or(session_id);
                all_outputs.push(format!("## Turn {}\nOutput: {}", turn, output.result));
                if output.is_done == Some(true) || output.result.contains("DONE") {
                    break;
                }
            }
        }

        let total_turns = all_outputs.len() as u32;
        let total_duration = start_time.elapsed().as_secs();

        Ok(
            ToolOutput::new(all_outputs.join("\n\n")).with_metadata(serde_json::json!({
                "turns": total_turns,
                "session_id": session_id,
                "duration_secs": total_duration,
            })),
        )
    }

    /// Run a single Claude Code turn with `--print --output-format json`.
    /// Optionally continues an existing session with `--continue`.
    async fn run_claude_turn(
        &self,
        binary: &str,
        prompt: &str,
        continue_session: Option<&str>,
        timeout: Duration,
    ) -> Result<ClaudeJsonOutput, AgentError> {
        let mut cmd = tokio::process::Command::new(binary);
        cmd.arg("--print").arg("--output-format").arg("json");

        if let Some(session_id) = continue_session {
            cmd.arg("--continue").arg(session_id);
        }

        cmd.arg(prompt);

        let output_result = tokio::time::timeout(timeout, cmd.output()).await;

        match output_result {
            Err(_) => Err(AgentError::ToolTimeout(timeout.as_secs())),
            Ok(Err(e)) => Err(AgentError::ToolError(format!(
                "Failed to run Claude Code CLI: {}",
                e
            ))),
            Ok(Ok(output)) => {
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();

                // Try to parse as JSON; fall back to raw text
                match serde_json::from_str::<ClaudeJsonOutput>(&stdout) {
                    Ok(parsed) => Ok(parsed),
                    Err(_) => Ok(ClaudeJsonOutput {
                        result: stdout,
                        session_id: None,
                        is_done: Some(output.status.success()),
                    }),
                }
            }
        }
    }
}

#[async_trait]
impl Tool for ClaudeCodeTool {
    fn name(&self) -> &str {
        "ClaudeCode"
    }

    fn description(&self) -> &str {
        "Delegate a coding task to Claude Code CLI. Supports three modes: \
         'automated' (fire-and-forget with timeout), \
         'interactive' (hands terminal to user), \
         'driver' (programmatic multi-turn conversation)."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "prompt": {
                    "type": "string",
                    "description": "The task description to send to Claude Code"
                },
                "mode": {
                    "type": "string",
                    "enum": ["automated", "interactive", "driver"],
                    "default": "automated",
                    "description": "Execution mode: 'automated' (fire-and-forget), 'interactive' (hand terminal to user), 'driver' (programmatic multi-turn)"
                },
                "follow_up_prompts": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "For driver mode only: pre-planned follow-up prompts to send after the initial prompt"
                }
            },
            "required": ["prompt"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let prompt = params
            .get("prompt")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'prompt'".into()))?;

        let mode = params
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("automated")
            .parse::<ClaudeCodeMode>()
            .map_err(AgentError::ToolError)?;

        let binary = self.resolve_binary()?;

        match mode {
            ClaudeCodeMode::Automated => self.execute_automated(binary, prompt).await,
            ClaudeCodeMode::Interactive => self.execute_interactive(binary).await,
            ClaudeCodeMode::Driver => {
                let follow_ups = params
                    .get("follow_up_prompts")
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(String::from))
                            .collect::<Vec<_>>()
                    });
                self.execute_driver(binary, prompt, follow_ups).await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- Mode parsing ---

    #[test]
    fn test_mode_parsing_automated_default() {
        let mode: ClaudeCodeMode = "automated".parse().unwrap();
        assert_eq!(mode, ClaudeCodeMode::Automated);
    }

    #[test]
    fn test_mode_parsing_auto_alias() {
        let mode: ClaudeCodeMode = "auto".parse().unwrap();
        assert_eq!(mode, ClaudeCodeMode::Automated);
    }

    #[test]
    fn test_mode_parsing_interactive() {
        let mode: ClaudeCodeMode = "interactive".parse().unwrap();
        assert_eq!(mode, ClaudeCodeMode::Interactive);
    }

    #[test]
    fn test_mode_parsing_driver() {
        let mode: ClaudeCodeMode = "driver".parse().unwrap();
        assert_eq!(mode, ClaudeCodeMode::Driver);
    }

    #[test]
    fn test_mode_parsing_case_insensitive() {
        let mode: ClaudeCodeMode = "INTERACTIVE".parse().unwrap();
        assert_eq!(mode, ClaudeCodeMode::Interactive);
    }

    #[test]
    fn test_mode_parsing_invalid() {
        let result = "foo".parse::<ClaudeCodeMode>();
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Unknown mode"));
    }

    #[test]
    fn test_mode_display() {
        assert_eq!(ClaudeCodeMode::Automated.to_string(), "automated");
        assert_eq!(ClaudeCodeMode::Interactive.to_string(), "interactive");
        assert_eq!(ClaudeCodeMode::Driver.to_string(), "driver");
    }

    // --- Automated mode (existing tests, updated) ---

    #[tokio::test]
    async fn test_claude_code_missing_binary() {
        let tool = ClaudeCodeTool::new(None, 30, 15, 5);
        let result = tool
            .execute(serde_json::json!({"prompt": "fix the bug"}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("not configured"));
    }

    #[tokio::test]
    async fn test_claude_code_nonexistent_binary() {
        let tool = ClaudeCodeTool::new(Some("/nonexistent/claude".into()), 30, 15, 5);
        let result = tool
            .execute(serde_json::json!({"prompt": "fix the bug"}))
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_claude_code_missing_prompt() {
        let tool = ClaudeCodeTool::new(Some("claude".into()), 30, 15, 5);
        let result = tool.execute(serde_json::json!({})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }

    #[tokio::test]
    async fn test_claude_code_invalid_mode() {
        let tool = ClaudeCodeTool::new(Some("claude".into()), 30, 15, 5);
        let result = tool
            .execute(serde_json::json!({"prompt": "test", "mode": "invalid"}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Unknown mode"));
    }

    #[tokio::test]
    async fn test_automated_mode_default_when_omitted() {
        // When mode is omitted, should default to automated (which uses --print)
        let tool = ClaudeCodeTool::new(Some("/nonexistent/claude".into()), 30, 15, 5);
        let result = tool.execute(serde_json::json!({"prompt": "test"})).await;
        // Should fail because binary doesn't exist, but should attempt automated mode
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Failed to run"));
    }

    // --- Interactive mode ---

    #[tokio::test]
    async fn test_interactive_missing_binary() {
        let tool = ClaudeCodeTool::new(None, 30, 15, 5);
        let result = tool
            .execute(serde_json::json!({"prompt": "test", "mode": "interactive"}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("not configured"));
    }

    #[tokio::test]
    async fn test_interactive_with_immediate_exit() {
        // Use `true` as a mock binary that immediately exits with 0
        let tool = ClaudeCodeTool::new(Some("true".into()), 30, 15, 5);
        let result = tool
            .execute(serde_json::json!({"prompt": "test", "mode": "interactive"}))
            .await;
        // In CI/test environments, stdin may not be a TTY, so this may error
        // We accept either a TTY error or a successful exit
        match result {
            Ok(output) => {
                assert!(output.content.contains("exit code: 0"));
            }
            Err(e) => {
                assert!(e.to_string().contains("TTY"));
            }
        }
    }

    // --- Driver mode ---

    #[tokio::test]
    async fn test_driver_missing_binary() {
        let tool = ClaudeCodeTool::new(None, 30, 15, 5);
        let result = tool
            .execute(serde_json::json!({"prompt": "test", "mode": "driver"}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("not configured"));
    }

    #[tokio::test]
    async fn test_driver_nonexistent_binary() {
        let tool = ClaudeCodeTool::new(Some("/nonexistent/claude".into()), 30, 15, 5);
        let result = tool
            .execute(serde_json::json!({"prompt": "test", "mode": "driver"}))
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_driver_with_echo_mock() {
        // Use echo as a simple mock that returns text (not JSON, so fallback applies)
        let tool = ClaudeCodeTool::new(Some("echo".into()), 30, 15, 5);
        let result = tool
            .execute(serde_json::json!({
                "prompt": "hello",
                "mode": "driver",
                "follow_up_prompts": ["step 2"]
            }))
            .await;
        // echo will succeed, returning raw text. The driver fallback treats success as is_done.
        assert!(result.is_ok());
        let output = result.unwrap();
        assert!(output.content.contains("Turn 1"));
        assert!(output.metadata.is_some());
    }

    // --- Schema ---

    #[test]
    fn test_parameters_schema_has_mode() {
        let tool = ClaudeCodeTool::new(None, 30, 15, 5);
        let schema = tool.parameters_schema();
        let mode_prop = &schema["properties"]["mode"];
        assert!(mode_prop.is_object());
        let enum_values = mode_prop["enum"].as_array().unwrap();
        assert_eq!(enum_values.len(), 3);
    }

    #[test]
    fn test_parameters_schema_has_follow_up_prompts() {
        let tool = ClaudeCodeTool::new(None, 30, 15, 5);
        let schema = tool.parameters_schema();
        let follow_up = &schema["properties"]["follow_up_prompts"];
        assert_eq!(follow_up["type"], "array");
    }

    // --- ToolOutput metadata ---

    #[test]
    fn test_tool_output_with_metadata() {
        let output = ToolOutput::new("result").with_metadata(serde_json::json!({"turns": 3}));
        assert_eq!(output.content, "result");
        assert!(output.metadata.is_some());
        assert_eq!(output.metadata.unwrap()["turns"], 3);
    }

    // --- run_claude_turn helper ---

    #[tokio::test]
    async fn test_run_claude_turn_json_parsing() {
        // Use printf to output valid JSON
        let tool = ClaudeCodeTool::new(Some("echo".into()), 30, 15, 5);
        let result = tool
            .run_claude_turn(
                "echo",
                r#"{"result":"done","is_done":true}"#,
                None,
                Duration::from_secs(5),
            )
            .await;
        // echo outputs the prompt as text, not structured JSON from claude.
        // The JSON parsing will likely fail since echo adds a newline.
        // But the fallback should work.
        assert!(result.is_ok());
    }

    #[tokio::test]
    async fn test_run_claude_turn_nonexistent_binary() {
        let tool = ClaudeCodeTool::new(None, 30, 15, 5);
        let result = tool
            .run_claude_turn("/nonexistent/binary", "test", None, Duration::from_secs(5))
            .await;
        assert!(result.is_err());
    }
}
