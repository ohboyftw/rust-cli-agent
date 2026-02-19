impl super::ReactAgent {
    pub(crate) fn build_system_prompt(&self) -> String {
        let project_instructions = self
            .config
            .project_instructions
            .as_deref()
            .map(|p| format!("\n\n## Project Instructions\n{p}"))
            .unwrap_or_default();

        let memory_section = self
            .memory_content
            .as_deref()
            .map(|m| format!("\n\n## Session Memory\n{m}"))
            .unwrap_or_default();

        let workspace = &self.config.workspace_root;

        if self.llm_client.supports_native_tools() {
            format!(
                r#"You are a coding agent that solves programming tasks by reasoning step-by-step and using tools.

Working directory: {workspace}
All file paths should be relative to or absolute within this directory.

Think before acting. Use the simplest approach possible. If a tool fails, try an alternative.
When done, call the "finish" tool with a summary.
{project_instructions}{memory_section}"#
            )
        } else {
            let tool_descriptions = self.tool_registry.tool_descriptions();
            format!(
                r#"You are a coding agent that solves programming tasks by reasoning step-by-step and using tools.

Working directory: {workspace}
All file paths should be relative to or absolute within this directory.

## Available Tools
{tool_descriptions}

## Response Format
You MUST respond with a JSON object in one of these two formats:

To use a tool:
{{"thought": "your reasoning about what to do next", "action": "ToolName", "parameters": {{...}}}}

To finish the task:
{{"thought": "your reasoning about why the task is complete", "action": "finish", "summary": "description of what was accomplished"}}

Important:
- Always think before acting
- Use the simplest approach possible
- If a tool fails, try an alternative approach
- When the task is done, use the "finish" action
{project_instructions}{memory_section}"#
            )
        }
    }
}
