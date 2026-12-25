//! Tau-style agent host: tool registry with execution modes, provider abstraction and the
//! multi-step tool loop, plus the first-party tool implementations (files, skills, GeoSpec subset,
//! MCP stdio server, todos/questions, sandboxed shell).
//!
//! The host is provider-agnostic: `Provider` is implemented by the desktop's OpenAI-compatible
//! client (streaming over `reqwest`); tests use a scripted fake provider.
pub mod files;
pub mod geospec;
pub mod host;
pub mod mcp;
pub mod provider;
pub mod registry;
pub mod shell;
pub mod skills;
pub mod workbench;

pub use host::{HostLimits, ToolExecutor, run_turn};
pub use provider::{Provider, ProviderResponse, ToolCall, parse_assistant_message};
pub use registry::{Batch, Capabilities, Capability, ExecutionMode, Registry, ToolDefinition};
