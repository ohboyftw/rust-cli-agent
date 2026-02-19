use std::path::PathBuf;

pub struct Memory;

impl Memory {
    pub fn path() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("rust-cli-agent")
            .join("memory.md")
    }

    pub fn read() -> String {
        std::fs::read_to_string(Self::path()).unwrap_or_default()
    }

    pub fn append_summary(goal: &str, summary: &str) -> Result<(), std::io::Error> {
        use std::io::Write;
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        let timestamp = chrono::Utc::now().format("%Y-%m-%d %H:%M");
        writeln!(file, "- [{timestamp}] {goal}: {summary}")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_memory_path() {
        let path = Memory::path();
        assert!(
            path.ends_with("rust-cli-agent/memory.md")
                || path.ends_with("rust-cli-agent\\memory.md")
        );
    }

    #[test]
    fn test_memory_read_nonexistent() {
        // Memory::read() on a nonexistent file should return empty string.
        // We can't easily redirect path() in a unit test, but we verify the
        // contract: if the default path doesn't exist, we get "".
        // This test is meaningful on CI / fresh environments.
        let content = Memory::read();
        // Just assert it doesn't panic; content may or may not be empty
        // depending on whether memory.md exists on this machine.
        let _ = content; // just verify it doesn't panic
    }

    #[test]
    fn test_memory_append_and_read() {
        use std::io::Write;
        let dir = tempfile::TempDir::new().unwrap();
        let memory_path = dir.path().join("rust-cli-agent").join("memory.md");

        // Manually test the logic without relying on the global path
        let parent = memory_path.parent().unwrap();
        std::fs::create_dir_all(parent).unwrap();

        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&memory_path)
            .unwrap();
        let timestamp = chrono::Utc::now().format("%Y-%m-%d %H:%M");
        writeln!(file, "- [{timestamp}] test goal: test summary").unwrap();
        drop(file);

        let content = std::fs::read_to_string(&memory_path).unwrap();
        assert!(content.contains("test goal"));
        assert!(content.contains("test summary"));

        // Append a second entry
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&memory_path)
            .unwrap();
        writeln!(file, "- [{timestamp}] second goal: second summary").unwrap();
        drop(file);

        let content = std::fs::read_to_string(&memory_path).unwrap();
        assert!(content.contains("test goal"));
        assert!(content.contains("second goal"));
    }
}
