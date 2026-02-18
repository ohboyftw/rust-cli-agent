#![allow(dead_code)]

use anyhow::Result;
use clap::Parser;
use colored::*;
use log::{error, info};
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

mod agent;
mod config;
mod context;
mod cost_tracker;
mod error;
mod event;
mod llm;
mod safety;
mod session;
mod tools;

use config::{AppConfig, ApprovalMode};
use cost_tracker::CostTracker;
use llm::{create_llm_client, LLMProvider};
use safety::SafetyGuard;
use session::Session;
use tools::create_default_registry;

/// A ReAct-based CLI coding agent with safety layer and Claude Code integration
#[derive(Parser, Debug)]
#[command(author, version, about)]
struct Cli {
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
}

#[tokio::main]
async fn main() -> Result<()> {
    // Load .env
    let current_exe = std::env::current_exe()?;
    let project_root = current_exe
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .unwrap_or_else(|| std::path::Path::new("."));
    let dotenv_path = project_root.join(".env");
    dotenvy::from_path(dotenv_path).ok();

    env_logger::builder()
        .filter_level(log::LevelFilter::Info)
        .init();

    let cli = Cli::parse();
    info!("CLI arguments parsed.");

    // Load config
    let mut config = AppConfig::load()?;

    // Override config with CLI args
    if let Ok(mode) = cli.approval_mode.parse::<ApprovalMode>() {
        config.approval_mode = mode;
    }
    if let Some(max_iter) = cli.max_iterations {
        config.max_iterations = max_iter;
    }

    let config = Arc::new(config);

    println!("{}", "================================".cyan());
    println!("{}", " Rust CLI Coding Agent v2.0".bold().cyan());
    println!("{}", "================================".cyan());
    println!("{} {}", "Provider:".bold(), cli.provider);
    println!("{} {}", "Approval:".bold(), config.approval_mode);
    println!("{} {}", "Max iter:".bold(), config.max_iterations);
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

        let mut agent = agent::ReactAgent::new(
            llm_client,
            tool_registry,
            safety,
            config.clone(),
            cost_tracker.clone(),
        )
        .with_events(session.events);

        match agent.run(&session.goal).await {
            Ok(summary) => println!("{} {}", "Done:".green().bold(), summary),
            Err(e) => {
                error!("Agent failed: {:?}", e);
                println!("{} {}", "Failed:".red().bold(), e);
            }
        }

        println!("{} ${:.4}", "Cost:".bold(), cost_tracker.get_total_cost());
        return Ok(());
    }

    // Interactive loop
    loop {
        println!("{}", "Enter your goal (or 'quit' to exit):".yellow());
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

        println!("{} {}", "Goal:".bold().green(), goal);

        let llm_client = create_llm_client(cli.provider, config.clone())?;
        let tool_registry = create_default_registry(&config);
        let safety = SafetyGuard::new(config.approval_mode, PathBuf::from(&config.workspace_root));
        let cost_tracker = Arc::new(CostTracker::new());

        let mut agent = agent::ReactAgent::new(
            llm_client,
            tool_registry,
            safety,
            config.clone(),
            cost_tracker.clone(),
        );

        // Create session for persistence
        let mut session = Session::new(goal);

        match agent.run(goal).await {
            Ok(summary) => {
                println!("{} {}", "Done:".green().bold(), summary);
            }
            Err(e) => {
                error!("Agent failed: {:?}", e);
                println!("{} {}", "Failed:".red().bold(), e);
            }
        }

        // Save session
        session.events = agent.events().clone();
        let session_path = format!("sessions/{}.json", session.id);
        if let Err(e) = std::fs::create_dir_all("sessions") {
            info!("Could not create sessions dir: {}", e);
        } else if let Err(e) = session.save(&session_path) {
            info!("Could not save session: {}", e);
        } else {
            println!("{} {}", "Session saved:".dimmed(), session_path);
        }

        println!("{} ${:.4}", "Cost:".bold(), cost_tracker.get_total_cost());
        println!("{}", "================================".cyan());
    }

    Ok(())
}
