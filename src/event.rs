use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: Uuid,
    pub timestamp: DateTime<Utc>,
    pub kind: EventKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum EventKind {
    UserGoal {
        goal: String,
    },
    Thought {
        content: String,
    },
    ToolCall {
        tool_name: String,
        parameters: serde_json::Value,
    },
    ToolResult {
        tool_name: String,
        success: bool,
        output: String,
    },
    LLMRequest {
        provider: String,
        token_count: usize,
    },
    LLMResponse {
        provider: String,
        content: String,
        input_tokens: u32,
        output_tokens: u32,
        cost: f64,
    },
    Error {
        message: String,
    },
    GoalComplete {
        summary: String,
    },
    ClaudeCodeDelegation {
        prompt: String,
    },
    ClaudeCodeResult {
        output: String,
        success: bool,
    },
}

impl Event {
    pub fn new(kind: EventKind) -> Self {
        Self {
            id: Uuid::new_v4(),
            timestamp: Utc::now(),
            kind,
        }
    }

    pub fn thought(content: impl Into<String>) -> Self {
        Self::new(EventKind::Thought {
            content: content.into(),
        })
    }

    pub fn tool_call(tool_name: impl Into<String>, parameters: serde_json::Value) -> Self {
        Self::new(EventKind::ToolCall {
            tool_name: tool_name.into(),
            parameters,
        })
    }

    pub fn tool_result(
        tool_name: impl Into<String>,
        success: bool,
        output: impl Into<String>,
    ) -> Self {
        Self::new(EventKind::ToolResult {
            tool_name: tool_name.into(),
            success,
            output: output.into(),
        })
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::new(EventKind::Error {
            message: message.into(),
        })
    }

    pub fn goal_complete(summary: impl Into<String>) -> Self {
        Self::new(EventKind::GoalComplete {
            summary: summary.into(),
        })
    }
}

/// Chronological stream of all events in a session
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EventStream {
    events: Vec<Event>,
}

impl EventStream {
    pub fn new() -> Self {
        Self { events: Vec::new() }
    }

    pub fn push(&mut self, event: Event) {
        self.events.push(event);
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Event> {
        self.events.iter()
    }

    pub fn last(&self) -> Option<&Event> {
        self.events.last()
    }

    pub fn filter_tool_results(&self) -> Vec<&Event> {
        self.events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::ToolResult { .. }))
            .collect()
    }

    pub fn filter_thoughts(&self) -> Vec<&Event> {
        self.events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::Thought { .. }))
            .collect()
    }

    pub fn filter_errors(&self) -> Vec<&Event> {
        self.events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::Error { .. }))
            .collect()
    }

    /// Render the event stream as context for the LLM, most recent first,
    /// stopping when `max_chars` is exceeded.
    pub fn render_context(&self, max_chars: usize) -> String {
        let mut context = String::new();
        let mut total_chars = 0;

        for event in self.events.iter().rev() {
            let entry = match &event.kind {
                EventKind::UserGoal { goal } => format!("[GOAL] {}\n", goal),
                EventKind::Thought { content } => format!("[THOUGHT] {}\n", content),
                EventKind::ToolCall {
                    tool_name,
                    parameters,
                } => {
                    format!("[ACTION] {} {}\n", tool_name, parameters)
                }
                EventKind::ToolResult {
                    tool_name,
                    success,
                    output,
                } => {
                    let status = if *success { "OK" } else { "FAIL" };
                    let truncated = truncate_safe(output, 500);
                    format!("[RESULT:{}] {} -> {}\n", status, tool_name, truncated)
                }
                EventKind::Error { message } => format!("[ERROR] {}\n", message),
                EventKind::GoalComplete { summary } => format!("[COMPLETE] {}\n", summary),
                EventKind::LLMRequest {
                    provider,
                    token_count,
                } => {
                    format!("[LLM_REQ] {} ({} tokens)\n", provider, token_count)
                }
                EventKind::LLMResponse {
                    provider, content, ..
                } => {
                    let truncated = truncate_safe(content, 300);
                    format!("[LLM_RESP] {} -> {}\n", provider, truncated)
                }
                EventKind::ClaudeCodeDelegation { prompt } => {
                    format!("[DELEGATE:CLAUDE_CODE] {}\n", truncate_safe(prompt, 300))
                }
                EventKind::ClaudeCodeResult { output, success } => {
                    let status = if *success { "OK" } else { "FAIL" };
                    format!("[CLAUDE_CODE:{}] {}\n", status, truncate_safe(output, 500))
                }
            };

            if total_chars + entry.len() > max_chars {
                break;
            }
            total_chars += entry.len();
            context = format!("{}{}", entry, context);
        }

        context
    }
}

/// Truncate a string safely at char boundaries
pub fn truncate_safe(s: &str, max_chars: usize) -> &str {
    if s.len() <= max_chars {
        return s;
    }
    let mut end = max_chars;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_event_creation() {
        let event = Event::thought("I should read the file first");
        match &event.kind {
            EventKind::Thought { content } => assert_eq!(content, "I should read the file first"),
            _ => panic!("Expected Thought event"),
        }
        assert!(!event.id.is_nil());
    }

    #[test]
    fn test_event_tool_call() {
        let event = Event::tool_call("ReadFile", serde_json::json!({"path": "main.rs"}));
        match &event.kind {
            EventKind::ToolCall {
                tool_name,
                parameters,
            } => {
                assert_eq!(tool_name, "ReadFile");
                assert_eq!(parameters["path"], "main.rs");
            }
            _ => panic!("Expected ToolCall event"),
        }
    }

    #[test]
    fn test_event_tool_result() {
        let event = Event::tool_result("ReadFile", true, "file contents here");
        match &event.kind {
            EventKind::ToolResult {
                tool_name,
                success,
                output,
            } => {
                assert_eq!(tool_name, "ReadFile");
                assert!(success);
                assert_eq!(output, "file contents here");
            }
            _ => panic!("Expected ToolResult event"),
        }
    }

    #[test]
    fn test_event_error() {
        let event = Event::error("something went wrong");
        match &event.kind {
            EventKind::Error { message } => assert_eq!(message, "something went wrong"),
            _ => panic!("Expected Error event"),
        }
    }

    #[test]
    fn test_event_goal_complete() {
        let event = Event::goal_complete("Task finished successfully");
        match &event.kind {
            EventKind::GoalComplete { summary } => {
                assert_eq!(summary, "Task finished successfully")
            }
            _ => panic!("Expected GoalComplete event"),
        }
    }

    #[test]
    fn test_event_stream_push_and_len() {
        let mut stream = EventStream::new();
        assert!(stream.is_empty());
        assert_eq!(stream.len(), 0);

        stream.push(Event::thought("step 1"));
        stream.push(Event::thought("step 2"));
        assert_eq!(stream.len(), 2);
        assert!(!stream.is_empty());
    }

    #[test]
    fn test_event_stream_last() {
        let mut stream = EventStream::new();
        assert!(stream.last().is_none());

        stream.push(Event::thought("first"));
        stream.push(Event::thought("second"));
        match &stream.last().unwrap().kind {
            EventKind::Thought { content } => assert_eq!(content, "second"),
            _ => panic!("Expected Thought"),
        }
    }

    #[test]
    fn test_event_stream_filter_tool_results() {
        let mut stream = EventStream::new();
        stream.push(Event::thought("thinking"));
        stream.push(Event::tool_result("ReadFile", true, "data"));
        stream.push(Event::thought("more thinking"));
        stream.push(Event::tool_result("WriteFile", true, "ok"));

        let results = stream.filter_tool_results();
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn test_event_stream_filter_errors() {
        let mut stream = EventStream::new();
        stream.push(Event::thought("ok"));
        stream.push(Event::error("bad"));
        stream.push(Event::error("worse"));

        let errors = stream.filter_errors();
        assert_eq!(errors.len(), 2);
    }

    #[test]
    fn test_event_stream_render_context() {
        let mut stream = EventStream::new();
        stream.push(Event::new(EventKind::UserGoal {
            goal: "fix the bug".into(),
        }));
        stream.push(Event::thought("Let me read the file"));
        stream.push(Event::tool_result("ReadFile", true, "fn main() {}"));

        let context = stream.render_context(10_000);
        assert!(context.contains("[GOAL] fix the bug"));
        assert!(context.contains("[THOUGHT] Let me read the file"));
        assert!(context.contains("[RESULT:OK] ReadFile"));
    }

    #[test]
    fn test_event_stream_render_context_truncation() {
        let mut stream = EventStream::new();
        for i in 0..100 {
            stream.push(Event::thought(format!("thinking step {}", i)));
        }
        let context = stream.render_context(200);
        assert!(context.len() <= 250);
        assert!(context.contains("thinking step 99"));
    }

    #[test]
    fn test_event_serialization() {
        let event = Event::thought("test thought");
        let json = serde_json::to_string(&event).unwrap();
        let deserialized: Event = serde_json::from_str(&json).unwrap();
        match &deserialized.kind {
            EventKind::Thought { content } => assert_eq!(content, "test thought"),
            _ => panic!("Deserialization failed"),
        }
    }

    #[test]
    fn test_event_stream_serialization() {
        let mut stream = EventStream::new();
        stream.push(Event::thought("a"));
        stream.push(Event::error("b"));

        let json = serde_json::to_string(&stream).unwrap();
        let deserialized: EventStream = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.len(), 2);
    }

    #[test]
    fn test_truncate_safe_ascii() {
        assert_eq!(truncate_safe("hello world", 5), "hello");
        assert_eq!(truncate_safe("hello", 10), "hello");
        assert_eq!(truncate_safe("", 5), "");
    }

    #[test]
    fn test_truncate_safe_multibyte() {
        let s = "hello 🌍 world";
        let truncated = truncate_safe(s, 7);
        assert!(truncated.len() <= 7);
        assert!(truncated.is_char_boundary(truncated.len()));
    }

    #[test]
    fn test_event_stream_iter() {
        let mut stream = EventStream::new();
        stream.push(Event::thought("a"));
        stream.push(Event::thought("b"));
        let collected: Vec<&Event> = stream.iter().collect();
        assert_eq!(collected.len(), 2);
    }
}
