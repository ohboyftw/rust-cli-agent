use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;

pub struct SearchReplaceTool;

#[async_trait]
impl Tool for SearchReplaceTool {
    fn name(&self) -> &str {
        "SearchReplace"
    }

    fn description(&self) -> &str {
        "Perform a surgical edit on a file by finding an exact string and replacing it. \
         The search string must match exactly once in the file. If it matches zero times \
         or more than once, the edit is rejected."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to edit" },
                "search": { "type": "string", "description": "Exact string to find (must be unique in the file)" },
                "replace": { "type": "string", "description": "String to replace the search match with" }
            },
            "required": ["path", "search", "replace"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let path = params
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'path'".into()))?;

        let search = params
            .get("search")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'search'".into()))?;

        let replace = params
            .get("replace")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'replace'".into()))?;

        // Read the file
        let content = tokio::fs::read_to_string(path)
            .await
            .map_err(|e| AgentError::ToolError(format!("Failed to read '{}': {}", path, e)))?;

        // Count occurrences
        let count = content.matches(search).count();

        match count {
            0 => Err(AgentError::ToolError(format!(
                "Search string not found in '{}'. Provide the exact text to match.",
                path
            ))),
            1 => {
                let new_content = content.replacen(search, replace, 1);
                tokio::fs::write(path, &new_content).await.map_err(|e| {
                    AgentError::ToolError(format!("Failed to write '{}': {}", path, e))
                })?;
                Ok(ToolOutput::new(format!(
                    "Successfully replaced in '{}'. Changed {} bytes to {} bytes.",
                    path,
                    search.len(),
                    replace.len()
                )))
            }
            n => Err(AgentError::ToolError(format!(
                "Search string is not unique in '{}': found {} occurrences. \
                 Provide more surrounding context to make the match unique.",
                path, n
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[tokio::test]
    async fn test_search_replace_unique_match() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "fn old_name() {{\n    println!(\"hello\");\n}}").unwrap();
        let path = file.path().to_str().unwrap().to_string();

        let tool = SearchReplaceTool;
        let result = tool
            .execute(serde_json::json!({
                "path": path,
                "search": "fn old_name()",
                "replace": "fn new_name()"
            }))
            .await;

        assert!(result.is_ok());
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("fn new_name()"));
        assert!(!content.contains("fn old_name()"));
    }

    #[tokio::test]
    async fn test_search_replace_no_match() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "fn main() {{}}").unwrap();

        let tool = SearchReplaceTool;
        let result = tool
            .execute(serde_json::json!({
                "path": file.path().to_str().unwrap(),
                "search": "fn nonexistent()",
                "replace": "fn replaced()"
            }))
            .await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("not found"));
    }

    #[tokio::test]
    async fn test_search_replace_multiple_matches() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "let x = 1;\nlet y = 1;\nlet z = 1;").unwrap();

        let tool = SearchReplaceTool;
        let result = tool
            .execute(serde_json::json!({
                "path": file.path().to_str().unwrap(),
                "search": "= 1",
                "replace": "= 2"
            }))
            .await;

        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("not unique"));
        assert!(err.contains("3 occurrences"));
    }

    #[tokio::test]
    async fn test_search_replace_multiline() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "fn old() {{\n    // old code\n}}").unwrap();
        let path = file.path().to_str().unwrap().to_string();

        let tool = SearchReplaceTool;
        let result = tool
            .execute(serde_json::json!({
                "path": path,
                "search": "fn old() {\n    // old code\n}",
                "replace": "fn new() {\n    // new code\n}"
            }))
            .await;

        assert!(result.is_ok());
        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("fn new()"));
        assert!(content.contains("// new code"));
    }

    #[tokio::test]
    async fn test_search_replace_deletion() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "line1\nDELETE_ME\nline3").unwrap();
        let path = file.path().to_str().unwrap().to_string();

        let tool = SearchReplaceTool;
        let result = tool
            .execute(serde_json::json!({
                "path": path,
                "search": "DELETE_ME\n",
                "replace": ""
            }))
            .await;

        assert!(result.is_ok());
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(content, "line1\nline3");
    }

    #[tokio::test]
    async fn test_search_replace_missing_params() {
        let tool = SearchReplaceTool;
        let result = tool.execute(serde_json::json!({"path": "test.txt"})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }
}
