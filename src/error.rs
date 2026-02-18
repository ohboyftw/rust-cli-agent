use thiserror::Error;

#[derive(Error, Debug)]
pub enum AgentError {
    #[error("Configuration error: {0}")]
    ConfigError(String),

    #[error("LLM provider error: {0}")]
    LLMError(String),

    #[error("API key for {0} is not set in the environment variables")]
    ApiKeyMissing(String),

    #[error("Tool execution failed: {0}")]
    ToolError(String),

    #[error("I/O error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("WalkDir error: {0}")]
    WalkDirError(#[from] walkdir::Error),

    #[error("Network request failed: {0}")]
    RequestError(#[from] reqwest::Error),

    #[error("JSON serialization/deserialization failed: {0}")]
    JsonError(#[from] serde_json::Error),

    #[error("Failed to parse LLM response: {0}")]
    ResponseParseError(String),

    #[error("Safety violation: {0}")]
    SafetyError(String),

    #[error("Action denied by user: {0}")]
    ActionDenied(String),

    #[error("Context limit exceeded: used {used} tokens of {limit} budget")]
    ContextLimitExceeded { used: usize, limit: usize },

    #[error("Tool timeout after {0} seconds")]
    ToolTimeout(u64),

    #[error("Max iterations ({0}) reached without completing goal")]
    MaxIterationsReached(usize),

    #[error("Session error: {0}")]
    SessionError(String),

    #[error("Glob pattern error: {0}")]
    GlobPatternError(#[from] glob::PatternError),

    #[error("Regex error: {0}")]
    RegexError(#[from] regex::Error),
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error as IoError, ErrorKind};

    #[test]
    fn test_error_display_all_variants() {
        let cases: Vec<(AgentError, &str)> = vec![
            (
                AgentError::ConfigError("bad config".into()),
                "Configuration error: bad config",
            ),
            (
                AgentError::LLMError("timeout".into()),
                "LLM provider error: timeout",
            ),
            (
                AgentError::ApiKeyMissing("OpenAI".into()),
                "API key for OpenAI is not set in the environment variables",
            ),
            (
                AgentError::ToolError("not found".into()),
                "Tool execution failed: not found",
            ),
            (
                AgentError::ResponseParseError("invalid json".into()),
                "Failed to parse LLM response: invalid json",
            ),
            (
                AgentError::SafetyError("path traversal".into()),
                "Safety violation: path traversal",
            ),
            (
                AgentError::ActionDenied("rm -rf".into()),
                "Action denied by user: rm -rf",
            ),
            (
                AgentError::ContextLimitExceeded {
                    used: 5000,
                    limit: 4096,
                },
                "Context limit exceeded: used 5000 tokens of 4096 budget",
            ),
            (AgentError::ToolTimeout(30), "Tool timeout after 30 seconds"),
            (
                AgentError::MaxIterationsReached(25),
                "Max iterations (25) reached without completing goal",
            ),
            (
                AgentError::SessionError("corrupt".into()),
                "Session error: corrupt",
            ),
        ];

        for (error, expected) in cases {
            assert_eq!(error.to_string(), expected);
        }
    }

    #[test]
    fn test_io_error_conversion() {
        let io_error = IoError::new(ErrorKind::NotFound, "file not found");
        let agent_error: AgentError = io_error.into();
        match &agent_error {
            AgentError::IoError(_) => assert!(agent_error.to_string().contains("I/O error")),
            _ => panic!("Expected IoError variant, got {:?}", agent_error),
        }
    }

    #[test]
    fn test_json_error_conversion() {
        let json_error = serde_json::from_str::<serde_json::Value>("invalid{").unwrap_err();
        let agent_error: AgentError = json_error.into();
        match &agent_error {
            AgentError::JsonError(_) => assert!(agent_error.to_string().contains("JSON")),
            _ => panic!("Expected JsonError variant"),
        }
    }

    #[test]
    fn test_glob_error_conversion() {
        let glob_error = glob::Pattern::new("[invalid").unwrap_err();
        let agent_error: AgentError = glob_error.into();
        match &agent_error {
            AgentError::GlobPatternError(_) => assert!(agent_error.to_string().contains("Glob")),
            _ => panic!("Expected GlobPatternError variant"),
        }
    }

    #[test]
    #[allow(clippy::invalid_regex)]
    fn test_regex_error_conversion() {
        let regex_error = regex::Regex::new("[invalid").unwrap_err();
        let agent_error: AgentError = regex_error.into();
        match &agent_error {
            AgentError::RegexError(_) => assert!(agent_error.to_string().contains("Regex")),
            _ => panic!("Expected RegexError variant"),
        }
    }

    #[test]
    fn test_error_debug_format() {
        let error = AgentError::SafetyError("test".into());
        let debug = format!("{:?}", error);
        assert!(debug.contains("SafetyError"));
    }
}
