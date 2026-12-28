//! JSON-RPC 2.0 MCP stdio server loop and request router.

use crate::protocol::{
    CallToolParams, CallToolResult, ERR_INVALID_PARAMS, ERR_INVALID_REQUEST, ERR_METHOD_NOT_FOUND,
    ERR_PARSE, InitializeResult, JsonRpcRequest, JsonRpcResponse, MCP_PROTOCOL_VERSION,
    SERVER_NAME, SERVER_VERSION, ServerCapabilities, ServerInfo, ToolsCapability,
};
use crate::tools::{McpToolProfile, tools_list_result_for_profile};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

/// Backend dispatcher for MCP tool invocations.
pub trait ToolDispatcher {
    fn call_tool(&self, name: &str, args: &Value) -> CallToolResult;

    /// Optional hook to deliver MCP client root URIs reported during `initialize` or `roots/list`.
    fn set_client_roots(&self, _roots: Vec<String>) {}
}

/// Line-delimited JSON-RPC 2.0 MCP server over stdio.
pub struct McpServer<D: ToolDispatcher> {
    dispatcher: D,
    profile: McpToolProfile,
}

impl<D: ToolDispatcher> McpServer<D> {
    pub fn new(dispatcher: D) -> Self {
        Self::with_profile(dispatcher, McpToolProfile::Full)
    }

    pub fn with_profile(dispatcher: D, profile: McpToolProfile) -> Self {
        Self {
            dispatcher,
            profile,
        }
    }

    /// Processes a single JSON-RPC line. Returns `None` for notifications (requests without `id`).
    pub fn handle_line(&self, line: &str) -> Option<String> {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }

        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let resp = JsonRpcResponse::err(Value::Null, ERR_PARSE, format!("Parse error: {e}"));
                return serde_json::to_string(&resp).ok();
            }
        };

        // Notifications have no `id` and expect no response.
        let id = req.id?;

        if let Some(ref v) = req.jsonrpc
            && v != "2.0"
        {
            let resp = JsonRpcResponse::err(id, ERR_INVALID_REQUEST, "Invalid jsonrpc version");
            return serde_json::to_string(&resp).ok();
        }

        let response = match req.method.as_str() {
            "initialize" => {
                if let Some(params) = req.params.as_ref() {
                    let mut roots = Vec::new();
                    if let Some(arr) = params.get("workspaceFolders").and_then(Value::as_array) {
                        for item in arr {
                            if let Some(u) = item.get("uri").and_then(Value::as_str) {
                                roots.push(u.to_owned());
                            }
                        }
                    }
                    if let Some(arr) = params.get("roots").and_then(Value::as_array) {
                        for item in arr {
                            if let Some(u) = item.get("uri").and_then(Value::as_str) {
                                roots.push(u.to_owned());
                            } else if let Some(u) = item.as_str() {
                                roots.push(u.to_owned());
                            }
                        }
                    }
                    if roots.is_empty()
                        && let Some(u) = params.get("rootUri").and_then(Value::as_str)
                    {
                        roots.push(u.to_owned());
                    }
                    if !roots.is_empty() {
                        self.dispatcher.set_client_roots(roots);
                    }
                }
                let init = InitializeResult {
                    protocol_version: MCP_PROTOCOL_VERSION,
                    capabilities: ServerCapabilities {
                        tools: ToolsCapability {
                            list_changed: false,
                        },
                    },
                    server_info: ServerInfo {
                        name: SERVER_NAME,
                        version: SERVER_VERSION,
                    },
                };
                match serde_json::to_value(init) {
                    Ok(v) => JsonRpcResponse::ok(id, v),
                    Err(e) => JsonRpcResponse::err(id, ERR_INVALID_REQUEST, e.to_string()),
                }
            }
            "ping" => JsonRpcResponse::ok(id, json!({})),
            "tools/list" => {
                JsonRpcResponse::ok(id, tools_list_result_for_profile(self.profile).clone())
            }
            "tools/call" => self.handle_tools_call(id, req.params),
            _ => JsonRpcResponse::err(
                id,
                ERR_METHOD_NOT_FOUND,
                format!("Method not found: {}", req.method),
            ),
        };

        serde_json::to_string(&response).ok()
    }

    fn handle_tools_call(&self, id: Value, params: Option<Value>) -> JsonRpcResponse {
        let Some(params_val) = params else {
            return JsonRpcResponse::err(id, ERR_INVALID_PARAMS, "Missing params for tools/call");
        };

        let call_params: CallToolParams = match serde_json::from_value(params_val) {
            Ok(p) => p,
            Err(e) => {
                return JsonRpcResponse::err(
                    id,
                    ERR_INVALID_PARAMS,
                    format!("Invalid tools/call params: {e}"),
                );
            }
        };

        let empty_obj = json!({});
        let args = call_params.arguments.as_ref().unwrap_or(&empty_obj);
        let result = self.dispatcher.call_tool(&call_params.name, args);
        match serde_json::to_value(result) {
            Ok(v) => JsonRpcResponse::ok(id, v),
            Err(e) => JsonRpcResponse::err(id, ERR_INVALID_PARAMS, e.to_string()),
        }
    }

    /// Runs the synchronous line-delimited JSON-RPC 2.0 loop until EOF.
    pub fn run_stdio<R: BufRead, W: Write>(&self, mut reader: R, mut writer: W) -> io::Result<()> {
        let mut line = String::with_capacity(1024);
        loop {
            line.clear();
            let bytes = reader.read_line(&mut line)?;
            if bytes == 0 {
                break;
            }
            if let Some(resp) = self.handle_line(&line) {
                writer.write_all(resp.as_bytes())?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
        }
        Ok(())
    }
}
