//! Scenario tests: end-to-end agent workflows using sequential mock + real tools.
//!
//! These tests verify the full agent loop including tool execution, verification,
//! and session resume by using sequential mock LLM responses.

use async_trait::async_trait;
use std::sync::{Arc, Mutex};

use cli_coding_agent::{
    config::ApprovalMode,
    cost_tracker::CostTracker,
    error::AgentError,
    event::{EventKind, EventStream},
    llm::{AIResponse, LLMClient, ModelInfo},
    safety::SafetyGuard,
    tools::create_default_registry,
    AppConfig, Event, ReactAgent,
};

// ---------------------------------------------------------------------------
// Lightweight mock (duplicated from test_utils which is cfg(test)-gated)
// ---------------------------------------------------------------------------

struct SeqMock {
    responses: Mutex<Vec<String>>,
}

impl SeqMock {
    fn new(responses: Vec<String>) -> Self {
        Self {
            responses: Mutex::new(responses),
        }
    }
}

#[async_trait]
impl LLMClient for SeqMock {
    async fn generate(&self, _prompt: &str) -> Result<AIResponse, AgentError> {
        let mut r = self.responses.lock().unwrap();
        let content = if r.is_empty() {
            r#"{"thought":"done","action":"finish","summary":"fallback"}"#.to_string()
        } else {
            r.remove(0)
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

/// Try to build a test config. If AppConfig::load() fails, skip the test gracefully.
fn try_test_config(workspace: &str) -> Option<AppConfig> {
    let mut config = AppConfig::load().ok()?;
    config.workspace_root = workspace.to_string();
    config.approval_mode = ApprovalMode::FullAuto;
    config.max_iterations = 10;
    Some(config)
}

fn make_agent(responses: Vec<String>, workspace: &std::path::Path) -> Option<ReactAgent> {
    let config = try_test_config(&workspace.to_string_lossy())?;
    let config = Arc::new(config);
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(SeqMock::new(responses));
    let registry = create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, workspace);
    Some(ReactAgent::new(llm, registry, safety, config, cost_tracker))
}

fn make_agent_with_verify(
    responses: Vec<String>,
    workspace: &std::path::Path,
    verify_cmd: &str,
) -> Option<ReactAgent> {
    let mut config = try_test_config(&workspace.to_string_lossy())?;
    config.verify_command = Some(verify_cmd.to_string());
    config.max_verify_retries = 3;
    let config = Arc::new(config);
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(SeqMock::new(responses));
    let registry = create_default_registry(&config);
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, workspace);
    Some(ReactAgent::new(llm, registry, safety, config, cost_tracker))
}

// ===========================================================================
// Scenario 1: Fix a compile error
// Agent reads a broken file, edits it, then finishes.
// ===========================================================================

#[tokio::test]
async fn scenario_fix_compile_error() {
    let dir = tempfile::TempDir::new().unwrap();
    let broken_file = dir.path().join("main.rs");
    std::fs::write(&broken_file, "fn main() {\n    println!(\"hello\")\n}\n").unwrap();

    let path = broken_file.to_string_lossy().replace('\\', "\\\\");

    let responses = vec![
        // Step 1: Read the file
        format!(
            r#"{{"thought":"Let me read the file","action":"ReadFile","parameters":{{"path":"{}"}}}}"#,
            path
        ),
        // Step 2: Write a fix
        format!(
            r#"{{"thought":"Missing semicolon","action":"WriteFile","parameters":{{"path":"{}","content":"fn main() {{\n    println!(\"hello\");\n}}\n"}}}}"#,
            path
        ),
        // Step 3: Finish
        r#"{"thought":"Fixed","action":"finish","summary":"Added semicolon after println"}"#
            .to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_fix_compile_error: AppConfig::load() failed");
            return;
        }
    };

    let result = agent.run("Fix the compile error in main.rs").await;
    assert!(result.is_ok(), "Agent should succeed: {:?}", result.err());

    let summary = result.unwrap();
    assert!(
        summary.contains("semicolon"),
        "Summary should mention the fix: {summary}"
    );

    // Verify the file was actually modified
    let content = std::fs::read_to_string(&broken_file).unwrap();
    assert!(
        content.contains("println!(\"hello\");"),
        "File should have the semicolon fix: {content}"
    );
}

// ===========================================================================
// Scenario 2: Verification retry
// Agent finishes prematurely, verify_command fails, agent retries.
// ===========================================================================

#[tokio::test]
async fn scenario_verification_retry() {
    let dir = tempfile::TempDir::new().unwrap();
    let test_file = dir.path().join("output.txt");
    std::fs::write(&test_file, "initial").unwrap();

    let path = test_file.to_string_lossy().replace('\\', "\\\\");

    // Verify command checks file contains "fixed"
    let verify_cmd = if cfg!(windows) {
        format!("findstr fixed \"{}\"", test_file.to_string_lossy())
    } else {
        format!("grep fixed '{}'", test_file.to_string_lossy())
    };

    let responses = vec![
        // Step 1: Agent tries to finish without fixing (verify will fail)
        r#"{"thought":"looks fine","action":"finish","summary":"all good"}"#.to_string(),
        // Step 2: After verify failure, agent writes the fix
        format!(
            r#"{{"thought":"Verification failed, need to fix","action":"WriteFile","parameters":{{"path":"{}","content":"fixed content"}}}}"#,
            path
        ),
        // Step 3: Finish again — verify should pass now
        r#"{"thought":"now it should pass","action":"finish","summary":"fixed the file"}"#
            .to_string(),
    ];

    let mut agent = match make_agent_with_verify(responses, dir.path(), &verify_cmd) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_verification_retry: AppConfig::load() failed");
            return;
        }
    };

    let result = agent.run("Fix output.txt to contain 'fixed'").await;
    assert!(result.is_ok(), "Agent should succeed: {:?}", result.err());

    // Verify file was actually fixed
    let content = std::fs::read_to_string(&test_file).unwrap();
    assert!(
        content.contains("fixed"),
        "File should contain 'fixed': {content}"
    );

    // Check events show a verification failure
    let has_verify_fail = agent.events().iter().any(|e| {
        matches!(
            &e.kind,
            EventKind::VerificationAttempt { success: false, .. }
        )
    });
    assert!(
        has_verify_fail,
        "Should have at least one failed verification attempt"
    );
}

// ===========================================================================
// Scenario 3: Session resume
// Build a partial EventStream, construct agent with .with_events(), verify
// the agent continues from where it left off.
// ===========================================================================

#[tokio::test]
async fn scenario_session_resume() {
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("data.txt");
    std::fs::write(&file, "original data").unwrap();

    let path = file.to_string_lossy().replace('\\', "\\\\");

    // Build a partial event stream (simulating a previous session)
    let mut prior_events = EventStream::new();
    prior_events.push(Event::new(EventKind::UserGoal {
        goal: "Update data.txt with new content".to_string(),
    }));
    prior_events.push(Event::tool_result("ReadFile", true, "original data"));

    let responses = vec![
        // Agent should see the prior context and write the update
        format!(
            r#"{{"thought":"I already read the file. Now I'll update it.","action":"WriteFile","parameters":{{"path":"{}","content":"updated data"}}}}"#,
            path
        ),
        r#"{"thought":"done","action":"finish","summary":"Updated data.txt"}"#.to_string(),
    ];

    let agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_session_resume: AppConfig::load() failed");
            return;
        }
    };
    let mut agent = agent.with_events(prior_events);

    let result = agent.run("Update data.txt with new content").await;
    assert!(result.is_ok(), "Agent should succeed: {:?}", result.err());

    // Verify file was updated
    let content = std::fs::read_to_string(&file).unwrap();
    assert_eq!(content, "updated data");

    // Verify the event stream includes both prior and new events
    let has_user_goal = agent.events().iter().any(|e| {
        matches!(
            &e.kind,
            EventKind::UserGoal { goal } if goal.contains("Update data.txt")
        )
    });
    assert!(has_user_goal, "Should have the original UserGoal event");

    let has_write = agent.events().iter().any(|e| {
        matches!(
            &e.kind,
            EventKind::ToolResult {
                tool_name,
                success: true,
                ..
            } if tool_name == "WriteFile"
        )
    });
    assert!(
        has_write,
        "Should have the WriteFile result from resumed session"
    );
}
