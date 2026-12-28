//! Model Context Protocol (MCP) JSON-RPC 2.0 stdio server for CodeExplorer.

pub mod dispatcher;
pub mod handlers_extended;
pub mod mcp_config;
pub mod protocol;
pub mod server;
pub mod taxonomy_meta;
pub mod tools;
pub mod toon_yaml;
pub mod watcher;
pub mod workspace;

pub use dispatcher::{CodeExplorerDispatcher, load_context_gate_rules};
pub use protocol::{CallToolResult, ContentBlock, JsonRpcRequest, JsonRpcResponse, ToolDefinition};
pub use server::{McpServer, ToolDispatcher};
pub use tools::{
    McpToolProfile, tool_definitions, tool_definitions_for_profile, tools_list_result,
    tools_list_result_for_profile,
};
pub use watcher::McpWatcherGuard;
pub use workspace::{
    WorkspacePaths, convert_file_uri_to_path, find_workspace_in_dir, resolve_explicit_only,
    resolve_workspace,
};

#[cfg(test)]
mod tests;
