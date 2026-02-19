# rust-cli-agent

A production-grade multi-provider coding assistant with a unique **resilience trifecta**: circuit breaker, drift detection, and verification loop -- powered by event-sourced state management.

[![CI](https://github.com/OWNER/rust-cli-agent/actions/workflows/ci.yml/badge.svg)](https://github.com/OWNER/rust-cli-agent/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

## What Makes This Different

| Feature | rust-cli-agent | aichat | Aider | AutoAgents |
|---------|:-------------:|:------:|:-----:|:----------:|
| Circuit breaker | **yes** | no | no | no |
| Drift detection | **yes** | no | no | no |
| Verification loop | **yes** | no | no | no |
| Event sourcing | **yes** | no | no | no |
| Safety guard (3-tier) | **yes** | no | partial | no |
| Context compaction | **yes** | no | partial | no |
| Multi-provider | **yes** | yes | yes | no |
| Written in Rust | **yes** | yes | no | yes |

## Quickstart

```bash
# Install from source
cargo install --path .

# Set your API key
export ANTHROPIC_API_KEY=sk-...

# Run
rca --provider claude
```

## Features

### Resilience Trifecta

- **Circuit Breaker** -- Prevents cascading failures. After N consecutive LLM failures, the circuit opens and stops wasting API calls. Auto-recovers after a timeout.
- **Drift Detection** -- Monitors whether the agent stays on-task by comparing modified files against goal keywords. Warns when the agent drifts.
- **Verification Loop** -- Runs a user-specified command (e.g., `cargo test`) after the agent claims completion. If verification fails, the agent retries automatically.

### Event-Sourced State

Every action is recorded as an immutable `Event`. This enables:
- Session persistence and resume (`--resume`)
- Smart context compaction (4 zones: green/yellow/orange/red)
- Full audit trail of agent decisions

### Multi-Provider LLM Support

| Provider | Native Tool Use | Streaming |
|----------|:--------------:|:---------:|
| Claude (Anthropic) | yes | yes |
| GPT-4 (OpenAI) | yes | yes |
| Gemini (Google) | yes | no |
| DeepSeek | no | no |
| Ollama (local) | no | no |

### Safety Model (3-tier)

1. **Path sandboxing** -- All file operations are restricted to the workspace root. Path traversal attacks are blocked.
2. **Approval modes** -- `manual` (approve everything), `auto-edit` (reads auto-approved, writes need approval), `full-auto` (everything auto-approved).
3. **Tool-level controls** -- Claude Code interactive mode always requires user approval, even in full-auto.

## Architecture

```
                    +------------------+
                    |    CLI / TUI     |
                    +--------+---------+
                             |
                    +--------+---------+
                    |   ReactAgent     |
                    |  (ReAct loop)    |
                    +--------+---------+
                             |
              +--------------+--------------+
              |              |              |
     +--------+------+ +----+----+ +-------+-------+
     | LLM Providers | | Tools   | | Safety Guard  |
     | (5 providers) | | (8 tools)| | (path/mode)  |
     +-------+-------+ +----+----+ +-------+-------+
              |              |              |
     +--------+--------------+--------------+--------+
     |                EventStream                     |
     |  (immutable event log, serializable)           |
     +--------+--------------+--------------+--------+
              |              |              |
     +--------+--+  +--------+--+  +--------+------+
     | Circuit   |  | Context   |  | Drift         |
     | Breaker   |  | Manager   |  | Detection     |
     | (Mutex)   |  | (4 zones) |  | (keywords)    |
     +-----------+  +-----------+  +---------------+
```

### Tools

| Tool | Description |
|------|-------------|
| `ReadFile` | Read file contents |
| `WriteFile` | Create or overwrite a file |
| `SearchReplace` | Find-and-replace within a file |
| `ListFiles` | List directory contents |
| `Glob` | Pattern-based file search |
| `Grep` | Regex search across files |
| `RunCommand` | Execute shell commands |
| `ClaudeCode` | Delegate to Claude Code (3 modes) |

## Configuration

### CLI Flags

```bash
rca --provider claude \
    --approval-mode auto-edit \
    --max-iterations 30 \
    --stream \
    --verify-command "cargo test" \
    --max-verify-retries 5 \
    --no-drift-check \
    --tui
```

### Config File

Create `~/.config/rust-cli-agent/config.toml`:

```toml
[agent]
max_iterations = 25
approval_mode = "manual"

[providers]
default = "claude"
anthropic_model = "claude-opus-4-5"

[circuit_breaker]
max_failures = 5
timeout_secs = 60

[verify]
command = "cargo test"
max_retries = 3
```

Priority: **TOML defaults < environment variables < CLI flags**

### Environment Variables

```bash
# Provider API keys
ANTHROPIC_API_KEY=sk-...
OPENAI_API_KEY=sk-...
GOOGLE_API_KEY=...
DEEPSEEK_API_KEY=...

# Agent behavior
APPROVAL_MODE=manual
MAX_ITERATIONS=25
WORKSPACE_ROOT=.
VERIFY_COMMAND="cargo test"

# Circuit breaker
CIRCUIT_BREAKER_MAX_FAILURES=5
CIRCUIT_BREAKER_TIMEOUT_SECS=60
```

## Shell Completions

```bash
# Bash
rca completions bash > ~/.bash_completion.d/rca

# Zsh
rca completions zsh > ~/.zfunc/_rca

# Fish
rca completions fish > ~/.config/fish/completions/rca.fish

# PowerShell
rca completions powershell > _rca.ps1
```

## Benchmarks

### Synthetic Benchmarks (no API calls)

Run with:
```bash
cargo bench --features bench
```

Benchmark groups:
- `circuit_breaker` -- Mutex overhead per operation
- `drift_detection` -- Keyword extraction and file matching throughput
- `event_serialization` -- serde_json hot-path performance
- `context_compaction` -- Token savings and compaction time
- `safety_guard` -- Path check throughput
- `session_persistence` -- File I/O roundtrip performance
- `react_loop` -- Full agent run() overhead with mock LLM
- `verification_loop` -- Verify command scheduling cost
- `context_pipeline` -- End-to-end context management

### API Benchmarks (requires API keys)

```bash
cargo run --bin api_bench -- --provider claude --tasks all --output results.json --report results.md
cargo run --bin api_bench -- --dry-run  # Preview tasks without API calls
```

## Development

```bash
# Build
cargo build

# Test (203 tests)
cargo test

# Lint
cargo clippy --all-targets -- -D warnings

# Format
cargo fmt

# Benchmarks (compile check)
cargo bench --features bench --bench component_benchmarks -- --test
```

## License

MIT
