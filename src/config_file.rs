use serde::Deserialize;
use std::path::PathBuf;

use crate::config::{AppConfig, HotConfig};

#[derive(Debug, Default, Deserialize)]
pub struct FileConfig {
    #[serde(default)]
    pub agent: AgentSection,
    #[serde(default)]
    pub providers: ProvidersSection,
    #[serde(default)]
    pub circuit_breaker: CircuitBreakerSection,
    #[serde(default)]
    pub verify: VerifySection,
    #[serde(default)]
    pub retry: RetrySection,
}

#[derive(Debug, Default, Deserialize)]
pub struct AgentSection {
    pub max_iterations: Option<usize>,
    pub approval_mode: Option<String>,
    pub tool_timeout_secs: Option<u64>,
    pub context_token_budget: Option<usize>,
    pub workspace_root: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[allow(dead_code)] // Deserialized from config file
pub struct ProvidersSection {
    pub default: Option<String>,
    pub openai_model: Option<String>,
    pub anthropic_model: Option<String>,
    pub google_model: Option<String>,
    pub deepseek_model: Option<String>,
    pub ollama_model: Option<String>,
    pub ollama_base_url: Option<String>,
    pub minimax_model: Option<String>,
    pub moonshot_model: Option<String>,
    pub glm_model: Option<String>,
    pub openrouter_model: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct CircuitBreakerSection {
    pub max_failures: Option<u32>,
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
pub struct VerifySection {
    pub command: Option<String>,
    pub max_retries: Option<usize>,
}

#[derive(Debug, Default, Deserialize)]
pub struct RetrySection {
    pub max_retries: Option<u32>,
    pub initial_backoff_ms: Option<u64>,
}

impl FileConfig {
    /// Load config from the default location: ~/.config/rust-cli-agent/config.toml
    pub fn load_default() -> Option<Self> {
        let config_dir = dirs::config_dir()?;
        let config_path = config_dir.join("rust-cli-agent").join("config.toml");
        Self::load_from(&config_path)
    }

    /// Load config from a specific path
    pub fn load_from(path: &PathBuf) -> Option<Self> {
        let content = std::fs::read_to_string(path).ok()?;
        toml::from_str(&content).ok()
    }

    /// Apply file config as defaults to an AppConfig (env vars override file config)
    pub fn apply_to(&self, config: &mut AppConfig) {
        // Agent section
        if let Some(max_iter) = self.agent.max_iterations {
            if std::env::var("MAX_ITERATIONS").is_err() {
                config.max_iterations = max_iter;
            }
        }
        if let Some(ref mode) = self.agent.approval_mode {
            if std::env::var("APPROVAL_MODE").is_err() {
                if let Ok(parsed) = mode.parse() {
                    config.approval_mode = parsed;
                }
            }
        }
        if let Some(timeout) = self.agent.tool_timeout_secs {
            if std::env::var("TOOL_TIMEOUT_SECS").is_err() {
                config.tool_timeout_secs = timeout;
            }
        }
        if let Some(budget) = self.agent.context_token_budget {
            if std::env::var("CONTEXT_TOKEN_BUDGET").is_err() {
                config.context_token_budget = budget;
            }
        }
        if let Some(ref root) = self.agent.workspace_root {
            if std::env::var("WORKSPACE_ROOT").is_err() {
                config.workspace_root = root.clone();
            }
        }

        // Providers section
        if let Some(ref model) = self.providers.openai_model {
            if config.openai_model.is_none() {
                config.openai_model = Some(model.clone());
            }
        }
        if let Some(ref model) = self.providers.anthropic_model {
            if config.anthropic_model.is_none() {
                config.anthropic_model = Some(model.clone());
            }
        }
        if let Some(ref model) = self.providers.google_model {
            if config.google_model.is_none() {
                config.google_model = Some(model.clone());
            }
        }
        if let Some(ref model) = self.providers.deepseek_model {
            if config.deepseek_model.is_none() {
                config.deepseek_model = Some(model.clone());
            }
        }
        if let Some(ref model) = self.providers.ollama_model {
            if std::env::var("OLLAMA_MODEL").is_err() {
                config.ollama_model = model.clone();
            }
        }
        if let Some(ref url) = self.providers.ollama_base_url {
            if std::env::var("OLLAMA_BASE_URL").is_err() {
                config.ollama_base_url = url.clone();
            }
        }
        if let Some(ref model) = self.providers.minimax_model {
            if config.minimax_model.is_none() {
                config.minimax_model = Some(model.clone());
            }
        }
        if let Some(ref model) = self.providers.moonshot_model {
            if config.moonshot_model.is_none() {
                config.moonshot_model = Some(model.clone());
            }
        }
        if let Some(ref model) = self.providers.glm_model {
            if config.glm_model.is_none() {
                config.glm_model = Some(model.clone());
            }
        }
        if let Some(ref model) = self.providers.openrouter_model {
            if config.openrouter_model.is_none() {
                config.openrouter_model = Some(model.clone());
            }
        }

        // Circuit breaker section
        if let Some(max_failures) = self.circuit_breaker.max_failures {
            if std::env::var("CIRCUIT_BREAKER_MAX_FAILURES").is_err() {
                config.circuit_breaker_max_failures = max_failures;
            }
        }
        if let Some(timeout) = self.circuit_breaker.timeout_secs {
            if std::env::var("CIRCUIT_BREAKER_TIMEOUT_SECS").is_err() {
                config.circuit_breaker_timeout_secs = timeout;
            }
        }

        // Verify section
        if let Some(ref cmd) = self.verify.command {
            if config.verify_command.is_none() {
                config.verify_command = Some(cmd.clone());
            }
        }
        if let Some(retries) = self.verify.max_retries {
            if std::env::var("MAX_VERIFY_RETRIES").is_err() {
                config.max_verify_retries = retries;
            }
        }

        // Retry section
        if let Some(max_retries) = self.retry.max_retries {
            if std::env::var("MAX_RETRIES").is_err() {
                config.max_retries = max_retries;
            }
        }
        if let Some(backoff) = self.retry.initial_backoff_ms {
            if std::env::var("INITIAL_BACKOFF_MS").is_err() {
                config.initial_backoff_ms = backoff;
            }
        }
    }

    pub fn to_hot_config(&self) -> HotConfig {
        HotConfig {
            approval_mode: self
                .agent
                .approval_mode
                .as_deref()
                .and_then(|s| s.parse().ok())
                .unwrap_or_default(),
            max_iterations: self.agent.max_iterations.unwrap_or(25),
            tool_timeout_secs: self.agent.tool_timeout_secs.unwrap_or(120),
            verify_command: self.verify.command.clone(),
            max_verify_retries: self.verify.max_retries.unwrap_or(3),
            circuit_breaker_max_failures: self.circuit_breaker.max_failures.unwrap_or(5),
            circuit_breaker_timeout_secs: self.circuit_breaker.timeout_secs.unwrap_or(60),
            max_retries: self.retry.max_retries.unwrap_or(3),
            initial_backoff_ms: self.retry.initial_backoff_ms.unwrap_or(1000),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_empty_config() {
        let config: FileConfig = toml::from_str("").unwrap();
        assert!(config.agent.max_iterations.is_none());
        assert!(config.providers.default.is_none());
    }

    #[test]
    fn test_parse_full_config() {
        let toml_str = r#"
[agent]
max_iterations = 30
approval_mode = "auto-edit"

[providers]
default = "claude"
anthropic_model = "claude-opus-4-5"

[circuit_breaker]
max_failures = 3
timeout_secs = 30

[verify]
command = "cargo test"
max_retries = 5
"#;
        let config: FileConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.agent.max_iterations, Some(30));
        assert_eq!(config.agent.approval_mode.as_deref(), Some("auto-edit"));
        assert_eq!(config.providers.default.as_deref(), Some("claude"));
        assert_eq!(
            config.providers.anthropic_model.as_deref(),
            Some("claude-opus-4-5")
        );
        assert_eq!(config.circuit_breaker.max_failures, Some(3));
        assert_eq!(config.verify.command.as_deref(), Some("cargo test"));
        assert_eq!(config.verify.max_retries, Some(5));
    }

    #[test]
    fn test_apply_to_config() {
        let toml_str = r#"
[agent]
max_iterations = 50

[verify]
command = "cargo test"
max_retries = 5
"#;
        let file_config: FileConfig = toml::from_str(toml_str).unwrap();
        let mut config = AppConfig::test_config();

        // Clear env vars that would override
        std::env::remove_var("MAX_ITERATIONS");
        std::env::remove_var("MAX_VERIFY_RETRIES");

        file_config.apply_to(&mut config);
        assert_eq!(config.max_iterations, 50);
        assert_eq!(config.verify_command.as_deref(), Some("cargo test"));
        assert_eq!(config.max_verify_retries, 5);
    }

    #[test]
    fn test_parse_config_with_retry_section() {
        let toml_str = r#"
[retry]
max_retries = 5
initial_backoff_ms = 2000
"#;
        let config: FileConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.retry.max_retries, Some(5));
        assert_eq!(config.retry.initial_backoff_ms, Some(2000));
    }

    #[test]
    fn test_apply_retry_config() {
        let toml_str = r#"
[retry]
max_retries = 7
initial_backoff_ms = 500
"#;
        let file_config: FileConfig = toml::from_str(toml_str).unwrap();
        let mut config = AppConfig::test_config();

        std::env::remove_var("MAX_RETRIES");
        std::env::remove_var("INITIAL_BACKOFF_MS");

        file_config.apply_to(&mut config);
        assert_eq!(config.max_retries, 7);
        assert_eq!(config.initial_backoff_ms, 500);
    }

    #[test]
    fn test_to_hot_config() {
        let toml_str = r#"
[agent]
max_iterations = 40
approval_mode = "full-auto"
tool_timeout_secs = 90

[circuit_breaker]
max_failures = 10
timeout_secs = 120

[verify]
command = "cargo test"
max_retries = 4

[retry]
max_retries = 6
initial_backoff_ms = 750
"#;
        let file_config: FileConfig = toml::from_str(toml_str).unwrap();
        let hot = file_config.to_hot_config();
        assert_eq!(hot.max_iterations, 40);
        assert_eq!(hot.tool_timeout_secs, 90);
        assert_eq!(hot.circuit_breaker_max_failures, 10);
        assert_eq!(hot.circuit_breaker_timeout_secs, 120);
        assert_eq!(hot.verify_command.as_deref(), Some("cargo test"));
        assert_eq!(hot.max_verify_retries, 4);
        assert_eq!(hot.max_retries, 6);
        assert_eq!(hot.initial_backoff_ms, 750);
    }

    #[test]
    fn test_load_nonexistent() {
        let result = FileConfig::load_from(&PathBuf::from("/nonexistent/config.toml"));
        assert!(result.is_none());
    }
}
