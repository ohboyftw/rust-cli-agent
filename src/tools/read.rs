use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;

const MAX_FILE_SIZE: usize = 1_048_576; // 1 MB

pub struct ReadFileTool;

#[async_trait]
impl Tool for ReadFileTool {
    fn name(&self) -> &str {
        "ReadFile"
    }

    fn description(&self) -> &str {
        "Read the contents of a file. Returns the file content as text. Limited to 1MB."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to read" }
            },
            "required": ["path"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let path = params
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'path'".into()))?;

        let metadata = tokio::fs::metadata(path)
            .await
            .map_err(|e| AgentError::ToolError(format!("Cannot read '{}': {}", path, e)))?;

        let file_size = metadata.len() as usize;

        if file_size > MAX_FILE_SIZE {
            // Read only the first MAX_FILE_SIZE bytes
            let bytes = tokio::fs::read(path).await?;
            let truncated_bytes = &bytes[..MAX_FILE_SIZE.min(bytes.len())];
            let content = String::from_utf8_lossy(truncated_bytes).to_string();
            return Ok(ToolOutput::truncated(format!(
                "{}\n\n[TRUNCATED: File is {} bytes, showing first {} bytes]",
                content, file_size, MAX_FILE_SIZE
            )));
        }

        let content = tokio::fs::read_to_string(path)
            .await
            .map_err(|e| AgentError::ToolError(format!("Failed to read '{}': {}", path, e)))?;

        Ok(ToolOutput::new(content))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[tokio::test]
    async fn test_read_file_success() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "hello world").unwrap();

        let tool = ReadFileTool;
        let result = tool
            .execute(serde_json::json!({"path": file.path().to_str().unwrap()}))
            .await;
        let output = result.unwrap();
        assert_eq!(output.content, "hello world");
        assert!(!output.truncated);
    }

    #[tokio::test]
    async fn test_read_file_not_found() {
        let tool = ReadFileTool;
        let result = tool
            .execute(serde_json::json!({"path": "/nonexistent/file.txt"}))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Cannot read"));
    }

    #[tokio::test]
    async fn test_read_file_size_limit() {
        let mut file = NamedTempFile::new().unwrap();
        let large_content = "x".repeat(MAX_FILE_SIZE + 1000);
        write!(file, "{}", large_content).unwrap();

        let tool = ReadFileTool;
        let result = tool
            .execute(serde_json::json!({"path": file.path().to_str().unwrap()}))
            .await;
        let output = result.unwrap();
        assert!(output.truncated);
        assert!(output.content.contains("TRUNCATED"));
    }

    #[tokio::test]
    async fn test_read_file_missing_path_param() {
        let tool = ReadFileTool;
        let result = tool.execute(serde_json::json!({})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }

    #[tokio::test]
    async fn test_read_file_utf8() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "hello 🌍 world").unwrap();

        let tool = ReadFileTool;
        let result = tool
            .execute(serde_json::json!({"path": file.path().to_str().unwrap()}))
            .await;
        assert_eq!(result.unwrap().content, "hello 🌍 world");
    }
}
