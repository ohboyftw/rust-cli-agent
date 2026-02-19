//! VCR-style integration tests using wiremock to replay recorded API responses.
//!
//! These tests verify that LLM clients correctly parse real API response formats
//! by replaying pre-recorded JSON "cassettes" through a wiremock mock server.

use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use cli_coding_agent::llm::openai::OpenAIClient;
use cli_coding_agent::llm::LLMClient;

/// Load a cassette file from tests/vcr/cassettes/.
fn load_cassette(name: &str) -> String {
    let path = format!(
        "{}/tests/vcr/cassettes/{}.json",
        env!("CARGO_MANIFEST_DIR"),
        name
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("Failed to load cassette {path}: {e}"))
}

// ===========================================================================
// OpenAI: simple generate
// ===========================================================================

#[tokio::test]
async fn vcr_openai_generate() {
    let server = MockServer::start().await;
    let cassette = load_cassette("openai_simple_generate");

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_string_contains("gpt-4o"))
        .respond_with(ResponseTemplate::new(200).set_body_string(cassette))
        .mount(&server)
        .await;

    let client = OpenAIClient::new("test-key".to_string(), None).with_base_url(server.uri());

    let response = client.generate("Fix the bug in main.rs").await;
    assert!(
        response.is_ok(),
        "Generate should succeed: {:?}",
        response.err()
    );

    let resp = response.unwrap();
    assert!(
        resp.content.contains("finish"),
        "Response should contain finish action: {}",
        resp.content
    );
    assert!(
        resp.content.contains("Fixed the bug"),
        "Response should contain summary: {}",
        resp.content
    );
    assert_eq!(resp.input_tokens, 150);
    assert_eq!(resp.output_tokens, 30);
}

// ===========================================================================
// OpenAI: error response (rate limit)
// ===========================================================================

#[tokio::test]
async fn vcr_openai_rate_limit_error() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(429).set_body_string(
            r#"{"error":{"message":"Rate limit exceeded","type":"rate_limit_error"}}"#,
        ))
        .mount(&server)
        .await;

    let client = OpenAIClient::new("test-key".to_string(), None).with_base_url(server.uri());

    let response = client.generate("anything").await;
    assert!(response.is_err(), "Should return error on 429");

    let err = response.unwrap_err();
    let err_str = format!("{err}");
    assert!(
        err_str.contains("429") || err_str.contains("Rate limit") || err_str.contains("rate_limit"),
        "Error should mention rate limit or 429: {err_str}"
    );
}

// ===========================================================================
// OpenAI: malformed JSON response
// ===========================================================================

#[tokio::test]
async fn vcr_openai_malformed_response() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_string("this is not json"))
        .mount(&server)
        .await;

    let client = OpenAIClient::new("test-key".to_string(), None).with_base_url(server.uri());

    let response = client.generate("anything").await;
    assert!(response.is_err(), "Should fail on malformed JSON");
}
