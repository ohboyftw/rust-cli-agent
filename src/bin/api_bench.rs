//! API benchmark runner for real-provider evaluation.
//!
//! Usage:
//!   cargo run --bin api_bench -- --provider claude --tasks all --output results.json
//!   cargo run --bin api_bench -- --dry-run

use anyhow::Result;
use chrono::Utc;
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// API benchmark runner for rust-cli-agent
#[derive(Parser, Debug)]
#[command(
    name = "api_bench",
    about = "Run coding task benchmarks against LLM providers"
)]
struct Args {
    /// Providers to benchmark (can specify multiple)
    #[arg(long, value_delimiter = ',', default_value = "openai")]
    providers: Vec<String>,

    /// Task IDs to run (comma-separated, or "all")
    #[arg(long, default_value = "all")]
    tasks: String,

    /// Output JSON results file
    #[arg(long)]
    output: Option<PathBuf>,

    /// Output Markdown report file
    #[arg(long)]
    report: Option<PathBuf>,

    /// Dry run — print task specs without calling APIs
    #[arg(long)]
    dry_run: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct TaskSpec {
    id: String,
    name: String,
    difficulty: String,
    description: String,
    scaffold_file: String,
    test_file: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct BenchResult {
    task_id: String,
    provider: String,
    success: bool,
    iterations: usize,
    time_secs: f64,
    cost: f64,
    input_tokens: u32,
    output_tokens: u32,
    drift_detected: bool,
    verify_attempts: usize,
    error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct BenchReport {
    timestamp: String,
    results: Vec<BenchResult>,
}

fn load_task_specs(tasks_dir: &Path) -> Result<Vec<TaskSpec>> {
    let mut specs = Vec::new();
    if !tasks_dir.exists() {
        anyhow::bail!("Tasks directory not found: {}", tasks_dir.display());
    }

    for entry in std::fs::read_dir(tasks_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let spec_file = path.join("task.json");
            if spec_file.exists() {
                let content = std::fs::read_to_string(&spec_file)?;
                let spec: TaskSpec = serde_json::from_str(&content)?;
                specs.push(spec);
            }
        }
    }

    specs.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(specs)
}

fn generate_markdown_report(report: &BenchReport) -> String {
    let mut md = String::new();
    md.push_str(&format!(
        "# API Benchmark Results\n\nRun: {}\n\n",
        report.timestamp
    ));

    md.push_str("| Task | Provider | Success | Iterations | Time (s) | Cost ($) | Tokens (in/out) | Drift | Verify |\n");
    md.push_str("|------|----------|---------|------------|----------|----------|-----------------|-------|--------|\n");

    for r in &report.results {
        md.push_str(&format!(
            "| {} | {} | {} | {} | {:.1} | {:.4} | {}/{} | {} | {} |\n",
            r.task_id,
            r.provider,
            if r.success { "PASS" } else { "FAIL" },
            r.iterations,
            r.time_secs,
            r.cost,
            r.input_tokens,
            r.output_tokens,
            if r.drift_detected { "yes" } else { "no" },
            r.verify_attempts,
        ));
    }

    // Summary by provider
    let providers: Vec<String> = report
        .results
        .iter()
        .map(|r| r.provider.clone())
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();

    md.push_str("\n## Summary by Provider\n\n");
    md.push_str("| Provider | Completion Rate | Avg Cost | Avg Iterations | Avg Time (s) |\n");
    md.push_str("|----------|----------------|----------|----------------|-------------|\n");

    for provider in &providers {
        let provider_results: Vec<&BenchResult> = report
            .results
            .iter()
            .filter(|r| &r.provider == provider)
            .collect();
        let total = provider_results.len() as f64;
        let successes = provider_results.iter().filter(|r| r.success).count() as f64;
        let avg_cost: f64 = provider_results.iter().map(|r| r.cost).sum::<f64>() / total;
        let avg_iter: f64 = provider_results
            .iter()
            .map(|r| r.iterations as f64)
            .sum::<f64>()
            / total;
        let avg_time: f64 = provider_results.iter().map(|r| r.time_secs).sum::<f64>() / total;

        md.push_str(&format!(
            "| {} | {:.0}% | ${:.4} | {:.1} | {:.1} |\n",
            provider,
            (successes / total) * 100.0,
            avg_cost,
            avg_iter,
            avg_time,
        ));
    }

    md
}

fn main() -> Result<()> {
    let args = Args::parse();

    let tasks_dir = PathBuf::from("benches/tasks");
    let specs = load_task_specs(&tasks_dir).unwrap_or_else(|_| {
        eprintln!("Warning: No task specs found in benches/tasks/. Create task directories with task.json files.");
        Vec::new()
    });

    let specs: Vec<&TaskSpec> = if args.tasks == "all" {
        specs.iter().collect()
    } else {
        let ids: Vec<&str> = args.tasks.split(',').collect();
        specs
            .iter()
            .filter(|s| ids.contains(&s.id.as_str()))
            .collect()
    };

    if args.dry_run {
        println!("=== DRY RUN — API Benchmark ===\n");
        println!("Providers: {:?}", args.providers);
        println!("Tasks: {}\n", specs.len());
        for spec in &specs {
            println!(
                "  [{}] {} ({}): {}",
                spec.id, spec.name, spec.difficulty, spec.description
            );
        }
        println!("\nNo API calls will be made.");
        return Ok(());
    }

    println!("=== API Benchmark Runner ===");
    println!("Providers: {:?}", args.providers);
    println!("Tasks: {}", specs.len());
    println!();

    // Placeholder: actual API benchmarking would go here
    // For now, create an empty report
    let report = BenchReport {
        timestamp: Utc::now().to_rfc3339(),
        results: Vec::new(),
    };

    if let Some(ref output_path) = args.output {
        let json = serde_json::to_string_pretty(&report)?;
        std::fs::write(output_path, json)?;
        println!("Results written to {}", output_path.display());
    }

    if let Some(ref report_path) = args.report {
        let md = generate_markdown_report(&report);
        std::fs::write(report_path, md)?;
        println!("Report written to {}", report_path.display());
    }

    println!("\nNote: Full API benchmarking requires provider API keys.");
    println!("Run with --dry-run to see available tasks without making API calls.");

    Ok(())
}
