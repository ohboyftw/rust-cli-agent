use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;

pub struct ClaudeCodeTool {
    claude_code_path: Option<String>,
    timeout_secs: u64,
}

impl ClaudeCodeTool {
    pub fn new(claude_code_path: Option<String>, timeout_secs: u64) -> Self {
        Self {
            claude_code_path,
            timeout_secs,
        }
    }
}

#[async_trait]
impl Tool for ClaudeCodeTool {
    fn name(&self) -> &str {
        "ClaudeCode"
    }

    fn description(&self) -> &str {
        "Delegate a coding task to Claude Code CLI. Use this for complex multi-file \
         changes, deep code analysis, or tasks that benefit from Claude's native tools."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "prompt": { "type": "string", "description": "The task description to send to Claude Code" }
            },
            "required": ["prompt"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let prompt = params
            .get("prompt")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'prompt'".into()))?;

        let binary = self.claude_code_path.as_deref().ok_or_else(|| {
            AgentError::ToolError(
                "Claude Code CLI path not configured. Set CLAUDE_CODE_PATH environment variable."
                    .into(),
            )
        })?;

        let timeout = std::time::Duration::from_secs(self.timeout_secs);

        let output_result = tokio::time::timeout(timeout, async {
            tokio::process::Command::new(binary)
                .arg("--print")
                .arg(prompt)
                .output()
                .await
        })
        .await;

        match output_result {
            Err(_) => Err(AgentError::ToolTimeout(self.timeout_secs)),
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_claude_code_missing_binary() {
        let tool = ClaudeCodeTool::new(None, 30);
        let result = tool
            .execute(serde_json::json!({"prompt": "fix the bug"}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("not configured"));
    }

    #[tokio::test]
    async fn test_claude_code_nonexistent_binary() {
        let tool = ClaudeCodeTool::new(Some("/nonexistent/claude".into()), 30);
        let result = tool
            .execute(serde_json::json!({"prompt": "fix the bug"}))
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_claude_code_missing_prompt() {
        let tool = ClaudeCodeTool::new(Some("claude".into()), 30);
        let result = tool.execute(serde_json::json!({})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }
}
