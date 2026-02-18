use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;
use walkdir::WalkDir;

pub struct ListFilesTool;

#[async_trait]
impl Tool for ListFilesTool {
    fn name(&self) -> &str {
        "ListFiles"
    }

    fn description(&self) -> &str {
        "List files in a directory. Excludes .git/, target/, and node_modules/ directories."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Directory path to list (default: '.')" },
                "max_depth": { "type": "integer", "description": "Maximum directory depth (default: 10)" }
            }
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let path = params.get("path").and_then(|v| v.as_str()).unwrap_or(".");

        let max_depth = params
            .get("max_depth")
            .and_then(|v| v.as_u64())
            .unwrap_or(10) as usize;

        let mut files = Vec::new();

        for entry in WalkDir::new(path)
            .max_depth(max_depth)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            // Use component-based filtering to work on both Unix and Windows
            let dominated = entry.path().components().any(|c| {
                matches!(c, std::path::Component::Normal(s)
                    if s == ".git" || s == "target" || s == "node_modules")
            });
            if dominated {
                continue;
            }
            let path_str = entry.path().display().to_string();
            files.push(path_str);
        }

        Ok(ToolOutput::new(format!(
            "{}\n\n[{} entries]",
            files.join("\n"),
            files.len()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[tokio::test]
    async fn test_list_files_basic() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("a.rs"), "").unwrap();
        fs::write(dir.path().join("b.txt"), "").unwrap();

        let tool = ListFilesTool;
        let result = tool
            .execute(serde_json::json!({"path": dir.path().to_str().unwrap()}))
            .await
            .unwrap();
        assert!(result.content.contains("a.rs"));
        assert!(result.content.contains("b.txt"));
    }

    #[tokio::test]
    async fn test_list_files_excludes_hidden() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join(".git/objects")).unwrap();
        fs::write(dir.path().join(".git/config"), "").unwrap();
        fs::write(dir.path().join("main.rs"), "").unwrap();

        let tool = ListFilesTool;
        let result = tool
            .execute(serde_json::json!({"path": dir.path().to_str().unwrap()}))
            .await
            .unwrap();
        assert!(result.content.contains("main.rs"));
        assert!(!result.content.contains("objects"));
        assert!(!result.content.contains(".git/config"));
    }

    #[tokio::test]
    async fn test_list_files_max_depth() {
        let dir = TempDir::new().unwrap();
        fs::create_dir_all(dir.path().join("a/b/c/d")).unwrap();
        fs::write(dir.path().join("a/b/c/d/deep.txt"), "").unwrap();

        let tool = ListFilesTool;
        let result = tool
            .execute(serde_json::json!({
                "path": dir.path().to_str().unwrap(),
                "max_depth": 2
            }))
            .await
            .unwrap();

        // With max_depth 2, should not reach d/deep.txt
        assert!(!result.content.contains("deep.txt"));
    }
}
