//! rust-cli-agent v2.0 - A ReAct-based CLI coding agent with safety layer and Claude Code integration

pub mod agent;
pub mod approval;
pub mod circuit_breaker;
pub mod config;
pub mod config_file;
pub mod config_watcher;
pub mod context;
pub mod cost_tracker;
pub mod drift;
pub mod error;
pub mod event;
pub mod llm;
pub mod memory;
pub mod safety;
pub mod session;
#[allow(dead_code)] // Test utilities used by integration tests and benchmarks
pub mod test_utils;
pub mod tools;
pub mod tui;

pub use agent::{AgentEvent, ReactAgent};
pub use approval::{AutoApproveHandler, DenyAllHandler, ReplApprovalHandler, TuiApprovalHandler};
pub use config::{AppConfig, ApprovalMode, HotConfig, SharedHotConfig};
pub use cost_tracker::CostTracker;
pub use error::AgentError;
pub use event::{Event, EventKind, EventStream};
pub use llm::{
    create_llm_client, flatten_messages_to_prompt, AIResponse, LLMClient, LLMProvider, Message,
    MessageRole, ModelInfo, StreamSender, StreamToken, ToolCall, ToolDefinition, ToolUseResponse,
};
pub use memory::Memory;
pub use safety::{Approval, ApprovalDecision, ApprovalHandler, SafetyGuard};
pub use session::{Session, SessionIndex, SessionIndexEntry, SessionStatus};
pub use tools::{Tool, ToolOutput, ToolRegistry};
