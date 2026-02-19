//! TUI snapshot tests using insta + ratatui TestBackend.
//!
//! Tests three states: initial (empty), active task (populated), error state.
//! Run `cargo insta review` to approve/update snapshots.

use ratatui::{backend::TestBackend, Terminal};

use cli_coding_agent::tui::{
    ui, CircuitState, FileEntry, FileStatus, TuiApp, TuiEvent, TuiEventKind,
};

/// Helper: create a TuiEvent with a fixed timestamp for deterministic snapshots.
fn fixed_event(kind: TuiEventKind, message: &str) -> TuiEvent {
    TuiEvent {
        time: "00:00:00".to_string(),
        kind,
        message: message.to_string(),
    }
}

/// Helper: render a TuiApp to a string via TestBackend.
fn render_to_string(app: &TuiApp, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| ui::render(f, app)).unwrap();
    // Convert the buffer to a string
    let backend = terminal.backend();
    let buf = backend.buffer();
    let mut output = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            let cell = &buf[(x, y)];
            output.push_str(cell.symbol());
        }
        output.push('\n');
    }
    output
}

fn make_test_app() -> TuiApp {
    // Build a minimal app without needing AppConfig::test_config()
    TuiApp {
        input: String::new(),
        goal: String::new(),
        events: vec![fixed_event(TuiEventKind::System, "RCA v2.0.0 initialized.")],
        current_thought: "Awaiting mission...".to_string(),
        current_tool: None,
        code_preview: String::new(),
        files_touched: Vec::new(),
        circuit_state: CircuitState::Closed,
        drift_percent: 0,
        provider_name: "mock-model".to_string(),
        cost: 0.0,
        tokens_used: 0,
        max_tokens: 50000,
        iteration: 0,
        max_iterations: 10,
        last_verify_pass: None,
        verify_detail: String::new(),
        agent_running: false,
        approval_pending: None,
    }
}

// ===========================================================================
// Snapshot 1: Initial empty state
// ===========================================================================

#[test]
fn tui_snapshot_initial_state() {
    let app = make_test_app();
    let output = render_to_string(&app, 120, 30);
    insta::assert_snapshot!("tui_initial_state", output);
}

// ===========================================================================
// Snapshot 2: Active task with populated fields
// ===========================================================================

#[test]
fn tui_snapshot_active_task() {
    let mut app = make_test_app();
    app.goal = "Fix the compile error in src/main.rs".to_string();
    app.iteration = 3;
    app.max_iterations = 10;
    app.current_thought = "The issue is a missing semicolon on line 42.".to_string();
    app.current_tool = Some("WriteFile".to_string());
    app.code_preview = "fn main() {\n    println!(\"hello\");\n}".to_string();
    app.cost = 0.0234;
    app.tokens_used = 12500;
    app.agent_running = true;
    app.last_verify_pass = Some(true);
    app.verify_detail = "attempt 2".to_string();
    app.files_touched = vec![
        FileEntry {
            name: "main.rs".to_string(),
            full_path: "src/main.rs".to_string(),
            status: FileStatus::Read,
        },
        FileEntry {
            name: "lib.rs".to_string(),
            full_path: "src/lib.rs".to_string(),
            status: FileStatus::Modified,
        },
        FileEntry {
            name: "new.rs".to_string(),
            full_path: "src/new.rs".to_string(),
            status: FileStatus::Created,
        },
    ];
    app.events = vec![
        fixed_event(TuiEventKind::System, "RCA initialized."),
        fixed_event(TuiEventKind::System, "Goal: Fix the compile error"),
        fixed_event(TuiEventKind::Thought, "Let me read the file first"),
        fixed_event(TuiEventKind::ToolCall, "ReadFile started"),
        fixed_event(TuiEventKind::ToolResult, "ReadFile OK (12ms)"),
        fixed_event(TuiEventKind::Thought, "Found the missing semicolon"),
        fixed_event(TuiEventKind::ToolCall, "WriteFile started"),
    ];

    let output = render_to_string(&app, 120, 30);
    insta::assert_snapshot!("tui_active_task", output);
}

// ===========================================================================
// Snapshot 3: Error state (circuit breaker open, verification failed)
// ===========================================================================

#[test]
fn tui_snapshot_error_state() {
    let mut app = make_test_app();
    app.goal = "Deploy to production".to_string();
    app.iteration = 10;
    app.max_iterations = 10;
    app.current_thought = "Agent error: max iterations reached".to_string();
    app.circuit_state = CircuitState::Open;
    app.drift_percent = 85;
    app.cost = 0.1567;
    app.tokens_used = 48000;
    app.max_tokens = 50000;
    app.last_verify_pass = Some(false);
    app.verify_detail = "FAIL".to_string();
    app.agent_running = false;
    app.events = vec![
        fixed_event(TuiEventKind::System, "RCA initialized."),
        fixed_event(TuiEventKind::Error, "Circuit breaker OPEN"),
        fixed_event(TuiEventKind::Error, "Verification failed: cargo test"),
        fixed_event(TuiEventKind::Error, "Max iterations reached"),
    ];

    let output = render_to_string(&app, 120, 30);
    insta::assert_snapshot!("tui_error_state", output);
}
