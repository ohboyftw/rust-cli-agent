use std::collections::HashSet;
use std::sync::Mutex;

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::agent::AgentEvent;
use crate::safety::{ApprovalDecision, ApprovalHandler};

/// Auto-approves everything. Used for tests and FullAuto mode.
pub struct AutoApproveHandler;

#[async_trait]
impl ApprovalHandler for AutoApproveHandler {
    async fn request_approval(&self, _tool_name: &str, _description: &str) -> ApprovalDecision {
        ApprovalDecision::Allow
    }
}

/// Denies everything. Used for non-interactive/headless contexts.
pub struct DenyAllHandler;

#[async_trait]
impl ApprovalHandler for DenyAllHandler {
    async fn request_approval(&self, _tool_name: &str, _description: &str) -> ApprovalDecision {
        ApprovalDecision::Deny
    }
}

/// Interactive REPL handler that prompts the user.
pub struct ReplApprovalHandler {
    always_allowed: Mutex<HashSet<String>>,
    timeout_secs: u64,
}

impl ReplApprovalHandler {
    pub fn new(timeout_secs: u64) -> Self {
        Self {
            always_allowed: Mutex::new(HashSet::new()),
            timeout_secs,
        }
    }
}

#[async_trait]
impl ApprovalHandler for ReplApprovalHandler {
    async fn request_approval(&self, tool_name: &str, description: &str) -> ApprovalDecision {
        // Check if already always-allowed
        {
            let allowed = self.always_allowed.lock().unwrap();
            if allowed.contains(tool_name) {
                return ApprovalDecision::Allow;
            }
        }

        // Print prompt
        println!("\n{}", "━".repeat(50));
        println!("Tool requires approval:");
        println!("   Tool: {tool_name}");
        println!("   Action: {description}");
        println!("   [y]es / [n]o / [a]lways allow this tool");
        print!("   > ");
        let _ = std::io::Write::flush(&mut std::io::stdout());

        // Read with timeout
        let timeout = std::time::Duration::from_secs(self.timeout_secs);
        let result = tokio::time::timeout(timeout, async {
            let mut input = String::new();
            tokio::task::spawn_blocking(move || {
                std::io::stdin().read_line(&mut input).ok();
                input
            })
            .await
            .unwrap_or_default()
        })
        .await;

        match result {
            Ok(input) => {
                let trimmed = input.trim().to_lowercase();
                match trimmed.as_str() {
                    "y" | "yes" => ApprovalDecision::Allow,
                    "a" | "always" => {
                        let mut allowed = self.always_allowed.lock().unwrap();
                        allowed.insert(tool_name.to_string());
                        ApprovalDecision::AlwaysAllow
                    }
                    _ => ApprovalDecision::Deny,
                }
            }
            Err(_) => ApprovalDecision::Timeout,
        }
    }
}

/// TUI approval handler that sends approval requests through the AgentEvent channel.
/// The TUI event loop receives ApprovalNeeded, renders a modal, and responds via oneshot.
pub struct TuiApprovalHandler {
    event_tx: mpsc::Sender<AgentEvent>,
}

impl TuiApprovalHandler {
    pub fn new(event_tx: mpsc::Sender<AgentEvent>) -> Self {
        Self { event_tx }
    }
}

#[async_trait]
impl ApprovalHandler for TuiApprovalHandler {
    async fn request_approval(&self, tool_name: &str, description: &str) -> ApprovalDecision {
        let (respond_tx, respond_rx) = tokio::sync::oneshot::channel();
        let event = AgentEvent::ApprovalNeeded {
            tool_name: tool_name.to_string(),
            description: description.to_string(),
            respond: respond_tx,
        };
        if self.event_tx.send(event).await.is_err() {
            return ApprovalDecision::Deny;
        }
        match respond_rx.await {
            Ok(true) => ApprovalDecision::Allow,
            Ok(false) => ApprovalDecision::Deny,
            Err(_) => ApprovalDecision::Timeout,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_tui_approval_handler_allow() {
        let (event_tx, mut event_rx) = mpsc::channel::<AgentEvent>(16);
        let handler = TuiApprovalHandler::new(event_tx);

        let handle = tokio::spawn(async move {
            handler
                .request_approval("WriteFile", "write to test.txt")
                .await
        });

        if let Some(AgentEvent::ApprovalNeeded { respond, .. }) = event_rx.recv().await {
            respond.send(true).unwrap();
        }

        let decision = handle.await.unwrap();
        assert!(matches!(decision, ApprovalDecision::Allow));
    }

    #[tokio::test]
    async fn test_tui_approval_handler_deny() {
        let (event_tx, mut event_rx) = mpsc::channel::<AgentEvent>(16);
        let handler = TuiApprovalHandler::new(event_tx);

        let handle =
            tokio::spawn(async move { handler.request_approval("RunCommand", "rm -rf /").await });

        if let Some(AgentEvent::ApprovalNeeded { respond, .. }) = event_rx.recv().await {
            respond.send(false).unwrap();
        }

        let decision = handle.await.unwrap();
        assert!(matches!(decision, ApprovalDecision::Deny));
    }

    #[tokio::test]
    async fn test_auto_approve_handler() {
        let handler = AutoApproveHandler;
        assert_eq!(
            handler
                .request_approval("WriteFile", "Write file: test.txt")
                .await,
            ApprovalDecision::Allow
        );
        assert_eq!(
            handler
                .request_approval("RunCommand", "Execute: rm -rf /")
                .await,
            ApprovalDecision::Allow
        );
    }

    #[tokio::test]
    async fn test_deny_all_handler() {
        let handler = DenyAllHandler;
        assert_eq!(
            handler
                .request_approval("ReadFile", "Read file: test.txt")
                .await,
            ApprovalDecision::Deny
        );
        assert_eq!(
            handler
                .request_approval("WriteFile", "Write file: test.txt")
                .await,
            ApprovalDecision::Deny
        );
    }

    #[tokio::test]
    async fn test_repl_handler_always_allow_remembers() {
        let handler = ReplApprovalHandler::new(30);

        // Simulate "always allow" by directly inserting into the set
        {
            let mut allowed = handler.always_allowed.lock().unwrap();
            allowed.insert("WriteFile".to_string());
        }

        // Now it should auto-approve WriteFile
        assert_eq!(
            handler
                .request_approval("WriteFile", "Write file: test.txt")
                .await,
            ApprovalDecision::Allow
        );

        // But not other tools
        // (Can't test interactively, but we verify the always_allowed logic works)
        let allowed = handler.always_allowed.lock().unwrap();
        assert!(allowed.contains("WriteFile"));
        assert!(!allowed.contains("RunCommand"));
    }
}
