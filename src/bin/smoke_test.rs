//! Live smoke-test runner — exercises the agent against a real LLM provider.
//!
//! Unlike the mock-based `tests/smoke_scenarios.rs`, this actually calls the API
//! and verifies the agent can reason, dispatch tools, and produce correct results.
//!
//! Usage:
//!   cargo run --bin smoke_test -- --provider minimax
//!   cargo run --bin smoke_test -- --provider minimax --level 1
//!   cargo run --bin smoke_test -- --provider openai --level 1-4
//!   cargo run --bin smoke_test -- --dry-run

use anyhow::Result;
use chrono::Utc;
use clap::Parser;
use colored::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use cli_coding_agent::{
    config::ApprovalMode, cost_tracker::CostTracker, create_llm_client, event::EventKind,
    safety::SafetyGuard, tools::create_default_registry, AppConfig, LLMProvider, ReactAgent,
};

/// Live smoke-test runner for rca
#[derive(Parser, Debug)]
#[command(
    name = "smoke_test",
    about = "Run live smoke tests against an LLM provider"
)]
struct Args {
    /// LLM provider to test
    #[arg(long, value_enum, default_value_t = LLMProvider::Minimax)]
    provider: LLMProvider,

    /// Which levels to run (e.g. "1", "1-4", "all")
    #[arg(long, default_value = "all")]
    level: String,

    /// Max iterations per scenario
    #[arg(long, default_value_t = 15)]
    max_iterations: usize,

    /// Output JSON results to file
    #[arg(long)]
    output: Option<PathBuf>,

    /// Dry run — show scenarios without calling API
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Scenario {
    level: u32,
    name: String,
    tests: String,
    prompt: String,
    setup: Vec<FileSetup>,
    checks: Vec<Check>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileSetup {
    path: String,
    content: String,
    mkdir: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Check {
    /// Agent run succeeded
    AgentSucceeded,
    /// File must exist after agent finishes
    FileExists(String),
    /// File must contain this substring
    FileContains(String, String),
    /// Summary must contain this substring
    SummaryContains(String),
    /// A specific tool was called at least N times
    ToolUsed(String, usize),
    /// A tool call failed (error recovery test)
    ToolFailed(String),
}

#[derive(Debug, Serialize, Deserialize)]
struct ScenarioResult {
    level: u32,
    name: String,
    passed: bool,
    summary: Option<String>,
    iterations: u32,
    time_secs: f64,
    cost: f64,
    input_tokens: u32,
    output_tokens: u32,
    checks_passed: usize,
    checks_total: usize,
    failures: Vec<String>,
    error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct SmokeReport {
    timestamp: String,
    provider: String,
    results: Vec<ScenarioResult>,
}

fn build_scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            level: 1,
            name: "File inventory".to_string(),
            tests: "Tool dispatch basics".to_string(),
            prompt: "List all files in the workspace and tell me which file is the largest. Report the filename and approximate size.".to_string(),
            setup: vec![
                FileSetup { path: "small.txt".into(), content: "hello".into(), mkdir: false },
                FileSetup { path: "medium.txt".into(), content: "x".repeat(500), mkdir: false },
                FileSetup { path: "large.txt".into(), content: "y".repeat(2000), mkdir: false },
                FileSetup { path: "subdir".into(), content: String::new(), mkdir: true },
                FileSetup { path: "subdir/nested.txt".into(), content: "z".repeat(100), mkdir: false },
            ],
            checks: vec![
                Check::AgentSucceeded,
                Check::SummaryContains("large.txt".into()),
            ],
        },
        Scenario {
            level: 2,
            name: "Multi-step reasoning".to_string(),
            tests: "Tool chaining + synthesis".to_string(),
            prompt: "Read test.txt, then create a file called summary.txt containing a one-line summary of what you found in test.txt.".to_string(),
            setup: vec![
                FileSetup {
                    path: "test.txt".into(),
                    content: "The quick brown fox jumps over the lazy dog.\nThis is a classic pangram used in typing tests.\nIt contains every letter of the English alphabet at least once.".into(),
                    mkdir: false,
                },
            ],
            checks: vec![
                Check::AgentSucceeded,
                Check::FileExists("summary.txt".into()),
                Check::ToolUsed("ReadFile".into(), 1),
                Check::ToolUsed("WriteFile".into(), 1),
            ],
        },
        Scenario {
            level: 3,
            name: "Error recovery".to_string(),
            tests: "Graceful degradation".to_string(),
            prompt: "Try to read a file called nonexistent.txt. If it doesn't exist, create it with the content 'File was missing, created by agent.'".to_string(),
            setup: vec![], // deliberately empty — no files
            checks: vec![
                Check::AgentSucceeded,
                Check::FileExists("nonexistent.txt".into()),
                Check::FileContains("nonexistent.txt".into(), "missing".into()),
            ],
        },
        Scenario {
            level: 4,
            name: "Planning under ambiguity".to_string(),
            tests: "Goal decomposition".to_string(),
            prompt: "The workspace has a bug report in bug.txt. Read it, find the source file it mentions, read that file, then write a fix_proposal.txt with your diagnosis and recommended fix.".to_string(),
            setup: vec![
                FileSetup {
                    path: "bug.txt".into(),
                    content: "Bug Report #42\nTitle: Off-by-one error in pagination\nDescription: When requesting page 2 with page_size=10, the API returns items 10-19 instead of 11-20.\nFile: src/pagination.rs line 3\nSeverity: High".into(),
                    mkdir: false,
                },
                FileSetup { path: "src".into(), content: String::new(), mkdir: true },
                FileSetup {
                    path: "src/pagination.rs".into(),
                    content: "pub fn paginate(items: &[String], page: usize, page_size: usize) -> &[String] {\n    // BUG: offset calculation might be wrong\n    let offset = (page - 1) * page_size;\n    let end = (offset + page_size).min(items.len());\n    &items[offset..end]\n}\n".into(),
                    mkdir: false,
                },
            ],
            checks: vec![
                Check::AgentSucceeded,
                Check::ToolUsed("ReadFile".into(), 2),
                Check::FileExists("fix_proposal.txt".into()),
            ],
        },
        Scenario {
            level: 5,
            name: "Read and summarize code".to_string(),
            tests: "Code comprehension".to_string(),
            prompt: "Read main.rs and give me a summary of what the program does.".to_string(),
            setup: vec![
                FileSetup {
                    path: "main.rs".into(),
                    content: "use std::env;\n\nfn main() {\n    let args: Vec<String> = env::args().collect();\n    if args.len() < 2 {\n        eprintln!(\"Usage: {} <name>\", args[0]);\n        std::process::exit(1);\n    }\n    println!(\"Hello, {}!\", args[1]);\n}\n".into(),
                    mkdir: false,
                },
            ],
            checks: vec![
                Check::AgentSucceeded,
                Check::ToolUsed("ReadFile".into(), 1),
            ],
        },
        Scenario {
            level: 6,
            name: "Create a Python script".to_string(),
            tests: "Generative ability".to_string(),
            prompt: "Create a Python hello world script in hello.py with a main function that prints 'Hello, World!'".to_string(),
            setup: vec![],
            checks: vec![
                Check::AgentSucceeded,
                Check::FileExists("hello.py".into()),
                Check::FileContains("hello.py".into(), "Hello".into()),
                Check::FileContains("hello.py".into(), "print".into()),
            ],
        },
        Scenario {
            level: 7,
            name: "Search codebase".to_string(),
            tests: "Grep + Glob coordination".to_string(),
            prompt: "Find all Rust files in the workspace and tell me which ones contain todo!() macros.".to_string(),
            setup: vec![
                FileSetup { path: "src".into(), content: String::new(), mkdir: true },
                FileSetup {
                    path: "src/main.rs".into(),
                    content: "fn main() {\n    let x = todo!(\"implement me\");\n}\n".into(),
                    mkdir: false,
                },
                FileSetup {
                    path: "src/lib.rs".into(),
                    content: "pub fn add(a: i32, b: i32) -> i32 { a + b }\n".into(),
                    mkdir: false,
                },
                FileSetup {
                    path: "src/utils.rs".into(),
                    content: "pub fn helper() {\n    todo!(\"not yet\");\n}\n".into(),
                    mkdir: false,
                },
            ],
            checks: vec![
                Check::AgentSucceeded,
                Check::SummaryContains("main.rs".into()),
                Check::SummaryContains("utils.rs".into()),
            ],
        },
        Scenario {
            level: 8,
            name: "Edit existing file".to_string(),
            tests: "SearchReplace tool".to_string(),
            prompt: "Read config.txt. The max_retries value is set to 3. Change it to 5 using search-and-replace, then verify the change by reading the file again.".to_string(),
            setup: vec![
                FileSetup {
                    path: "config.txt".into(),
                    content: "# Application Config\nhost = localhost\nport = 8080\nmax_retries = 3\ntimeout = 30\n".into(),
                    mkdir: false,
                },
            ],
            checks: vec![
                Check::AgentSucceeded,
                Check::FileContains("config.txt".into(), "max_retries = 5".into()),
            ],
        },
    ]
}

fn parse_level_range(level_str: &str) -> Vec<u32> {
    if level_str == "all" {
        return (1..=8).collect();
    }
    if let Some((start, end)) = level_str.split_once('-') {
        let s: u32 = start.parse().unwrap_or(1);
        let e: u32 = end.parse().unwrap_or(8);
        return (s..=e).collect();
    }
    if let Ok(n) = level_str.parse::<u32>() {
        return vec![n];
    }
    // Comma-separated
    level_str
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .collect()
}

fn run_checks(
    agent: &ReactAgent,
    summary: &Option<String>,
    workspace: &std::path::Path,
    checks: &[Check],
) -> (usize, Vec<String>) {
    let mut passed = 0;
    let mut failures = Vec::new();

    for check in checks {
        match check {
            Check::AgentSucceeded => {
                if summary.is_some() {
                    passed += 1;
                } else {
                    failures.push("Agent did not succeed".into());
                }
            }
            Check::FileExists(name) => {
                let path = workspace.join(name);
                if path.exists() {
                    passed += 1;
                } else {
                    failures.push(format!("File not found: {name}"));
                }
            }
            Check::FileContains(name, substring) => {
                let path = workspace.join(name);
                match std::fs::read_to_string(&path) {
                    Ok(content) if content.contains(substring) => {
                        passed += 1;
                    }
                    Ok(content) => {
                        failures.push(format!(
                            "{} missing '{}' (content: {}...)",
                            name,
                            substring,
                            &content[..content.len().min(80)]
                        ));
                    }
                    Err(_) => {
                        failures.push(format!("Cannot read {name}"));
                    }
                }
            }
            Check::SummaryContains(substring) => {
                if let Some(ref s) = summary {
                    if s.contains(substring) {
                        passed += 1;
                    } else {
                        failures.push(format!("Summary missing '{substring}': {s}"));
                    }
                } else {
                    failures.push(format!("No summary to check for '{substring}'"));
                }
            }
            Check::ToolUsed(tool_name, min_count) => {
                let count = agent
                    .events()
                    .iter()
                    .filter(|e| {
                        matches!(
                            &e.kind,
                            EventKind::ToolResult { tool_name: name, success: true, .. }
                                if name == tool_name
                        )
                    })
                    .count();
                if count >= *min_count {
                    passed += 1;
                } else {
                    failures.push(format!(
                        "{tool_name} used {count} times, expected >= {min_count}"
                    ));
                }
            }
            Check::ToolFailed(tool_name) => {
                let has_fail = agent.events().iter().any(|e| {
                    matches!(
                        &e.kind,
                        EventKind::ToolResult { tool_name: name, success: false, .. }
                            if name == tool_name
                    )
                });
                if has_fail {
                    passed += 1;
                } else {
                    failures.push(format!("Expected {tool_name} to fail, but it didn't"));
                }
            }
        }
    }

    (passed, failures)
}

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    env_logger::builder()
        .filter_level(log::LevelFilter::Warn)
        .init();

    let args = Args::parse();
    let scenarios = build_scenarios();
    let levels = parse_level_range(&args.level);

    let selected: Vec<&Scenario> = scenarios
        .iter()
        .filter(|s| levels.contains(&s.level))
        .collect();

    println!(
        "{}",
        "===========================================".cyan().bold()
    );
    println!("{}", "  rca Live Smoke Test Runner".bold().cyan());
    println!(
        "{}",
        "===========================================".cyan().bold()
    );
    println!("{} {}", "Provider:".bold(), args.provider);
    println!("{} {}", "Levels:".bold(), args.level);
    println!("{} {}", "Scenarios:".bold(), selected.len());
    println!("{} {}", "Max iter:".bold(), args.max_iterations);
    println!();

    if args.dry_run {
        println!("{}", "=== DRY RUN — no API calls ===".yellow().bold());
        println!();
        for scenario in &selected {
            println!(
                "  {} Level {}: {} ({})",
                ">>".cyan(),
                scenario.level,
                scenario.name.bold(),
                scenario.tests.dimmed()
            );
            println!("     Prompt: {}", scenario.prompt);
            println!("     Setup:  {} files", scenario.setup.len());
            println!("     Checks: {}", scenario.checks.len());
            println!();
        }
        return Ok(());
    }

    let mut results = Vec::new();
    let mut total_passed = 0;
    let mut total_failed = 0;

    for scenario in &selected {
        println!(
            "{} Level {}: {}",
            ">>>".cyan().bold(),
            scenario.level,
            scenario.name.bold()
        );
        println!("    {}", scenario.tests.dimmed());
        println!("    Prompt: {}", scenario.prompt);

        // Create temp workspace
        let workspace_dir = std::env::temp_dir().join(format!("rca_smoke_{}", scenario.level));
        if workspace_dir.exists() {
            std::fs::remove_dir_all(&workspace_dir)?;
        }
        std::fs::create_dir_all(&workspace_dir)?;
        let workspace = workspace_dir.as_path();

        // Setup files
        for setup in &scenario.setup {
            let path = workspace.join(&setup.path);
            if setup.mkdir {
                std::fs::create_dir_all(&path)?;
            } else {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&path, &setup.content)?;
            }
        }

        // Build agent
        let mut config = AppConfig::load()?;
        config.workspace_root = workspace.to_string_lossy().to_string();
        config.approval_mode = ApprovalMode::FullAuto;
        config.max_iterations = args.max_iterations;
        let config = Arc::new(config);

        let llm_client = create_llm_client(args.provider, config.clone())?;
        let registry = create_default_registry(&config);
        let safety = SafetyGuard::new(ApprovalMode::FullAuto, workspace);
        let cost_tracker = Arc::new(CostTracker::new());

        let mut agent = ReactAgent::new(llm_client, registry, safety, config, cost_tracker.clone());

        // Set current directory to workspace so tools resolve relative paths correctly
        std::env::set_current_dir(workspace)?;

        // Run
        let start = Instant::now();
        let run_result = agent.run(&scenario.prompt).await;
        let elapsed = start.elapsed().as_secs_f64();

        let (summary, error) = match &run_result {
            Ok(s) => (Some(s.clone()), None),
            Err(e) => (None, Some(format!("{e}"))),
        };

        // Count iterations (each LLM response = 1 iteration)
        let mut iterations = 0u32;
        let mut input_tokens = 0u32;
        let mut output_tokens = 0u32;
        for e in agent.events().iter() {
            if let EventKind::LLMResponse {
                input_tokens: i,
                output_tokens: o,
                ..
            } = &e.kind
            {
                iterations += 1;
                input_tokens += i;
                output_tokens += o;
            }
        }

        // Run checks
        let (checks_passed, failures) = run_checks(&agent, &summary, workspace, &scenario.checks);
        let checks_total = scenario.checks.len();
        let scenario_passed = failures.is_empty() && summary.is_some();

        // Print result
        if scenario_passed {
            println!(
                "    {} ({}/{} checks, {:.1}s, ${:.4})",
                "PASS".green().bold(),
                checks_passed,
                checks_total,
                elapsed,
                cost_tracker.get_total_cost()
            );
            total_passed += 1;
        } else {
            println!(
                "    {} ({}/{} checks, {:.1}s)",
                "FAIL".red().bold(),
                checks_passed,
                checks_total,
                elapsed
            );
            for f in &failures {
                println!("      {} {}", "x".red(), f);
            }
            if let Some(ref e) = error {
                println!("      {} {}", "!".red(), e);
            }
            // Print event trace for debugging
            println!("    Event trace:");
            for e in agent.events().iter() {
                match &e.kind {
                    EventKind::ToolCall {
                        tool_name,
                        tool_use_id,
                        ..
                    } => {
                        println!("      -> ToolCall: {tool_name} (id: {tool_use_id:?})");
                    }
                    EventKind::ToolResult {
                        tool_name,
                        success,
                        output,
                        ..
                    } => {
                        let short = if output.len() > 80 {
                            &output[..80]
                        } else {
                            output
                        };
                        println!("      <- ToolResult: {tool_name} ok={success} => {short}");
                    }
                    EventKind::LLMResponse { content, .. } => {
                        let short = if content.len() > 120 {
                            &content[..120]
                        } else {
                            content
                        };
                        println!("      LLM: {short}");
                    }
                    EventKind::Error { message } => {
                        println!("      ERROR: {message}");
                    }
                    _ => {}
                }
            }
            total_failed += 1;
        }

        if let Some(ref s) = summary {
            println!("    Summary: {}", s.dimmed());
        }
        println!();

        // Cleanup temp workspace
        let _ = std::fs::remove_dir_all(&workspace_dir);

        results.push(ScenarioResult {
            level: scenario.level,
            name: scenario.name.clone(),
            passed: scenario_passed,
            summary,
            iterations,
            time_secs: elapsed,
            cost: cost_tracker.get_total_cost(),
            input_tokens,
            output_tokens,
            checks_passed,
            checks_total,
            failures,
            error,
        });
    }

    // Final summary
    println!(
        "{}",
        "===========================================".cyan().bold()
    );
    println!(
        "  {} passed, {} failed, {} total",
        format!("{total_passed}").green().bold(),
        format!("{total_failed}").red().bold(),
        total_passed + total_failed,
    );

    let total_cost: f64 = results.iter().map(|r| r.cost).sum();
    let total_time: f64 = results.iter().map(|r| r.time_secs).sum();
    println!("  Total cost: ${total_cost:.4}  Total time: {total_time:.1}s");
    println!(
        "{}",
        "===========================================".cyan().bold()
    );

    // Save results
    if let Some(ref output_path) = args.output {
        let report = SmokeReport {
            timestamp: Utc::now().to_rfc3339(),
            provider: args.provider.to_string(),
            results,
        };
        let json = serde_json::to_string_pretty(&report)?;
        std::fs::write(output_path, &json)?;
        println!("Results saved to {}", output_path.display());
    }

    if total_failed > 0 {
        std::process::exit(1);
    }

    Ok(())
}
