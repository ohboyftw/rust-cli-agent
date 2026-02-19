# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [2.0.0] - 2026-02-18

### Added

- **ReAct agent architecture** -- Full ground-up rewrite with a reasoning-action loop
- **Circuit breaker** -- Prevents cascading LLM failures with automatic recovery
- **Drift detection** -- Monitors agent behavior against goal keywords, warns on drift
- **Verification loop** -- Post-completion command execution with retry logic
- **Event sourcing** -- All agent actions recorded as immutable events
- **Context compaction** -- Smart 4-zone (green/yellow/orange/red) context management
- **Native tool-use APIs** -- Claude and OpenAI use structured tool calls instead of JSON parsing
- **Streaming output** -- Token-by-token output with `--stream` flag
- **Session persistence** -- Save and resume sessions with `--resume`
- **Multi-provider support** -- OpenAI, Claude, Gemini, DeepSeek, Ollama
- **Claude Code integration** -- 3 modes: automated, interactive, driver (multi-turn)
- **Safety guard** -- 3-tier: path sandboxing, approval modes, tool-level controls
- **8 built-in tools** -- ReadFile, WriteFile, SearchReplace, ListFiles, Glob, Grep, RunCommand, ClaudeCode
- **TUI mode** -- Terminal UI with `--tui` flag (ratatui-based)
- **Config file support** -- TOML config at `~/.config/rust-cli-agent/config.toml`
- **Shell completions** -- `rca completions {bash,zsh,fish,powershell}`
- **Binary alias** -- `rca` as short alias for `cli_coding_agent`
- **Criterion benchmarks** -- 32 synthetic benchmarks across 9 groups
- **API benchmark runner** -- Standardized coding task evaluation across providers

### Changed

- Complete rewrite from v1.0 orchestrator-based architecture to v2.0 ReAct loop
- LLM trait now supports native tool use, streaming, and JSON generation
- Error handling unified under `AgentError` with `thiserror`

## [1.0.0] - 2024-12-01

### Added

- Initial release with orchestrator-based architecture
- OpenAI, Gemini, Claude, DeepSeek, Ollama support
- Basic tool system (ReadFile, WriteFile, RunCommand, ListFiles, Search)
- Interactive CLI loop
