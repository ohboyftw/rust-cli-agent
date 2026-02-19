use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

use crate::error::AgentError;
use crate::event::{EventKind, EventStream};

#[derive(Debug, Serialize, Deserialize)]
pub struct Session {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub goal: String,
    pub events: EventStream,
}

impl Session {
    pub fn new(goal: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            created_at: Utc::now(),
            goal: goal.into(),
            events: EventStream::new(),
        }
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), AgentError> {
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AgentError::SessionError(format!("Failed to serialize session: {e}")))?;
        std::fs::write(path, json)
            .map_err(|e| AgentError::SessionError(format!("Failed to write session file: {e}")))?;
        Ok(())
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, AgentError> {
        let content = std::fs::read_to_string(path.as_ref())
            .map_err(|e| AgentError::SessionError(format!("Failed to read session file: {e}")))?;
        serde_json::from_str(&content)
            .map_err(|e| AgentError::SessionError(format!("Failed to parse session: {e}")))
    }
}

// --- Session Index ---

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum SessionStatus {
    Completed,
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionIndexEntry {
    pub id: Uuid,
    pub short_id: String,
    pub goal: String,
    pub created_at: DateTime<Utc>,
    pub status: SessionStatus,
    pub event_count: usize,
    pub file_path: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SessionIndex {
    pub entries: Vec<SessionIndexEntry>,
}

impl SessionIndex {
    /// Load from sessions/index.json, return default if missing.
    pub fn load() -> Self {
        let path = Path::new("sessions").join("index.json");
        Self::load_from(&path)
    }

    fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    /// Save to sessions/index.json.
    pub fn save(&self) -> Result<(), AgentError> {
        let dir = Path::new("sessions");
        std::fs::create_dir_all(dir)
            .map_err(|e| AgentError::SessionError(format!("Failed to create sessions dir: {e}")))?;
        let path = dir.join("index.json");
        self.save_to(&path)
    }

    fn save_to(&self, path: &Path) -> Result<(), AgentError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| AgentError::SessionError(format!("Failed to create dir: {e}")))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| AgentError::SessionError(format!("Failed to serialize index: {e}")))?;
        std::fs::write(path, json)
            .map_err(|e| AgentError::SessionError(format!("Failed to write index: {e}")))?;
        Ok(())
    }

    /// Update or insert an entry by id.
    pub fn upsert(&mut self, entry: SessionIndexEntry) {
        if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
    }

    /// Most recent N entries, ordered by created_at descending.
    pub fn recent(&self, limit: usize) -> Vec<&SessionIndexEntry> {
        let mut sorted: Vec<&SessionIndexEntry> = self.entries.iter().collect();
        sorted.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        sorted.truncate(limit);
        sorted
    }

    /// Find entry by short_id prefix match.
    pub fn find_by_short_id(&self, prefix: &str) -> Option<&SessionIndexEntry> {
        self.entries.iter().find(|e| e.short_id.starts_with(prefix))
    }

    /// Case-insensitive search in goals.
    pub fn search(&self, query: &str) -> Vec<&SessionIndexEntry> {
        let query_lower = query.to_lowercase();
        self.entries
            .iter()
            .filter(|e| e.goal.to_lowercase().contains(&query_lower))
            .collect()
    }

    /// Rebuild index by scanning session JSON files in a directory.
    #[allow(dead_code)]
    pub fn rebuild_from_directory() -> Result<Self, AgentError> {
        Self::rebuild_from_dir(Path::new("sessions"))
    }

    #[allow(dead_code)]
    fn rebuild_from_dir(dir: &Path) -> Result<Self, AgentError> {
        let mut index = SessionIndex::default();
        let entries = std::fs::read_dir(dir)
            .map_err(|e| AgentError::SessionError(format!("Failed to read sessions dir: {e}")))?;

        for entry in entries {
            let entry = entry
                .map_err(|e| AgentError::SessionError(format!("Failed to read dir entry: {e}")))?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json")
                && path.file_name().and_then(|n| n.to_str()) != Some("index.json")
            {
                if let Ok(session) = Session::load(&path) {
                    let has_complete = session
                        .events
                        .iter()
                        .any(|ev| matches!(&ev.kind, EventKind::GoalComplete { .. }));
                    let has_error = session
                        .events
                        .iter()
                        .any(|ev| matches!(&ev.kind, EventKind::Error { .. }));
                    let status = if has_complete {
                        SessionStatus::Completed
                    } else if has_error {
                        SessionStatus::Failed
                    } else {
                        SessionStatus::Interrupted
                    };

                    let id_str = session.id.to_string();
                    index.upsert(SessionIndexEntry {
                        id: session.id,
                        short_id: id_str[..8].to_string(),
                        goal: session.goal,
                        created_at: session.created_at,
                        status,
                        event_count: session.events.len(),
                        file_path: path.to_string_lossy().to_string(),
                    });
                }
            }
        }

        Ok(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use tempfile::TempDir;

    #[test]
    fn test_session_new() {
        let session = Session::new("fix the bug");
        assert!(!session.id.is_nil());
        assert_eq!(session.goal, "fix the bug");
        assert!(session.events.is_empty());
    }

    #[test]
    fn test_session_save_and_load() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("session.json");

        let mut session = Session::new("test goal");
        session.events.push(Event::thought("thinking"));
        session
            .events
            .push(Event::tool_result("ReadFile", true, "content"));
        session.save(&path).unwrap();

        let loaded = Session::load(&path).unwrap();
        assert_eq!(loaded.id, session.id);
        assert_eq!(loaded.goal, "test goal");
        assert_eq!(loaded.events.len(), 2);
    }

    #[test]
    fn test_session_load_nonexistent() {
        let result = Session::load("/nonexistent/session.json");
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Failed to read session file"));
    }

    #[test]
    fn test_session_load_corrupt() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("corrupt.json");
        std::fs::write(&path, "not valid json {{{").unwrap();

        let result = Session::load(&path);
        assert!(result.is_err());
        assert!(result
            .unwrap_err()
            .to_string()
            .contains("Failed to parse session"));
    }

    #[test]
    fn test_session_id_is_uuid_v4() {
        let session = Session::new("test");
        // UUID v4 has version 4 in its format
        let id_str = session.id.to_string();
        assert_eq!(id_str.len(), 36); // Standard UUID format
        assert_eq!(id_str.chars().nth(14), Some('4')); // Version 4 indicator
    }

    // --- SessionIndex tests ---

    fn make_entry(goal: &str, minutes_ago: i64) -> SessionIndexEntry {
        let id = Uuid::new_v4();
        let id_str = id.to_string();
        SessionIndexEntry {
            id,
            short_id: id_str[..8].to_string(),
            goal: goal.to_string(),
            created_at: Utc::now() - chrono::Duration::minutes(minutes_ago),
            status: SessionStatus::Completed,
            event_count: 5,
            file_path: format!("sessions/{id}.json"),
        }
    }

    #[test]
    fn test_session_index_new() {
        let index = SessionIndex::default();
        assert!(index.entries.is_empty());
    }

    #[test]
    fn test_session_index_upsert() {
        let mut index = SessionIndex::default();
        let entry1 = make_entry("fix bug", 10);
        let id = entry1.id;
        index.upsert(entry1);
        assert_eq!(index.entries.len(), 1);

        // Upsert with same id should replace, not duplicate
        let mut entry2 = make_entry("fix bug updated", 5);
        entry2.id = id;
        entry2.short_id = id.to_string()[..8].to_string();
        index.upsert(entry2);
        assert_eq!(index.entries.len(), 1);
        assert_eq!(index.entries[0].goal, "fix bug updated");

        // Different id should add
        index.upsert(make_entry("add feature", 3));
        assert_eq!(index.entries.len(), 2);
    }

    #[test]
    fn test_session_index_recent() {
        let mut index = SessionIndex::default();
        index.upsert(make_entry("oldest", 30));
        index.upsert(make_entry("middle", 20));
        index.upsert(make_entry("newest", 10));

        let recent = index.recent(2);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].goal, "newest");
        assert_eq!(recent[1].goal, "middle");

        // Asking for more than available
        let all = index.recent(100);
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn test_session_index_find_by_short_id() {
        let mut index = SessionIndex::default();
        let entry = make_entry("target session", 5);
        let short = entry.short_id.clone();
        index.upsert(entry);
        index.upsert(make_entry("other session", 10));

        // Full short_id match
        let found = index.find_by_short_id(&short);
        assert!(found.is_some());
        assert_eq!(found.unwrap().goal, "target session");

        // Prefix match (first 4 chars)
        let found = index.find_by_short_id(&short[..4]);
        assert!(found.is_some());

        // No match
        let found = index.find_by_short_id("zzzzzzzz");
        assert!(found.is_none());
    }

    #[test]
    fn test_session_index_search() {
        let mut index = SessionIndex::default();
        index.upsert(make_entry("Fix the login bug", 10));
        index.upsert(make_entry("Add new feature", 20));
        index.upsert(make_entry("Fix the logout bug", 30));

        let results = index.search("fix");
        assert_eq!(results.len(), 2);

        let results = index.search("FIX"); // case insensitive
        assert_eq!(results.len(), 2);

        let results = index.search("feature");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].goal, "Add new feature");

        let results = index.search("nonexistent");
        assert!(results.is_empty());
    }

    #[test]
    fn test_session_index_save_and_load() {
        let dir = TempDir::new().unwrap();
        let index_path = dir.path().join("index.json");

        let mut index = SessionIndex::default();
        index.upsert(make_entry("session one", 10));
        index.upsert(make_entry("session two", 5));
        index.save_to(&index_path).unwrap();

        let loaded = SessionIndex::load_from(&index_path);
        assert_eq!(loaded.entries.len(), 2);
        assert_eq!(loaded.entries[0].goal, "session one");
        assert_eq!(loaded.entries[1].goal, "session two");
    }

    #[test]
    fn test_session_index_rebuild() {
        let dir = TempDir::new().unwrap();

        // Create some session files
        let mut s1 = Session::new("build the widget");
        s1.events.push(Event::thought("thinking"));
        s1.events.push(Event::goal_complete("done"));
        s1.save(dir.path().join("session1.json")).unwrap();

        let mut s2 = Session::new("fix the crash");
        s2.events.push(Event::error("something broke"));
        s2.save(dir.path().join("session2.json")).unwrap();

        let mut s3 = Session::new("interrupted task");
        s3.events.push(Event::thought("started"));
        s3.save(dir.path().join("session3.json")).unwrap();

        let index = SessionIndex::rebuild_from_dir(dir.path()).unwrap();
        assert_eq!(index.entries.len(), 3);

        // Find each and check status
        let widget = index.search("widget");
        assert_eq!(widget.len(), 1);
        assert_eq!(widget[0].status, SessionStatus::Completed);

        let crash = index.search("crash");
        assert_eq!(crash.len(), 1);
        assert_eq!(crash[0].status, SessionStatus::Failed);

        let interrupted = index.search("interrupted");
        assert_eq!(interrupted.len(), 1);
        assert_eq!(interrupted[0].status, SessionStatus::Interrupted);
    }

    #[test]
    fn test_session_status_serialization() {
        let statuses = vec![
            SessionStatus::Completed,
            SessionStatus::Failed,
            SessionStatus::Interrupted,
        ];
        for status in statuses {
            let json = serde_json::to_string(&status).unwrap();
            let deserialized: SessionStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(deserialized, status);
        }
    }
}
