use anyhow::Result;
use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::{generate, Shell};
use colored::*;
use log::{error, info};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

mod agent;
mod approval;
mod circuit_breaker;
mod config;
mod config_file;
mod config_watcher;
mod context;
mod cost_tracker;
mod drift;
mod error;
mod event;
mod llm;
mod memory;
mod safety;
mod session;
mod test_utils;
mod tools;
mod tui;

use approval::ReplApprovalHandler;
use config::{AppConfig, ApprovalMode, HotConfig, SharedHotConfig};
use config_file::FileConfig;
use config_watcher::ConfigWatcher;
use cost_tracker::CostTracker;
use llm::{create_llm_client, LLMProvider, StreamToken};
use memory::Memory;
use safety::{ApprovalHandler, SafetyGuard};
use session::{Session, SessionIndex, SessionIndexEntry, SessionStatus};
use tools::create_default_registry;

/// A ReAct-based CLI coding agent with safety layer and Claude Code integration
#[derive(Parser, Debug)]
#[command(author, version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// The LLM provider to use
    #[arg(long, value_enum, default_value_t = LLMProvider::OpenAI)]
    provider: LLMProvider,

    /// Approval mode: manual, auto-edit, full-auto
    #[arg(long, default_value = "manual")]
    approval_mode: String,

    /// Maximum iterations per goal
    #[arg(long)]
    max_iterations: Option<usize>,

    /// Resume a previous session by file path
    #[arg(long)]
    resume: Option<String>,

    /// Enable streaming output (token-by-token)
    #[arg(long)]
    stream: bool,

    /// Verification command to run after agent finishes (e.g. "cargo test")
    #[arg(long)]
    verify_command: Option<String>,

    /// Maximum verification retries before accepting result
    #[arg(long)]
    max_verify_retries: Option<usize>,

    /// Disable drift detection on agent output
    #[arg(long)]
    no_drift_check: bool,

    /// Launch the TUI interface instead of the REPL
    #[arg(long)]
    tui: bool,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Generate shell completions
    Completions {
        /// Shell to generate completions for
        #[arg(value_enum)]
        shell: Shell,
    },
}

/// Spawn a task that prints streaming tokens to stdout.
fn spawn_stream_printer(mut rx: mpsc::Receiver<StreamToken>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(token) = rx.recv().await {
            match token {
                StreamToken::Text(text) => {
                    print!("{text}");
                    let _ = io::stdout().flush();
                }
                StreamToken::Thinking(text) => {
                    print!("{}", text.dimmed());
                    let _ = io::stdout().flush();
                }
                StreamToken::ToolCallComplete(tc) => {
                    println!("{} {}", "[tool]".blue(), tc.name);
                }
                StreamToken::Done {
                    input_tokens,
                    output_tokens,
                    ..
                } => {
                    println!(
                        "\n{}",
                        format!("[tokens: {input_tokens}in/{output_tokens}out]").dimmed()
                    );
                }
            }
        }
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    // Load .env — try current directory first, then exe-relative path.
    // dotenvy won't overwrite vars already set in the environment (e.g. from PowerShell),
    // so system env vars always take priority over .env file values.
    let loaded_dotenv = dotenvy::from_path(std::path::Path::new(".env")).is_ok();
    if !loaded_dotenv {
        let current_exe = std::env::current_exe()?;
        let project_root = current_exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .unwrap_or_else(|| std::path::Path::new("."));
        dotenvy::from_path(project_root.join(".env")).ok();
    }

    env_logger::builder()
        .filter_level(log::LevelFilter::Info)
        .init();

    let cli = Cli::parse();
    info!("CLI arguments parsed.");

    // Handle subcommands
    if let Some(Commands::Completions { shell }) = &cli.command {
        let mut cmd = Cli::command();
        let bin_name = cmd.get_name().to_string();
        generate(*shell, &mut cmd, bin_name, &mut io::stdout());
        return Ok(());
    }

    // Load config: TOML defaults < env vars < CLI flags
    let mut config = AppConfig::load()?;

    // Apply file config as defaults (env vars already override in AppConfig::load)
    if let Some(file_config) = FileConfig::load_default() {
        file_config.apply_to(&mut config);
    }

    // Override config with CLI args
    if let Ok(mode) = cli.approval_mode.parse::<ApprovalMode>() {
        config.approval_mode = mode;
    }
    if let Some(max_iter) = cli.max_iterations {
        config.max_iterations = max_iter;
    }
    if let Some(ref verify_cmd) = cli.verify_command {
        config.verify_command = Some(verify_cmd.clone());
    }
    if let Some(max_retries) = cli.max_verify_retries {
        config.max_verify_retries = max_retries;
    }

    let config = Arc::new(config);

    // Create shared hot config and spawn watcher
    let hot_config: SharedHotConfig =
        Arc::new(tokio::sync::RwLock::new(HotConfig::from(config.as_ref())));
    let watcher = ConfigWatcher::new(hot_config.clone());
    let _watcher_handle = watcher.spawn();

    // TUI mode
    if cli.tui {
        return tui::run_tui(cli.provider, config, hot_config)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"));
    }

    println!("{}", "================================".cyan());
    println!("{}", " Rust CLI Coding Agent v2.0".bold().cyan());
    println!("{}", "================================".cyan());
    println!("{} {}", "Provider:".bold(), cli.provider);
    println!("{} {}", "Approval:".bold(), config.approval_mode);
    println!("{} {}", "Max iter:".bold(), config.max_iterations);
    if cli.stream {
        println!("{} enabled", "Stream:".bold());
    }
    println!();

    // Handle session resume
    if let Some(session_path) = &cli.resume {
        let session = Session::load(session_path)?;
        println!(
            "{} {} ({})",
            "Resuming session:".yellow(),
            session.id,
            session.goal
        );

        let llm_client = create_llm_client(cli.provider, config.clone())?;
        let tool_registry = create_default_registry(&config);
        let safety = SafetyGuard::new(config.approval_mode, PathBuf::from(&config.workspace_root));
        let cost_tracker = Arc::new(CostTracker::new());

        let mut agent_builder = agent::ReactAgent::new(
            llm_client,
            tool_registry,
            safety,
            config.clone(),
            cost_tracker.clone(),
        )
        .with_events(session.events)
        .with_hot_config(hot_config.clone());

        // Wire approval handler based on mode
        match config.approval_mode {
            ApprovalMode::FullAuto => {} // No handler needed, SafetyGuard auto-approves
            ApprovalMode::AutoEdit | ApprovalMode::Manual => {
                let handler: Arc<dyn ApprovalHandler> = Arc::new(ReplApprovalHandler::new(60));
                agent_builder = agent_builder.with_approval_handler(handler);
            }
        }

        let _stream_handle = if cli.stream {
            let (tx, rx) = mpsc::channel(256);
            let handle = spawn_stream_printer(rx);
            agent_builder = agent_builder.with_stream(tx);
            Some(handle)
        } else {
            None
        };

        let mut agent = agent_builder;

        match agent.run(&session.goal).await {
            Ok(summary) => {
                println!("{} {}", "Done:".green().bold(), summary);
                if !cli.no_drift_check {
                    let report = drift::detect_drift(&session.goal, agent.events());
                    if report.has_drift() {
                        println!("{}", report.summary().yellow());
                    }
                }
            }
            Err(e) => {
                error!("Agent failed: {e:?}");
                println!("{} {}", "Failed:".red().bold(), e);
            }
        }

        println!("{} ${:.4}", "Cost:".bold(), cost_tracker.get_total_cost());
        return Ok(());
    }

    // Interactive loop
    loop {
        println!(
            "{}",
            "Enter your goal (or 'quit' to exit, /help for commands):".yellow()
        );
        io::stdout().flush()?;

        let mut goal = String::new();
        io::stdin().read_line(&mut goal)?;
        let goal = goal.trim();

        if goal.eq_ignore_ascii_case("quit") || goal.eq_ignore_ascii_case("exit") {
            println!("{}", "Goodbye!".bold().cyan());
            break;
        }

        if goal.is_empty() {
            println!("{}", "Goal cannot be empty.".red());
            continue;
        }

        // REPL commands
        if goal == "/help" {
            println!("{}", "Available commands:".bold());
            println!("  {}  - List recent sessions", "/sessions".cyan());
            println!("  {} - Resume a session by short ID", "/resume <id>".cyan());
            println!("  {} - Search session goals", "/search <query>".cyan());
            println!("  {}   - Show session memory", "/memory".cyan());
            println!("  {}     - This help message", "/help".cyan());
            println!("  {}     - Exit the agent", "quit".cyan());
            continue;
        }

        if goal == "/sessions" {
            let index = SessionIndex::load();
            let recent = index.recent(10);
            if recent.is_empty() {
                println!("{}", "No sessions found.".dimmed());
            } else {
                println!("{}", "Recent sessions:".bold());
                for entry in recent {
                    let status = match entry.status {
                        SessionStatus::Completed => "OK".green(),
                        SessionStatus::Failed => "FAIL".red(),
                        SessionStatus::Interrupted => "INT".yellow(),
                    };
                    println!(
                        "  {} [{}] {} ({})",
                        entry.short_id.cyan(),
                        status,
                        entry.goal,
                        entry.created_at.format("%Y-%m-%d %H:%M")
                    );
                }
            }
            continue;
        }

        if let Some(query) = goal.strip_prefix("/search ") {
            let index = SessionIndex::load();
            let results = index.search(query.trim());
            if results.is_empty() {
                println!("{}", "No matching sessions found.".dimmed());
            } else {
                println!(
                    "{} '{}' ({} results):",
                    "Search for".bold(),
                    query.trim(),
                    results.len()
                );
                for entry in results {
                    println!(
                        "  {} {} ({})",
                        entry.short_id.cyan(),
                        entry.goal,
                        entry.created_at.format("%Y-%m-%d %H:%M")
                    );
                }
            }
            continue;
        }

        if let Some(short_id) = goal.strip_prefix("/resume ") {
            let index = SessionIndex::load();
            match index.find_by_short_id(short_id.trim()) {
                Some(entry) => match Session::load(&entry.file_path) {
                    Ok(resumed_session) => {
                        println!(
                            "{} {} ({})",
                            "Resuming:".yellow(),
                            entry.short_id,
                            entry.goal
                        );
                        let llm_client = create_llm_client(cli.provider, config.clone())?;
                        let tool_registry = create_default_registry(&config);
                        let safety = SafetyGuard::new(
                            config.approval_mode,
                            PathBuf::from(&config.workspace_root),
                        );
                        let cost_tracker = Arc::new(CostTracker::new());
                        let memory_content = Memory::read();

                        let mut agent_builder = agent::ReactAgent::new(
                            llm_client,
                            tool_registry,
                            safety,
                            config.clone(),
                            cost_tracker.clone(),
                        )
                        .with_events(resumed_session.events)
                        .with_memory(memory_content);

                        if cli.stream {
                            let (tx, rx) = mpsc::channel(256);
                            let _handle = spawn_stream_printer(rx);
                            agent_builder = agent_builder.with_stream(tx);
                        }

                        let mut agent = agent_builder;
                        match agent.run(&resumed_session.goal).await {
                            Ok(summary) => println!("{} {}", "Done:".green().bold(), summary),
                            Err(e) => println!("{} {}", "Failed:".red().bold(), e),
                        }
                        println!("{} ${:.4}", "Cost:".bold(), cost_tracker.get_total_cost());
                    }
                    Err(e) => println!("{} {}", "Failed to load session:".red(), e),
                },
                None => println!("{}", "Session not found.".red()),
            }
            continue;
        }

        if goal == "/memory" {
            let content = Memory::read();
            if content.is_empty() {
                println!("{}", "No session memory yet.".dimmed());
            } else {
                println!("{}", "Session Memory:".bold());
                println!("{content}");
            }
            continue;
        }

        println!("{} {}", "Goal:".bold().green(), goal);

        let llm_client = create_llm_client(cli.provider, config.clone())?;
        let tool_registry = create_default_registry(&config);
        let safety = SafetyGuard::new(config.approval_mode, PathBuf::from(&config.workspace_root));
        let cost_tracker = Arc::new(CostTracker::new());
        let memory_content = Memory::read();

        let mut agent_builder = agent::ReactAgent::new(
            llm_client,
            tool_registry,
            safety,
            config.clone(),
            cost_tracker.clone(),
        )
        .with_memory(memory_content)
        .with_hot_config(hot_config.clone());

        // Wire approval handler based on mode
        match config.approval_mode {
            ApprovalMode::FullAuto => {} // No handler needed, SafetyGuard auto-approves
            ApprovalMode::AutoEdit | ApprovalMode::Manual => {
                let handler: Arc<dyn ApprovalHandler> = Arc::new(ReplApprovalHandler::new(60));
                agent_builder = agent_builder.with_approval_handler(handler);
            }
        }

        let _stream_handle = if cli.stream {
            let (tx, rx) = mpsc::channel(256);
            let handle = spawn_stream_printer(rx);
            agent_builder = agent_builder.with_stream(tx);
            Some(handle)
        } else {
            None
        };

        let mut agent = agent_builder;

        // Create session for persistence
        let mut session = Session::new(goal);

        let run_result = agent.run(goal).await;
        let session_status;
        match &run_result {
            Ok(summary) => {
                println!("{} {}", "Done:".green().bold(), summary);
                session_status = SessionStatus::Completed;
                if !cli.no_drift_check {
                    let report = drift::detect_drift(goal, agent.events());
                    if report.has_drift() {
                        println!("{}", report.summary().yellow());
                    }
                }
            }
            Err(e) => {
                error!("Agent failed: {e:?}");
                println!("{} {}", "Failed:".red().bold(), e);
                session_status = SessionStatus::Failed;
            }
        }

        // Save session
        session.events = agent.events().clone();
        let session_path = format!("sessions/{}.json", session.id);
        if let Err(e) = std::fs::create_dir_all("sessions") {
            info!("Could not create sessions dir: {e}");
        } else if let Err(e) = session.save(&session_path) {
            info!("Could not save session: {e}");
        } else {
            println!("{} {}", "Session saved:".dimmed(), session_path);
        }

        // Update session index
        let id_str = session.id.to_string();
        let mut index = SessionIndex::load();
        index.upsert(SessionIndexEntry {
            id: session.id,
            short_id: id_str[..8].to_string(),
            goal: goal.to_string(),
            created_at: session.created_at,
            status: session_status.clone(),
            event_count: session.events.len(),
            file_path: session_path.clone(),
        });
        if let Err(e) = index.save() {
            info!("Could not save session index: {e}");
        }

        // Append to memory on successful completion
        if session_status == SessionStatus::Completed {
            if let Ok(ref summary) = run_result {
                if let Err(e) = Memory::append_summary(goal, summary) {
                    info!("Could not append to memory: {e}");
                }
            }
        }

        println!("{} ${:.4}", "Cost:".bold(), cost_tracker.get_total_cost());
        println!("{}", "================================".cyan());
    }

    Ok(())
}
