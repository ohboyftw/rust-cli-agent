use super::{Tool, ToolOutput};
use crate::error::AgentError;
use async_trait::async_trait;

pub struct WebSearchTool {
    api_key: String,
    client: reqwest::Client,
}

impl WebSearchTool {
    pub fn new(api_key: String) -> Self {
        Self {
            api_key,
            client: reqwest::Client::new(),
        }
    }
}

/// Maximum character length for the formatted search results output.
const MAX_OUTPUT_CHARS: usize = 4000;

/// Brave Search API endpoint.
const BRAVE_SEARCH_URL: &str = "https://api.search.brave.com/res/v1/web/search";

#[async_trait]
impl Tool for WebSearchTool {
    fn name(&self) -> &str {
        "WebSearch"
    }

    fn description(&self) -> &str {
        "Search the web using Brave Search API. Returns titles, URLs, and snippets \
         for top results. Useful for finding current information, documentation, \
         and answers to factual questions."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "Search query string"
                }
            },
            "required": ["query"]
        })
    }

    async fn execute(&self, params: serde_json::Value) -> Result<ToolOutput, AgentError> {
        let query = params
            .get("query")
            .and_then(|v| v.as_str())
            .ok_or_else(|| AgentError::ToolError("Missing required parameter: 'query'".into()))?;

        let response = self
            .client
            .get(BRAVE_SEARCH_URL)
            .header("Accept", "application/json")
            .header("Accept-Encoding", "gzip")
            .header("X-Subscription-Token", &self.api_key)
            .query(&[("q", query), ("count", "10")])
            .send()
            .await
            .map_err(|e| AgentError::ToolError(format!("Brave Search request failed: {e}")))?;

        if !response.status().is_success() {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_else(|_| "(no body)".into());
            return Err(AgentError::ToolError(format!(
                "Brave Search API error (status {status}): {body}"
            )));
        }

        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|e| AgentError::ToolError(format!("Failed to parse search response: {e}")))?;

        let results = format_search_results(&body);

        if results.len() > MAX_OUTPUT_CHARS {
            Ok(ToolOutput::truncated(&results[..MAX_OUTPUT_CHARS]))
        } else {
            Ok(ToolOutput::new(results))
        }
    }
}

/// Format the Brave Search API JSON response into a readable string.
fn format_search_results(body: &serde_json::Value) -> String {
    let mut output = String::new();

    let web_results = body
        .get("web")
        .and_then(|w| w.get("results"))
        .and_then(|r| r.as_array());

    match web_results {
        None => {
            output.push_str("No search results found.");
        }
        Some(results) => {
            for (i, result) in results.iter().enumerate() {
                let title = result
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("(no title)");
                let url = result
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("(no url)");
                let description = result
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                output.push_str(&format!(
                    "{}. {title}\n   {url}\n   {description}\n\n",
                    i + 1
                ));

                // Stop early if we're already past the limit
                if output.len() > MAX_OUTPUT_CHARS {
                    break;
                }
            }
        }
    }

    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tool_name() {
        let tool = WebSearchTool::new("test-key".into());
        assert_eq!(tool.name(), "WebSearch");
    }

    #[test]
    fn test_tool_description() {
        let tool = WebSearchTool::new("test-key".into());
        let desc = tool.description();
        assert!(desc.contains("Brave Search"));
    }

    #[test]
    fn test_tool_parameters_schema() {
        let tool = WebSearchTool::new("test-key".into());
        let schema = tool.parameters_schema();
        let required = schema["required"].as_array().unwrap();
        assert!(required.contains(&serde_json::json!("query")));
    }

    #[test]
    fn test_format_search_results_with_results() {
        let body = serde_json::json!({
            "web": {
                "results": [
                    {
                        "title": "Rust Programming Language",
                        "url": "https://www.rust-lang.org",
                        "description": "A language empowering everyone to build reliable software."
                    },
                    {
                        "title": "Rust Book",
                        "url": "https://doc.rust-lang.org/book/",
                        "description": "The Rust Programming Language book."
                    }
                ]
            }
        });
        let result = format_search_results(&body);
        assert!(result.contains("Rust Programming Language"));
        assert!(result.contains("https://www.rust-lang.org"));
        assert!(result.contains("reliable software"));
        assert!(result.contains("Rust Book"));
        assert!(result.contains("2."));
    }

    #[test]
    fn test_format_search_results_empty() {
        let body = serde_json::json!({});
        let result = format_search_results(&body);
        assert!(result.contains("No search results found"));
    }

    #[test]
    fn test_format_search_results_no_web_results() {
        let body = serde_json::json!({"web": {"results": []}});
        let result = format_search_results(&body);
        // Empty array produces empty output (no items iterated)
        assert!(result.is_empty());
    }

    #[test]
    fn test_format_search_results_truncation() {
        // Create many results to exceed MAX_OUTPUT_CHARS
        let mut results = Vec::new();
        for i in 0..100 {
            results.push(serde_json::json!({
                "title": format!("Result {i} with a very long title to fill up space quickly for testing truncation behavior"),
                "url": format!("https://example.com/very/long/path/to/result/{i}"),
                "description": "A".repeat(200)
            }));
        }
        let body = serde_json::json!({"web": {"results": results}});
        let result = format_search_results(&body);
        // The formatter breaks early but the outer execute() does the final truncation
        // Just verify it doesn't panic
        assert!(!result.is_empty());
    }

    #[test]
    fn test_format_search_results_missing_fields() {
        let body = serde_json::json!({
            "web": {
                "results": [
                    {"title": "Only Title"},
                    {"url": "https://only-url.com"},
                    {}
                ]
            }
        });
        let result = format_search_results(&body);
        assert!(result.contains("Only Title"));
        assert!(result.contains("(no title)"));
        assert!(result.contains("(no url)"));
    }

    #[tokio::test]
    async fn test_missing_query_param() {
        let tool = WebSearchTool::new("test-key".into());
        let result = tool.execute(serde_json::json!({})).await;
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Missing required parameter"));
    }

    // NOTE: Integration test with actual Brave Search API is not included here
    // as it requires a valid API key. Such tests should be in tests/integration/.
}
