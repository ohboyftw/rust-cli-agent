use cli_coding_agent::{
    config::AppConfig,
    error::AgentError,
    llm::{create_llm_client, LLMProvider},
};
use std::sync::Arc;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

fn base_config() -> AppConfig {
    AppConfig {
        openai_api_key: None,
        openai_model: None,
        anthropic_api_key: None,
        anthropic_model: None,
        google_api_key: None,
        google_model: None,
        deepseek_api_key: None,
        deepseek_model: None,
        ollama_base_url: "http://localhost:11434".to_string(),
        ollama_model: "llama3".to_string(),
        brave_search_api_key: None,
        approval_mode: cli_coding_agent::config::ApprovalMode::Manual,
        workspace_root: ".".to_string(),
        max_iterations: 25,
        tool_timeout_secs: 120,
        context_token_budget: 100_000,
        claude_code_path: None,
        claude_code_automated_timeout_secs: 30,
        claude_code_driver_turn_timeout_secs: 15,
        claude_code_driver_max_turns: 5,
        project_instructions: None,
    }
}

#[tokio::test]
async fn test_ollama_client_success() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/generate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "response": "Hello, this is a test response!"
        })))
        .mount(&mock_server)
        .await;

    let mut config = base_config();
    config.ollama_base_url = mock_server.uri();
    config.ollama_model = "test_model".to_string();

    let client = create_llm_client(LLMProvider::Ollama, Arc::new(config)).unwrap();

    let result = client.generate("Test prompt").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap().content, "Hello, this is a test response!");
}

#[tokio::test]
async fn test_ollama_client_error_response() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/generate"))
        .respond_with(ResponseTemplate::new(500).set_body_string("Internal Server Error"))
        .mount(&mock_server)
        .await;

    let mut config = base_config();
    config.ollama_base_url = mock_server.uri();
    config.ollama_model = "test_model".to_string();

    let client = create_llm_client(LLMProvider::Ollama, Arc::new(config)).unwrap();

    let result = client.generate("Test prompt").await;
    assert!(result.is_err());

    match result.unwrap_err() {
        AgentError::LLMError(msg) => {
            assert!(msg.contains("Ollama API Error"));
        }
        _ => panic!("Expected LLMError"),
    }
}

#[tokio::test]
async fn test_ollama_client_invalid_json_response() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/generate"))
        .respond_with(ResponseTemplate::new(200).set_body_string("invalid json"))
        .mount(&mock_server)
        .await;

    let mut config = base_config();
    config.ollama_base_url = mock_server.uri();
    config.ollama_model = "test_model".to_string();

    let client = create_llm_client(LLMProvider::Ollama, Arc::new(config)).unwrap();

    let result = client.generate("Test prompt").await;
    assert!(result.is_err());

    let error = result.unwrap_err();
    match error {
        AgentError::RequestError(_) => {}
        AgentError::JsonError(_) => {}
        _ => panic!("Expected RequestError or JsonError, got: {:?}", error),
    }
}

#[test]
fn test_create_llm_client_missing_api_key() {
    let config = base_config();

    // Test OpenAI without API key
    let result = create_llm_client(LLMProvider::OpenAI, Arc::new(config.clone()));
    assert!(result.is_err());
    if let Err(AgentError::ApiKeyMissing(provider)) = result {
        assert_eq!(provider, "OpenAI");
    } else {
        panic!("Expected ApiKeyMissing error for OpenAI");
    }

    // Test Claude without API key
    let result = create_llm_client(LLMProvider::Claude, Arc::new(config.clone()));
    assert!(result.is_err());
    if let Err(AgentError::ApiKeyMissing(provider)) = result {
        assert_eq!(provider, "Anthropic Claude");
    } else {
        panic!("Expected ApiKeyMissing error for Claude");
    }

    // Test Gemini without API key
    let result = create_llm_client(LLMProvider::Gemini, Arc::new(config.clone()));
    assert!(result.is_err());
    if let Err(AgentError::ApiKeyMissing(provider)) = result {
        assert_eq!(provider, "Google Gemini");
    } else {
        panic!("Expected ApiKeyMissing error for Gemini");
    }

    // Test DeepSeek without API key
    let result = create_llm_client(LLMProvider::DeepSeek, Arc::new(config.clone()));
    assert!(result.is_err());
    if let Err(AgentError::ApiKeyMissing(provider)) = result {
        assert_eq!(provider, "DeepSeek");
    } else {
        panic!("Expected ApiKeyMissing error for DeepSeek");
    }

    // Test Ollama - should work without API key
    let result = create_llm_client(LLMProvider::Ollama, Arc::new(config));
    assert!(result.is_ok());
}

#[test]
fn test_create_llm_client_with_api_keys() {
    let mut config = base_config();
    config.openai_api_key = Some("test_openai_key".to_string());
    config.anthropic_api_key = Some("test_anthropic_key".to_string());
    config.google_api_key = Some("test_google_key".to_string());
    config.deepseek_api_key = Some("test_deepseek_key".to_string());

    let providers = [
        LLMProvider::OpenAI,
        LLMProvider::Claude,
        LLMProvider::Gemini,
        LLMProvider::DeepSeek,
        LLMProvider::Ollama,
    ];

    for provider in providers {
        let result = create_llm_client(provider, Arc::new(config.clone()));
        assert!(result.is_ok(), "Failed to create client for {:?}", provider);
    }
}

#[test]
fn test_llm_provider_display() {
    assert_eq!(LLMProvider::OpenAI.to_string(), "OpenAI");
    assert_eq!(LLMProvider::Claude.to_string(), "Claude");
    assert_eq!(LLMProvider::Gemini.to_string(), "Gemini");
    assert_eq!(LLMProvider::DeepSeek.to_string(), "DeepSeek");
    assert_eq!(LLMProvider::Ollama.to_string(), "Ollama");
}

#[test]
fn test_llm_provider_debug() {
    let providers = [
        LLMProvider::OpenAI,
        LLMProvider::Claude,
        LLMProvider::Gemini,
        LLMProvider::DeepSeek,
        LLMProvider::Ollama,
    ];

    for provider in providers {
        let debug_str = format!("{:?}", provider);
        assert!(!debug_str.is_empty());
    }
}

#[test]
fn test_llm_provider_clone_and_copy() {
    let provider = LLMProvider::OpenAI;
    let cloned = provider;
    let copied = provider;

    assert_eq!(provider, cloned);
    assert_eq!(provider, copied);
}

#[test]
fn test_llm_provider_equality() {
    assert_eq!(LLMProvider::OpenAI, LLMProvider::OpenAI);
    assert_eq!(LLMProvider::Claude, LLMProvider::Claude);
    assert_ne!(LLMProvider::OpenAI, LLMProvider::Claude);
    assert_ne!(LLMProvider::Gemini, LLMProvider::DeepSeek);
}

#[tokio::test]
async fn test_ollama_request_structure() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/generate"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "response": "Test response"
        })))
        .mount(&mock_server)
        .await;

    let mut config = base_config();
    config.ollama_base_url = mock_server.uri();
    config.ollama_model = "test_model".to_string();

    let client = create_llm_client(LLMProvider::Ollama, Arc::new(config)).unwrap();

    let result = client.generate("Test prompt").await;
    assert!(result.is_ok());
    assert_eq!(result.unwrap().content, "Test response");
}

#[tokio::test]
async fn test_ollama_network_error() {
    let mut config = base_config();
    config.ollama_base_url = "http://invalid-url:99999".to_string();
    config.ollama_model = "test_model".to_string();

    let client = create_llm_client(LLMProvider::Ollama, Arc::new(config)).unwrap();

    let result = client.generate("Test prompt").await;
    assert!(result.is_err());

    match result.unwrap_err() {
        AgentError::RequestError(_) => {}
        _ => panic!("Expected RequestError"),
    }
}
