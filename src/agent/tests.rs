use super::*;
use crate::config::ApprovalMode;
use crate::llm::{AIResponse, ModelInfo};
use crate::safety::{ApprovalDecision, ApprovalHandler};
use async_trait::async_trait;
use std::sync::Mutex;

struct MockApprovalHandler {
    decision: ApprovalDecision,
}

#[async_trait]
impl ApprovalHandler for MockApprovalHandler {
    async fn request_approval(&self, _: &str, _: &str) -> ApprovalDecision {
        self.decision.clone()
    }
}

struct MockLLMClient {
    responses: Mutex<Vec<String>>,
}

impl MockLLMClient {
    fn new(responses: Vec<&str>) -> Self {
        Self {
            responses: Mutex::new(responses.into_iter().map(String::from).collect()),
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

fn make_test_agent(responses: Vec<&str>) -> ReactAgent {
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(responses));
    let registry = ToolRegistry::new(); // Empty registry for most tests
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    ReactAgent::new(llm, registry, safety, config, cost_tracker)
}

fn make_agent_with_tools(responses: Vec<&str>) -> ReactAgent {
    make_agent_with_tools_in(responses, std::env::temp_dir())
}

fn make_agent_with_tools_in(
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

#[tokio::test]
async fn test_react_agent_finish_immediately() {
    let mut agent = make_test_agent(vec![
        r#"{"thought": "Nothing to do", "action": "finish", "summary": "Task completed"}"#,
    ]);
    let result = agent.run("say hello").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "Task completed");

    // Should have: UserGoal + LLMResponse + Thought + GoalComplete
    assert!(agent.events().len() >= 3);
}

#[tokio::test]
async fn test_react_agent_single_tool_and_finish() {
    let dir = tempfile::TempDir::new().unwrap();
    let file_path = dir.path().join("test.txt");
    std::fs::write(&file_path, b"hello from file").unwrap();
    let path = file_path.to_str().unwrap();

    let mut agent = make_agent_with_tools_in(
        vec![
            &format!(
                r#"{{"thought": "Read the file", "action": "ReadFile", "parameters": {{"path": "{}"}}}}"#,
                path.replace('\\', "\\\\")
            ),
            r#"{"thought": "Done reading", "action": "finish", "summary": "Read the file successfully"}"#,
        ],
        dir.path(),
    );

    let result = agent.run("read the file").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "Read the file successfully");

    // Verify tool was called
    let tool_results = agent.events().filter_tool_results();
    assert_eq!(tool_results.len(), 1);
}

#[tokio::test]
async fn test_react_agent_max_iterations() {
    // Agent that never finishes
    let responses: Vec<&str> = (0..15)
        .map(|_| r#"{"thought": "keep going", "action": "ListFiles", "parameters": {"path": "."}}"#)
        .collect();

    let mut agent = make_agent_with_tools(responses);
    let result = agent.run("infinite task").await;

    assert!(result.is_err());
    match result.unwrap_err() {
        AgentError::MaxIterationsReached(n) => assert_eq!(n, 10), // test_config has 10
        e => panic!("Expected MaxIterationsReached, got {e:?}"),
    }
}

#[tokio::test]
async fn test_react_agent_tool_error_continues() {
    let dir = tempfile::TempDir::new().unwrap();
    let nonexistent = dir.path().join("nonexistent_agent_test_file.txt");
    let nonexistent_str = nonexistent.to_str().unwrap();

    let mut agent = make_agent_with_tools_in(
        vec![
            &format!(
                r#"{{"thought": "Read nonexistent", "action": "ReadFile", "parameters": {{"path": "{}"}}}}"#,
                nonexistent_str.replace('\\', "\\\\")
            ),
            r#"{"thought": "That failed, finish", "action": "finish", "summary": "Handled error gracefully"}"#,
        ],
        dir.path(),
    );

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
    let mut agent = make_test_agent(vec![
        "```json\n{\"thought\": \"in fences\", \"action\": \"finish\", \"summary\": \"parsed fences\"}\n```",
    ]);

    let result = agent.run("parse fences").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "parsed fences");
}

#[tokio::test]
async fn test_react_agent_safety_blocks_unsafe_path() {
    let dir = tempfile::TempDir::new().unwrap();
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(vec![
        r#"{"thought": "Read shadow", "action": "ReadFile", "parameters": {"path": "/etc/shadow"}}"#,
        r#"{"thought": "Blocked, finish", "action": "finish", "summary": "Safety works"}"#,
    ]));
    let registry = crate::tools::create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());

    let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker);
    let result = agent.run("test safety").await;
    assert!(result.is_ok());

    // Should have a safety error in events
    let errors = agent.events().filter_errors();
    assert!(!errors.is_empty());
}

#[tokio::test]
async fn test_react_agent_cost_tracking() {
    let cost_tracker = Arc::new(CostTracker::new());
    let config = Arc::new(AppConfig::test_config());
    let llm = Arc::new(MockLLMClient::new(vec![
        r#"{"thought": "done", "action": "finish", "summary": "quick task"}"#,
    ]));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker.clone());
    agent.run("track costs").await.unwrap();

    assert!(cost_tracker.get_total_cost() > 0.0);
}

#[test]
fn test_clean_json_response_plain() {
    let input = r#"{"thought": "test", "action": "finish", "summary": "done"}"#;
    assert_eq!(clean_json_response(input), input);
}

#[test]
fn test_clean_json_response_with_fences() {
    let input = "```json\n{\"thought\": \"test\", \"action\": \"finish\"}\n```";
    let cleaned = clean_json_response(input);
    assert!(cleaned.starts_with('{'));
    assert!(cleaned.ends_with('}'));
}

#[test]
fn test_clean_json_response_with_surrounding_text() {
    let input = "Here is my response:\n{\"thought\": \"test\", \"action\": \"finish\"}\nDone!";
    let cleaned = clean_json_response(input);
    assert!(cleaned.starts_with('{'));
    assert!(cleaned.ends_with('}'));
}

#[tokio::test]
async fn test_verification_pass() {
    let mut config = AppConfig::test_config();
    config.verify_command = Some("echo ok".to_string());
    let config = Arc::new(config);
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(vec![
        r#"{"thought": "done", "action": "finish", "summary": "Task completed"}"#,
    ]));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker);
    let result = agent.run("do something").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "Task completed");

    // Should have a VerificationAttempt event
    let has_verify = agent.events().iter().any(|e| {
        matches!(
            &e.kind,
            EventKind::VerificationAttempt { success: true, .. }
        )
    });
    assert!(has_verify);
}

#[tokio::test]
async fn test_verification_disabled_by_default() {
    let mut agent = make_test_agent(vec![
        r#"{"thought": "done", "action": "finish", "summary": "No verify"}"#,
    ]);
    let result = agent.run("basic task").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "No verify");

    // No VerificationAttempt events when verify_command is None
    let has_verify = agent
        .events()
        .iter()
        .any(|e| matches!(&e.kind, EventKind::VerificationAttempt { .. }));
    assert!(!has_verify);
}

#[tokio::test]
async fn test_verification_max_retries_exhausted() {
    let mut config = AppConfig::test_config();
    // Use a command that always fails
    if cfg!(target_os = "windows") {
        config.verify_command = Some("cmd /C exit 1".to_string());
    } else {
        config.verify_command = Some("false".to_string());
    }
    config.max_verify_retries = 2;
    config.max_iterations = 20; // enough room for retries
    let config = Arc::new(config);
    let cost_tracker = Arc::new(CostTracker::new());
    // Agent keeps trying to finish
    let llm = Arc::new(MockLLMClient::new(vec![
        r#"{"thought": "try 1", "action": "finish", "summary": "attempt 1"}"#,
        r#"{"thought": "try 2", "action": "finish", "summary": "attempt 2"}"#,
        r#"{"thought": "try 3", "action": "finish", "summary": "attempt 3"}"#,
    ]));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker);
    let result = agent.run("failing verify").await;
    assert!(result.is_ok());
    let summary = result.unwrap();
    assert!(summary.contains("warning: verification command failed"));
}

#[test]
fn test_verification_event_serialization() {
    let event = Event::new(EventKind::VerificationAttempt {
        command: "cargo test".to_string(),
        success: true,
        output: "all tests passed".to_string(),
        attempt: 1,
    });
    let json = serde_json::to_string(&event).unwrap();
    let deserialized: crate::event::Event = serde_json::from_str(&json).unwrap();
    match &deserialized.kind {
        EventKind::VerificationAttempt {
            command,
            success,
            output,
            attempt,
        } => {
            assert_eq!(command, "cargo test");
            assert!(success);
            assert_eq!(output, "all tests passed");
            assert_eq!(*attempt, 1);
        }
        _ => panic!("Expected VerificationAttempt"),
    }
}

#[tokio::test]
async fn test_react_agent_with_memory() {
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(vec![
        r#"{"thought": "done", "action": "finish", "summary": "done"}"#,
    ]));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let agent = ReactAgent::new(llm, registry, safety, config, cost_tracker)
        .with_memory("- [2024-01-01] fixed login: resolved auth bug".to_string());

    assert!(agent.memory_content.is_some());
    let prompt = agent.build_system_prompt();
    assert!(prompt.contains("## Session Memory"));
    assert!(prompt.contains("fixed login"));
}

#[test]
fn test_react_agent_with_empty_memory() {
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(vec![]));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let agent =
        ReactAgent::new(llm, registry, safety, config, cost_tracker).with_memory(String::new());

    assert!(agent.memory_content.is_none());
    let prompt = agent.build_system_prompt();
    assert!(!prompt.contains("Session Memory"));
}

#[tokio::test]
async fn test_react_agent_with_hot_config() {
    use crate::config::HotConfig;
    use tokio::sync::RwLock;

    let hot_config = Arc::new(RwLock::new(HotConfig {
        approval_mode: ApprovalMode::FullAuto,
        max_iterations: 50,
        tool_timeout_secs: 60,
        verify_command: None,
        max_verify_retries: 3,
        circuit_breaker_max_failures: 5,
        circuit_breaker_timeout_secs: 60,
        max_retries: 3,
        initial_backoff_ms: 1000,
    }));

    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(vec![
        r#"{"thought": "done", "action": "finish", "summary": "hot config works"}"#,
    ]));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker)
        .with_hot_config(hot_config.clone());

    let result = agent.run("test hot config").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "hot config works");

    let hc = hot_config.read().await;
    assert_eq!(hc.max_iterations, 50);
}

#[test]
fn test_react_agent_with_approval_handler() {
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(vec![]));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::Manual, ".");
    let handler = Arc::new(MockApprovalHandler {
        decision: ApprovalDecision::Allow,
    });
    let agent =
        ReactAgent::new(llm, registry, safety, config, cost_tracker).with_approval_handler(handler);
    assert!(agent.approval_handler.is_some());
}

#[tokio::test]
async fn test_react_agent_approval_allows_tool() {
    let dir = tempfile::TempDir::new().unwrap();
    let file_path = dir.path().join("test.txt");
    std::fs::write(&file_path, b"hello").unwrap();
    let path = file_path.to_str().unwrap();
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(vec![
        &format!(
            r#"{{"thought": "Read file", "action": "ReadFile", "parameters": {{"path": "{}"}}}}"#,
            path.replace('\\', "\\\\")
        ),
        r#"{"thought": "Done", "action": "finish", "summary": "Approved and read"}"#,
    ]));
    let registry = crate::tools::create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::Manual, dir.path());
    let handler = Arc::new(MockApprovalHandler {
        decision: ApprovalDecision::Allow,
    });
    let mut agent =
        ReactAgent::new(llm, registry, safety, config, cost_tracker).with_approval_handler(handler);
    let result = agent.run("read the file").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "Approved and read");
    let tool_results = agent.events().filter_tool_results();
    assert_eq!(tool_results.len(), 1);
    match &tool_results[0].kind {
        EventKind::ToolResult { success, .. } => assert!(success),
        _ => panic!("Expected ToolResult"),
    }
}

struct RetryMockLLMClient {
    fail_count: Mutex<u32>,
    retryable: bool,
}

impl RetryMockLLMClient {
    fn new(fail_count: u32, retryable: bool) -> Self {
        Self {
            fail_count: Mutex::new(fail_count),
            retryable,
        }
    }
}

#[async_trait]
impl LLMClient for RetryMockLLMClient {
    async fn generate(&self, _prompt: &str) -> Result<AIResponse, AgentError> {
        let mut count = self.fail_count.lock().unwrap();
        if *count > 0 {
            *count -= 1;
            if self.retryable {
                Err(AgentError::LLMHttpError {
                    status: 429,
                    message: "rate limited".into(),
                })
            } else {
                Err(AgentError::LLMHttpError {
                    status: 401,
                    message: "unauthorized".into(),
                })
            }
        } else {
            Ok(AIResponse {
                content: r#"{"thought": "done", "action": "finish", "summary": "retried ok"}"#
                    .to_string(),
                input_tokens: 10,
                output_tokens: 5,
                cost: 0.001,
                model: "mock".to_string(),
                provider: "Mock".to_string(),
            })
        }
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

#[tokio::test]
async fn test_retry_succeeds_after_transient_failure() {
    // Fail twice with 429, then succeed
    let llm = Arc::new(RetryMockLLMClient::new(2, true));
    let mut config = AppConfig::test_config();
    config.max_retries = 3;
    config.initial_backoff_ms = 10; // fast for tests
    let config = Arc::new(config);
    let cost_tracker = Arc::new(CostTracker::new());
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker);
    let result = agent.run("retry test").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "retried ok");
}

#[tokio::test]
async fn test_retry_fails_on_non_retryable() {
    // Fail with 401 (non-retryable) - should fail immediately
    let llm = Arc::new(RetryMockLLMClient::new(5, false));
    let mut config = AppConfig::test_config();
    config.max_retries = 3;
    config.initial_backoff_ms = 10;
    let config = Arc::new(config);
    let cost_tracker = Arc::new(CostTracker::new());
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker);
    let result = agent.run("fail test").await;
    assert!(result.is_err());
    match result.unwrap_err() {
        AgentError::LLMHttpError { status, .. } => assert_eq!(status, 401),
        e => panic!("Expected LLMHttpError 401, got {e:?}"),
    }
}

#[tokio::test]
async fn test_retry_exhausted() {
    // Fail more times than max_retries allows
    let llm = Arc::new(RetryMockLLMClient::new(10, true));
    let mut config = AppConfig::test_config();
    config.max_retries = 2;
    config.initial_backoff_ms = 10;
    let config = Arc::new(config);
    let cost_tracker = Arc::new(CostTracker::new());
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker);
    let result = agent.run("exhaust retries").await;
    assert!(result.is_err());
    assert!(result.unwrap_err().is_retryable());
}

#[tokio::test]
async fn test_agent_emits_events_during_run() {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<AgentEvent>(64);
    let mut agent = make_test_agent(vec![
        r#"{"thought":"thinking","action":"finish","summary":"done"}"#,
    ])
    .with_event_sender(tx);

    let _ = agent.run("test goal").await;

    let mut events = vec![];
    while let Ok(evt) = rx.try_recv() {
        events.push(evt);
    }

    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::IterationStart { .. })));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::Thinking { .. })));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::Finished { success: true, .. })));
}

#[tokio::test]
async fn test_agent_emits_tool_events() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("test.txt"), "hello").unwrap();
    let path = dir
        .path()
        .join("test.txt")
        .to_str()
        .unwrap()
        .replace('\\', "\\\\");

    let (tx, mut rx) = tokio::sync::mpsc::channel::<AgentEvent>(64);
    let mut agent = make_agent_with_tools_in(
        vec![
            &format!(
                r#"{{"thought":"read it","action":"ReadFile","parameters":{{"path":"{path}"}}}}"#
            ),
            r#"{"thought":"done","action":"finish","summary":"read complete"}"#,
        ],
        dir.path(),
    )
    .with_event_sender(tx);

    let _ = agent.run("read test.txt").await;

    let mut events = vec![];
    while let Ok(evt) = rx.try_recv() {
        events.push(evt);
    }

    assert!(events.iter().any(
        |e| matches!(e, AgentEvent::ToolCallStart { tool_name, .. } if tool_name == "ReadFile")
    ));
    assert!(events.iter().any(
        |e| matches!(e, AgentEvent::ToolCallResult { tool_name, success: true, .. } if tool_name == "ReadFile")
    ));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::LLMResponse { .. })));
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::CostUpdate { .. })));
}

#[tokio::test]
async fn test_react_agent_approval_denies_tool() {
    let dir = tempfile::TempDir::new().unwrap();
    let file_path = dir.path().join("test.txt");
    std::fs::write(&file_path, b"hello").unwrap();
    let path = file_path.to_str().unwrap();
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(MockLLMClient::new(vec![
        &format!(
            r#"{{"thought": "Read file", "action": "ReadFile", "parameters": {{"path": "{}"}}}}"#,
            path.replace('\\', "\\\\")
        ),
        r#"{"thought": "Denied, finish", "action": "finish", "summary": "Tool was denied"}"#,
    ]));
    let registry = crate::tools::create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::Manual, dir.path());
    let handler = Arc::new(MockApprovalHandler {
        decision: ApprovalDecision::Deny,
    });
    let mut agent =
        ReactAgent::new(llm, registry, safety, config, cost_tracker).with_approval_handler(handler);
    let result = agent.run("read the file").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap(), "Tool was denied");
    let errors = agent.events().filter_errors();
    assert!(errors.iter().any(|e| {
        if let EventKind::Error { message } = &e.kind {
            message.contains("denied by user")
        } else {
            false
        }
    }));
    let tool_results = agent.events().filter_tool_results();
    assert!(tool_results.is_empty());
}
