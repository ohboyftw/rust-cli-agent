use crate::event::EventStream;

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

    pub fn token_budget(&self) -> usize {
        self.token_budget
    }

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

    pub fn build_context(&mut self, events: &EventStream, system_prompt: &str) -> String {
        let system_tokens = estimate_tokens(system_prompt);
        let available = self.token_budget.saturating_sub(system_tokens);
        let context_budget_chars = available * 4;

        let context = events.render_context(context_budget_chars);
        self.current_tokens = system_tokens + estimate_tokens(&context);
        context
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
        let mut tool_calls = 0;
        let mut errors = 0;
        for event in events.iter().skip(1).take(middle_count) {
            match &event.kind {
                crate::event::EventKind::ToolCall { .. }
                | crate::event::EventKind::ToolResult { .. } => tool_calls += 1,
                crate::event::EventKind::Error { .. } => errors += 1,
                _ => {}
            }
        }

        if middle_count > 0 {
            compacted.push(crate::event::Event::thought(format!(
                "[COMPACTED: {} events summarized - {} tool interactions, {} errors]",
                middle_count, tool_calls, errors
            )));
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
            events.push(Event::thought(format!("thought {}", i)));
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
                serde_json::json!({"path": format!("file{}.rs", i)}),
            ));
            events.push(Event::tool_result(
                "ReadFile",
                true,
                format!("content of file {}", i),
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
            events.push(Event::thought(format!("thought {}", i)));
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
