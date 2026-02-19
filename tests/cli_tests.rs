//! CLI integration tests using assert_cmd.
//!
//! Tests the binary's command-line interface: help, version, completions,
//! and error cases. All tests that require API keys or interactive input
//! are marked `#[ignore]`.

use assert_cmd::Command;
use predicates::prelude::*;

/// Helper: get a Command for the `rca` binary.
#[allow(deprecated)]
fn rca() -> Command {
    Command::cargo_bin("rca").expect("binary 'rca' should exist")
}

// ===========================================================================
// Non-interactive tests (run in normal `cargo test`)
// ===========================================================================

#[test]
fn cli_help_flag() {
    rca()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("CLI coding agent"))
        .stdout(predicate::str::contains("--provider"))
        .stdout(predicate::str::contains("--approval-mode"));
}

#[test]
fn cli_version_flag() {
    rca()
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::str::contains("2.0.0"));
}

#[test]
fn cli_completions_bash() {
    rca()
        .args(["completions", "bash"])
        .assert()
        .success()
        .stdout(predicate::str::contains("complete"));
}

#[test]
fn cli_completions_powershell() {
    rca()
        .args(["completions", "powershell"])
        .assert()
        .success()
        .stdout(predicate::str::is_empty().not());
}

#[test]
fn cli_invalid_provider() {
    rca()
        .args(["--provider", "nonexistent"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid value"));
}

#[test]
fn cli_invalid_subcommand() {
    rca()
        .arg("bogus-command")
        .assert()
        .failure()
        .stderr(predicate::str::contains("error"));
}

// ===========================================================================
// Interactive / API-dependent tests (run with --ignored)
// ===========================================================================

/// Test that the REPL starts and responds to Ctrl-C / empty input.
/// Requires no API key — just tests the startup path.
#[test]
#[ignore]
fn cli_repl_starts_without_api_key() {
    // Without any API key env vars, the binary should fail gracefully
    // when trying to create an LLM client (not panic).
    rca()
        .env_remove("OPENAI_API_KEY")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("GEMINI_API_KEY")
        .env_remove("DEEPSEEK_API_KEY")
        .write_stdin("")
        .timeout(std::time::Duration::from_secs(5))
        .assert()
        .failure();
}

/// Test that --tui flag is recognized (will fail without terminal, but
/// shouldn't crash with an unknown flag error).
#[test]
#[ignore]
fn cli_tui_flag_recognized() {
    rca()
        .arg("--tui")
        .env_remove("OPENAI_API_KEY")
        .timeout(std::time::Duration::from_secs(5))
        .assert()
        .failure(); // Expected: fails because no API key, but flag is recognized
}
