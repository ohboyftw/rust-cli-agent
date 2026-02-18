use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;
use regex::Regex;
use walkdir::WalkDir;

const MAX_OUTPUT_LINES: usize = 200;

pub struct GrepTool;

#[async_trait]
impl Tool for GrepTool {
    fn name(&self) -> &str {
        "Grep"
    }

    fn description(&self) -> &str {
        "Search for a regex pattern across files in a directory. Returns matching lines \
         with file paths and line numbers."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Regex pattern to search for" },
                "path": { "type": "string", "description": "Directory to search in (default: '.')" },
                "include": { "type": "string", "description": "Glob pattern to filter files (e.g., '*.rs')" }
            },
            "required": ["pattern"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let pattern_str = params
            .get("pattern")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'pattern'".into()))?;

        let search_path = params.get("path").and_then(|v| v.as_str()).unwrap_or(".");

        let include_pattern = params.get("include").and_then(|v| v.as_str());

        let regex = Regex::new(pattern_str)?;

        let include_glob = if let Some(pat) = include_pattern {
            Some(glob::Pattern::new(pat)?)
        } else {
            None
        };

        let mut results = Vec::new();
        let mut total_matches = 0;

        for entry in WalkDir::new(search_path)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
        {
            let path = entry.path();
            let path_str = path.display().to_string();

            // Skip hidden dirs and common exclusions
            if path_str.contains("/.git/")
                || path_str.contains("/target/")
                || path_str.contains("/node_modules/")
            {
                continue;
            }

            // Apply include filter
            if let Some(ref glob_pat) = include_glob {
                if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
                    if !glob_pat.matches(file_name) {
                        continue;
                    }
                }
            }

            // Read file (skip binary files)
            let content = match std::fs::read_to_string(path) {
                Ok(c) => c,
                Err(_) => continue, // Skip unreadable/binary files
            };

            for (line_num, line) in content.lines().enumerate() {
                if regex.is_match(line) {
                    total_matches += 1;
                    if results.len() < MAX_OUTPUT_LINES {
                        results.push(format!("{}:{}:{}", path_str, line_num + 1, line));
                    }
                }
            }
        }

        if results.is_empty() {
            return Ok(ToolOutput::new(format!(
                "No matches found for pattern '{}'",
                pattern_str
            )));
        }

        let truncated = total_matches > MAX_OUTPUT_LINES;
        let mut output = results.join("\n");
        if truncated {
            output.push_str(&format!(
                "\n\n[TRUNCATED: Showing {} of {} matches]",
                MAX_OUTPUT_LINES, total_matches
            ));
        }

        if truncated {
            Ok(ToolOutput::truncated(output))
        } else {
            Ok(ToolOutput::new(output))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn setup_test_dir() -> TempDir {
        let dir = TempDir::new().unwrap();
        fs::write(
            dir.path().join("main.rs"),
            "fn main() {\n    println!(\"hello\");\n}",
        )
        .unwrap();
        fs::write(
            dir.path().join("lib.rs"),
            "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}",
        )
        .unwrap();
        fs::write(
            dir.path().join("readme.txt"),
            "This is a readme file.\nNothing to see here.",
        )
        .unwrap();
        dir
    }

    #[tokio::test]
    async fn test_grep_basic_pattern() {
        let dir = setup_test_dir();
        let tool = GrepTool;
        let result = tool
            .execute(serde_json::json!({
                "pattern": "fn ",
                "path": dir.path().to_str().unwrap()
            }))
            .await
            .unwrap();

        assert!(result.content.contains("fn main()"));
        assert!(result.content.contains("fn add"));
    }

    #[tokio::test]
    async fn test_grep_regex_pattern() {
        let dir = setup_test_dir();
        let tool = GrepTool;
        let result = tool
            .execute(serde_json::json!({
                "pattern": r"fn\s+\w+\(",
                "path": dir.path().to_str().unwrap()
            }))
            .await
            .unwrap();

        assert!(result.content.contains("fn main()"));
        assert!(result.content.contains("fn add("));
    }

    #[tokio::test]
    async fn test_grep_no_matches() {
        let dir = setup_test_dir();
        let tool = GrepTool;
        let result = tool
            .execute(serde_json::json!({
                "pattern": "nonexistent_pattern_xyz",
                "path": dir.path().to_str().unwrap()
            }))
            .await
            .unwrap();

        assert!(result.content.contains("No matches found"));
    }

    #[tokio::test]
    async fn test_grep_invalid_regex() {
        let tool = GrepTool;
        let result = tool
            .execute(serde_json::json!({
                "pattern": "[invalid",
                "path": "."
            }))
            .await;

        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_grep_with_include_filter() {
        let dir = setup_test_dir();
        let tool = GrepTool;
        let result = tool
            .execute(serde_json::json!({
                "pattern": "fn ",
                "path": dir.path().to_str().unwrap(),
                "include": "*.rs"
            }))
            .await
            .unwrap();

        assert!(result.content.contains("fn main()"));
        // Should not match .txt files
        assert!(!result.content.contains("readme.txt"));
    }

    #[tokio::test]
    async fn test_grep_missing_pattern() {
        let tool = GrepTool;
        let result = tool.execute(serde_json::json!({"path": "."})).await;
        assert!(result.is_err());
    }
}
