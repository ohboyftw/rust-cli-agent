use crate::config::AppConfig;
use crate::error::AgentError;
use async_trait::async_trait;
use std::path::PathBuf;

pub mod claude_code;
pub mod command;
pub mod diff;
pub mod edit;
pub mod git;
pub mod glob_tool;
pub mod grep;
pub mod list_files;
pub mod read;
pub mod web_search;
pub mod write;

#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub content: String,
    #[allow(dead_code)] // Informational field
    pub truncated: bool,
    pub metadata: Option<serde_json::Value>,
}

impl ToolOutput {
    pub fn new(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            truncated: false,
            metadata: None,
        }
    }

    pub fn truncated(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            truncated: true,
            metadata: None,
        }
    }

    pub fn with_metadata(mut self, metadata: serde_json::Value) -> Self {
        self.metadata = Some(metadata);
        self
    }
}

#[async_trait]
pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn parameters_schema(&self) -> serde_json::Value;
    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError>;
}

pub struct ToolRegistry {
    tools: Vec<Box<dyn Tool>>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self { tools: Vec::new() }
    }

    pub fn register(&mut self, tool: Box<dyn Tool>) {
        self.tools.push(tool);
    }

    pub fn get(&self, name: &str) -> Option<&dyn Tool> {
        self.tools
            .iter()
            .find(|t| t.name() == name)
            .map(|t| t.as_ref())
    }

    #[allow(dead_code)]
    pub fn list_tools(&self) -> Vec<(&str, &str)> {
        self.tools
            .iter()
            .map(|t| (t.name(), t.description()))
            .collect()
    }

    pub async fn execute(
        &self,
        name: &str,
        params: serde_json::Value,
    ) -> Result<ToolOutput, AgentError> {
        let tool = self
            .get(name)
            .ok_or_else(|| AgentError::ToolError(format!("Unknown tool: '{name}'")))?;
        tool.execute(params).await
    }

    /// Convert registered tools to `ToolDefinition` structs for the LLM API.
    pub fn tool_definitions(&self) -> Vec<crate::llm::ToolDefinition> {
        self.tools
            .iter()
            .map(|t| crate::llm::ToolDefinition {
                name: t.name().to_string(),
                description: t.description().to_string(),
                parameters: t.parameters_schema(),
            })
            .collect()
    }

    /// Build tool descriptions for the LLM system prompt
    pub fn tool_descriptions(&self) -> String {
        let mut desc = String::new();
        for tool in &self.tools {
            desc.push_str(&format!(
                "- **{}**: {}\n  Parameters: {}\n\n",
                tool.name(),
                tool.description(),
                tool.parameters_schema()
            ));
        }
        desc
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

pub fn create_default_registry(config: &AppConfig) -> ToolRegistry {
    let mut registry = ToolRegistry::new();
    registry.register(Box::new(read::ReadFileTool));
    registry.register(Box::new(write::WriteFileTool));
    registry.register(Box::new(edit::SearchReplaceTool));
    registry.register(Box::new(grep::GrepTool));
    registry.register(Box::new(glob_tool::GlobTool));
    registry.register(Box::new(command::RunCommandTool::new(
        config.tool_timeout_secs,
        PathBuf::from(&config.workspace_root),
    )));
    registry.register(Box::new(claude_code::ClaudeCodeTool::new(
        config.claude_code_path.clone(),
        config.claude_code_automated_timeout_secs,
        config.claude_code_driver_turn_timeout_secs,
        config.claude_code_driver_max_turns,
    )));
    registry.register(Box::new(list_files::ListFilesTool));
    registry.register(Box::new(diff::ApplyDiffTool));
    registry.register(Box::new(git::GitTool));
    if let Some(ref key) = config.brave_search_api_key {
        registry.register(Box::new(web_search::WebSearchTool::new(key.clone())));
    }
    registry
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockTool;

    #[async_trait]
    impl Tool for MockTool {
        fn name(&self) -> &str {
            "MockTool"
        }
        fn description(&self) -> &str {
            "A mock tool for testing"
        }
        fn parameters_schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object"})
        }
        async fn execute(&self, _params: serde_json::Value) -> Result<ToolOutput, AgentError> {
            Ok(ToolOutput::new("mock output"))
        }
    }

    #[test]
    fn test_tool_registry_register_and_get() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(MockTool));
        assert!(registry.get("MockTool").is_some());
    }

    #[test]
    fn test_tool_registry_get_unknown() {
        let registry = ToolRegistry::new();
        assert!(registry.get("NonExistent").is_none());
    }

    #[test]
    fn test_tool_registry_list_tools() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(MockTool));
        let tools = registry.list_tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].0, "MockTool");
        assert_eq!(tools[0].1, "A mock tool for testing");
    }

    #[tokio::test]
    async fn test_tool_registry_execute_success() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(MockTool));
        let result = registry.execute("MockTool", serde_json::json!({})).await;
        assert!(result.is_ok());
        assert_eq!(result.unwrap().content, "mock output");
    }

    #[tokio::test]
    async fn test_tool_registry_execute_unknown_tool() {
        let registry = ToolRegistry::new();
        let result = registry.execute("NonExistent", serde_json::json!({})).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Unknown tool"));
    }

    #[test]
    fn test_tool_output_new_and_truncated() {
        let output = ToolOutput::new("hello");
        assert_eq!(output.content, "hello");
        assert!(!output.truncated);

        let output = ToolOutput::truncated("partial...");
        assert_eq!(output.content, "partial...");
        assert!(output.truncated);
    }

    #[test]
    fn test_tool_descriptions() {
        let mut registry = ToolRegistry::new();
        registry.register(Box::new(MockTool));
        let desc = registry.tool_descriptions();
        assert!(desc.contains("MockTool"));
        assert!(desc.contains("A mock tool for testing"));
    }
}
