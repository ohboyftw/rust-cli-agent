use std::sync::Arc;
use tokio::sync::RwLock;

use crate::error::AgentError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalMode {
    /// All actions require user approval
    #[default]
    Manual,
    /// File edits auto-approved, commands need approval
    AutoEdit,
    /// Everything auto-approved (dangerous)
    FullAuto,
}

impl std::fmt::Display for ApprovalMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Manual => write!(f, "manual"),
            Self::AutoEdit => write!(f, "auto-edit"),
            Self::FullAuto => write!(f, "full-auto"),
        }
    }
}

impl std::str::FromStr for ApprovalMode {
    type Err = AgentError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "manual" => Ok(Self::Manual),
            "auto-edit" | "autoedit" => Ok(Self::AutoEdit),
            "full-auto" | "fullauto" | "yolo" => Ok(Self::FullAuto),
            _ => Err(AgentError::ConfigError(format!(
                "Unknown approval mode: '{s}'. Use manual, auto-edit, or full-auto"
            ))),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    // LLM provider keys
    pub openai_api_key: Option<String>,
    pub openai_model: Option<String>,
    pub anthropic_api_key: Option<String>,
    pub anthropic_model: Option<String>,
    pub google_api_key: Option<String>,
    pub google_model: Option<String>,
    pub deepseek_api_key: Option<String>,
    pub deepseek_model: Option<String>,
    pub minimax_api_key: Option<String>,
    pub minimax_model: Option<String>,
    pub moonshot_api_key: Option<String>,
    pub moonshot_model: Option<String>,
    pub glm_api_key: Option<String>,
    pub glm_model: Option<String>,
    pub openrouter_api_key: Option<String>,
    pub openrouter_model: Option<String>,
    pub ollama_base_url: String,
    pub ollama_model: String,

    // Search
    pub brave_search_api_key: Option<String>,

    // Safety
    pub approval_mode: ApprovalMode,
    pub workspace_root: String,

    // Agent behavior
    pub max_iterations: usize,
    pub tool_timeout_secs: u64,
    pub context_token_budget: usize,

    // Claude Code integration
    pub claude_code_path: Option<String>,
    pub claude_code_automated_timeout_secs: u64,
    pub claude_code_driver_turn_timeout_secs: u64,
    pub claude_code_driver_max_turns: u32,

    // Project instructions
    pub project_instructions: Option<String>,

    // Circuit breaker
    pub circuit_breaker_max_failures: u32,
    pub circuit_breaker_timeout_secs: u64,

    // Verification loop
    pub verify_command: Option<String>,
    pub max_verify_retries: usize,

    // Retry
    pub max_retries: u32,
    pub initial_backoff_ms: u64,
}

impl AppConfig {
    pub fn load() -> Result<Self, AgentError> {
        let approval_str = std::env::var("APPROVAL_MODE").unwrap_or_default();
        let approval_mode = if approval_str.is_empty() {
            ApprovalMode::default()
        } else {
            approval_str.parse()?
        };

        let workspace_root = std::env::var("WORKSPACE_ROOT").unwrap_or_else(|_| ".".to_string());

        let project_instructions = Self::load_project_instructions(&workspace_root);

        Ok(Self {
            openai_api_key: std::env::var("OPENAI_API_KEY").ok(),
            openai_model: std::env::var("OPENAI_MODEL").ok(),
            anthropic_api_key: std::env::var("ANTHROPIC_API_KEY").ok(),
            anthropic_model: std::env::var("ANTHROPIC_MODEL").ok(),
            google_api_key: std::env::var("GOOGLE_API_KEY").ok(),
            google_model: std::env::var("GOOGLE_MODEL").ok(),
            deepseek_api_key: std::env::var("DEEPSEEK_API_KEY").ok(),
            deepseek_model: std::env::var("DEEPSEEK_MODEL").ok(),
            minimax_api_key: std::env::var("MINIMAX_API_KEY").ok(),
            minimax_model: std::env::var("MINIMAX_MODEL").ok(),
            moonshot_api_key: std::env::var("MOONSHOT_API_KEY").ok(),
            moonshot_model: std::env::var("MOONSHOT_MODEL").ok(),
            glm_api_key: std::env::var("GLM_API_KEY").ok(),
            glm_model: std::env::var("GLM_MODEL").ok(),
            openrouter_api_key: std::env::var("OPENROUTER_API_KEY").ok(),
            openrouter_model: std::env::var("OPENROUTER_MODEL").ok(),
            ollama_base_url: std::env::var("OLLAMA_BASE_URL")
                .unwrap_or_else(|_| "http://localhost:11434".to_string()),
            ollama_model: std::env::var("OLLAMA_MODEL").unwrap_or_else(|_| "llama3".to_string()),
            brave_search_api_key: std::env::var("BRAVE_SEARCH_API_KEY").ok(),
            approval_mode,
            workspace_root,
            max_iterations: std::env::var("MAX_ITERATIONS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(25),
            tool_timeout_secs: std::env::var("TOOL_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(120),
            context_token_budget: std::env::var("CONTEXT_TOKEN_BUDGET")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(100_000),
            claude_code_path: std::env::var("CLAUDE_CODE_PATH").ok(),
            claude_code_automated_timeout_secs: std::env::var("CLAUDE_CODE_AUTOMATED_TIMEOUT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(600),
            claude_code_driver_turn_timeout_secs: std::env::var("CLAUDE_CODE_DRIVER_TURN_TIMEOUT")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(180),
            claude_code_driver_max_turns: std::env::var("CLAUDE_CODE_DRIVER_MAX_TURNS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10),
            project_instructions,
            circuit_breaker_max_failures: std::env::var("CIRCUIT_BREAKER_MAX_FAILURES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(5),
            circuit_breaker_timeout_secs: std::env::var("CIRCUIT_BREAKER_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(60),
            verify_command: std::env::var("VERIFY_COMMAND").ok(),
            max_verify_retries: std::env::var("MAX_VERIFY_RETRIES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),
            max_retries: std::env::var("MAX_RETRIES")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),
            initial_backoff_ms: std::env::var("INITIAL_BACKOFF_MS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(1000),
        })
    }

    fn load_project_instructions(workspace_root: &str) -> Option<String> {
        let agents_path = std::path::Path::new(workspace_root).join("AGENTS.md");
        std::fs::read_to_string(agents_path).ok()
    }

    #[cfg(any(test, feature = "bench"))]
    pub fn test_config() -> Self {
        Self {
            openai_api_key: Some("test-key".to_string()),
            openai_model: Some("gpt-4o".to_string()),
            anthropic_api_key: Some("test-key".to_string()),
            anthropic_model: Some("claude-sonnet-4-5-20250929".to_string()),
            google_api_key: None,
            google_model: None,
            deepseek_api_key: None,
            deepseek_model: None,
            minimax_api_key: None,
            minimax_model: None,
            moonshot_api_key: None,
            moonshot_model: None,
            glm_api_key: None,
            glm_model: None,
            openrouter_api_key: None,
            openrouter_model: None,
            ollama_base_url: "http://localhost:11434".to_string(),
            ollama_model: "llama3".to_string(),
            brave_search_api_key: None,
            approval_mode: ApprovalMode::FullAuto,
            workspace_root: ".".to_string(),
            max_iterations: 10,
            tool_timeout_secs: 30,
            context_token_budget: 50_000,
            claude_code_path: None,
            claude_code_automated_timeout_secs: 30,
            claude_code_driver_turn_timeout_secs: 15,
            claude_code_driver_max_turns: 5,
            project_instructions: None,
            circuit_breaker_max_failures: 5,
            circuit_breaker_timeout_secs: 60,
            verify_command: None,
            max_verify_retries: 3,
            max_retries: 3,
            initial_backoff_ms: 1000,
        }
    }
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // Fields read via hot-reload watcher
pub struct HotConfig {
    pub approval_mode: ApprovalMode,
    pub max_iterations: usize,
    pub tool_timeout_secs: u64,
    pub verify_command: Option<String>,
    pub max_verify_retries: usize,
    pub circuit_breaker_max_failures: u32,
    pub circuit_breaker_timeout_secs: u64,
    pub max_retries: u32,
    pub initial_backoff_ms: u64,
}

pub type SharedHotConfig = Arc<RwLock<HotConfig>>;

impl From<&AppConfig> for HotConfig {
    fn from(config: &AppConfig) -> Self {
        Self {
            approval_mode: config.approval_mode,
            max_iterations: config.max_iterations,
            tool_timeout_secs: config.tool_timeout_secs,
            verify_command: config.verify_command.clone(),
            max_verify_retries: config.max_verify_retries,
            circuit_breaker_max_failures: config.circuit_breaker_max_failures,
            circuit_breaker_timeout_secs: config.circuit_breaker_timeout_secs,
            max_retries: config.max_retries,
            initial_backoff_ms: config.initial_backoff_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;

    #[test]
    fn test_approval_mode_default() {
        assert_eq!(ApprovalMode::default(), ApprovalMode::Manual);
    }

    #[test]
    fn test_approval_mode_display() {
        assert_eq!(ApprovalMode::Manual.to_string(), "manual");
        assert_eq!(ApprovalMode::AutoEdit.to_string(), "auto-edit");
        assert_eq!(ApprovalMode::FullAuto.to_string(), "full-auto");
    }

    #[test]
    fn test_approval_mode_from_str() {
        assert_eq!(
            "manual".parse::<ApprovalMode>().unwrap(),
            ApprovalMode::Manual
        );
        assert_eq!(
            "auto-edit".parse::<ApprovalMode>().unwrap(),
            ApprovalMode::AutoEdit
        );
        assert_eq!(
            "autoedit".parse::<ApprovalMode>().unwrap(),
            ApprovalMode::AutoEdit
        );
        assert_eq!(
            "full-auto".parse::<ApprovalMode>().unwrap(),
            ApprovalMode::FullAuto
        );
        assert_eq!(
            "fullauto".parse::<ApprovalMode>().unwrap(),
            ApprovalMode::FullAuto
        );
        assert_eq!(
            "yolo".parse::<ApprovalMode>().unwrap(),
            ApprovalMode::FullAuto
        );
        assert_eq!(
            "MANUAL".parse::<ApprovalMode>().unwrap(),
            ApprovalMode::Manual
        );
    }

    #[test]
    fn test_approval_mode_invalid() {
        let result = "invalid".parse::<ApprovalMode>();
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Unknown approval mode"));
    }

    #[test]
    fn test_approval_mode_serialization() {
        let mode = ApprovalMode::AutoEdit;
        let json = serde_json::to_string(&mode).unwrap();
        let deserialized: ApprovalMode = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized, ApprovalMode::AutoEdit);
    }

    #[test]
    fn test_test_config() {
        let config = AppConfig::test_config();
        assert_eq!(config.approval_mode, ApprovalMode::FullAuto);
        assert_eq!(config.max_iterations, 10);
        assert_eq!(config.tool_timeout_secs, 30);
        assert_eq!(config.context_token_budget, 50_000);
        assert!(config.openai_api_key.is_some());
    }

    #[test]
    fn test_config_clone() {
        let config = AppConfig::test_config();
        let cloned = config.clone();
        assert_eq!(config.approval_mode, cloned.approval_mode);
        assert_eq!(config.max_iterations, cloned.max_iterations);
        assert_eq!(config.workspace_root, cloned.workspace_root);
    }

    #[test]
    fn test_config_debug() {
        let config = AppConfig::test_config();
        let debug = format!("{config:?}");
        assert!(debug.contains("AppConfig"));
        assert!(debug.contains("approval_mode"));
    }

    #[test]
    fn test_load_project_instructions_missing_file() {
        let result = AppConfig::load_project_instructions("/nonexistent/path");
        assert!(result.is_none());
    }

    #[test]
    #[serial]
    fn test_config_load_with_defaults() {
        std::env::remove_var("OPENAI_API_KEY");
        std::env::remove_var("APPROVAL_MODE");
        std::env::remove_var("WORKSPACE_ROOT");
        std::env::remove_var("MAX_ITERATIONS");
        std::env::remove_var("TOOL_TIMEOUT_SECS");
        std::env::remove_var("CONTEXT_TOKEN_BUDGET");
        std::env::remove_var("CLAUDE_CODE_PATH");
        std::env::remove_var("CLAUDE_CODE_AUTOMATED_TIMEOUT");
        std::env::remove_var("CLAUDE_CODE_DRIVER_TURN_TIMEOUT");
        std::env::remove_var("CLAUDE_CODE_DRIVER_MAX_TURNS");
        std::env::remove_var("OLLAMA_BASE_URL");
        std::env::remove_var("OLLAMA_MODEL");

        let config = AppConfig::load().unwrap();
        assert_eq!(config.approval_mode, ApprovalMode::Manual);
        assert_eq!(config.max_iterations, 25);
        assert_eq!(config.tool_timeout_secs, 120);
        assert_eq!(config.context_token_budget, 100_000);
        assert_eq!(config.ollama_base_url, "http://localhost:11434");
        assert_eq!(config.claude_code_automated_timeout_secs, 600);
        assert_eq!(config.claude_code_driver_turn_timeout_secs, 180);
        assert_eq!(config.claude_code_driver_max_turns, 10);
    }

    #[test]
    fn test_hot_config_from_app_config() {
        let config = AppConfig::test_config();
        let hot: HotConfig = HotConfig::from(&config);
        assert_eq!(hot.approval_mode, config.approval_mode);
        assert_eq!(hot.max_iterations, config.max_iterations);
        assert_eq!(hot.tool_timeout_secs, config.tool_timeout_secs);
        assert_eq!(hot.verify_command, config.verify_command);
        assert_eq!(hot.max_verify_retries, config.max_verify_retries);
        assert_eq!(
            hot.circuit_breaker_max_failures,
            config.circuit_breaker_max_failures
        );
        assert_eq!(
            hot.circuit_breaker_timeout_secs,
            config.circuit_breaker_timeout_secs
        );
        assert_eq!(hot.max_retries, config.max_retries);
        assert_eq!(hot.initial_backoff_ms, config.initial_backoff_ms);
    }

    #[test]
    fn test_hot_config_clone() {
        let config = AppConfig::test_config();
        let hot: HotConfig = HotConfig::from(&config);
        let cloned = hot.clone();
        assert_eq!(cloned.max_iterations, hot.max_iterations);
        assert_eq!(cloned.max_retries, hot.max_retries);
        assert_eq!(cloned.initial_backoff_ms, hot.initial_backoff_ms);
    }

    #[test]
    fn test_config_has_retry_fields() {
        let config = AppConfig::test_config();
        assert_eq!(config.max_retries, 3);
        assert_eq!(config.initial_backoff_ms, 1000);
    }

    #[test]
    #[serial]
    fn test_config_load_with_env_vars() {
        std::env::set_var("APPROVAL_MODE", "auto-edit");
        std::env::set_var("MAX_ITERATIONS", "50");
        std::env::set_var("TOOL_TIMEOUT_SECS", "60");

        let config = AppConfig::load().unwrap();
        assert_eq!(config.approval_mode, ApprovalMode::AutoEdit);
        assert_eq!(config.max_iterations, 50);
        assert_eq!(config.tool_timeout_secs, 60);

        std::env::remove_var("APPROVAL_MODE");
        std::env::remove_var("MAX_ITERATIONS");
        std::env::remove_var("TOOL_TIMEOUT_SECS");
        std::env::remove_var("CLAUDE_CODE_AUTOMATED_TIMEOUT");
        std::env::remove_var("CLAUDE_CODE_DRIVER_TURN_TIMEOUT");
        std::env::remove_var("CLAUDE_CODE_DRIVER_MAX_TURNS");
    }
}
