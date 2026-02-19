use criterion::{black_box, criterion_group, criterion_main, Criterion};
use std::sync::Arc;

use cli_coding_agent::{
    agent::ReactAgent,
    config::{AppConfig, ApprovalMode},
    context::ContextManager,
    cost_tracker::CostTracker,
    error::AgentError,
    event::{Event, EventKind, EventStream},
    llm::{AIResponse, LLMClient, ModelInfo},
    safety::SafetyGuard,
    tools::ToolRegistry,
};

use async_trait::async_trait;
use std::sync::Mutex;

/// Mock LLM client for benchmarks (duplicated here since test_utils is cfg(test) gated
/// and benchmarks need it too).
struct BenchMockLLMClient {
    responses: Mutex<Vec<String>>,
}

impl BenchMockLLMClient {
    fn new(responses: Vec<String>) -> Self {
        Self {
            responses: Mutex::new(responses),
        }
    }
}

#[async_trait]
impl LLMClient for BenchMockLLMClient {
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

fn make_bench_agent(responses: Vec<String>) -> ReactAgent {
    let config = Arc::new(AppConfig::test_config());
    let cost_tracker = Arc::new(CostTracker::new());
    let llm = Arc::new(BenchMockLLMClient::new(responses));
    let registry = ToolRegistry::new();
    let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");

    ReactAgent::new(llm, registry, safety, config, cost_tracker)
}

// ─── ReAct Loop Benchmarks ─────────────────────────────────────────────────

fn bench_react_loop(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut group = c.benchmark_group("react_loop");

    group.bench_function("single_finish", |b| {
        b.iter(|| {
            let mut agent = make_bench_agent(vec![
                r#"{"thought": "done", "action": "finish", "summary": "completed"}"#.to_string(),
            ]);
            rt.block_on(async {
                black_box(agent.run("simple task").await.unwrap());
            });
        });
    });

    group.bench_function("3_tool_calls_then_finish", |b| {
        b.iter(|| {
            let mut agent = make_bench_agent(vec![
                r#"{"thought": "read", "action": "ReadFile", "parameters": {"path": "test.rs"}}"#.to_string(),
                r#"{"thought": "list", "action": "ListFiles", "parameters": {"path": "."}}"#.to_string(),
                r#"{"thought": "grep", "action": "Grep", "parameters": {"pattern": "fn main", "directory": "."}}"#.to_string(),
                r#"{"thought": "done", "action": "finish", "summary": "completed"}"#.to_string(),
            ]);
            rt.block_on(async {
                // Tool calls will fail (empty registry) but agent should still proceed
                let _ = black_box(agent.run("multi-step task").await);
            });
        });
    });

    group.bench_function("json_parse_overhead", |b| {
        let responses = vec![
            r#"```json
{"thought": "I need to analyze the code structure", "action": "finish", "summary": "parsed through fences"}
```"#.to_string(),
        ];
        b.iter(|| {
            let mut agent = make_bench_agent(responses.clone());
            rt.block_on(async {
                black_box(agent.run("parse test").await.unwrap());
            });
        });
    });

    group.bench_function("system_prompt_build", |b| {
        // This benchmarks the overhead of creating an agent (which builds config, circuit breaker, etc.)
        b.iter(|| {
            black_box(make_bench_agent(vec![
                r#"{"thought": "done", "action": "finish", "summary": "ok"}"#.to_string(),
            ]));
        });
    });

    group.finish();
}

// ─── Verification Loop Benchmarks ──────────────────────────────────────────

fn bench_verification_loop(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut group = c.benchmark_group("verification_loop");

    group.bench_function("echo_ok_pass", |b| {
        b.iter(|| {
            let mut config = AppConfig::test_config();
            config.verify_command = Some("echo ok".to_string());
            let config = Arc::new(config);
            let cost_tracker = Arc::new(CostTracker::new());
            let llm = Arc::new(BenchMockLLMClient::new(vec![
                r#"{"thought": "done", "action": "finish", "summary": "ok"}"#.to_string(),
            ]));
            let registry = ToolRegistry::new();
            let safety = SafetyGuard::new(ApprovalMode::FullAuto, ".");
            let mut agent = ReactAgent::new(llm, registry, safety, config, cost_tracker);
            rt.block_on(async {
                black_box(agent.run("verify task").await.unwrap());
            });
        });
    });

    group.finish();
}

// ─── Context Pipeline Benchmarks ───────────────────────────────────────────

fn bench_context_pipeline(c: &mut Criterion) {
    let mut group = c.benchmark_group("context_pipeline");

    group.bench_function("full_pipeline_200_events", |b| {
        let mut events = EventStream::new();
        events.push(Event::new(EventKind::UserGoal {
            goal: "refactor the authentication system".into(),
        }));
        for i in 0..100 {
            events.push(Event::tool_call(
                "ReadFile",
                serde_json::json!({"path": format!("src/auth/mod_{}.rs", i)}),
            ));
            events.push(Event::tool_result(
                "ReadFile",
                true,
                format!("pub fn handler_{}() {{ todo!() }}", i),
            ));
        }
        let system_prompt = "You are a coding agent that solves programming tasks.";

        b.iter_with_setup(
            || ContextManager::new(100_000),
            |mut mgr| {
                black_box(mgr.build_context(&events, system_prompt));
            },
        );
    });

    group.bench_function("zone_transitions", |b| {
        b.iter(|| {
            let mut mgr = ContextManager::new(1000);
            // Simulate token growth through zones
            for tokens in (0..1100).step_by(50) {
                // Manually set tokens to simulate growth
                let events = EventStream::new();
                let ctx = mgr.build_context(&events, &"x".repeat(tokens * 4));
                black_box(&ctx);
                black_box(mgr.zone());
                black_box(mgr.needs_compaction());
            }
        });
    });

    group.finish();
}

criterion_group!(
    benches,
    bench_react_loop,
    bench_verification_loop,
    bench_context_pipeline,
);
criterion_main!(benches);
