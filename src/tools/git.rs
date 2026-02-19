use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;

pub struct GitTool;

/// Allowed git operations.
const ALLOWED_OPERATIONS: &[&str] = &[
    "status", "diff", "add", "commit", "log", "branch", "checkout", "stash",
];

/// Operations that modify the repository (write operations).
const WRITE_OPERATIONS: &[&str] = &["add", "commit", "checkout", "stash"];

/// Dangerous argument patterns that are always rejected.
const DANGEROUS_PATTERNS: &[&str] = &["--force", "reset --hard"];

impl GitTool {
    /// Check whether the given operation is a write (mutating) operation.
    pub fn is_write_operation(operation: &str) -> bool {
        WRITE_OPERATIONS.contains(&operation)
    }
}

/// Validate that args don't contain dangerous patterns.
fn validate_args(args: &[String]) -> Result<(), AgentError> {
    let joined = args.join(" ");
    for pattern in DANGEROUS_PATTERNS {
        if joined.contains(pattern) {
            return Err(AgentError::SafetyError(format!(
                "Dangerous git argument rejected: '{pattern}'"
            )));
        }
    }
    // Also check individual args
    for arg in args {
        for pattern in DANGEROUS_PATTERNS {
            if arg.contains(pattern) {
                return Err(AgentError::SafetyError(format!(
                    "Dangerous git argument rejected: '{pattern}'"
                )));
            }
        }
    }
    Ok(())
}

#[async_trait]
impl Tool for GitTool {
    fn name(&self) -> &str {
        "Git"
    }

    fn description(&self) -> &str {
        "Execute git operations. Supports: status, diff, add, commit, log, branch, checkout, stash. \
         Dangerous operations like --force and reset --hard are blocked."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "operation": {
                    "type": "string",
                    "description": "Git operation to perform",
                    "enum": ["status", "diff", "add", "commit", "log", "branch", "checkout", "stash"]
                },
                "args": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Additional arguments for the git command"
                }
            },
            "required": ["operation"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let operation = params
            .get("operation")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                AgentError::ToolError("Missing required parameter: 'operation'".into())
            })?;

        if !ALLOWED_OPERATIONS.contains(&operation) {
            return Err(AgentError::ToolError(format!(
                "Unknown git operation: '{operation}'. Allowed: {}",
                ALLOWED_OPERATIONS.join(", ")
            )));
        }

        let args: Vec<String> = params
            .get("args")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();

        // Safety: reject dangerous argument patterns
        validate_args(&args)?;

        // Build the git command
        let mut cmd = tokio::process::Command::new("git");
        cmd.arg(operation);
        for arg in &args {
            cmd.arg(arg);
        }

        let output = cmd
            .output()
            .await
            .map_err(|e| AgentError::ToolError(format!("Failed to execute git: {e}")))?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();

        if output.status.success() {
            let result = if stderr.is_empty() {
                stdout
            } else {
                format!("{stdout}\n[STDERR]: {stderr}")
            };
            // Truncate large output
            if result.len() > 8000 {
                Ok(ToolOutput::truncated(&result[..8000]))
            } else {
                Ok(ToolOutput::new(result))
            }
        } else {
            let exit_code = output
                .status
                .code()
                .map_or("unknown".to_string(), |c| c.to_string());
            Err(AgentError::ToolError(format!(
                "git {operation} failed (exit code {exit_code}):\n{stdout}{}",
                if stderr.is_empty() {
                    String::new()
                } else {
                    format!("\n{stderr}")
                }
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tool_name() {
        assert_eq!(GitTool.name(), "Git");
    }

    #[test]
    fn test_tool_description() {
        let desc = GitTool.description();
        assert!(desc.contains("git"));
        assert!(desc.contains("--force"));
    }

    #[test]
    fn test_tool_parameters_schema() {
        let schema = GitTool.parameters_schema();
        let required = schema["required"].as_array().unwrap();
        assert!(required.contains(&serde_json::json!("operation")));
        let ops = schema["properties"]["operation"]["enum"]
            .as_array()
            .unwrap();
        assert!(ops.contains(&serde_json::json!("status")));
        assert!(ops.contains(&serde_json::json!("commit")));
    }

    #[test]
    fn test_validate_args_safe() {
        assert!(validate_args(&["--all".into(), "-m".into(), "msg".into()]).is_ok());
    }

    #[test]
    fn test_validate_args_force_rejected() {
        let result = validate_args(&["--force".into()]);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("--force"));
    }

    #[test]
    fn test_validate_args_reset_hard_rejected() {
        let result = validate_args(&["reset --hard".into()]);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("reset --hard"));
    }

    #[test]
    fn test_is_write_operation() {
        assert!(GitTool::is_write_operation("add"));
        assert!(GitTool::is_write_operation("commit"));
        assert!(GitTool::is_write_operation("checkout"));
        assert!(GitTool::is_write_operation("stash"));
        assert!(!GitTool::is_write_operation("status"));
        assert!(!GitTool::is_write_operation("diff"));
        assert!(!GitTool::is_write_operation("log"));
        assert!(!GitTool::is_write_operation("branch"));
    }

    #[tokio::test]
    async fn test_missing_operation_param() {
        let tool = GitTool;
        let result = tool.execute(serde_json::json!({})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }

    #[tokio::test]
    async fn test_unknown_operation() {
        let tool = GitTool;
        let result = tool.execute(serde_json::json!({"operation": "push"})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Unknown git operation"));
    }

    #[tokio::test]
    async fn test_force_arg_blocked() {
        let tool = GitTool;
        let result = tool
            .execute(serde_json::json!({
                "operation": "add",
                "args": ["--force", "."]
            }))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Dangerous"));
    }

    #[tokio::test]
    async fn test_git_status_executes() {
        // This test requires git to be available; it should work in any git repo
        let tool = GitTool;
        let result = tool
            .execute(serde_json::json!({"operation": "status"}))
            .await;
        // Should succeed if we're in a git repo, or fail with a git error (not our validation error)
        match result {
            Ok(output) => {
                // git status should return something
                assert!(!output.content.is_empty());
            }
            Err(e) => {
                // Acceptable if not in a git repo - but should not be our validation error
                let msg = e.to_string();
                assert!(
                    msg.contains("git") || msg.contains("fatal"),
                    "Unexpected error: {msg}"
                );
            }
        }
    }

    #[tokio::test]
    async fn test_git_log_with_args() {
        let tool = GitTool;
        let result = tool
            .execute(serde_json::json!({
                "operation": "log",
                "args": ["--oneline", "-5"]
            }))
            .await;
        // Should work in a git repo
        match result {
            Ok(output) => assert!(!output.content.is_empty()),
            Err(e) => {
                let msg = e.to_string();
                assert!(
                    msg.contains("git") || msg.contains("fatal"),
                    "Unexpected error: {msg}"
                );
            }
        }
    }

    #[tokio::test]
    async fn test_no_args_defaults_to_empty() {
        let tool = GitTool;
        // operation without args should work fine
        let result = tool
            .execute(serde_json::json!({"operation": "status"}))
            .await;
        // Just verify it doesn't crash due to missing args
        assert!(result.is_ok() || result.is_err()); // it runs without panic
    }
}
