//! Model Context Protocol (MCP) Dev Bridge and In-Process IPC Dispatcher.
//!
//! Provides the bidirectional communication pipeline connecting external AI agents
//! to active Strata runtime windows, emulating mouse movements with authentic Yaru
//! cursor overlays, taking high-resolution screenshots, and safely batching UI actions.

mod actions;
mod command;
mod ipc;
mod parse;

pub use actions::McpDrainOutcome;
pub use command::{
    drain_and_execute_mcp_requests, drain_and_execute_mcp_requests_with_hook,
    drain_and_execute_mcp_requests_with_outcome, execute_mcp_command_core,
    execute_mcp_command_with_hook, execute_mcp_command_with_outcome,
};
pub use ipc::{default_dev_socket_path, start_mcp_dev_listener};
