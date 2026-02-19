use std::path::{Path, PathBuf};

use async_trait::async_trait;

use crate::config::ApprovalMode;
use crate::error::AgentError;

#[derive(Debug, Clone, PartialEq)]
pub enum ApprovalDecision {
    Allow,
    AlwaysAllow,
    Deny,
    Timeout,
}

#[async_trait]
pub trait ApprovalHandler: Send + Sync {
    async fn request_approval(&self, tool_name: &str, description: &str) -> ApprovalDecision;
}

/// Strip Windows UNC path prefix (`\\?\`) that `canonicalize()` adds.
/// On non-Windows platforms this is a no-op.
fn strip_unc_prefix(path: PathBuf) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let s = path.to_string_lossy();
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    path
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Approval {
    AutoApproved,
    NeedsUserApproval {
        tool_name: String,
        description: String,
    },
}

pub struct SafetyGuard {
    approval_mode: ApprovalMode,
    workspace_root: PathBuf,
}

impl SafetyGuard {
    pub fn new(approval_mode: ApprovalMode, workspace_root: impl Into<PathBuf>) -> Self {
        let raw_root: PathBuf = workspace_root.into();
        let workspace_root = std::fs::canonicalize(&raw_root)
            .map(strip_unc_prefix)
            .unwrap_or(raw_root);
        Self {
            approval_mode,
            workspace_root,
        }
    }

    /// Check if a path is within the workspace root.
    /// Resolves symlinks and `..` components.
    pub fn is_path_safe(&self, path: impl AsRef<Path>) -> bool {
        let path = path.as_ref();

        // If path is relative, join with workspace root
        let absolute = if path.is_relative() {
            self.workspace_root.join(path)
        } else {
            path.to_path_buf()
        };

        // Try to canonicalize (works for existing paths)
        if let Ok(canonical) = std::fs::canonicalize(&absolute) {
            return strip_unc_prefix(canonical).starts_with(&self.workspace_root);
        }

        // For non-existing paths, normalize manually
        let normalized = normalize_path(&absolute);
        normalized.starts_with(&self.workspace_root)
    }

    /// Determine if a tool requires user approval given the current mode.
    pub fn requires_approval(&self, tool_name: &str) -> bool {
        match self.approval_mode {
            ApprovalMode::FullAuto => false,
            ApprovalMode::AutoEdit => {
                // Read-only tools don't need approval
                !matches!(
                    tool_name,
                    "ReadFile" | "Glob" | "Grep" | "ListFiles" | "WebSearch"
                )
            }
            ApprovalMode::Manual => true,
        }
    }

    /// Check if a tool call is allowed.
    /// Returns Ok(AutoApproved) if the call can proceed automatically.
    /// Returns Ok(NeedsUserApproval) if the caller should prompt the user.
    /// Returns Err(SafetyError) if the call is always blocked (e.g., path violation).
    pub fn check_tool_call(
        &self,
        tool_name: &str,
        params: &serde_json::Value,
    ) -> Result<Approval, AgentError> {
        // 1. Check path safety for file-related tools
        if let Some(path) = extract_path_param(tool_name, params) {
            if !self.is_path_safe(&path) {
                return Err(AgentError::SafetyError(format!(
                    "Path '{path}' is outside the workspace '{}'",
                    self.workspace_root.display()
                )));
            }
        }

        // 2. Git tool: in AutoEdit mode, read ops are auto-approved, write ops need approval
        if tool_name == "Git" && self.approval_mode == ApprovalMode::AutoEdit {
            let operation = params
                .get("operation")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if crate::tools::git::GitTool::is_write_operation(operation) {
                return Ok(Approval::NeedsUserApproval {
                    tool_name: tool_name.to_string(),
                    description: format_tool_description(tool_name, params),
                });
            } else {
                return Ok(Approval::AutoApproved);
            }
        }

        // 3. Claude Code interactive mode ALWAYS needs user approval
        if tool_name == "ClaudeCode" {
            if let Some(mode) = params.get("mode").and_then(|v| v.as_str()) {
                if mode == "interactive" {
                    return Ok(Approval::NeedsUserApproval {
                        tool_name: tool_name.to_string(),
                        description: format_tool_description(tool_name, params),
                    });
                }
            }
        }

        // 4. Check if approval is needed
        if self.requires_approval(tool_name) {
            return Ok(Approval::NeedsUserApproval {
                tool_name: tool_name.to_string(),
                description: format_tool_description(tool_name, params),
            });
        }

        Ok(Approval::AutoApproved)
    }
}

/// Extract the path parameter from tool params, if applicable.
fn extract_path_param(tool_name: &str, params: &serde_json::Value) -> Option<String> {
    match tool_name {
        "ReadFile" | "WriteFile" | "SearchReplace" | "ListFiles" | "ApplyDiff" => params
            .get("path")
            .and_then(|v| v.as_str())
            .map(String::from),
        "Grep" | "Glob" => params
            .get("directory")
            .and_then(|v| v.as_str())
            .map(String::from)
            .or_else(|| {
                params
                    .get("path")
                    .and_then(|v| v.as_str())
                    .map(String::from)
            }),
        _ => None,
    }
}

/// Format a human-readable description of a tool call for approval prompts.
fn format_tool_description(tool_name: &str, params: &serde_json::Value) -> String {
    match tool_name {
        "RunCommand" => {
            let cmd = params
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("(unknown)");
            format!("Execute command: {cmd}")
        }
        "WriteFile" => {
            let path = params
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("(unknown)");
            format!("Write file: {path}")
        }
        "SearchReplace" => {
            let path = params
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("(unknown)");
            format!("Edit file: {path}")
        }
        "ClaudeCode" => {
            let mode = params
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("automated");
            let prompt = params
                .get("prompt")
                .and_then(|v| v.as_str())
                .unwrap_or("(unknown)");
            let truncated = if prompt.len() > 80 {
                &prompt[..80]
            } else {
                prompt
            };
            match mode {
                "interactive" => {
                    "Launch Claude Code interactive session (takes over terminal)".to_string()
                }
                "driver" => format!("Drive Claude Code multi-turn: {truncated}..."),
                _ => format!("Delegate to Claude Code: {truncated}..."),
            }
        }
        "ApplyDiff" => {
            let path = params
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("(unknown)");
            format!("Apply diff to: {path}")
        }
        "Git" => {
            let operation = params
                .get("operation")
                .and_then(|v| v.as_str())
                .unwrap_or("(unknown)");
            let args = params
                .get("args")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            if args.is_empty() {
                format!("git {operation}")
            } else {
                format!("git {operation} {args}")
            }
        }
        _ => format!("{tool_name} {params:?}"),
    }
}

/// Normalize a path by resolving `.` and `..` components without filesystem access.
fn normalize_path(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                components.pop();
            }
            std::path::Component::CurDir => {}
            other => components.push(other),
        }
    }
    components.iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_path_safe_within_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::Manual, dir.path());
        let file_path = dir.path().join("src/main.rs");
        assert!(guard.is_path_safe(&file_path));
    }

    #[test]
    fn test_path_unsafe_outside_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::Manual, dir.path());
        assert!(!guard.is_path_safe("/etc/passwd"));
    }

    #[test]
    fn test_path_traversal_blocked() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::Manual, dir.path());
        let evil_path = dir.path().join("../../../etc/passwd");
        assert!(!guard.is_path_safe(&evil_path));
    }

    #[test]
    fn test_path_safe_relative_within_workspace() {
        let dir = tempfile::tempdir().unwrap();
        // Create an actual file so canonicalize works
        std::fs::write(dir.path().join("test.txt"), "hello").unwrap();
        let guard = SafetyGuard::new(ApprovalMode::Manual, dir.path());
        // Relative paths are joined with workspace_root
        assert!(guard.is_path_safe("test.txt"));
    }

    #[test]
    fn test_requires_approval_manual_mode() {
        let guard = SafetyGuard::new(ApprovalMode::Manual, "/tmp");
        assert!(guard.requires_approval("ReadFile"));
        assert!(guard.requires_approval("WriteFile"));
        assert!(guard.requires_approval("RunCommand"));
        assert!(guard.requires_approval("SearchReplace"));
        assert!(guard.requires_approval("Glob"));
    }

    #[test]
    fn test_requires_approval_autoedit_mode() {
        let guard = SafetyGuard::new(ApprovalMode::AutoEdit, "/tmp");
        assert!(!guard.requires_approval("ReadFile"));
        assert!(!guard.requires_approval("Glob"));
        assert!(!guard.requires_approval("Grep"));
        assert!(!guard.requires_approval("ListFiles"));
        assert!(guard.requires_approval("RunCommand"));
        assert!(guard.requires_approval("WriteFile"));
        assert!(guard.requires_approval("SearchReplace"));
    }

    #[test]
    fn test_requires_approval_fullauto_mode() {
        let guard = SafetyGuard::new(ApprovalMode::FullAuto, "/tmp");
        assert!(!guard.requires_approval("ReadFile"));
        assert!(!guard.requires_approval("WriteFile"));
        assert!(!guard.requires_approval("RunCommand"));
        assert!(!guard.requires_approval("SearchReplace"));
        assert!(!guard.requires_approval("ClaudeCode"));
    }

    #[test]
    fn test_check_tool_call_approved_in_fullauto() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());
        let result =
            guard.check_tool_call("RunCommand", &serde_json::json!({"command": "echo hello"}));
        assert_eq!(result.unwrap(), Approval::AutoApproved);
    }

    #[test]
    fn test_check_tool_call_path_violation() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());
        let result = guard.check_tool_call("ReadFile", &serde_json::json!({"path": "/etc/shadow"}));
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("outside the workspace"));
    }

    #[test]
    fn test_check_tool_call_needs_approval() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::Manual, dir.path());
        let file_path = dir.path().join("test.rs");
        let result = guard.check_tool_call(
            "ReadFile",
            &serde_json::json!({"path": file_path.to_str().unwrap()}),
        );
        match result.unwrap() {
            Approval::NeedsUserApproval { tool_name, .. } => {
                assert_eq!(tool_name, "ReadFile");
            }
            _ => panic!("Expected NeedsUserApproval"),
        }
    }

    #[test]
    fn test_normalize_path() {
        let normalized = normalize_path(Path::new("/a/b/../c/./d"));
        assert_eq!(normalized, PathBuf::from("/a/c/d"));
    }

    #[test]
    fn test_extract_path_param() {
        assert_eq!(
            extract_path_param("ReadFile", &serde_json::json!({"path": "main.rs"})),
            Some("main.rs".to_string())
        );
        assert_eq!(
            extract_path_param("RunCommand", &serde_json::json!({"command": "ls"})),
            None
        );
        assert_eq!(
            extract_path_param("Grep", &serde_json::json!({"directory": "src/"})),
            Some("src/".to_string())
        );
    }

    #[test]
    fn test_format_tool_description() {
        let desc =
            format_tool_description("RunCommand", &serde_json::json!({"command": "cargo test"}));
        assert!(desc.contains("cargo test"));
    }

    #[test]
    fn test_interactive_mode_always_needs_approval_fullauto() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());
        let result = guard.check_tool_call(
            "ClaudeCode",
            &serde_json::json!({"prompt": "test", "mode": "interactive"}),
        );
        match result.unwrap() {
            Approval::NeedsUserApproval { tool_name, .. } => {
                assert_eq!(tool_name, "ClaudeCode");
            }
            _ => panic!("Interactive mode should always require approval"),
        }
    }

    #[test]
    fn test_automated_mode_fullauto_auto_approved() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());
        let result = guard.check_tool_call(
            "ClaudeCode",
            &serde_json::json!({"prompt": "test", "mode": "automated"}),
        );
        assert_eq!(result.unwrap(), Approval::AutoApproved);
    }

    #[test]
    fn test_driver_mode_fullauto_auto_approved() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());
        let result = guard.check_tool_call(
            "ClaudeCode",
            &serde_json::json!({"prompt": "test", "mode": "driver"}),
        );
        assert_eq!(result.unwrap(), Approval::AutoApproved);
    }

    #[test]
    fn test_format_tool_description_interactive() {
        let desc = format_tool_description(
            "ClaudeCode",
            &serde_json::json!({"prompt": "test", "mode": "interactive"}),
        );
        assert!(desc.contains("interactive session"));
        assert!(desc.contains("takes over terminal"));
    }

    #[test]
    fn test_format_tool_description_driver() {
        let desc = format_tool_description(
            "ClaudeCode",
            &serde_json::json!({"prompt": "analyze code", "mode": "driver"}),
        );
        assert!(desc.contains("Drive Claude Code"));
        assert!(desc.contains("analyze code"));
    }

    #[test]
    fn test_format_tool_description_automated_default() {
        let desc = format_tool_description("ClaudeCode", &serde_json::json!({"prompt": "fix bug"}));
        assert!(desc.contains("Delegate to Claude Code"));
        assert!(desc.contains("fix bug"));
    }

    // --- Tests for new tools: ApplyDiff, Git, WebSearch ---

    #[test]
    fn test_extract_path_param_apply_diff() {
        assert_eq!(
            extract_path_param(
                "ApplyDiff",
                &serde_json::json!({"path": "src/main.rs", "diff": "..."})
            ),
            Some("src/main.rs".to_string())
        );
    }

    #[test]
    fn test_websearch_auto_approved_in_autoedit() {
        let guard = SafetyGuard::new(ApprovalMode::AutoEdit, "/tmp");
        assert!(!guard.requires_approval("WebSearch"));
    }

    #[test]
    fn test_websearch_needs_approval_in_manual() {
        let guard = SafetyGuard::new(ApprovalMode::Manual, "/tmp");
        assert!(guard.requires_approval("WebSearch"));
    }

    #[test]
    fn test_git_read_auto_approved_in_autoedit() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::AutoEdit, dir.path());
        for op in &["status", "diff", "log", "branch"] {
            let result = guard.check_tool_call("Git", &serde_json::json!({"operation": op}));
            assert_eq!(
                result.unwrap(),
                Approval::AutoApproved,
                "git {op} should be auto-approved in AutoEdit"
            );
        }
    }

    #[test]
    fn test_git_write_needs_approval_in_autoedit() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::AutoEdit, dir.path());
        for op in &["add", "commit", "checkout", "stash"] {
            let result = guard.check_tool_call("Git", &serde_json::json!({"operation": op}));
            match result.unwrap() {
                Approval::NeedsUserApproval { tool_name, .. } => {
                    assert_eq!(tool_name, "Git");
                }
                _ => panic!("git {op} should need approval in AutoEdit"),
            }
        }
    }

    #[test]
    fn test_git_auto_approved_in_fullauto() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());
        let result = guard.check_tool_call(
            "Git",
            &serde_json::json!({"operation": "commit", "args": ["-m", "test"]}),
        );
        assert_eq!(result.unwrap(), Approval::AutoApproved);
    }

    #[test]
    fn test_apply_diff_path_violation() {
        let dir = tempfile::tempdir().unwrap();
        let guard = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());
        let result = guard.check_tool_call(
            "ApplyDiff",
            &serde_json::json!({"path": "/etc/shadow", "diff": "..."}),
        );
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("outside the workspace"));
    }

    #[test]
    fn test_format_tool_description_apply_diff() {
        let desc = format_tool_description(
            "ApplyDiff",
            &serde_json::json!({"path": "src/main.rs", "diff": "..."}),
        );
        assert!(desc.contains("Apply diff to: src/main.rs"));
    }

    #[test]
    fn test_format_tool_description_git() {
        let desc = format_tool_description(
            "Git",
            &serde_json::json!({"operation": "commit", "args": ["-m", "fix bug"]}),
        );
        assert!(desc.contains("git commit"));
        assert!(desc.contains("-m fix bug"));
    }

    #[test]
    fn test_format_tool_description_git_no_args() {
        let desc = format_tool_description("Git", &serde_json::json!({"operation": "status"}));
        assert_eq!(desc, "git status");
    }

    #[test]
    fn test_approval_decision_variants() {
        // Debug
        let allow = ApprovalDecision::Allow;
        assert_eq!(format!("{allow:?}"), "Allow");

        // Clone
        let always = ApprovalDecision::AlwaysAllow;
        let cloned = always.clone();
        assert_eq!(always, cloned);

        // PartialEq
        assert_ne!(ApprovalDecision::Allow, ApprovalDecision::Deny);
        assert_ne!(ApprovalDecision::Deny, ApprovalDecision::Timeout);
        assert_eq!(ApprovalDecision::Timeout, ApprovalDecision::Timeout);
    }
}
