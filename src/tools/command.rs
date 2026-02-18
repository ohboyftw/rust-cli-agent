use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;
use std::path::PathBuf;

pub struct RunCommandTool {
    timeout_secs: u64,
    working_dir: PathBuf,
}

impl RunCommandTool {
    pub fn new(timeout_secs: u64, working_dir: PathBuf) -> Self {
        Self {
            timeout_secs,
            working_dir,
        }
    }
}

#[async_trait]
impl Tool for RunCommandTool {
    fn name(&self) -> &str {
        "RunCommand"
    }

    fn description(&self) -> &str {
        "Execute a shell command with a timeout. \
         Returns stdout on success or stdout+stderr on failure."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "Shell command to execute" }
            },
            "required": ["command"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let command = params
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'command'".into()))?;

        let timeout = std::time::Duration::from_secs(self.timeout_secs);

        let output_result = tokio::time::timeout(timeout, async {
            let mut cmd = if cfg!(target_os = "windows") {
                let mut c = tokio::process::Command::new("cmd");
                c.arg("/C").arg(command);
                c
            } else {
                let mut c = tokio::process::Command::new("sh");
                c.arg("-c").arg(command);
                c
            };
            cmd.current_dir(&self.working_dir).output().await
        })
        .await;

        match output_result {
            Err(_) => Err(AgentError::ToolTimeout(self.timeout_secs)),
            Ok(Err(e)) => Err(AgentError::ToolError(format!(
                "Failed to execute command: {}",
                e
            ))),
            Ok(Ok(output)) => {
                let stdout = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr).to_string();

                let result = if output.status.success() {
                    if stderr.is_empty() {
                        stdout
                    } else {
                        format!("{}\n[STDERR]: {}", stdout, stderr)
                    }
                } else {
                    let exit_code = output
                        .status
                        .code()
                        .map_or("unknown".to_string(), |c| c.to_string());
                    format!(
                        "Command failed (exit code {}).\nSTDOUT:\n{}\nSTDERR:\n{}",
                        exit_code, stdout, stderr
                    )
                };

                Ok(ToolOutput::new(result))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_tool() -> RunCommandTool {
        RunCommandTool::new(10, PathBuf::from("."))
    }

    #[tokio::test]
    async fn test_run_command_success() {
        let tool = test_tool();
        let result = tool
            .execute(serde_json::json!({"command": "echo hello"}))
            .await;
        let output = result.unwrap();
        assert!(output.content.contains("hello"));
    }

    #[tokio::test]
    async fn test_run_command_failure() {
        let tool = test_tool();
        let cmd = if cfg!(target_os = "windows") {
            "exit 1"
        } else {
            "false"
        };
        let result = tool.execute(serde_json::json!({"command": cmd})).await;
        let output = result.unwrap();
        assert!(output.content.contains("Command failed"));
    }

    #[tokio::test]
    async fn test_run_command_timeout() {
        let tool = RunCommandTool::new(1, PathBuf::from("."));
        let cmd = if cfg!(target_os = "windows") {
            "ping -n 11 127.0.0.1"
        } else {
            "sleep 10"
        };
        let result = tool.execute(serde_json::json!({"command": cmd})).await;
        assert!(result.is_err());
        match result.unwrap_err() {
            AgentError::ToolTimeout(secs) => assert_eq!(secs, 1),
            e => panic!("Expected ToolTimeout, got {:?}", e),
        }
    }

    #[tokio::test]
    async fn test_run_command_missing_param() {
        let tool = test_tool();
        let result = tool.execute(serde_json::json!({})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }

    #[tokio::test]
    async fn test_run_command_captures_stderr() {
        let tool = test_tool();
        let cmd = if cfg!(target_os = "windows") {
            "echo error 1>&2"
        } else {
            "echo error >&2"
        };
        let result = tool.execute(serde_json::json!({"command": cmd})).await;
        let output = result.unwrap();
        assert!(output.content.contains("error"));
    }
}
