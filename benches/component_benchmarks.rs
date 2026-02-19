use criterion::{black_box, criterion_group, criterion_main, Criterion};
use std::time::Duration;

use cli_coding_agent::{
    circuit_breaker::CircuitBreaker,
    config::ApprovalMode,
    context::ContextManager,
    drift,
    event::{Event, EventKind, EventStream},
    safety::SafetyGuard,
    session::Session,
};

// ─── Circuit Breaker Benchmarks ────────────────────────────────────────────

fn bench_circuit_breaker(c: &mut Criterion) {
    let mut group = c.benchmark_group("circuit_breaker");

    group.bench_function("check_closed", |b| {
        let cb = CircuitBreaker::new(5, Duration::from_secs(60));
        b.iter(|| {
            black_box(cb.check()).unwrap();
        });
    });

    group.bench_function("check_open", |b| {
        let cb = CircuitBreaker::new(1, Duration::from_secs(3600));
        cb.record_failure(); // trips to Open
        b.iter(|| {
            let _ = black_box(cb.check());
        });
    });

    group.bench_function("record_failure", |b| {
        b.iter_with_setup(
            || CircuitBreaker::new(1000, Duration::from_secs(60)),
            |cb| {
                cb.record_failure();
                black_box(&cb);
            },
        );
    });

    group.bench_function("full_state_cycle", |b| {
        b.iter(|| {
            let cb = CircuitBreaker::new(2, Duration::from_millis(1));
            cb.record_failure();
            cb.record_failure();
            // Now Open; sleep just barely past timeout
            std::thread::sleep(Duration::from_millis(2));
            let _ = cb.check(); // HalfOpen
            cb.record_success(); // Closed
            black_box(cb.state());
        });
    });

    group.finish();
}

// ─── Drift Detection Benchmarks ───────────────────────────────────────────

fn bench_drift_detection(c: &mut Criterion) {
    let mut group = c.benchmark_group("drift_detection");

    group.bench_function("extract_keywords_5_words", |b| {
        b.iter(|| {
            black_box(drift::extract_keywords(
                "Fix the authentication handler API",
            ));
        });
    });

    group.bench_function("extract_keywords_50_words", |b| {
        let goal = "Implement a comprehensive authentication system with JWT token \
            validation, refresh token rotation, role-based access control, \
            password hashing with bcrypt, session management, CSRF protection, \
            rate limiting on login attempts, account lockout after failed \
            attempts, secure cookie handling, and integration with OAuth2 \
            providers like Google and GitHub for single sign-on functionality";
        b.iter(|| {
            black_box(drift::extract_keywords(goal));
        });
    });

    group.bench_function("detect_drift_0_files", |b| {
        let events = EventStream::new();
        b.iter(|| {
            black_box(drift::detect_drift("Fix auth", &events));
        });
    });

    group.bench_function("detect_drift_10_files", |b| {
        let mut events = EventStream::new();
        for i in 0..10 {
            events.push(Event::tool_call(
                "WriteFile",
                serde_json::json!({"path": format!("src/file_{}.rs", i), "content": "..."}),
            ));
        }
        b.iter(|| {
            black_box(drift::detect_drift(
                "Fix the authentication handler",
                &events,
            ));
        });
    });

    group.bench_function("detect_drift_100_files", |b| {
        let mut events = EventStream::new();
        for i in 0..100 {
            events.push(Event::tool_call(
                "WriteFile",
                serde_json::json!({"path": format!("src/module_{}/file_{}.rs", i / 10, i), "content": "..."}),
            ));
        }
        b.iter(|| {
            black_box(drift::detect_drift(
                "Refactor the authentication module",
                &events,
            ));
        });
    });

    group.finish();
}

// ─── Event Serialization Benchmarks ────────────────────────────────────────

fn bench_event_serialization(c: &mut Criterion) {
    let mut group = c.benchmark_group("event_serialization");

    group.bench_function("serialize_single_event", |b| {
        let event = Event::new(EventKind::LLMResponse {
            provider: "OpenAI".to_string(),
            content: "Here is the implementation...".repeat(10),
            input_tokens: 1500,
            output_tokens: 800,
            cost: 0.015,
        });
        b.iter(|| {
            black_box(serde_json::to_string(&event).unwrap());
        });
    });

    group.bench_function("deserialize_single_event", |b| {
        let event = Event::new(EventKind::LLMResponse {
            provider: "OpenAI".to_string(),
            content: "Here is the implementation...".repeat(10),
            input_tokens: 1500,
            output_tokens: 800,
            cost: 0.015,
        });
        let json = serde_json::to_string(&event).unwrap();
        b.iter(|| {
            black_box(serde_json::from_str::<Event>(&json).unwrap());
        });
    });

    group.bench_function("roundtrip_100_events", |b| {
        let mut stream = EventStream::new();
        for i in 0..100 {
            stream.push(Event::thought(format!("thinking step {}", i)));
            if i % 3 == 0 {
                stream.push(Event::tool_call(
                    "ReadFile",
                    serde_json::json!({"path": format!("file_{}.rs", i)}),
                ));
                stream.push(Event::tool_result("ReadFile", true, "fn main() {}"));
            }
        }
        b.iter(|| {
            let json = serde_json::to_string(&stream).unwrap();
            black_box(serde_json::from_str::<EventStream>(&json).unwrap());
        });
    });

    group.finish();
}

// ─── Context Compaction Benchmarks ─────────────────────────────────────────

fn make_event_stream(n: usize) -> EventStream {
    let mut stream = EventStream::new();
    stream.push(Event::new(EventKind::UserGoal {
        goal: "refactor authentication".into(),
    }));
    for i in 0..n {
        stream.push(Event::tool_call(
            "ReadFile",
            serde_json::json!({"path": format!("src/mod_{}.rs", i)}),
        ));
        stream.push(Event::tool_result(
            "ReadFile",
            true,
            format!("fn handler_{}() {{ /* ... */ }}", i),
        ));
    }
    stream
}

fn bench_context_compaction(c: &mut Criterion) {
    let mut group = c.benchmark_group("context_compaction");

    group.bench_function("compact_20_events", |b| {
        let mgr = ContextManager::new(100_000);
        let events = make_event_stream(10); // 1 goal + 20 tool events = 21
        b.iter(|| {
            black_box(mgr.compact_events(&events));
        });
    });

    group.bench_function("compact_100_events", |b| {
        let mgr = ContextManager::new(100_000);
        let events = make_event_stream(50);
        b.iter(|| {
            black_box(mgr.compact_events(&events));
        });
    });

    group.bench_function("compact_500_events", |b| {
        let mgr = ContextManager::new(100_000);
        let events = make_event_stream(250);
        b.iter(|| {
            black_box(mgr.compact_events(&events));
        });
    });

    group.bench_function("build_context_small", |b| {
        let events = make_event_stream(5);
        b.iter_with_setup(
            || ContextManager::new(100_000),
            |mut mgr| {
                black_box(mgr.build_context(&events, "You are a coding agent."));
            },
        );
    });

    group.bench_function("build_context_large", |b| {
        let events = make_event_stream(100);
        b.iter_with_setup(
            || ContextManager::new(100_000),
            |mut mgr| {
                black_box(mgr.build_context(&events, "You are a coding agent."));
            },
        );
    });

    group.finish();
}

// ─── Safety Guard Benchmarks ───────────────────────────────────────────────

fn bench_safety_guard(c: &mut Criterion) {
    let mut group = c.benchmark_group("safety_guard");

    let dir = tempfile::tempdir().unwrap();
    // Create a file inside the workspace
    std::fs::write(dir.path().join("test.rs"), "fn main() {}").unwrap();
    let guard = SafetyGuard::new(ApprovalMode::FullAuto, dir.path());

    group.bench_function("is_path_safe_within", |b| {
        let path = dir.path().join("test.rs");
        b.iter(|| {
            black_box(guard.is_path_safe(&path));
        });
    });

    group.bench_function("is_path_safe_outside", |b| {
        b.iter(|| {
            black_box(guard.is_path_safe("/etc/passwd"));
        });
    });

    group.bench_function("is_path_safe_nonexistent", |b| {
        let path = dir.path().join("nonexistent/deep/path.rs");
        b.iter(|| {
            black_box(guard.is_path_safe(&path));
        });
    });

    group.bench_function("check_tool_call", |b| {
        let file_path = dir.path().join("test.rs");
        let params = serde_json::json!({"path": file_path.to_str().unwrap()});
        b.iter(|| {
            black_box(guard.check_tool_call("ReadFile", &params)).unwrap();
        });
    });

    group.finish();
}

// ─── Session Persistence Benchmarks ────────────────────────────────────────

fn bench_session_persistence(c: &mut Criterion) {
    let mut group = c.benchmark_group("session_persistence");

    group.bench_function("save_10_events", |b| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let mut session = Session::new("test goal");
        for i in 0..10 {
            session
                .events
                .push(Event::thought(format!("thought {}", i)));
        }
        b.iter(|| {
            session.save(&path).unwrap();
            black_box(&path);
        });
    });

    group.bench_function("save_500_events", |b| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let mut session = Session::new("test goal");
        for i in 0..500 {
            session.events.push(Event::new(EventKind::LLMResponse {
                provider: "OpenAI".to_string(),
                content: format!("response content {}", i),
                input_tokens: 100,
                output_tokens: 50,
                cost: 0.001,
            }));
        }
        b.iter(|| {
            session.save(&path).unwrap();
            black_box(&path);
        });
    });

    group.bench_function("load_10_events", |b| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let mut session = Session::new("test goal");
        for i in 0..10 {
            session
                .events
                .push(Event::thought(format!("thought {}", i)));
        }
        session.save(&path).unwrap();
        b.iter(|| {
            black_box(Session::load(&path).unwrap());
        });
    });

    group.bench_function("roundtrip_100_events", |b| {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let mut session = Session::new("roundtrip test");
        for i in 0..100 {
            session.events.push(Event::tool_call(
                "ReadFile",
                serde_json::json!({"path": format!("file_{}.rs", i)}),
            ));
            session
                .events
                .push(Event::tool_result("ReadFile", true, "content"));
        }
        b.iter(|| {
            session.save(&path).unwrap();
            black_box(Session::load(&path).unwrap());
        });
    });

    group.finish();
}

criterion_group!(
    benches,
    bench_circuit_breaker,
    bench_drift_detection,
    bench_event_serialization,
    bench_context_compaction,
    bench_safety_guard,
    bench_session_persistence,
);
criterion_main!(benches);
