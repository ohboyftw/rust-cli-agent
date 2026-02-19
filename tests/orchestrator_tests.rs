// Integration tests for the v2 ReactAgent and supporting types.
// Replaces old orchestrator_tests.rs from v1.

use async_trait::async_trait;
use cli_coding_agent::{
    config::{AppConfig, ApprovalMode},
    cost_tracker::CostTracker,
    error::AgentError,
    event::{Event, EventKind, EventStream},
    llm::{AIResponse, LLMClient, ModelInfo},
    safety::SafetyGuard,
    session::Session,
    tools::ToolRegistry,
    ReactAgent,
};
use std::sync::{Arc, Mutex};

// Mock LLM client for integration testing
#[derive(Clone)]
struct MockLLMClient {
    responses: Arc<Mutex<Vec<String>>>,
    call_count: Arc<Mutex<usize>>,
}

impl MockLLMClient {
    fn new(responses: Vec<String>) -> Self {
        Self {
            responses: Arc::new(Mutex::new(responses)),
            call_count: Arc::new(Mutex::new(0)),
        }
    }

    fn get_call_count(&self) -> usize {
        *self.call_count.lock().unwrap()
    }
}

#[async_trait]
impl LLMClient for MockLLMClient {
    async fn generate(&self, _prompt: &str) -> Result<AIResponse, AgentError> {
        let mut count = self.call_count.lock().unwrap();
        let responses = self.responses.lock().unwrap();

        if *count < responses.len() {
            let response = responses[*count].clone();
            *count += 1;
            Ok(AIResponse {
                content: response,
                input_tokens: 100,
                output_tokens: 50,
                cost: 0.001,
                model: "mock-model".to_string(),
                provider: "Mock".to_string(),
            })
        } else {
            // Fallback: auto-finish so tests don't hang
            Ok(AIResponse {
                content: r#"{"thought": "done", "action": "finish", "summary": "fallback finish"}"#
                    .to_string(),
                input_tokens: 10,
                output_tokens: 10,
                cost: 0.0001,
                model: "mock-model".to_string(),
                provider: "Mock".to_string(),
            })
        }
    }

    async fn generate_json(&self, prompt: &str) -> Result<AIResponse, AgentError> {
        self.generate(prompt).await
    }

    fn get_model_info(&self) -> ModelInfo {
        ModelInfo {
            name: "mock-model".to_string(),
            input_cost_per_token: 0.00001,
            output_cost_per_token: 0.00002,
        }
    }

    fn calculate_cost(&self, input_tokens: u32, output_tokens: u32) -> f64 {
        (input_tokens as f64 * 0.00001) + (output_tokens as f64 * 0.00002)
    }
}

fn test_config() -> AppConfig {
    AppConfig {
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

#[tokio::test]
async fn test_react_agent_finish_immediately() {
    let config = Arc::new(test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let mock_client = Arc::new(MockLLMClient::new(vec![
        r#"{"thought": "Nothing to do", "action": "finish", "summary": "Task completed successfully"}"#.to_string(),
    ]));

    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(mock_client.clone(), registry, safety, config, cost_tracker);
    let result = agent.run("say hello").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "Task completed successfully");
    assert_eq!(mock_client.get_call_count(), 1);
}

#[tokio::test]
async fn test_react_agent_with_tool_call() {
    let dir = tempfile::TempDir::new().unwrap();
    let file_path = dir.path().join("test_content.txt");
    std::fs::write(&file_path, "file content here").unwrap();
    let path = file_path.to_str().unwrap();

    let config = Arc::new(test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let mock_client = Arc::new(MockLLMClient::new(vec![
        format!(
            r#"{{"thought": "Read the file", "action": "ReadFile", "parameters": {{"path": "{}"}}}}"#,
            path.replace('\\', "\\\\")
        ),
        r#"{"thought": "Done", "action": "finish", "summary": "Read file successfully"}"#
            .to_string(),
    ]));

    let registry = cli_coding_agent::tools::create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());

    let mut agent = ReactAgent::new(mock_client.clone(), registry, safety, config, cost_tracker);
    let result = agent.run("read a file").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "Read file successfully");
    assert_eq!(mock_client.get_call_count(), 2);

    // Verify tool was invoked
    let tool_results = agent.events().filter_tool_results();
    assert_eq!(tool_results.len(), 1);
}

#[tokio::test]
async fn test_react_agent_max_iterations() {
    let config = Arc::new(test_config());
    let cost_tracker = Arc::new(CostTracker::new());

    // Agent that never finishes - always calls ListFiles
    let responses: Vec<String> = (0..15)
        .map(|_| {
            r#"{"thought": "keep going", "action": "ListFiles", "parameters": {"path": "."}}"#
                .to_string()
        })
        .collect();

    let mock_client = Arc::new(MockLLMClient::new(responses));
    let registry = cli_coding_agent::tools::create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(mock_client, registry, safety, config, cost_tracker);
    let result = agent.run("infinite task").await;

    assert!(result.is_err());
    match result.unwrap_err() {
        AgentError::MaxIterationsReached(n) => assert_eq!(n, 10),
        e => panic!("Expected MaxIterationsReached, got {e:?}"),
    }
}

#[tokio::test]
async fn test_react_agent_cost_tracking() {
    let config = Arc::new(test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let mock_client = Arc::new(MockLLMClient::new(vec![
        r#"{"thought": "done", "action": "finish", "summary": "quick task"}"#.to_string(),
    ]));

    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(mock_client, registry, safety, config, cost_tracker.clone());
    agent.run("track costs").await.unwrap();

    assert!(cost_tracker.get_total_cost() > 0.0);
}

#[tokio::test]
async fn test_react_agent_tool_error_continues() {
    let dir = tempfile::TempDir::new().unwrap();
    let nonexistent = dir.path().join("nonexistent_agent_test_file.txt");
    let nonexistent_str = nonexistent.to_str().unwrap();

    let config = Arc::new(test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let mock_client = Arc::new(MockLLMClient::new(vec![
        format!(
            r#"{{"thought": "Read nonexistent", "action": "ReadFile", "parameters": {{"path": "{}"}}}}"#,
            nonexistent_str.replace('\\', "\\\\")
        ),
        r#"{"thought": "That failed, finish", "action": "finish", "summary": "Handled error gracefully"}"#.to_string(),
    ]));

    let registry = cli_coding_agent::tools::create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());

    let mut agent = ReactAgent::new(mock_client, registry, safety, config, cost_tracker);
    let result = agent.run("handle errors").await;
    assert!(result.is_ok());

    // Should have an error in the tool results
    let tool_results = agent.events().filter_tool_results();
    assert_eq!(tool_results.len(), 1);
    match &tool_results[0].kind {
        EventKind::ToolResult { success, .. } => assert!(!success),
        _ => panic!("Expected ToolResult"),
    }
}

#[tokio::test]
async fn test_react_agent_json_parsing_lenient() {
    let config = Arc::new(test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let mock_client = Arc::new(MockLLMClient::new(vec![
        "```json\n{\"thought\": \"in fences\", \"action\": \"finish\", \"summary\": \"parsed fences\"}\n```".to_string(),
    ]));

    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(mock_client, registry, safety, config, cost_tracker);
    let result = agent.run("parse fences").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "parsed fences");
}

#[test]
fn test_mock_llm_client_behavior() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let responses = vec!["First response".to_string(), "Second response".to_string()];

    let client = MockLLMClient::new(responses);

    rt.block_on(async {
        let result1 = client.generate("prompt1").await;
        assert!(result1.is_ok());
        assert_eq!(result1.unwrap().content, "First response");
        assert_eq!(client.get_call_count(), 1);

        let result2 = client.generate("prompt2").await;
        assert!(result2.is_ok());
        assert_eq!(result2.unwrap().content, "Second response");
        assert_eq!(client.get_call_count(), 2);

        // Third call returns fallback finish
        let result3 = client.generate("prompt3").await;
        assert!(result3.is_ok());
        assert!(result3.unwrap().content.contains("fallback finish"));
    });
}

#[test]
fn test_mock_llm_client_clone() {
    let client = MockLLMClient::new(vec!["Test".to_string()]);
    let cloned = client.clone();

    assert_eq!(client.get_call_count(), 0);
    assert_eq!(cloned.get_call_count(), 0);
}

#[test]
fn test_session_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.json");

    let mut session = Session::new("test integration goal");
    session.events.push(Event::thought("thinking..."));
    session
        .events
        .push(Event::tool_result("ReadFile", true, "file content"));
    session.save(&path).unwrap();

    let loaded = Session::load(&path).unwrap();
    assert_eq!(loaded.id, session.id);
    assert_eq!(loaded.goal, "test integration goal");
    assert_eq!(loaded.events.len(), 2);
}

#[test]
fn test_event_stream_filtering() {
    let mut stream = EventStream::new();
    stream.push(Event::new(EventKind::UserGoal {
        goal: "test".to_string(),
    }));
    stream.push(Event::thought("thought 1"));
    stream.push(Event::tool_result("ReadFile", true, "ok"));
    stream.push(Event::tool_result("WriteFile", false, "error"));
    stream.push(Event::error("something went wrong"));
    stream.push(Event::goal_complete("all done"));

    assert_eq!(stream.len(), 6);
    assert_eq!(stream.filter_thoughts().len(), 1);
    assert_eq!(stream.filter_tool_results().len(), 2);
    assert_eq!(stream.filter_errors().len(), 1);
}
