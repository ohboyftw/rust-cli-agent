# Contributing to rust-cli-agent

## Development Setup

1. Install Rust via [rustup](https://rustup.rs/)
2. Clone the repository
3. Copy `.env.example` to `.env` and add your API keys
4. Run `cargo build` to verify setup

## Commands

```bash
cargo build              # Build
cargo test               # Run all tests
cargo clippy --all-targets -- -D warnings  # Lint
cargo fmt                # Format
cargo bench --features bench  # Run benchmarks
```

## Adding a New LLM Provider

1. Create `src/llm/<provider>.rs`
2. Implement the `LLMClient` trait (see `src/llm.rs` for the trait definition)
3. Add the provider variant to `LLMProvider` enum in `src/llm.rs`
4. Wire it up in `create_llm_client()` in `src/llm.rs`
5. Add relevant config fields to `AppConfig` in `src/config.rs`
6. Add tests in the new file and integration tests in `tests/llm_integration_tests.rs`

## Adding a New Tool

1. Create `src/tools/<tool_name>.rs`
2. Implement the `Tool` trait (see `src/tools/mod.rs`)
3. Register it in `create_default_registry()` in `src/tools/mod.rs`
4. Add tests in the new file and integration tests in `tests/tools_tests.rs`
5. If the tool accesses the filesystem, ensure path safety checks in `SafetyGuard`

## Code Style

- Use `thiserror` for error types, `anyhow` in binaries
- Async everywhere -- use `tokio` for all I/O
- Prefer `Arc<dyn Trait>` for dependency injection
- Keep files under 400 lines; split if larger
- All public APIs need doc comments
- Tests alongside source in `#[cfg(test)] mod tests`

## PR Checklist

- [ ] `cargo test` passes (all 200+ tests)
- [ ] `cargo clippy --all-targets -- -D warnings` has zero warnings
- [ ] `cargo fmt --check` passes
- [ ] New code has tests
- [ ] Public APIs have doc comments
- [ ] `CHANGELOG.md` updated if user-facing change
