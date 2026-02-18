//! rust-cli-agent v2.0 - A ReAct-based CLI coding agent with safety layer and Claude Code integration
#![allow(dead_code)]

pub mod agent;
pub mod config;
pub mod context;
pub mod cost_tracker;
pub mod error;
pub mod event;
pub mod llm;
pub mod safety;
pub mod session;
pub mod tools;

pub use agent::ReactAgent;
pub use config::{AppConfig, ApprovalMode};
pub use cost_tracker::CostTracker;
pub use error::AgentError;
pub use event::{Event, EventKind, EventStream};
pub use llm::{
    create_llm_client, AIResponse, LLMClient, LLMProvider, ModelInfo, StreamSender, StreamToken,
    ToolCall, ToolDefinition, ToolUseResponse,
};
pub use safety::{Approval, SafetyGuard};
pub use session::Session;
pub use tools::{Tool, ToolOutput, ToolRegistry};
