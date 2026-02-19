use cli_coding_agent::config::AppConfig;
use cli_coding_agent::tools::{create_default_registry, ToolOutput, ToolRegistry};
use std::fs;
use tempfile::{tempdir, NamedTempFile};

fn test_config_for_tools() -> AppConfig {
    AppConfig {
        openai_api_key: None,
        openai_model: None,
        anthropic_api_key: None,
        anthropic_model: None,
        google_api_key: None,
        google_model: None,
        deepseek_api_key: None,
        deepseek_model: None,
        minimax_api_key: None,
        minimax_model: None,
        moonshot_api_key: None,
        moonshot_model: None,
        glm_api_key: None,
        glm_model: None,
        openrouter_api_key: None,
        openrouter_model: None,
        ollama_base_url: "http://localhost:11434".to_string(),
        ollama_model: "llama3".to_string(),
        brave_search_api_key: None,
        approval_mode: cli_coding_agent::config::ApprovalMode::FullAuto,
        workspace_root: ".".to_string(),
        max_iterations: 10,
        tool_timeout_secs: 30,
        context_token_budget: 50_000,
        claude_code_path: None,
        claude_code_automated_timeout_secs: 30,
        claude_code_driver_turn_timeout_secs: 15,
        claude_code_driver_max_turns: 5,
        project_instructions: None,
        circuit_breaker_max_failures: 5,
        circuit_breaker_timeout_secs: 60,
        verify_command: None,
        max_verify_retries: 3,
        max_retries: 3,
        initial_backoff_ms: 1000,
    }
}

#[tokio::test]
async fn test_read_file_success() {
    let temp_file = NamedTempFile::new().unwrap();
    let test_content = "Hello, World!\nThis is a test file.";
    fs::write(temp_file.path(), test_content).unwrap();

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "ReadFile",
            serde_json::json!({"path": temp_file.path().to_str().unwrap()}),
        )
        .await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap().content, test_content);
}

#[tokio::test]
async fn test_read_file_not_found() {
    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "ReadFile",
            serde_json::json!({"path": "/nonexistent/file.txt"}),
        )
        .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_write_file_success() {
    let temp_dir = tempdir().unwrap();
    let file_path = temp_dir.path().join("test.txt");
    let test_content = "This is test content.";

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "WriteFile",
            serde_json::json!({
                "path": file_path.to_str().unwrap(),
                "content": test_content
            }),
        )
        .await;
    assert!(result.is_ok());

    let written_content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(written_content, test_content);
}

#[tokio::test]
async fn test_write_file_creates_parent_dirs() {
    let temp_dir = tempdir().unwrap();
    let file_path = temp_dir.path().join("nested/dir/test.txt");

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "WriteFile",
            serde_json::json!({
                "path": file_path.to_str().unwrap(),
                "content": "nested content"
            }),
        )
        .await;
    assert!(result.is_ok());
    assert!(file_path.exists());
}

#[tokio::test]
async fn test_search_replace_success() {
    let temp_dir = tempdir().unwrap();
    let file_path = temp_dir.path().join("edit_test.txt");
    fs::write(&file_path, "Hello World! This is unique.").unwrap();

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "SearchReplace",
            serde_json::json!({
                "path": file_path.to_str().unwrap(),
                "search": "unique",
                "replace": "replaced"
            }),
        )
        .await;
    assert!(result.is_ok());

    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("replaced"));
    assert!(!content.contains("unique"));
}

#[tokio::test]
async fn test_search_replace_not_found() {
    let temp_dir = tempdir().unwrap();
    let file_path = temp_dir.path().join("edit_test2.txt");
    fs::write(&file_path, "Hello World!").unwrap();

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "SearchReplace",
            serde_json::json!({
                "path": file_path.to_str().unwrap(),
                "search": "nonexistent",
                "replace": "something"
            }),
        )
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("not found"));
}

#[tokio::test]
async fn test_search_replace_not_unique() {
    let temp_dir = tempdir().unwrap();
    let file_path = temp_dir.path().join("edit_test3.txt");
    fs::write(&file_path, "hello hello hello").unwrap();

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "SearchReplace",
            serde_json::json!({
                "path": file_path.to_str().unwrap(),
                "search": "hello",
                "replace": "world"
            }),
        )
        .await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("not unique"));
}

#[tokio::test]
async fn test_run_command_success() {
    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "RunCommand",
            serde_json::json!({"command": "echo 'Hello, World!'"}),
        )
        .await;
    assert!(result.is_ok());
    assert!(result.unwrap().content.contains("Hello, World!"));
}

#[tokio::test]
async fn test_list_files_success() {
    let temp_dir = tempdir().unwrap();

    let file1 = temp_dir.path().join("file1.txt");
    let file2 = temp_dir.path().join("file2.txt");
    fs::write(&file1, "content1").unwrap();
    fs::write(&file2, "content2").unwrap();

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "ListFiles",
            serde_json::json!({"path": temp_dir.path().to_str().unwrap()}),
        )
        .await;
    assert!(result.is_ok());
    let output = result.unwrap().content;
    assert!(output.contains("file1.txt"));
    assert!(output.contains("file2.txt"));
}

#[tokio::test]
async fn test_list_files_filters_git_and_target() {
    let temp_dir = tempdir().unwrap();

    let file1 = temp_dir.path().join("file1.txt");
    let target_dir = temp_dir.path().join("target");
    let git_dir = temp_dir.path().join(".git");

    fs::write(&file1, "content1").unwrap();
    fs::create_dir(&target_dir).unwrap();
    fs::create_dir(&git_dir).unwrap();

    let target_file = target_dir.join("built.exe");
    let git_file = git_dir.join("config");
    fs::write(&target_file, "binary").unwrap();
    fs::write(&git_file, "git config").unwrap();

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "ListFiles",
            serde_json::json!({"path": temp_dir.path().to_str().unwrap()}),
        )
        .await;
    assert!(result.is_ok());
    let output = result.unwrap().content;
    assert!(output.contains("file1.txt"));
    assert!(!output.contains("built.exe"));
    assert!(!output.contains(".git"));
}

#[tokio::test]
async fn test_glob_tool() {
    let temp_dir = tempdir().unwrap();
    fs::write(temp_dir.path().join("main.rs"), "fn main() {}").unwrap();
    fs::write(temp_dir.path().join("lib.rs"), "pub mod foo;").unwrap();
    fs::write(temp_dir.path().join("readme.md"), "# Readme").unwrap();

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let pattern = format!("{}/*.rs", temp_dir.path().to_str().unwrap());
    let result = registry
        .execute("Glob", serde_json::json!({"pattern": pattern}))
        .await;
    assert!(result.is_ok());
    let output = result.unwrap().content;
    assert!(output.contains("main.rs"));
    assert!(output.contains("lib.rs"));
    assert!(!output.contains("readme.md"));
}

#[tokio::test]
async fn test_grep_tool() {
    let temp_dir = tempdir().unwrap();
    fs::write(
        temp_dir.path().join("test.txt"),
        "hello world\nfoo bar\nhello again",
    )
    .unwrap();
    fs::write(temp_dir.path().join("other.txt"), "no match here").unwrap();

    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let result = registry
        .execute(
            "Grep",
            serde_json::json!({
                "pattern": "hello",
                "directory": temp_dir.path().to_str().unwrap()
            }),
        )
        .await;
    assert!(result.is_ok());
    let output = result.unwrap().content;
    assert!(output.contains("hello"));
}

#[tokio::test]
async fn test_tool_registry_unknown_tool() {
    let registry = ToolRegistry::new();
    let result = registry.execute("FakeTool", serde_json::json!({})).await;
    assert!(result.is_err());
    assert!(result.unwrap_err().to_string().contains("Unknown tool"));
}

#[test]
fn test_tool_output_constructors() {
    let output = ToolOutput::new("hello");
    assert_eq!(output.content, "hello");
    assert!(!output.truncated);

    let output = ToolOutput::truncated("partial...");
    assert_eq!(output.content, "partial...");
    assert!(output.truncated);
}

#[test]
fn test_default_registry_has_all_tools() {
    let config = test_config_for_tools();
    let registry = create_default_registry(&config);

    let expected_tools = [
        "ReadFile",
        "WriteFile",
        "SearchReplace",
        "Grep",
        "Glob",
        "RunCommand",
        "ClaudeCode",
        "ListFiles",
    ];

    for tool_name in &expected_tools {
        assert!(
            registry.get(tool_name).is_some(),
            "Missing tool: {tool_name}"
        );
    }
}
