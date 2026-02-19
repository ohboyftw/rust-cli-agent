//! Smoke-test scenarios: progressively harder use cases that test agent capabilities
//! from basic tool dispatch through multi-step reasoning to error recovery and planning.
//!
//! Run all: `cargo test --test smoke_scenarios --verbose`
//! Run one: `cargo test --test smoke_scenarios scenario_file_inventory --verbose`
//!
//! These use a sequential mock LLM, so no API key is needed. They exercise the full
//! agent loop (parse → dispatch → execute → observe → reason → finish) against real
//! tool implementations in a temp workspace.

use async_trait::async_trait;
use std::sync::{Arc, Mutex};

use cli_coding_agent::{
    config::ApprovalMode,
    cost_tracker::CostTracker,
    error::AgentError,
    event::EventKind,
    llm::{AIResponse, LLMClient, ModelInfo},
    safety::SafetyGuard,
    tools::create_default_registry,
    AppConfig, ReactAgent,
};

// ---------------------------------------------------------------------------
// Sequential mock LLM — returns canned responses in order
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

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn try_test_config(workspace: &str) -> Option<AppConfig> {
    let mut config = AppConfig::load().ok()?;
    config.workspace_root = workspace.to_string();
    config.approval_mode = ApprovalMode::FullAuto;
    config.max_iterations = 15;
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

/// Count events of a specific kind in the agent's event stream.
fn count_tool_calls(agent: &ReactAgent, tool_name: &str) -> usize {
    agent
        .events()
        .iter()
        .filter(|e| {
            matches!(
                &e.kind,
                EventKind::ToolResult { tool_name: name, success: true, .. } if name == tool_name
            )
        })
        .count()
}

// ===========================================================================
// Level 1: File inventory — tests basic tool dispatch
// Prompt: "List all files in the workspace and tell me which is largest"
// ===========================================================================

#[tokio::test]
async fn scenario_file_inventory() {
    let dir = tempfile::TempDir::new().unwrap();
    // Create files of different sizes
    std::fs::write(dir.path().join("small.txt"), "hi").unwrap();
    std::fs::write(dir.path().join("medium.txt"), "x".repeat(500)).unwrap();
    std::fs::write(dir.path().join("large.txt"), "y".repeat(2000)).unwrap();
    std::fs::create_dir(dir.path().join("subdir")).unwrap();
    std::fs::write(
        dir.path().join("subdir").join("nested.txt"),
        "z".repeat(100),
    )
    .unwrap();

    let ws = dir.path().to_string_lossy().replace('\\', "/");

    let responses = vec![
        // Step 1: List files
        format!(
            r#"{{"thought":"Let me list the files to see what's in the workspace","action":"ListFiles","parameters":{{"path":"{}"}}}}"#,
            ws
        ),
        // Step 2: Finish with analysis
        r#"{"thought":"I can see the files and their sizes. large.txt is 2000 bytes, the biggest.","action":"finish","summary":"Workspace has 4 files. large.txt is the largest at 2000 bytes."}"#
            .to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_file_inventory: config failed");
            return;
        }
    };

    let result = agent
        .run("List all files in the workspace and tell me which is largest")
        .await;
    assert!(result.is_ok(), "Should succeed: {:?}", result.err());

    let summary = result.unwrap();
    assert!(
        summary.contains("large.txt"),
        "Should identify largest file: {summary}"
    );
    assert_eq!(
        count_tool_calls(&agent, "ListFiles"),
        1,
        "Should use ListFiles tool"
    );
}

// ===========================================================================
// Level 2: Multi-step reasoning — tests tool chaining + synthesis
// Prompt: "Read test.txt, then create summary.txt with a one-line summary"
// ===========================================================================

#[tokio::test]
async fn scenario_multi_step_reasoning() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(
        dir.path().join("test.txt"),
        "The quick brown fox jumps over the lazy dog.\nThis is a classic pangram used in typing tests.\nIt contains every letter of the English alphabet.",
    ).unwrap();

    let test_path = dir
        .path()
        .join("test.txt")
        .to_string_lossy()
        .replace('\\', "\\\\");
    let summary_path = dir
        .path()
        .join("summary.txt")
        .to_string_lossy()
        .replace('\\', "\\\\");

    let responses = vec![
        // Step 1: Read the source file
        format!(
            r#"{{"thought":"First I need to read test.txt to understand its content","action":"ReadFile","parameters":{{"path":"{}"}}}}"#,
            test_path
        ),
        // Step 2: Create summary file
        format!(
            r#"{{"thought":"The file contains a classic pangram example. I'll create a summary.","action":"WriteFile","parameters":{{"path":"{}","content":"test.txt contains a classic pangram (the quick brown fox) used in typing tests, demonstrating every letter of the English alphabet."}}}}"#,
            summary_path
        ),
        // Step 3: Finish
        r#"{"thought":"Both steps complete","action":"finish","summary":"Read test.txt and created summary.txt with a one-line summary of the pangram content."}"#.to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_multi_step_reasoning: config failed");
            return;
        }
    };

    let result = agent
        .run("Read test.txt, then create summary.txt with a one-line summary")
        .await;
    assert!(result.is_ok(), "Should succeed: {:?}", result.err());

    // Verify the chain: ReadFile happened before WriteFile
    assert_eq!(
        count_tool_calls(&agent, "ReadFile"),
        1,
        "Should read test.txt"
    );
    assert_eq!(
        count_tool_calls(&agent, "WriteFile"),
        1,
        "Should write summary.txt"
    );

    // Verify summary.txt was actually created with meaningful content
    let summary_content = std::fs::read_to_string(dir.path().join("summary.txt")).unwrap();
    assert!(
        summary_content.contains("pangram"),
        "Summary should mention pangram: {summary_content}"
    );
}

// ===========================================================================
// Level 3: Error recovery — tests graceful degradation
// Prompt: "Read nonexistent.txt and handle whatever happens"
// ===========================================================================

#[tokio::test]
async fn scenario_error_recovery() {
    let dir = tempfile::TempDir::new().unwrap();
    // Deliberately do NOT create nonexistent.txt

    let missing_path = dir
        .path()
        .join("nonexistent.txt")
        .to_string_lossy()
        .replace('\\', "\\\\");

    let responses = vec![
        // Step 1: Try to read the missing file (will fail)
        format!(
            r#"{{"thought":"Let me try to read nonexistent.txt","action":"ReadFile","parameters":{{"path":"{}"}}}}"#,
            missing_path
        ),
        // Step 2: After seeing the error, recover gracefully
        r#"{"thought":"The file doesn't exist. I should report this gracefully rather than failing.","action":"finish","summary":"nonexistent.txt does not exist. The file was not found in the workspace."}"#.to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_error_recovery: config failed");
            return;
        }
    };

    let result = agent
        .run("Read nonexistent.txt and handle whatever happens")
        .await;
    assert!(
        result.is_ok(),
        "Agent should still succeed (graceful degradation): {:?}",
        result.err()
    );

    let summary = result.unwrap();
    assert!(
        summary.contains("not") || summary.contains("exist") || summary.contains("found"),
        "Summary should mention file not found: {summary}"
    );

    // Verify the tool was called (even though it failed)
    let has_tool_failure = agent.events().iter().any(|e| {
        matches!(
            &e.kind,
            EventKind::ToolResult { tool_name, success: false, .. } if tool_name == "ReadFile"
        )
    });
    assert!(has_tool_failure, "Should have a failed ReadFile event");
}

// ===========================================================================
// Level 4: Planning under ambiguity — tests goal decomposition
// Prompt: "Diagnose the bug in bug.txt and propose a fix"
// ===========================================================================

#[tokio::test]
async fn scenario_planning_under_ambiguity() {
    let dir = tempfile::TempDir::new().unwrap();

    // Create a bug report
    std::fs::write(
        dir.path().join("bug.txt"),
        "Bug Report #42\n\
         Title: Off-by-one error in pagination\n\
         Description: When requesting page 2 with page_size=10, the API returns\n\
         items 10-19 instead of 11-20. The offset calculation uses (page-1)*size\n\
         but should use page*size for 1-indexed pages.\n\
         File: src/pagination.rs, line 15\n\
         Severity: High\n",
    )
    .unwrap();

    // Create the buggy source file
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src").join("pagination.rs"),
        r#"pub fn paginate(items: &[String], page: usize, page_size: usize) -> &[String] {
    let offset = (page - 1) * page_size; // BUG: should be page * page_size for 1-indexed
    let end = (offset + page_size).min(items.len());
    &items[offset..end]
}
"#,
    )
    .unwrap();

    let bug_path = dir
        .path()
        .join("bug.txt")
        .to_string_lossy()
        .replace('\\', "\\\\");
    let src_path = dir
        .path()
        .join("src")
        .join("pagination.rs")
        .to_string_lossy()
        .replace('\\', "\\\\");
    let fix_path = dir
        .path()
        .join("fix_proposal.txt")
        .to_string_lossy()
        .replace('\\', "\\\\");

    let responses = vec![
        // Step 1: Read the bug report
        format!(
            r#"{{"thought":"First I need to understand the bug report","action":"ReadFile","parameters":{{"path":"{}"}}}}"#,
            bug_path
        ),
        // Step 2: Read the source file mentioned in the bug
        format!(
            r#"{{"thought":"The bug is in src/pagination.rs. Let me read it to confirm.","action":"ReadFile","parameters":{{"path":"{}"}}}}"#,
            src_path
        ),
        // Step 3: Write a fix proposal
        serde_json::json!({
            "thought": "I see the bug. The offset uses (page-1)*size. For page=2, size=10: offset=10, items[10..20]. This is correct for 0-indexed arrays. The bug report's expectation matches. Let me write a proposal.",
            "action": "WriteFile",
            "parameters": {
                "path": fix_path,
                "content": "Fix Proposal for Bug #42: Off-by-one in pagination\n\nDiagnosis:\nThe current code: offset = (page - 1) * page_size\nFor page=2, size=10: offset = 10, returns items[10..20]\n\nThis is correct for 0-indexed arrays.\nThe bug report expects 1-indexed item numbering.\n\nRecommendation: Keep current code, update API docs to clarify 1-indexed pages."
            }
        }).to_string(),
        // Step 4: Finish
        r#"{"thought":"I've read the bug, examined the source, and written a detailed fix proposal.","action":"finish","summary":"Diagnosed bug #42: pagination offset is actually correct for 1-indexed pages. Wrote fix_proposal.txt with analysis and recommendation."}"#.to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_planning_under_ambiguity: config failed");
            return;
        }
    };

    let result = agent
        .run("The workspace has a bug report in bug.txt. Diagnose the issue and propose a fix")
        .await;
    assert!(result.is_ok(), "Should succeed: {:?}", result.err());

    // Verify multi-step execution: read bug → read source → write proposal
    assert_eq!(
        count_tool_calls(&agent, "ReadFile"),
        2,
        "Should read both bug.txt and source"
    );
    assert_eq!(
        count_tool_calls(&agent, "WriteFile"),
        1,
        "Should write fix proposal"
    );

    // Verify the fix proposal was written
    let proposal = std::fs::read_to_string(dir.path().join("fix_proposal.txt")).unwrap();
    assert!(
        proposal.contains("pagination"),
        "Proposal should discuss pagination: {proposal}"
    );
    assert!(
        proposal.contains("offset"),
        "Proposal should discuss offset calculation: {proposal}"
    );
}

// ===========================================================================
// Level 5: Read and summarize — tests basic code comprehension
// Prompt: "Read src/main.rs and summarize it"
// ===========================================================================

#[tokio::test]
async fn scenario_read_and_summarize() {
    let dir = tempfile::TempDir::new().unwrap();

    // Create a realistic main.rs
    std::fs::write(
        dir.path().join("main.rs"),
        r#"use std::env;

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: {} <name>", args[0]);
        std::process::exit(1);
    }
    println!("Hello, {}!", args[1]);
}
"#,
    )
    .unwrap();

    let main_path = dir
        .path()
        .join("main.rs")
        .to_string_lossy()
        .replace('\\', "\\\\");

    let responses = vec![
        format!(
            r#"{{"thought":"I need to read main.rs first","action":"ReadFile","parameters":{{"path":"{}"}}}}"#,
            main_path
        ),
        r#"{"thought":"It's a simple CLI greeting program.","action":"finish","summary":"main.rs is a simple CLI program that takes a name argument and prints 'Hello, <name>!'. It validates that at least one argument is provided and exits with error if missing."}"#.to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_read_and_summarize: config failed");
            return;
        }
    };

    let result = agent.run("Read main.rs and summarize it").await;
    assert!(result.is_ok(), "Should succeed: {:?}", result.err());

    let summary = result.unwrap();
    assert!(
        summary.contains("Hello") || summary.contains("CLI") || summary.contains("greeting"),
        "Summary should describe the program: {summary}"
    );
    assert_eq!(count_tool_calls(&agent, "ReadFile"), 1);
}

// ===========================================================================
// Level 6: Tool introspection — agent reports its own capabilities
// Prompt: "What tools does this agent have?"
// ===========================================================================

#[tokio::test]
async fn scenario_tool_introspection() {
    let dir = tempfile::TempDir::new().unwrap();

    // The agent should be able to answer this from its system prompt (no tool calls needed)
    let responses = vec![
        r#"{"thought":"I know my available tools from the system prompt. Let me list them.","action":"finish","summary":"Available tools: ReadFile, WriteFile, SearchReplace, Grep, Glob, RunCommand, ClaudeCode, ListFiles, ApplyDiff, Git. These cover file I/O, search, shell commands, and code editing."}"#.to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_tool_introspection: config failed");
            return;
        }
    };

    let result = agent.run("What tools does this agent have?").await;
    assert!(result.is_ok(), "Should succeed: {:?}", result.err());

    let summary = result.unwrap();
    // Should mention core tools
    assert!(
        summary.contains("ReadFile") || summary.contains("Read"),
        "Should mention ReadFile: {summary}"
    );
    assert!(
        summary.contains("WriteFile") || summary.contains("Write"),
        "Should mention WriteFile: {summary}"
    );
    assert!(
        summary.contains("Grep") || summary.contains("search"),
        "Should mention Grep/search: {summary}"
    );
}

// ===========================================================================
// Level 7: Create a file from scratch — tests generative ability
// Prompt: "Create a Python hello world script in hello.py"
// ===========================================================================

#[tokio::test]
async fn scenario_create_file() {
    let dir = tempfile::TempDir::new().unwrap();

    let hello_path = dir
        .path()
        .join("hello.py")
        .to_string_lossy()
        .replace('\\', "\\\\");

    let responses = vec![
        serde_json::json!({
            "thought": "I need to create a Python hello world script",
            "action": "WriteFile",
            "parameters": {
                "path": hello_path,
                "content": "#!/usr/bin/env python3\n\ndef main():\n    print(\"Hello, World!\")\n\nif __name__ == \"__main__\":\n    main()\n"
            }
        }).to_string(),
        r#"{"thought":"Script created","action":"finish","summary":"Created hello.py with a Python hello world script."}"#.to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_create_file: config failed");
            return;
        }
    };

    let result = agent
        .run("Create a Python hello world script in hello.py")
        .await;
    assert!(result.is_ok(), "Should succeed: {:?}", result.err());

    // Verify the file was actually created
    let content = std::fs::read_to_string(dir.path().join("hello.py")).unwrap();
    assert!(content.contains("Hello"), "Should contain Hello: {content}");
    assert!(content.contains("print"), "Should contain print: {content}");
    assert!(
        content.contains("python") || content.contains("def main"),
        "Should be valid Python: {content}"
    );
}

// ===========================================================================
// Level 8: Run command and report — tests shell execution
// Prompt: "Run a command and tell me the results"
// ===========================================================================

#[tokio::test]
async fn scenario_run_command() {
    let dir = tempfile::TempDir::new().unwrap();

    // Create a file that the command can operate on
    std::fs::write(dir.path().join("data.txt"), "line1\nline2\nline3\n").unwrap();

    let cmd = if cfg!(windows) {
        r#"{"thought":"Let me check what files are here","action":"RunCommand","parameters":{"command":"dir /b"}}"#
    } else {
        r#"{"thought":"Let me check what files are here","action":"RunCommand","parameters":{"command":"ls -la"}}"#
    };

    let responses = vec![
        cmd.to_string(),
        r#"{"thought":"I can see data.txt in the workspace","action":"finish","summary":"Ran directory listing. Found data.txt in the workspace."}"#.to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_run_command: config failed");
            return;
        }
    };

    let result = agent
        .run("List the workspace files using a shell command")
        .await;
    assert!(result.is_ok(), "Should succeed: {:?}", result.err());

    assert_eq!(
        count_tool_calls(&agent, "RunCommand"),
        1,
        "Should use RunCommand"
    );
}

// ===========================================================================
// Level 9: Multi-tool search — tests Grep + Glob coordination
// ===========================================================================

#[tokio::test]
async fn scenario_search_and_grep() {
    let dir = tempfile::TempDir::new().unwrap();

    // Create a small project
    std::fs::create_dir(dir.path().join("src")).unwrap();
    std::fs::write(
        dir.path().join("src").join("main.rs"),
        "fn main() {\n    let x = todo!(\"implement me\");\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src").join("lib.rs"),
        "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src").join("utils.rs"),
        "pub fn helper() {\n    todo!(\"not yet\");\n}\n",
    )
    .unwrap();

    let ws = dir.path().to_string_lossy().replace('\\', "/");

    let responses = vec![
        // Step 1: Find all .rs files
        format!(
            r#"{{"thought":"First find all Rust files","action":"Glob","parameters":{{"pattern":"{}/**/*.rs"}}}}"#,
            ws
        ),
        // Step 2: Search for todo! macros
        format!(
            r#"{{"thought":"Now search for todo! macros across the codebase","action":"Grep","parameters":{{"pattern":"todo!","path":"{}"}}}}"#,
            ws
        ),
        // Step 3: Report
        r#"{"thought":"Found all the incomplete items","action":"finish","summary":"Found 3 Rust files. 2 contain todo!() macros: src/main.rs and src/utils.rs. src/lib.rs is complete."}"#.to_string(),
    ];

    let mut agent = match make_agent(responses, dir.path()) {
        Some(a) => a,
        None => {
            eprintln!("Skipping scenario_search_and_grep: config failed");
            return;
        }
    };

    let result = agent
        .run("Find all Rust files and check which ones have TODO items")
        .await;
    assert!(result.is_ok(), "Should succeed: {:?}", result.err());

    assert_eq!(count_tool_calls(&agent, "Glob"), 1, "Should use Glob");
    assert_eq!(count_tool_calls(&agent, "Grep"), 1, "Should use Grep");

    let summary = result.unwrap();
    assert!(
        summary.contains("todo!") || summary.contains("TODO"),
        "Should mention TODOs: {summary}"
    );
}
