use crate::event::{EventKind, EventStream};

/// Report of potential drift between the agent's goal and the files it modified.
#[derive(Debug)]
#[allow(dead_code)] // Public data structure
pub struct DriftReport {
    pub modified_files: Vec<String>,
    pub goal_keywords: Vec<String>,
    pub unrelated_files: Vec<String>,
}

impl DriftReport {
    pub fn has_drift(&self) -> bool {
        !self.unrelated_files.is_empty()
    }

    pub fn summary(&self) -> String {
        if self.unrelated_files.is_empty() {
            return "No drift detected.".to_string();
        }
        let mut s = String::from(
            "Drift warning: the following files were modified but don't match any goal keywords:\n",
        );
        for f in &self.unrelated_files {
            s.push_str(&format!("  - {f}\n"));
        }
        s.push_str(&format!(
            "Goal keywords: {}\n",
            self.goal_keywords.join(", ")
        ));
        s
    }
}

const STOP_WORDS: &[&str] = &[
    "a",
    "an",
    "the",
    "is",
    "are",
    "was",
    "were",
    "be",
    "been",
    "being",
    "have",
    "has",
    "had",
    "do",
    "does",
    "did",
    "will",
    "would",
    "could",
    "should",
    "may",
    "might",
    "shall",
    "can",
    "need",
    "dare",
    "ought",
    "used",
    "to",
    "of",
    "in",
    "for",
    "on",
    "with",
    "at",
    "by",
    "from",
    "as",
    "into",
    "through",
    "during",
    "before",
    "after",
    "above",
    "below",
    "between",
    "out",
    "off",
    "over",
    "under",
    "again",
    "further",
    "then",
    "once",
    "here",
    "there",
    "when",
    "where",
    "why",
    "how",
    "all",
    "both",
    "each",
    "few",
    "more",
    "most",
    "other",
    "some",
    "such",
    "no",
    "nor",
    "not",
    "only",
    "own",
    "same",
    "so",
    "than",
    "too",
    "very",
    "just",
    "don",
    "now",
    "and",
    "but",
    "or",
    "if",
    "this",
    "that",
    "these",
    "those",
    "it",
    "its",
    "my",
    "me",
    "we",
    "us",
    "you",
    "your",
    "he",
    "him",
    "his",
    "she",
    "her",
    "they",
    "them",
    "their",
    "what",
    "which",
    "who",
    "whom",
    "i",
    "about",
    "up",
    "make",
    "add",
    "create",
    "update",
    "fix",
    "implement",
    "change",
    "modify",
    "write",
    "read",
    "delete",
    "remove",
    "get",
    "set",
    "use",
    "file",
    "code",
    "function",
    "method",
    "class",
    "module",
    "new",
    "please",
];

/// Extract meaningful keywords from a goal string.
pub fn extract_keywords(goal: &str) -> Vec<String> {
    let words: Vec<String> = goal
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|w| w.len() > 2)
        .filter(|w| !STOP_WORDS.contains(&&**w))
        .map(String::from)
        .collect();

    // Deduplicate while preserving order
    let mut seen = std::collections::HashSet::new();
    words
        .into_iter()
        .filter(|w| seen.insert(w.clone()))
        .collect()
}

/// Extract file paths that were modified by the agent (WriteFile and SearchReplace tool calls).
pub fn extract_modified_files(events: &EventStream) -> Vec<String> {
    let mut files = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for event in events.iter() {
        if let EventKind::ToolCall {
            tool_name,
            parameters,
            ..
        } = &event.kind
        {
            let path = match tool_name.as_str() {
                "WriteFile" | "SearchReplace" | "CreateFile" | "AppendFile" => {
                    parameters.get("path").and_then(|v| v.as_str())
                }
                _ => None,
            };
            if let Some(p) = path {
                if seen.insert(p.to_string()) {
                    files.push(p.to_string());
                }
            }
        }
    }

    files
}

/// Check if a file path matches any of the goal keywords.
fn file_matches_keywords(file_path: &str, keywords: &[String]) -> bool {
    let path_lower = file_path.to_lowercase();
    keywords.iter().any(|kw| path_lower.contains(kw))
}

/// Detect drift between the agent's goal and the files it modified.
pub fn detect_drift(goal: &str, events: &EventStream) -> DriftReport {
    let keywords = extract_keywords(goal);
    let modified_files = extract_modified_files(events);

    let unrelated_files: Vec<String> = modified_files
        .iter()
        .filter(|f| !file_matches_keywords(f, &keywords))
        .cloned()
        .collect();

    DriftReport {
        modified_files,
        goal_keywords: keywords,
        unrelated_files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;

    #[test]
    fn test_extract_keywords_filters_stop_words() {
        let keywords = extract_keywords("Add a new authentication handler for the API");
        assert!(keywords.contains(&"authentication".to_string()));
        assert!(keywords.contains(&"handler".to_string()));
        assert!(keywords.contains(&"api".to_string()));
        // Stop words should be filtered
        assert!(!keywords.contains(&"the".to_string()));
        assert!(!keywords.contains(&"for".to_string()));
        assert!(!keywords.contains(&"add".to_string()));
        assert!(!keywords.contains(&"new".to_string()));
    }

    #[test]
    fn test_extract_modified_files() {
        let mut events = EventStream::new();
        events.push(Event::tool_call(
            "WriteFile",
            serde_json::json!({"path": "src/auth.rs", "content": "..."}),
        ));
        events.push(Event::tool_call(
            "ReadFile",
            serde_json::json!({"path": "src/main.rs"}),
        ));
        events.push(Event::tool_call(
            "SearchReplace",
            serde_json::json!({"path": "src/config.rs", "search": "x", "replace": "y"}),
        ));
        // Duplicate should not appear twice
        events.push(Event::tool_call(
            "WriteFile",
            serde_json::json!({"path": "src/auth.rs", "content": "...v2"}),
        ));

        let files = extract_modified_files(&events);
        assert_eq!(files.len(), 2);
        assert!(files.contains(&"src/auth.rs".to_string()));
        assert!(files.contains(&"src/config.rs".to_string()));
        // ReadFile is not a write operation
        assert!(!files.contains(&"src/main.rs".to_string()));
    }

    #[test]
    fn test_no_drift_when_files_match_keywords() {
        let mut events = EventStream::new();
        events.push(Event::tool_call(
            "WriteFile",
            serde_json::json!({"path": "src/authentication.rs", "content": "..."}),
        ));

        let report = detect_drift("Fix the authentication module", &events);
        assert!(!report.has_drift());
        assert!(report.unrelated_files.is_empty());
    }

    #[test]
    fn test_drift_detected_for_unrelated_file() {
        let mut events = EventStream::new();
        events.push(Event::tool_call(
            "WriteFile",
            serde_json::json!({"path": "src/authentication.rs", "content": "..."}),
        ));
        events.push(Event::tool_call(
            "WriteFile",
            serde_json::json!({"path": "src/database.rs", "content": "..."}),
        ));

        let report = detect_drift("Fix the authentication module", &events);
        assert!(report.has_drift());
        assert_eq!(report.unrelated_files.len(), 1);
        assert!(report
            .unrelated_files
            .contains(&"src/database.rs".to_string()));
    }

    #[test]
    fn test_empty_events_no_drift() {
        let events = EventStream::new();
        let report = detect_drift("Do something", &events);
        assert!(!report.has_drift());
        assert!(report.modified_files.is_empty());
        assert!(report.unrelated_files.is_empty());
    }

    #[test]
    fn test_keyword_match_in_params() {
        // File path contains a keyword even if it's part of a longer path segment
        let mut events = EventStream::new();
        events.push(Event::tool_call(
            "WriteFile",
            serde_json::json!({"path": "services/auth_handler/mod.rs", "content": "..."}),
        ));

        let report = detect_drift("Update the auth handler", &events);
        assert!(!report.has_drift());
    }
}
