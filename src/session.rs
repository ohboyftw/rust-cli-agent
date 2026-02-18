use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

use crate::error::AgentError;
use crate::event::EventStream;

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
            .map_err(|e| AgentError::SessionError(format!("Failed to serialize session: {}", e)))?;
        std::fs::write(path, json).map_err(|e| {
            AgentError::SessionError(format!("Failed to write session file: {}", e))
        })?;
        Ok(())
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, AgentError> {
        let content = std::fs::read_to_string(path.as_ref())
            .map_err(|e| AgentError::SessionError(format!("Failed to read session file: {}", e)))?;
        serde_json::from_str(&content)
            .map_err(|e| AgentError::SessionError(format!("Failed to parse session: {}", e)))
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
}
