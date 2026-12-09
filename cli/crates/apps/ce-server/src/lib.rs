//! Model Context Protocol (MCP) JSON-RPC 2.0 stdio server for CodeExplorer.

pub mod dispatcher;
pub mod handlers_extended;
pub mod protocol;
pub mod server;
pub mod taxonomy_meta;
pub mod tools;
pub mod workspace;

pub use dispatcher::CodeExplorerDispatcher;
pub use protocol::{CallToolResult, ContentBlock, JsonRpcRequest, JsonRpcResponse, ToolDefinition};
pub use server::{McpServer, ToolDispatcher};
pub use tools::{tool_definitions, tools_list_result};
pub use workspace::{WorkspacePaths, resolve_workspace};

#[cfg(test)]
mod tests;
