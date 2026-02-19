use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;

pub struct ApplyDiffTool;

/// A single hunk parsed from a unified diff.
#[derive(Debug, Clone)]
struct Hunk {
    /// 1-based starting line in the original file
    old_start: usize,
    /// Lines of context/removal from the original (prefixed with ' ' or '-')
    old_lines: Vec<String>,
    /// Lines of context/addition for the new file (prefixed with ' ' or '+')
    new_lines: Vec<String>,
}

/// Parse a unified diff string into a list of hunks.
fn parse_unified_diff(diff: &str) -> Result<Vec<Hunk>, AgentError> {
    let lines: Vec<&str> = diff.lines().collect();
    let mut hunks = Vec::new();
    let mut i = 0;

    // Skip file headers (--- and +++ lines) at the top
    while i < lines.len() {
        let line = lines[i];
        if line.starts_with("--- ") || line.starts_with("+++ ") {
            i += 1;
            continue;
        }
        if line.starts_with("@@ ") {
            break;
        }
        // Skip any other preamble (e.g., diff --git lines)
        i += 1;
    }

    while i < lines.len() {
        let line = lines[i];
        if !line.starts_with("@@ ") {
            i += 1;
            continue;
        }

        // Parse @@ -old_start,old_count +new_start,new_count @@
        let header = line;
        let (old_start, _old_count) = parse_hunk_header(header)?;

        i += 1;

        let mut old_lines = Vec::new();
        let mut new_lines = Vec::new();

        while i < lines.len() && !lines[i].starts_with("@@ ") {
            let hunk_line = lines[i];
            if let Some(content) = hunk_line.strip_prefix('-') {
                old_lines.push(content.to_string());
            } else if let Some(content) = hunk_line.strip_prefix('+') {
                new_lines.push(content.to_string());
            } else if let Some(content) = hunk_line.strip_prefix(' ') {
                old_lines.push(content.to_string());
                new_lines.push(content.to_string());
            } else if hunk_line == "\\ No newline at end of file" {
                // Skip this marker
            } else {
                // Treat bare lines as context
                old_lines.push(hunk_line.to_string());
                new_lines.push(hunk_line.to_string());
            }
            i += 1;
        }

        hunks.push(Hunk {
            old_start,
            old_lines,
            new_lines,
        });
    }

    if hunks.is_empty() {
        return Err(AgentError::ToolError(
            "No hunks found in diff. Ensure the diff uses unified format with @@ headers.".into(),
        ));
    }

    Ok(hunks)
}

/// Parse the @@ header to extract old_start and old_count.
fn parse_hunk_header(header: &str) -> Result<(usize, usize), AgentError> {
    // Format: @@ -old_start[,old_count] +new_start[,new_count] @@
    let parts: Vec<&str> = header.split_whitespace().collect();
    if parts.len() < 3 || parts[0] != "@@" {
        return Err(AgentError::ToolError(format!(
            "Invalid hunk header: {header}"
        )));
    }

    let old_range = parts[1]
        .strip_prefix('-')
        .ok_or_else(|| AgentError::ToolError(format!("Invalid old range in header: {header}")))?;

    let (start_str, count_str) = if let Some((s, c)) = old_range.split_once(',') {
        (s, c)
    } else {
        (old_range, "1")
    };

    let start: usize = start_str
        .parse()
        .map_err(|_| AgentError::ToolError(format!("Invalid line number in header: {header}")))?;
    let count: usize = count_str
        .parse()
        .map_err(|_| AgentError::ToolError(format!("Invalid line count in header: {header}")))?;

    Ok((start, count))
}

/// Apply parsed hunks to file content, validating context lines.
fn apply_hunks(content: &str, hunks: &[Hunk]) -> Result<String, AgentError> {
    let mut file_lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();

    // Apply hunks in reverse order so line numbers stay valid
    let mut sorted_hunks: Vec<&Hunk> = hunks.iter().collect();
    sorted_hunks.sort_by(|a, b| b.old_start.cmp(&a.old_start));

    for hunk in &sorted_hunks {
        let start_idx = if hunk.old_start == 0 {
            0
        } else {
            hunk.old_start - 1
        };

        // Validate that old_lines match file content at this position
        for (j, old_line) in hunk.old_lines.iter().enumerate() {
            let file_idx = start_idx + j;
            if file_idx >= file_lines.len() {
                return Err(AgentError::ToolError(format!(
                    "Context mismatch: diff expects line {} but file only has {} lines",
                    file_idx + 1,
                    file_lines.len()
                )));
            }
            if file_lines[file_idx] != *old_line {
                return Err(AgentError::ToolError(format!(
                    "Context mismatch at line {}: expected '{old_line}', found '{}'",
                    file_idx + 1,
                    file_lines[file_idx]
                )));
            }
        }

        // Remove old lines and insert new lines
        let remove_count = hunk.old_lines.len();
        file_lines.splice(
            start_idx..start_idx + remove_count,
            hunk.new_lines.iter().cloned(),
        );
    }

    // Preserve trailing newline if original had one
    let mut result = file_lines.join("\n");
    if content.ends_with('\n') {
        result.push('\n');
    }
    Ok(result)
}

#[async_trait]
impl Tool for ApplyDiffTool {
    fn name(&self) -> &str {
        "ApplyDiff"
    }

    fn description(&self) -> &str {
        "Apply a unified diff to a file. The diff must use unified format with --- , +++ , \
         and @@ headers. Context lines are validated before applying changes."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to patch" },
                "diff": { "type": "string", "description": "Unified diff content to apply" }
            },
            "required": ["path", "diff"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let path = params
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'path'".into()))?;

        let diff = params
            .get("diff")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'diff'".into()))?;

        let hunks = parse_unified_diff(diff)?;

        let content = tokio::fs::read_to_string(path)
            .await
            .map_err(|e| AgentError::ToolError(format!("Failed to read '{path}': {e}")))?;

        let new_content = apply_hunks(&content, &hunks)?;

        tokio::fs::write(path, &new_content)
            .await
            .map_err(|e| AgentError::ToolError(format!("Failed to write '{path}': {e}")))?;

        let hunk_count = hunks.len();
        Ok(ToolOutput::new(format!(
            "Applied {hunk_count} hunk{} to {path}",
            if hunk_count == 1 { "" } else { "s" }
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_parse_hunk_header_basic() {
        let (start, count) = parse_hunk_header("@@ -1,3 +1,4 @@").unwrap();
        assert_eq!(start, 1);
        assert_eq!(count, 3);
    }

    #[test]
    fn test_parse_hunk_header_no_count() {
        let (start, count) = parse_hunk_header("@@ -5 +5 @@").unwrap();
        assert_eq!(start, 5);
        assert_eq!(count, 1);
    }

    #[test]
    fn test_parse_hunk_header_invalid() {
        assert!(parse_hunk_header("not a header").is_err());
    }

    #[test]
    fn test_parse_unified_diff_single_hunk() {
        let diff = "\
--- a/test.txt
+++ b/test.txt
@@ -1,3 +1,3 @@
 line1
-line2
+line2_modified
 line3";
        let hunks = parse_unified_diff(diff).unwrap();
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].old_start, 1);
        assert_eq!(hunks[0].old_lines, vec!["line1", "line2", "line3"]);
        assert_eq!(hunks[0].new_lines, vec!["line1", "line2_modified", "line3"]);
    }

    #[test]
    fn test_parse_unified_diff_multiple_hunks() {
        let diff = "\
--- a/test.txt
+++ b/test.txt
@@ -1,2 +1,2 @@
-old1
+new1
 ctx
@@ -10,2 +10,2 @@
-old10
+new10
 ctx10";
        let hunks = parse_unified_diff(diff).unwrap();
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].old_start, 1);
        assert_eq!(hunks[1].old_start, 10);
    }

    #[test]
    fn test_parse_unified_diff_no_hunks() {
        let diff = "just some text\nwithout any hunks";
        assert!(parse_unified_diff(diff).is_err());
    }

    #[test]
    fn test_apply_hunks_simple_replacement() {
        let content = "line1\nline2\nline3\n";
        let hunks = vec![Hunk {
            old_start: 1,
            old_lines: vec!["line1".into(), "line2".into(), "line3".into()],
            new_lines: vec!["line1".into(), "modified".into(), "line3".into()],
        }];
        let result = apply_hunks(content, &hunks).unwrap();
        assert_eq!(result, "line1\nmodified\nline3\n");
    }

    #[test]
    fn test_apply_hunks_addition() {
        let content = "line1\nline2\n";
        let hunks = vec![Hunk {
            old_start: 1,
            old_lines: vec!["line1".into(), "line2".into()],
            new_lines: vec!["line1".into(), "inserted".into(), "line2".into()],
        }];
        let result = apply_hunks(content, &hunks).unwrap();
        assert_eq!(result, "line1\ninserted\nline2\n");
    }

    #[test]
    fn test_apply_hunks_deletion() {
        let content = "line1\ndelete_me\nline3\n";
        let hunks = vec![Hunk {
            old_start: 1,
            old_lines: vec!["line1".into(), "delete_me".into(), "line3".into()],
            new_lines: vec!["line1".into(), "line3".into()],
        }];
        let result = apply_hunks(content, &hunks).unwrap();
        assert_eq!(result, "line1\nline3\n");
    }

    #[test]
    fn test_apply_hunks_context_mismatch() {
        let content = "line1\nline2\nline3\n";
        let hunks = vec![Hunk {
            old_start: 1,
            old_lines: vec!["line1".into(), "wrong_line".into(), "line3".into()],
            new_lines: vec!["line1".into(), "modified".into(), "line3".into()],
        }];
        let result = apply_hunks(content, &hunks);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Context mismatch"));
    }

    #[test]
    fn test_apply_hunks_multiple_hunks() {
        // 10 lines of content
        let content = (1..=10)
            .map(|i| format!("line{i}"))
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";

        let hunks = vec![
            Hunk {
                old_start: 2,
                old_lines: vec!["line2".into()],
                new_lines: vec!["modified2".into()],
            },
            Hunk {
                old_start: 8,
                old_lines: vec!["line8".into()],
                new_lines: vec!["modified8".into()],
            },
        ];
        let result = apply_hunks(&content, &hunks).unwrap();
        assert!(result.contains("modified2"));
        assert!(result.contains("modified8"));
        assert!(result.contains("line1"));
        assert!(result.contains("line9"));
    }

    #[tokio::test]
    async fn test_apply_diff_tool_success() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "hello\nworld\nfoo\n").unwrap();
        let path = file.path().to_str().unwrap().to_string();

        let tool = ApplyDiffTool;
        let diff = "--- a/test.txt\n+++ b/test.txt\n@@ -1,3 +1,3 @@\n hello\n-world\n+earth\n foo";
        let result = tool
            .execute(serde_json::json!({
                "path": path,
                "diff": diff
            }))
            .await;

        assert!(result.is_ok());
        let output = result.unwrap();
        assert!(output.content.contains("Applied 1 hunk"));

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("earth"));
        assert!(!content.contains("world"));
    }

    #[tokio::test]
    async fn test_apply_diff_tool_context_mismatch_error() {
        let mut file = NamedTempFile::new().unwrap();
        write!(file, "hello\nworld\n").unwrap();
        let path = file.path().to_str().unwrap().to_string();

        let tool = ApplyDiffTool;
        let diff =
            "--- a/test.txt\n+++ b/test.txt\n@@ -1,2 +1,2 @@\n hello\n-wrong_content\n+replaced";
        let result = tool
            .execute(serde_json::json!({
                "path": path,
                "diff": diff
            }))
            .await;

        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Context mismatch"));
    }

    #[tokio::test]
    async fn test_apply_diff_tool_missing_path() {
        let tool = ApplyDiffTool;
        let result = tool
            .execute(serde_json::json!({"diff": "@@ -1 +1 @@\n-a\n+b"}))
            .await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }

    #[tokio::test]
    async fn test_apply_diff_tool_missing_diff() {
        let tool = ApplyDiffTool;
        let result = tool.execute(serde_json::json!({"path": "test.txt"})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }

    #[tokio::test]
    async fn test_apply_diff_tool_nonexistent_file() {
        let tool = ApplyDiffTool;
        let diff = "--- a/x\n+++ b/x\n@@ -1,1 +1,1 @@\n-a\n+b";
        let result = tool
            .execute(serde_json::json!({
                "path": "/nonexistent/path/file.txt",
                "diff": diff
            }))
            .await;
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Failed to read"));
    }

    #[test]
    fn test_tool_name() {
        assert_eq!(ApplyDiffTool.name(), "ApplyDiff");
    }

    #[test]
    fn test_tool_description() {
        let desc = ApplyDiffTool.description();
        assert!(desc.contains("unified diff"));
    }

    #[test]
    fn test_tool_parameters_schema() {
        let schema = ApplyDiffTool.parameters_schema();
        let required = schema["required"].as_array().unwrap();
        assert!(required.contains(&serde_json::json!("path")));
        assert!(required.contains(&serde_json::json!("diff")));
    }
}
