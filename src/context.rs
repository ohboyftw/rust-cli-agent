use crate::event::{EventKind, EventStream};
use crate::llm::{Message, ToolCall};

/// Approximate token count using the ~4 chars per token heuristic
pub fn estimate_tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextZone {
    Green,
    Yellow,
    Orange,
    Red,
}

impl std::fmt::Display for ContextZone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Green => write!(f, "green"),
            Self::Yellow => write!(f, "yellow"),
            Self::Orange => write!(f, "orange"),
            Self::Red => write!(f, "red"),
        }
    }
}

#[derive(Debug)]
pub struct ContextManager {
    token_budget: usize,
    current_tokens: usize,
}

impl ContextManager {
    pub fn new(token_budget: usize) -> Self {
        Self {
            token_budget,
            current_tokens: 0,
        }
    }

    #[allow(dead_code)]
    pub fn token_budget(&self) -> usize {
        self.token_budget
    }

    #[allow(dead_code)]
    pub fn current_tokens(&self) -> usize {
        self.current_tokens
    }

    pub fn usage_percent(&self) -> f64 {
        if self.token_budget == 0 {
            return 100.0;
        }
        (self.current_tokens as f64 / self.token_budget as f64) * 100.0
    }

    pub fn zone(&self) -> ContextZone {
        let pct = self.usage_percent();
        if pct < 50.0 {
            ContextZone::Green
        } else if pct < 70.0 {
            ContextZone::Yellow
        } else if pct < 90.0 {
            ContextZone::Orange
        } else {
            ContextZone::Red
        }
    }

    pub fn needs_compaction(&self) -> bool {
        matches!(self.zone(), ContextZone::Orange | ContextZone::Red)
    }

    #[allow(dead_code)] // JSON-fallback path
    pub fn build_context(&mut self, events: &EventStream, system_prompt: &str) -> String {
        let system_tokens = estimate_tokens(system_prompt);
        let available = self.token_budget.saturating_sub(system_tokens);
        let context_budget_chars = available * 4;

        let context = events.render_context(context_budget_chars);
        self.current_tokens = system_tokens + estimate_tokens(&context);
        context
    }

    /// Build a structured multi-turn message list from events.
    /// The system prompt is separate. Events are mapped to proper roles.
    pub fn build_messages(&mut self, events: &EventStream, system_prompt: &str) -> Vec<Message> {
        let system_tokens = estimate_tokens(system_prompt);
        let available = self.token_budget.saturating_sub(system_tokens);
        let char_budget = available * 4;

        let mut messages = Vec::new();
        messages.push(Message::system(system_prompt));

        let mut total_chars = 0;
        let event_list: Vec<_> = events.iter().collect();

        // Track last LLM response text so we can attach it to tool call messages.
        // Some providers (Minimax) need the assistant content (with <think> tags)
        // preserved alongside tool_calls for reasoning continuity.
        let mut last_llm_text: Option<String> = None;

        for (i, event) in event_list.iter().enumerate() {
            // Look ahead: skip LLMResponse if the next meaningful event is a ToolCall
            // (to avoid creating consecutive assistant messages that break OpenAI-compat APIs).
            let is_llm_before_tool = matches!(&event.kind, EventKind::LLMResponse { .. })
                && event_list[i + 1..]
                    .iter()
                    .find(|e| !matches!(&e.kind, EventKind::Thought { .. }))
                    .is_some_and(|e| matches!(&e.kind, EventKind::ToolCall { .. }));

            let msg = match &event.kind {
                EventKind::UserGoal { goal } => {
                    last_llm_text = None;
                    Some(Message::user(goal.clone()))
                }
                EventKind::Thought { content } => {
                    // Skip standalone Thought events — they'll either be captured in
                    // LLMResponse content or are redundant with tool call context.
                    // Keeping them would create invalid consecutive assistant messages.
                    let _ = content;
                    None
                }
                EventKind::LLMResponse { content, .. } => {
                    if is_llm_before_tool {
                        // Stash the text for the upcoming ToolCall message — don't emit
                        // a separate assistant message (would create consecutive assistant msgs).
                        last_llm_text = if content.starts_with("tool_use:") {
                            None
                        } else {
                            Some(content.clone())
                        };
                        None
                    } else {
                        last_llm_text = None;
                        Some(Message::assistant(content.clone()))
                    }
                }
                EventKind::ToolCall {
                    tool_name,
                    parameters,
                    tool_use_id,
                } => {
                    let tc = ToolCall {
                        id: tool_use_id.clone(),
                        name: tool_name.clone(),
                        arguments: parameters.clone(),
                    };
                    let msg = if let Some(text) = last_llm_text.take() {
                        Message::assistant_tool_call_with_content(tc, text)
                    } else {
                        Message::assistant_tool_call(tc)
                    };
                    Some(msg)
                }
                EventKind::ToolResult {
                    tool_name,
                    success,
                    output,
                    tool_use_id,
                } => {
                    let status = if *success { "OK" } else { "FAIL" };
                    let truncated = crate::event::truncate_safe(output, 500);
                    let content = format!("[{status}] {tool_name}: {truncated}");
                    let id = tool_use_id.clone().unwrap_or_else(|| tool_name.clone());
                    Some(Message::tool_result(id, content))
                }
                EventKind::Error { message } => Some(Message::user(format!("[ERROR] {message}"))),
                EventKind::GoalComplete { summary } => {
                    Some(Message::assistant(format!("[COMPLETE] {summary}")))
                }
                EventKind::VerificationAttempt {
                    command,
                    success,
                    output,
                    attempt,
                } => {
                    let status = if *success { "PASS" } else { "FAIL" };
                    let truncated = crate::event::truncate_safe(output, 500);
                    Some(Message::user(format!(
                        "[VERIFY:{status}:attempt{attempt}] {command} -> {truncated}"
                    )))
                }
                _ => None,
            };

            if let Some(m) = msg {
                let msg_chars = m.content.len();
                if total_chars + msg_chars > char_budget {
                    break;
                }
                total_chars += msg_chars;
                messages.push(m);
            }
        }

        self.current_tokens = system_tokens
            + estimate_tokens(
                &messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(""),
            );

        messages
    }

    pub fn compact_events(&self, events: &EventStream) -> EventStream {
        let mut compacted = EventStream::new();
        let total = events.len();

        if total <= 10 {
            return events.clone();
        }

        let mut iter = events.iter();
        if let Some(first) = iter.next() {
            compacted.push(first.clone());
        }

        let middle_count = total.saturating_sub(9);

        // Extract structured info from compacted events
        let mut files_read = Vec::new();
        let mut files_written = Vec::new();
        let mut commands_run = Vec::new();
        let mut error_messages = Vec::new();
        let mut tool_call_count = 0;

        for event in events.iter().skip(1).take(middle_count) {
            match &event.kind {
                crate::event::EventKind::ToolCall {
                    tool_name,
                    parameters,
                    ..
                } => {
                    tool_call_count += 1;
                    match tool_name.as_str() {
                        "ReadFile" => {
                            if let Some(p) = parameters.get("path").and_then(|v| v.as_str()) {
                                files_read.push(p.to_string());
                            }
                        }
                        "WriteFile" | "SearchReplace" => {
                            if let Some(p) = parameters.get("path").and_then(|v| v.as_str()) {
                                files_written.push(p.to_string());
                            }
                        }
                        "RunCommand" => {
                            if let Some(cmd) = parameters.get("command").and_then(|v| v.as_str()) {
                                let truncated = if cmd.len() > 60 {
                                    format!("{}...", &cmd[..60])
                                } else {
                                    cmd.to_string()
                                };
                                commands_run.push(truncated);
                            }
                        }
                        _ => {}
                    }
                }
                crate::event::EventKind::ToolResult { .. } => {
                    tool_call_count += 1;
                }
                crate::event::EventKind::Error { message } => {
                    let truncated = if message.len() > 80 {
                        format!("{}...", &message[..80])
                    } else {
                        message.clone()
                    };
                    error_messages.push(truncated);
                }
                _ => {}
            }
        }

        // Build structured summary
        let mut summary_parts = vec![format!(
            "[COMPACTED: {middle_count} events, {tool_call_count} tool interactions]"
        )];

        // Deduplicate file lists
        files_read.sort();
        files_read.dedup();
        files_written.sort();
        files_written.dedup();

        if !files_read.is_empty() {
            summary_parts.push(format!("Read files: {}", files_read.join(", ")));
        }
        if !files_written.is_empty() {
            summary_parts.push(format!("Wrote files: {}", files_written.join(", ")));
        }
        if !commands_run.is_empty() {
            summary_parts.push(format!("Ran commands: {}", commands_run.join("; ")));
        }
        if !error_messages.is_empty() {
            summary_parts.push(format!("Errors: {}", error_messages.join("; ")));
        }

        if middle_count > 0 {
            compacted.push(crate::event::Event::thought(summary_parts.join("\n")));
        }

        let skip_count = if total > 8 { total - 8 } else { 1 };
        for event in events.iter().skip(skip_count) {
            compacted.push(event.clone());
        }

        compacted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Event, EventKind};

    #[test]
    fn test_estimate_tokens() {
        assert_eq!(estimate_tokens(""), 0);
        assert_eq!(estimate_tokens("hello"), 2);
        assert_eq!(estimate_tokens("hello world"), 3);
        let long_text = "a".repeat(1000);
        assert_eq!(estimate_tokens(&long_text), 250);
    }

    #[test]
    fn test_context_zone_green() {
        let mut mgr = ContextManager::new(1000);
        mgr.current_tokens = 100;
        assert_eq!(mgr.zone(), ContextZone::Green);
        assert!(!mgr.needs_compaction());
    }

    #[test]
    fn test_context_zone_yellow() {
        let mut mgr = ContextManager::new(1000);
        mgr.current_tokens = 550;
        assert_eq!(mgr.zone(), ContextZone::Yellow);
        assert!(!mgr.needs_compaction());
    }

    #[test]
    fn test_context_zone_orange() {
        let mut mgr = ContextManager::new(1000);
        mgr.current_tokens = 750;
        assert_eq!(mgr.zone(), ContextZone::Orange);
        assert!(mgr.needs_compaction());
    }

    #[test]
    fn test_context_zone_red() {
        let mut mgr = ContextManager::new(1000);
        mgr.current_tokens = 950;
        assert_eq!(mgr.zone(), ContextZone::Red);
        assert!(mgr.needs_compaction());
    }

    #[test]
    fn test_context_zone_zero_budget() {
        let mgr = ContextManager::new(0);
        assert_eq!(mgr.usage_percent(), 100.0);
        assert_eq!(mgr.zone(), ContextZone::Red);
    }

    #[test]
    fn test_context_zone_display() {
        assert_eq!(ContextZone::Green.to_string(), "green");
        assert_eq!(ContextZone::Yellow.to_string(), "yellow");
        assert_eq!(ContextZone::Orange.to_string(), "orange");
        assert_eq!(ContextZone::Red.to_string(), "red");
    }

    #[test]
    fn test_build_context_updates_tokens() {
        let mut mgr = ContextManager::new(100_000);
        let mut events = EventStream::new();
        events.push(Event::new(EventKind::UserGoal {
            goal: "test goal".into(),
        }));
        events.push(Event::thought("think about it"));

        let context = mgr.build_context(&events, "You are an AI agent.");
        assert!(!context.is_empty());
        assert!(mgr.current_tokens() > 0);
    }

    #[test]
    fn test_compact_events_small_stream() {
        let mgr = ContextManager::new(100_000);
        let mut events = EventStream::new();
        for i in 0..5 {
            events.push(Event::thought(format!("thought {i}")));
        }
        let compacted = mgr.compact_events(&events);
        assert_eq!(compacted.len(), 5);
    }

    #[test]
    fn test_compact_events_large_stream() {
        let mgr = ContextManager::new(100_000);
        let mut events = EventStream::new();
        events.push(Event::new(EventKind::UserGoal {
            goal: "test".into(),
        }));
        for i in 0..20 {
            events.push(Event::tool_call(
                "ReadFile",
                serde_json::json!({"path": format!("file{i}.rs")}),
            ));
            events.push(Event::tool_result(
                "ReadFile",
                true,
                format!("content of file {i}"),
            ));
        }

        let compacted = mgr.compact_events(&events);
        assert_eq!(compacted.len(), 10);

        match &compacted.iter().next().unwrap().kind {
            EventKind::UserGoal { goal } => assert_eq!(goal, "test"),
            _ => panic!("Expected UserGoal as first event"),
        }

        let events_vec: Vec<&Event> = compacted.iter().collect();
        match &events_vec[1].kind {
            EventKind::Thought { content } => assert!(content.contains("COMPACTED")),
            _ => panic!("Expected compaction summary"),
        }
    }

    #[test]
    fn test_compact_preserves_recent_events() {
        let mgr = ContextManager::new(100_000);
        let mut events = EventStream::new();
        events.push(Event::new(EventKind::UserGoal {
            goal: "goal".into(),
        }));
        for i in 0..15 {
            events.push(Event::thought(format!("thought {i}")));
        }

        let compacted = mgr.compact_events(&events);
        let last_original = events.iter().last().unwrap();
        let last_compacted = compacted.iter().last().unwrap();
        match (&last_original.kind, &last_compacted.kind) {
            (EventKind::Thought { content: a }, EventKind::Thought { content: b }) => {
                assert_eq!(a, b);
            }
            _ => panic!("Last events should match"),
        }
    }

    #[test]
    fn test_compact_preserves_file_paths_in_summary() {
        let mgr = ContextManager::new(100_000);
        let mut events = EventStream::new();
        events.push(Event::new(EventKind::UserGoal {
            goal: "refactor".into(),
        }));

        // Add tool interactions with file paths
        events.push(Event::tool_call(
            "ReadFile",
            serde_json::json!({"path": "src/main.rs"}),
        ));
        events.push(Event::tool_result("ReadFile", true, "fn main() {}"));
        events.push(Event::tool_call(
            "WriteFile",
            serde_json::json!({"path": "src/main.rs", "content": "fn main() { println!(\"hello\"); }"}),
        ));
        events.push(Event::tool_result("WriteFile", true, "ok"));
        events.push(Event::tool_call(
            "RunCommand",
            serde_json::json!({"command": "cargo test"}),
        ));
        events.push(Event::tool_result("RunCommand", true, "test result: ok"));
        events.push(Event::error("some warning"));

        // Add enough events to trigger compaction
        for i in 0..10 {
            events.push(Event::thought(format!("filler thought {i}")));
        }

        let compacted = mgr.compact_events(&events);

        // Find the compaction summary
        let events_vec: Vec<&Event> = compacted.iter().collect();
        let summary_event = &events_vec[1]; // second event should be the summary
        match &summary_event.kind {
            EventKind::Thought { content } => {
                assert!(
                    content.contains("COMPACTED"),
                    "Should contain COMPACTED marker"
                );
                assert!(
                    content.contains("src/main.rs"),
                    "Should preserve file path src/main.rs"
                );
                assert!(
                    content.contains("Read files:"),
                    "Should have Read files section"
                );
                assert!(
                    content.contains("Wrote files:"),
                    "Should have Wrote files section"
                );
                assert!(content.contains("cargo test"), "Should preserve command");
                assert!(content.contains("Errors:"), "Should have Errors section");
            }
            _ => panic!("Expected Thought event with compaction summary"),
        }
    }

    #[test]
    fn test_usage_percent() {
        let mut mgr = ContextManager::new(200);
        mgr.current_tokens = 100;
        assert!((mgr.usage_percent() - 50.0).abs() < 0.01);
    }

    #[test]
    fn test_new_context_manager() {
        let mgr = ContextManager::new(50_000);
        assert_eq!(mgr.token_budget(), 50_000);
        assert_eq!(mgr.current_tokens(), 0);
        assert_eq!(mgr.zone(), ContextZone::Green);
    }
}
