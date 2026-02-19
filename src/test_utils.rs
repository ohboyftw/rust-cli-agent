//! Shared test utilities for unit tests and benchmarks.
//!
//! Gated on `#[cfg(any(test, feature = "bench"))]` so benchmarks can use
//! `MockLLMClient` and `make_test_agent` without duplicating them.

#![cfg(any(test, feature = "bench"))]

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use regex::Regex;

use crate::{
    agent::ReactAgent,
    config::{AppConfig, ApprovalMode},
    cost_tracker::CostTracker,
    error::AgentError,
    llm::{AIResponse, LLMClient, Message, ModelInfo, ToolCall, ToolDefinition, ToolUseResponse},
    safety::SafetyGuard,
    tools::ToolRegistry,
};

/// A mock LLM client that returns pre-configured responses in order.
pub struct MockLLMClient {
    responses: Mutex<Vec<String>>,
}

#[allow(dead_code)] // Used by integration tests
impl MockLLMClient {
    pub fn new(responses: Vec<&str>) -> Self {
        Self {
            responses: Mutex::new(responses.into_iter().map(String::from).collect()),
        }
    }

    pub fn from_strings(responses: Vec<String>) -> Self {
        Self {
            responses: Mutex::new(responses),
        }
    }
}

#[async_trait]
impl LLMClient for MockLLMClient {
    async fn generate(&self, _prompt: &str) -> Result<AIResponse, AgentError> {
        let mut responses = self.responses.lock().unwrap();
        let content = if responses.is_empty() {
            r#"{"thought": "done", "action": "finish", "summary": "fallback finish"}"#.to_string()
        } else {
            responses.remove(0)
        };
        Ok(AIResponse {
            content,
            input_tokens: 100,
            output_tokens: 50,
            cost: 0.001,
            model: "mock".to_string(),
            provider: "Mock".to_string(),
        })
    }

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.generate(prompt).await
    }

    fn get_model_info(&self) -> ModelInfo {
        ModelInfo {
            name: "mock".to_string(),
            input_cost_per_token: 0.0,
            output_cost_per_token: 0.0,
        }
    }

    fn calculate_cost(&self, _input: u32, _output: u32) -> f64 {
        0.0
    }
}

/// Create a test agent with an empty tool registry.
#[allow(dead_code)] // Used by integration tests
pub fn make_test_agent(responses: Vec<&str>) -> ReactAgent {
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(responses));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    ReactAgent::new(llm, registry, safety, config, cost_tracker)
}

/// Create a test agent with the full default tool registry.
#[allow(dead_code)]
pub fn make_agent_with_tools(responses: Vec<&str>) -> ReactAgent {
    make_agent_with_tools_in(responses, std::env::temp_dir())
}

/// Create a test agent with tools rooted at a specific workspace path.
#[allow(dead_code)]
pub fn make_agent_with_tools_in(
    responses: Vec<&str>,
    workspace: impl Into<std::path::PathBuf>,
) -> ReactAgent {
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(responses));
    let registry = crate::tools::create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, workspace.into());

    ReactAgent::new(llm, registry, safety, config, cost_tracker)
}

// ==========================================================================
// ScriptedLLMClient — pattern-matching mock for scenario tests
// ==========================================================================

/// A single rule: if the prompt matches the regex, return the response.
pub struct ScriptedRule {
    pattern: Regex,
    response: String,
    max_uses: Option<usize>,
    use_count: Mutex<usize>,
}

impl ScriptedRule {
    /// Create a rule that matches once and is then exhausted.
    pub fn once(pattern: &str, response: &str) -> Self {
        Self {
            pattern: Regex::new(pattern).expect("invalid regex in ScriptedRule"),
            response: response.to_string(),
            max_uses: Some(1),
            use_count: Mutex::new(0),
        }
    }

    /// Create a rule that matches unlimited times.
    pub fn always(pattern: &str, response: &str) -> Self {
        Self {
            pattern: Regex::new(pattern).expect("invalid regex in ScriptedRule"),
            response: response.to_string(),
            max_uses: None,
            use_count: Mutex::new(0),
        }
    }

    /// Create a rule that matches up to `n` times.
    pub fn times(pattern: &str, response: &str, n: usize) -> Self {
        Self {
            pattern: Regex::new(pattern).expect("invalid regex in ScriptedRule"),
            response: response.to_string(),
            max_uses: Some(n),
            use_count: Mutex::new(0),
        }
    }

    fn try_match(&self, prompt: &str) -> Option<String> {
        if !self.pattern.is_match(prompt) {
            return None;
        }
        let mut count = self.use_count.lock().unwrap();
        if let Some(max) = self.max_uses {
            if *count >= max {
                return None;
            }
        }
        *count += 1;
        Some(self.response.clone())
    }
}

/// Pattern-matching LLM mock. Rules are tried in order; first match wins.
/// When no rule matches, returns a fallback "finish" response.
/// Records all prompts for assertion via `assert_prompt_seen`.
pub struct ScriptedLLMClient {
    rules: Vec<ScriptedRule>,
    call_log: Mutex<Vec<String>>,
}

impl ScriptedLLMClient {
    pub fn new(rules: Vec<ScriptedRule>) -> Self {
        Self {
            rules,
            call_log: Mutex::new(Vec::new()),
        }
    }

    /// Assert that at least one prompt sent to this client matched `pattern`.
    pub fn assert_prompt_seen(&self, pattern: &str) {
        let re = Regex::new(pattern).expect("invalid regex in assert_prompt_seen");
        let log = self.call_log.lock().unwrap();
        assert!(
            log.iter().any(|p| re.is_match(p)),
            "No prompt matched pattern '{}'. Prompts seen:\n{}",
            pattern,
            log.iter()
                .enumerate()
                .map(|(i, p)| format!("  [{}] {}", i, &p[..p.len().min(120)]))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    /// Get the number of calls made to this client.
    pub fn call_count(&self) -> usize {
        self.call_log.lock().unwrap().len()
    }

    fn match_prompt(&self, prompt: &str) -> String {
        {
            let mut log = self.call_log.lock().unwrap();
            log.push(prompt.to_string());
        }
        for rule in &self.rules {
            if let Some(response) = rule.try_match(prompt) {
                return response;
            }
        }
        // Fallback: finish action
        r#"{"thought":"no matching rule","action":"finish","summary":"fallback finish"}"#
            .to_string()
    }
}

#[async_trait]
impl LLMClient for ScriptedLLMClient {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        let content = self.match_prompt(prompt);
        Ok(AIResponse {
            content,
            input_tokens: 100,
            output_tokens: 50,
            cost: 0.001,
            model: "scripted".to_string(),
            provider: "Scripted".to_string(),
        })
    }

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.generate(prompt).await
    }

    fn get_model_info(&self) -> ModelInfo {
        ModelInfo {
            name: "scripted".to_string(),
            input_cost_per_token: 0.0,
            output_cost_per_token: 0.0,
        }
    }

    fn calculate_cost(&self, _input: u32, _output: u32) -> f64 {
        0.0
    }
}

/// Create an agent with a ScriptedLLMClient and full tool registry.
#[allow(dead_code)]
pub fn make_scripted_agent_in(
    rules: Vec<ScriptedRule>,
    workspace: impl Into<std::path::PathBuf>,
) -> (ReactAgent, Arc<ScriptedLLMClient>) {
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(ScriptedLLMClient::new(rules));
    let registry = crate::tools::create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, workspace.into());

    let agent = ReactAgent::new(llm.clone(), registry, safety, config, cost_tracker);
    (agent, llm)
}

// ==========================================================================
// NativeToolScriptedClient — tests the native tool-use code path
// ==========================================================================

/// A mock client that returns pre-scripted `ToolUseResponse` objects and
/// reports `supports_native_tools() -> true`, exercising the native tool-use
/// code path that Claude/OpenAI/Gemini use in production.
pub struct NativeToolScriptedClient {
    responses: Mutex<Vec<ToolUseResponse>>,
    call_log: Mutex<Vec<String>>,
}

#[allow(dead_code)]
impl NativeToolScriptedClient {
    pub fn new(responses: Vec<ToolUseResponse>) -> Self {
        Self {
            responses: Mutex::new(responses),
            call_log: Mutex::new(Vec::new()),
        }
    }

    pub fn call_count(&self) -> usize {
        self.call_log.lock().unwrap().len()
    }
}

#[async_trait]
impl LLMClient for NativeToolScriptedClient {
    async fn generate(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.call_log.lock().unwrap().push(prompt.to_string());
        Ok(AIResponse {
            content: "native tool client — use generate_with_tools_messages".to_string(),
            input_tokens: 100,
            output_tokens: 50,
            cost: 0.001,
            model: "native-scripted".to_string(),
            provider: "NativeScripted".to_string(),
        })
    }

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.generate(prompt).await
    }

    fn get_model_info(&self) -> ModelInfo {
        ModelInfo {
            name: "native-scripted".to_string(),
            input_cost_per_token: 0.0,
            output_cost_per_token: 0.0,
        }
    }

    fn calculate_cost(&self, _input: u32, _output: u32) -> f64 {
        0.0
    }

    fn supports_native_tools(&self) -> bool {
        true
    }

    async fn generate_with_tools_messages(
        &self,
        messages: &[Message],
        _tools: &[ToolDefinition],
    ) -> Result<ToolUseResponse, AgentError> {
        // Log the last user message for debugging
        if let Some(last) = messages.last() {
            self.call_log.lock().unwrap().push(last.content.clone());
        }

        let mut responses = self.responses.lock().unwrap();
        if responses.is_empty() {
            // Fallback: text-only finish response
            Ok(ToolUseResponse {
                thinking: Some("no more scripted responses".to_string()),
                tool_call: None,
                tool_calls: vec![],
                text_content: Some("Task completed".to_string()),
                input_tokens: 100,
                output_tokens: 50,
                cost: 0.001,
                model: "native-scripted".to_string(),
                provider: "NativeScripted".to_string(),
            })
        } else {
            Ok(responses.remove(0))
        }
    }
}

/// Helper to build a ToolUseResponse with a tool call.
pub fn tool_response(name: &str, args: serde_json::Value) -> ToolUseResponse {
    let tc = ToolCall {
        id: Some(uuid::Uuid::new_v4().to_string()),
        name: name.to_string(),
        arguments: args,
    };
    ToolUseResponse {
        thinking: Some("scripted thought".to_string()),
        tool_call: Some(tc.clone()),
        tool_calls: vec![tc],
        text_content: None,
        input_tokens: 100,
        output_tokens: 50,
        cost: 0.001,
        model: "native-scripted".to_string(),
        provider: "NativeScripted".to_string(),
    }
}

/// Helper to build a text-only ToolUseResponse (finish response).
pub fn text_response(text: &str) -> ToolUseResponse {
    ToolUseResponse {
        thinking: Some("done".to_string()),
        tool_call: None,
        tool_calls: vec![],
        text_content: Some(text.to_string()),
        input_tokens: 100,
        output_tokens: 50,
        cost: 0.001,
        model: "native-scripted".to_string(),
        provider: "NativeScripted".to_string(),
    }
}

// ==========================================================================
// Tests for test utilities
// ==========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_scripted_client_matches_patterns() {
        let client = ScriptedLLMClient::new(vec![
            ScriptedRule::once(
                r"compile.*error",
                r#"{"thought":"t","action":"ReadFile","parameters":{"path":"main.rs"}}"#,
            ),
            ScriptedRule::once(
                r"not a number",
                r#"{"thought":"t","action":"finish","summary":"fixed"}"#,
            ),
        ]);

        let r1 = client.generate("fix the compile error").await.unwrap();
        assert!(r1.content.contains("ReadFile"));

        let r2 = client
            .generate("file contains: not a number")
            .await
            .unwrap();
        assert!(r2.content.contains("finish"));

        // Exhausted rule — falls back to finish
        let r3 = client.generate("compile error again").await.unwrap();
        assert!(r3.content.contains("fallback"));

        client.assert_prompt_seen(r"compile");
        assert_eq!(client.call_count(), 3);
    }

    #[tokio::test]
    async fn test_scripted_rule_always() {
        let client = ScriptedLLMClient::new(vec![ScriptedRule::always(
            r"hello",
            r#"{"thought":"t","action":"finish","summary":"hi"}"#,
        )]);

        // Should match every time
        for _ in 0..5 {
            let r = client.generate("hello world").await.unwrap();
            assert!(r.content.contains("finish"));
        }
        assert_eq!(client.call_count(), 5);
    }

    #[tokio::test]
    async fn test_scripted_rule_times() {
        let client = ScriptedLLMClient::new(vec![ScriptedRule::times(
            r"retry",
            r#"{"thought":"t","action":"RunCommand","parameters":{"command":"cargo test"}}"#,
            2,
        )]);

        let r1 = client.generate("retry please").await.unwrap();
        assert!(r1.content.contains("RunCommand"));

        let r2 = client.generate("retry again").await.unwrap();
        assert!(r2.content.contains("RunCommand"));

        // Third time: exhausted
        let r3 = client.generate("retry once more").await.unwrap();
        assert!(r3.content.contains("fallback"));
    }

    #[tokio::test]
    async fn test_native_tool_scripted_client() {
        let client = NativeToolScriptedClient::new(vec![
            tool_response("ReadFile", serde_json::json!({"path": "test.rs"})),
            text_response("done"),
        ]);
        assert!(client.supports_native_tools());

        let r = client.generate_with_tools_messages(&[], &[]).await.unwrap();
        assert_eq!(r.tool_call.unwrap().name, "ReadFile");

        let r2 = client.generate_with_tools_messages(&[], &[]).await.unwrap();
        assert!(r2.tool_call.is_none());
        assert_eq!(r2.text_content.unwrap(), "done");
    }

    #[tokio::test]
    async fn test_native_tool_client_fallback_when_exhausted() {
        let client = NativeToolScriptedClient::new(vec![]);
        let r = client.generate_with_tools_messages(&[], &[]).await.unwrap();
        assert!(r.tool_call.is_none());
        assert_eq!(r.text_content.unwrap(), "Task completed");
    }

    #[test]
    fn test_tool_response_helper() {
        let r = tool_response(
            "WriteFile",
            serde_json::json!({"path": "a.txt", "content": "hi"}),
        );
        assert!(r.tool_call.is_some());
        assert_eq!(r.tool_call.unwrap().name, "WriteFile");
        assert_eq!(r.tool_calls.len(), 1);
    }

    #[test]
    fn test_text_response_helper() {
        let r = text_response("all done");
        assert!(r.tool_call.is_none());
        assert_eq!(r.text_content.unwrap(), "all done");
    }
}
