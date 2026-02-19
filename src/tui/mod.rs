pub mod ui;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::{
    sync::mpsc,
    time::{self, Duration},
};

use crossterm::event::{self, Event as CrosstermEvent, KeyCode};
use ratatui::Terminal;

use crate::{
    agent::{AgentEvent, ReactAgent},
    approval::TuiApprovalHandler,
    config::{AppConfig, ApprovalMode, SharedHotConfig},
    cost_tracker::CostTracker,
    llm::{create_llm_client, LLMProvider},
    safety::{ApprovalHandler, SafetyGuard},
    tools::create_default_registry,
};

// --- TUI State Types ---

#[derive(Clone, Debug, PartialEq)]
#[allow(dead_code)] // Variants used in TUI state display
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Clone, Debug)]
pub enum FileStatus {
    Read,
    Modified,
    Created,
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub name: String,
    pub full_path: String,
    pub status: FileStatus,
}

#[derive(Clone, Debug)]
pub enum TuiEventKind {
    System,
    Thought,
    ToolCall,
    ToolResult,
    Error,
}

impl TuiEventKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::System => "SYSTEM",
            Self::Thought => "THOUGHT",
            Self::ToolCall => "TOOL",
            Self::ToolResult => "RESULT",
            Self::Error => "ERROR",
        }
    }
}

#[derive(Clone, Debug)]
pub struct TuiEvent {
    pub time: String,
    pub kind: TuiEventKind,
    pub message: String,
}

impl TuiEvent {
    pub fn now(kind: TuiEventKind, message: impl Into<String>) -> Self {
        let now = chrono::Local::now();
        Self {
            time: now.format("%H:%M:%S").to_string(),
            kind,
            message: message.into(),
        }
    }
}

// --- Main TUI App State ---

pub struct TuiApp {
    pub input: String,
    pub goal: String,
    pub events: Vec<TuiEvent>,
    pub current_thought: String,
    pub current_tool: Option<String>,
    pub code_preview: String,
    pub files_touched: Vec<FileEntry>,
    pub circuit_state: CircuitState,
    pub drift_percent: u16,
    pub provider_name: String,
    pub cost: f64,
    pub tokens_used: u32,
    pub max_tokens: u32,
    pub iteration: u32,
    pub max_iterations: u32,
    pub last_verify_pass: Option<bool>,
    pub verify_detail: String,
    pub agent_running: bool,
    pub approval_pending: Option<ApprovalRequest>,
}

/// Pending approval request rendered as a modal overlay.
pub struct ApprovalRequest {
    pub tool_name: String,
    pub description: String,
    pub respond: tokio::sync::oneshot::Sender<bool>,
}

impl TuiApp {
    pub fn new(provider_name: String, config: &AppConfig) -> Self {
        let max_iterations = config.max_iterations as u32;
        let max_tokens = config.context_token_budget as u32;
        Self {
            input: String::new(),
            goal: String::new(),
            events: vec![TuiEvent::now(
                TuiEventKind::System,
                format!("RCA v{} initialized.", env!("CARGO_PKG_VERSION")),
            )],
            current_thought: "Awaiting mission...".to_string(),
            current_tool: None,
            code_preview: String::new(),
            files_touched: Vec::new(),
            circuit_state: CircuitState::Closed,
            drift_percent: 0,
            provider_name,
            cost: 0.0,
            tokens_used: 0,
            max_tokens,
            iteration: 0,
            max_iterations,
            last_verify_pass: None,
            verify_detail: String::new(),
            agent_running: false,
            approval_pending: None,
        }
    }

    /// Process an AgentEvent and update TUI state accordingly.
    pub fn process_agent_event(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::IterationStart {
                iteration,
                max_iterations,
            } => {
                self.iteration = iteration as u32;
                self.max_iterations = max_iterations as u32;
                self.events.push(TuiEvent::now(
                    TuiEventKind::System,
                    format!("Iteration {iteration}/{max_iterations}"),
                ));
            }
            AgentEvent::Thinking { content } => {
                self.current_thought = content.clone();
                self.current_tool = None;
                self.events.push(TuiEvent::now(
                    TuiEventKind::Thought,
                    truncate_for_event(&content, 120),
                ));
            }
            AgentEvent::ToolCallStart {
                tool_name,
                parameters,
            } => {
                self.current_tool = Some(tool_name.clone());
                // Show parameter preview in code area
                self.code_preview = serde_json::to_string_pretty(&parameters).unwrap_or_default();
                self.events.push(TuiEvent::now(
                    TuiEventKind::ToolCall,
                    format!("{tool_name} started"),
                ));
                // Track files touched based on tool name and params
                track_file_touched(&mut self.files_touched, &tool_name, &parameters);
            }
            AgentEvent::ToolCallResult {
                tool_name,
                success,
                output,
                duration_ms,
            } => {
                self.current_tool = None;
                let status = if success { "OK" } else { "FAIL" };
                self.code_preview = truncate_for_event(&output, 500);
                self.events.push(TuiEvent::now(
                    TuiEventKind::ToolResult,
                    format!("{tool_name} {status} ({duration_ms}ms)"),
                ));
            }
            AgentEvent::ApprovalNeeded {
                tool_name,
                description,
                respond,
            } => {
                self.approval_pending = Some(ApprovalRequest {
                    tool_name: tool_name.clone(),
                    description: description.clone(),
                    respond,
                });
                self.events.push(TuiEvent::now(
                    TuiEventKind::System,
                    format!("Approval needed: {tool_name} - {description}"),
                ));
            }
            AgentEvent::LLMResponse {
                provider,
                input_tokens,
                output_tokens,
                cost,
            } => {
                self.tokens_used = self
                    .tokens_used
                    .saturating_add(input_tokens + output_tokens);
                self.cost += cost;
                self.events.push(TuiEvent::now(
                    TuiEventKind::System,
                    format!("{provider}: {input_tokens}+{output_tokens} tokens, ${cost:.4}"),
                ));
            }
            AgentEvent::ContextCompaction {
                before_events,
                after_events,
            } => {
                self.events.push(TuiEvent::now(
                    TuiEventKind::System,
                    format!("Context compacted: {before_events} -> {after_events} events"),
                ));
            }
            AgentEvent::VerificationAttempt {
                success,
                output,
                attempt,
            } => {
                self.last_verify_pass = Some(success);
                self.verify_detail = if success {
                    format!("attempt {attempt}")
                } else {
                    truncate_for_event(&output, 80)
                };
                let status = if success { "PASS" } else { "FAIL" };
                self.events.push(TuiEvent::now(
                    TuiEventKind::System,
                    format!("Verify #{attempt}: {status}"),
                ));
            }
            AgentEvent::CostUpdate { total_cost } => {
                self.cost = total_cost;
            }
            AgentEvent::Finished { success, summary } => {
                self.agent_running = false;
                self.current_tool = None;
                self.current_thought = summary.clone();
                let kind = if success {
                    TuiEventKind::System
                } else {
                    TuiEventKind::Error
                };
                let prefix = if success { "Finished" } else { "Failed" };
                self.events.push(TuiEvent::now(
                    kind,
                    format!("{}: {}", prefix, truncate_for_event(&summary, 100)),
                ));
            }
            AgentEvent::Error { message } => {
                self.events.push(TuiEvent::now(
                    TuiEventKind::Error,
                    truncate_for_event(&message, 120),
                ));
            }
        }
    }
}

/// Internal terminal event types for the TUI event loop.
enum TuiTermEvent {
    Input(crossterm::event::KeyEvent),
    Tick,
    Agent(AgentEvent),
    AgentDone(Result<String, String>),
}

pub async fn run_tui(
    provider: LLMProvider,
    config: Arc<AppConfig>,
    hot_config: SharedHotConfig,
) -> Result<(), Box<dyn std::error::Error>> {
    crossterm::terminal::enable_raw_mode()?;
    let mut stdout = io::stdout();
    crossterm::execute!(stdout, crossterm::terminal::EnterAlternateScreen)?;
    let backend = ratatui::backend::CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Main event channel for terminal events
    let (tx, mut rx) = mpsc::channel::<TuiTermEvent>(256);

    // Keyboard input reader
    let tx_input = tx.clone();
    tokio::spawn(async move {
        loop {
            if event::poll(Duration::from_millis(100)).unwrap() {
                if let CrosstermEvent::Key(key) = event::read().unwrap() {
                    let _ = tx_input.send(TuiTermEvent::Input(key)).await;
                }
            }
        }
    });

    // Tick timer for UI refresh
    let tx_tick = tx.clone();
    tokio::spawn(async move {
        loop {
            let _ = tx_tick.send(TuiTermEvent::Tick).await;
            time::sleep(Duration::from_millis(250)).await;
        }
    });

    // Create LLM client and get provider name for display
    let llm_client = create_llm_client(provider, config.clone())?;
    let provider_name = llm_client.get_model_info().name.clone();

    let mut app = TuiApp::new(provider_name, &config);

    // Shared state for spawning agents on each goal
    let shared_llm = llm_client;
    let shared_config = config.clone();
    let shared_hot_config = hot_config;

    loop {
        terminal.draw(|f| {
            ui::render(f, &app);
            // Render approval modal overlay if pending
            if let Some(ref req) = app.approval_pending {
                ui::render_approval_modal(f, &req.tool_name, &req.description);
            }
        })?;

        tokio::select! {
            Some(event) = rx.recv() => {
                match event {
                    TuiTermEvent::Input(key_event) => {
                        // If approval modal is showing, handle y/n
                        if app.approval_pending.is_some() {
                            match key_event.code {
                                KeyCode::Char('y') | KeyCode::Char('Y') => {
                                    if let Some(req) = app.approval_pending.take() {
                                        let _ = req.respond.send(true);
                                        app.events.push(TuiEvent::now(
                                            TuiEventKind::System,
                                            format!("Approved: {}", req.tool_name),
                                        ));
                                    }
                                }
                                KeyCode::Char('n') | KeyCode::Char('N') => {
                                    if let Some(req) = app.approval_pending.take() {
                                        let _ = req.respond.send(false);
                                        app.events.push(TuiEvent::now(
                                            TuiEventKind::System,
                                            format!("Denied: {}", req.tool_name),
                                        ));
                                    }
                                }
                                _ => {} // Ignore other keys during approval
                            }
                            continue;
                        }

                        match key_event.code {
                            KeyCode::Char(c) => app.input.push(c),
                            KeyCode::Backspace => { app.input.pop(); }
                            KeyCode::Enter => {
                                let input_text = app.input.drain(..).collect::<String>();
                                if input_text.eq_ignore_ascii_case("quit")
                                    || input_text.eq_ignore_ascii_case("exit")
                                {
                                    break;
                                }
                                if input_text.is_empty() || app.agent_running {
                                    continue;
                                }

                                // Set goal and launch ReactAgent
                                app.goal = input_text.clone();
                                app.agent_running = true;
                                app.iteration = 0;
                                app.current_thought = "Initializing agent...".to_string();
                                app.current_tool = None;
                                app.last_verify_pass = None;
                                app.verify_detail.clear();
                                app.files_touched.clear();
                                app.events.push(TuiEvent::now(
                                    TuiEventKind::System,
                                    format!("Goal: {input_text}"),
                                ));

                                // Create agent event channel
                                let (agent_event_tx, mut agent_event_rx) = mpsc::channel::<AgentEvent>(256);

                                // Forward agent events to main TUI channel
                                let tx_agent = tx.clone();
                                tokio::spawn(async move {
                                    while let Some(evt) = agent_event_rx.recv().await {
                                        if tx_agent.send(TuiTermEvent::Agent(evt)).await.is_err() {
                                            break;
                                        }
                                    }
                                });

                                // Build and spawn the ReactAgent
                                let llm_clone = shared_llm.clone();
                                let cfg = shared_config.clone();
                                let hc = shared_hot_config.clone();
                                let cost_tracker = Arc::new(CostTracker::new());
                                let tool_registry = create_default_registry(&cfg);
                                let safety = SafetyGuard::new(
                                    cfg.approval_mode,
                                    PathBuf::from(&cfg.workspace_root),
                                );

                                let mut agent = ReactAgent::new(
                                    llm_clone,
                                    tool_registry,
                                    safety,
                                    cfg.clone(),
                                    cost_tracker,
                                )
                                .with_event_sender(agent_event_tx.clone())
                                .with_hot_config(hc);

                                // Wire approval handler
                                match cfg.approval_mode {
                                    ApprovalMode::FullAuto => {}
                                    ApprovalMode::AutoEdit | ApprovalMode::Manual => {
                                        let handler: Arc<dyn ApprovalHandler> =
                                            Arc::new(TuiApprovalHandler::new(agent_event_tx));
                                        agent = agent.with_approval_handler(handler);
                                    }
                                }

                                let tx_done = tx.clone();
                                let goal = input_text;
                                tokio::spawn(async move {
                                    let result = agent.run(&goal).await;
                                    let _ = tx_done.send(TuiTermEvent::AgentDone(
                                        result.map_err(|e| e.to_string()),
                                    )).await;
                                });
                            }
                            KeyCode::Esc => { break; }
                            _ => {}
                        }
                    }
                    TuiTermEvent::Tick => {}
                    TuiTermEvent::Agent(agent_event) => {
                        app.process_agent_event(agent_event);
                    }
                    TuiTermEvent::AgentDone(result) => {
                        app.agent_running = false;
                        match result {
                            Ok(summary) => {
                                app.current_thought = summary;
                            }
                            Err(err) => {
                                app.current_thought = format!("Agent error: {err}");
                                app.events.push(TuiEvent::now(
                                    TuiEventKind::Error,
                                    truncate_for_event(&err, 120),
                                ));
                            }
                        }
                    }
                }
            }
        }
    }

    crossterm::terminal::disable_raw_mode()?;
    crossterm::execute!(
        terminal.backend_mut(),
        crossterm::terminal::LeaveAlternateScreen,
        crossterm::cursor::Show
    )?;
    terminal.show_cursor()?;

    Ok(())
}

/// Truncate a string for event log display.
fn truncate_for_event(s: &str, max: usize) -> String {
    // Take first line only, then truncate
    let first_line = s.lines().next().unwrap_or(s);
    if first_line.len() > max {
        format!("{}...", &first_line[..max.saturating_sub(3)])
    } else {
        first_line.to_string()
    }
}

/// Track files touched based on tool calls.
fn track_file_touched(files: &mut Vec<FileEntry>, tool_name: &str, params: &serde_json::Value) {
    let path = params
        .get("path")
        .and_then(|v| v.as_str())
        .map(String::from);
    if let Some(name) = path {
        // Avoid duplicates — update status if already tracked
        let status = match tool_name {
            "ReadFile" => FileStatus::Read,
            "WriteFile" => FileStatus::Created,
            "EditFile" | "ApplyDiff" => FileStatus::Modified,
            _ => return,
        };

        if let Some(existing) = files.iter_mut().find(|f| f.full_path == name) {
            // Upgrade: Read -> Modified/Created
            existing.status = status;
        } else {
            // Shorten to filename only for display
            let display_name = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_string();
            files.push(FileEntry {
                name: display_name,
                full_path: name,
                status,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;

    #[test]
    fn test_process_iteration_start() {
        let config = AppConfig::test_config();
        let mut app = TuiApp::new("test-model".to_string(), &config);

        app.process_agent_event(AgentEvent::IterationStart {
            iteration: 3,
            max_iterations: 10,
        });

        assert_eq!(app.iteration, 3);
        assert_eq!(app.max_iterations, 10);
    }

    #[test]
    fn test_process_thinking() {
        let config = AppConfig::test_config();
        let mut app = TuiApp::new("test-model".to_string(), &config);

        app.process_agent_event(AgentEvent::Thinking {
            content: "analyzing the code structure".to_string(),
        });

        assert_eq!(app.current_thought, "analyzing the code structure");
        assert!(app.current_tool.is_none());
    }

    #[test]
    fn test_process_tool_call_start() {
        let config = AppConfig::test_config();
        let mut app = TuiApp::new("test-model".to_string(), &config);

        app.process_agent_event(AgentEvent::ToolCallStart {
            tool_name: "ReadFile".to_string(),
            parameters: serde_json::json!({"path": "src/main.rs"}),
        });

        assert_eq!(app.current_tool, Some("ReadFile".to_string()));
        assert_eq!(app.files_touched.len(), 1);
        assert_eq!(app.files_touched[0].name, "main.rs");
    }

    #[test]
    fn test_process_tool_call_result() {
        let config = AppConfig::test_config();
        let mut app = TuiApp::new("test-model".to_string(), &config);
        app.current_tool = Some("ReadFile".to_string());

        app.process_agent_event(AgentEvent::ToolCallResult {
            tool_name: "ReadFile".to_string(),
            success: true,
            output: "file contents here".to_string(),
            duration_ms: 42,
        });

        assert!(app.current_tool.is_none());
    }

    #[test]
    fn test_process_finished() {
        let config = AppConfig::test_config();
        let mut app = TuiApp::new("test-model".to_string(), &config);
        app.agent_running = true;

        app.process_agent_event(AgentEvent::Finished {
            success: true,
            summary: "Task completed successfully".to_string(),
        });

        assert!(!app.agent_running);
        assert_eq!(app.current_thought, "Task completed successfully");
    }

    #[test]
    fn test_process_cost_update() {
        let config = AppConfig::test_config();
        let mut app = TuiApp::new("test-model".to_string(), &config);

        app.process_agent_event(AgentEvent::CostUpdate { total_cost: 0.0523 });

        assert!((app.cost - 0.0523).abs() < f64::EPSILON);
    }

    #[test]
    fn test_process_verification_attempt() {
        let config = AppConfig::test_config();
        let mut app = TuiApp::new("test-model".to_string(), &config);

        app.process_agent_event(AgentEvent::VerificationAttempt {
            success: false,
            output: "compilation failed".to_string(),
            attempt: 1,
        });

        assert_eq!(app.last_verify_pass, Some(false));
        assert_eq!(app.verify_detail, "compilation failed");

        app.process_agent_event(AgentEvent::VerificationAttempt {
            success: true,
            output: "".to_string(),
            attempt: 2,
        });

        assert_eq!(app.last_verify_pass, Some(true));
        assert_eq!(app.verify_detail, "attempt 2");
    }

    #[test]
    fn test_file_tracking_dedup() {
        let mut files = Vec::new();
        let params = serde_json::json!({"path": "src/main.rs"});

        track_file_touched(&mut files, "ReadFile", &params);
        assert_eq!(files.len(), 1);
        assert!(matches!(files[0].status, FileStatus::Read));

        // Same file, now modified — should update status, not add duplicate
        track_file_touched(&mut files, "EditFile", &params);
        assert_eq!(files.len(), 1);
        assert!(matches!(files[0].status, FileStatus::Modified));
    }

    #[test]
    fn test_truncate_for_event() {
        assert_eq!(truncate_for_event("short", 120), "short");
        let long = "a".repeat(200);
        let result = truncate_for_event(&long, 120);
        assert!(result.len() <= 120);
        assert!(result.ends_with("..."));
    }
}
