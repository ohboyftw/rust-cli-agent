use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;

pub struct GlobTool;

#[async_trait]
impl Tool for GlobTool {
    fn name(&self) -> &str {
        "Glob"
    }

    fn description(&self) -> &str {
        "Find files matching a glob pattern. Returns matching file paths, one per line."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Glob pattern (e.g., 'src/**/*.rs', '*.txt')" }
            },
            "required": ["pattern"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let pattern = params
            .get("pattern")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'pattern'".into()))?;

        let paths: Vec<String> = glob::glob(pattern)?
            .filter_map(|entry| entry.ok())
            .map(|path| path.display().to_string())
            .filter(|p| !p.contains("/.git/") && !p.contains("/target/"))
            .collect();

        if paths.is_empty() {
            Ok(ToolOutput::new(format!(
                "No files found matching '{}'",
                pattern
            )))
        } else {
            let count = paths.len();
            Ok(ToolOutput::new(format!(
                "{}\n\n[{} files found]",
                paths.join("\n"),
                count
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_glob_basic_pattern() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("a.rs"), "").unwrap();
        fs::write(dir.path().join("b.rs"), "").unwrap();
        fs::write(dir.path().join("c.txt"), "").unwrap();

        let tool = GlobTool;
        let pattern = format!("{}/*.rs", dir.path().display());
        let result = tool
            .execute(serde_json::json!({"pattern": pattern}))
            .await
            .unwrap();

        assert!(result.content.contains("a.rs"));
        assert!(result.content.contains("b.rs"));
        assert!(!result.content.contains("c.txt"));
        assert!(result.content.contains("2 files found"));
    }

    #[tokio::test]
    async fn test_glob_recursive() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("src/nested")).unwrap();
        fs::write(dir.path().join("src/main.rs"), "").unwrap();
        fs::write(dir.path().join("src/nested/lib.rs"), "").unwrap();

        let tool = GlobTool;
        let pattern = format!("{}/**/*.rs", dir.path().display());
        let result = tool
            .execute(serde_json::json!({"pattern": pattern}))
            .await
            .unwrap();

        assert!(result.content.contains("main.rs"));
        assert!(result.content.contains("lib.rs"));
    }

    #[tokio::test]
    async fn test_glob_no_matches() {
        let dir = TempDir::new().unwrap();
        let tool = GlobTool;
        let pattern = format!("{}/*.xyz", dir.path().display());
        let result = tool
            .execute(serde_json::json!({"pattern": pattern}))
            .await
            .unwrap();
        assert!(result.content.contains("No files found"));
    }

    #[tokio::test]
    async fn test_glob_invalid_pattern() {
        let tool = GlobTool;
        let result = tool
            .execute(serde_json::json!({"pattern": "[invalid"}))
            .await;
        assert!(result.is_err());
    }
}
