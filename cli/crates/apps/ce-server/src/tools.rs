//! Static MCP tool schemas for CodeExplorer.
//!
//! Supports two `tools/list` profiles to minimize MCP schema token overhead:
//! - [`McpToolProfile::Coding`] (10 core coding/search/lineage/gate tools with ultra-lean schemas, ~4.1 KB / ~1,025 tok)
//! - [`McpToolProfile::Full`] (all 22 tools with tightened TDQS-compliant schemas, ~15 KB / ~3,750 tok)
//!
//! Regardless of profile, `tools/call` in `dispatcher.rs` always dispatches all 22 tools
//! (including backward-compatible `find_symbol`) and all optional parameters.

use crate::protocol::{ToolAnnotations, ToolDefinition};
use serde_json::{Value, json};
use std::sync::LazyLock;

/// Controls which tools are advertised in MCP `tools/list`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpToolProfile {
    /// 10 core coding, lineage, blast-radius, and invariant-gate tools (lowest token tax).
    Coding,
    /// Full 22-tool inventory (architecture maps, blueprints, X-Ray, diagnostics, evidence).
    #[default]
    Full,
}

impl McpToolProfile {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "coding" | "compact" | "core" => Ok(Self::Coding),
            "full" | "all" => Ok(Self::Full),
            other => Err(format!(
                "Unknown MCP profile '{other}' (expected 'coding' or 'full')"
            )),
        }
    }
}

static FULL_TOOL_DEFINITIONS: LazyLock<Vec<ToolDefinition>> =
    LazyLock::new(build_full_tool_definitions);
static CODING_TOOL_DEFINITIONS: LazyLock<Vec<ToolDefinition>> =
    LazyLock::new(build_coding_tool_definitions);

static FULL_TOOLS_LIST_PAYLOAD: LazyLock<Value> = LazyLock::new(|| {
    json!({
        "tools": &*FULL_TOOL_DEFINITIONS
    })
});
static CODING_TOOLS_LIST_PAYLOAD: LazyLock<Value> = LazyLock::new(|| {
    json!({
        "tools": &*CODING_TOOL_DEFINITIONS
    })
});

/// Returns the static full list of all 22 MCP tool definitions.
pub fn tool_definitions() -> &'static [ToolDefinition] {
    &FULL_TOOL_DEFINITIONS
}

/// Returns the static list of MCP tool definitions for the given profile.
pub fn tool_definitions_for_profile(profile: McpToolProfile) -> &'static [ToolDefinition] {
    match profile {
        McpToolProfile::Coding => &CODING_TOOL_DEFINITIONS,
        McpToolProfile::Full => &FULL_TOOL_DEFINITIONS,
    }
}

/// Returns the pre-built `tools/list` JSON-RPC result payload for the full profile.
pub fn tools_list_result() -> &'static Value {
    &FULL_TOOLS_LIST_PAYLOAD
}

/// Returns the pre-built `tools/list` JSON-RPC result payload for the given profile.
pub fn tools_list_result_for_profile(profile: McpToolProfile) -> &'static Value {
    match profile {
        McpToolProfile::Coding => &CODING_TOOLS_LIST_PAYLOAD,
        McpToolProfile::Full => &FULL_TOOLS_LIST_PAYLOAD,
    }
}

fn ws_prop() -> Value {
    json!({ "type": "string", "description": "Workspace root override." })
}

fn build_coding_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "get_task_context",
            title: None,
            description: "One-shot task subgraph: focal symbols, call chains, table owners, active SIG gates, file read plan.",
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "Task keywords, symptom, route, or symbol." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "graph_grep",
            title: None,
            description: "Exhaustive key-only search across files/symbols (no file reads) with arch badges and completeness counts.",
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "Terms (AND default; OR, w:/r:/pub:/sub:/route:/decl:/ref:)." },
                    "view": { "type": "string", "enum": ["files", "symbols"], "description": "files (default) or symbols." },
                    "kind": { "type": "string", "enum": ["any", "decl", "ref", "data_write", "data_read", "queue", "route"], "description": "Channel filter." },
                    "scope": { "type": "string", "enum": ["production", "tests", "all"], "description": "Scope (default: production)." },
                    "pathPrefix": { "type": "string", "description": "Path prefix." },
                    "limit": { "type": "integer", "description": "Max items (default 100)." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "get_callers",
            title: None,
            description: "Direct 1-hop callers, consumers, table/topic accessors, or interface/DI implementations.",
            input_schema: json!({
                "type": "object",
                "required": ["target"],
                "properties": {
                    "target": { "type": "string", "description": "Symbol, service, table, or topic." },
                    "methodName": { "type": "string", "description": "Interface method for DI implementations." },
                    "file": { "type": "string", "description": "File path filter." },
                    "project": { "type": "string", "description": "Project filter." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "get_call_chain",
            title: None,
            description: "Directed call paths from startFunction to endFunction.",
            input_schema: json!({
                "type": "object",
                "required": ["startFunction", "endFunction"],
                "properties": {
                    "startFunction": { "type": "string", "description": "Start caller." },
                    "endFunction": { "type": "string", "description": "End callee." },
                    "maxDepth": { "type": "integer", "description": "Max hops (1-10, default 5)." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "analyze_code_impact",
            title: None,
            description: "Multi-hop blast radius: callers, derived types, affected endpoints, downstream projects.",
            input_schema: json!({
                "type": "object",
                "required": ["symbolName"],
                "properties": {
                    "symbolName": { "type": "string", "description": "Symbol, service, or table." },
                    "file": { "type": "string", "description": "File path filter." },
                    "project": { "type": "string", "description": "Project filter." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "inspect_data_lineage",
            title: None,
            description: "Trace all readers, writers, ORM entities, and migrations for a DB table.",
            input_schema: json!({
                "type": "object",
                "required": ["tableName"],
                "properties": {
                    "tableName": { "type": "string", "description": "Table or collection name." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "get_affected_tests",
            title: None,
            description: "Tests impacted by modified files, git diff, or symbol.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "filePath": { "type": "string", "description": "Modified file path." },
                    "filePaths": { "type": "array", "items": { "type": "string" }, "description": "Modified file paths." },
                    "gitDiff": { "type": "string", "description": "Unified git diff." },
                    "symbolName": { "type": "string", "description": "Modified symbol." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "check_semantic_gates",
            title: None,
            description: "Auto-refreshes edits and runs SIG gates against .ce/ ratchet baseline for net-new violations.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "gateId": { "type": "string", "description": "Gate ID." },
                    "fileFilter": { "type": "string", "description": "File substring." },
                    "includeTolerated": { "type": "boolean", "description": "Include baselined debt." },
                    "projectName": { "type": "string", "description": "Project filter." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "execute_custom_read_cypher",
            title: None,
            description: "Read-only Cypher (MATCH/RETURN) against .ce/graph.db.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Cypher query." },
                    "savedQuery": { "type": "string", "description": "Saved query in .ce/queries/." }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY_COMPACT,
        },
        ToolDefinition {
            name: "scan_workspace",
            title: None,
            description: "Only for clear rebuilds or keyIndex switch; edits auto-refresh before graph_grep/gates.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Subfolder." },
                    "clear": { "type": "boolean", "description": "Full rebuild." },
                    "keyIndex": { "type": "string", "enum": ["standard", "extended"], "description": "Key index depth." }
                }
            }),
            annotations: ToolAnnotations::WRITE_IDEMPOTENT_COMPACT,
        },
    ]
}

fn build_full_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "get_architecture_map",
            title: Some("Get Workspace Architecture Map"),
            description: "Inspect projects, languages, dependencies, databases, endpoints, and diagrams (YAML/Mermaid/C4).",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectName": { "type": "string", "description": "Project/service filter." },
                    "view": {
                        "type": "string",
                        "enum": [
                            "overview", "c1", "c2", "c3", "layers", "tiers",
                            "domain", "bounded-context", "services", "database",
                            "project-map", "class-map", "clusters", "lineage", "cqrs"
                        ],
                        "default": "overview",
                        "description": "Architecture viewpoint."
                    },
                    "format": { "type": "string", "enum": ["yaml", "mermaid", "c4"], "default": "yaml", "description": "Output format." },
                    "includeLibraries": { "type": "boolean", "default": false, "description": "Include shared libraries." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_project_dependencies",
            title: Some("Get Project and Package Dependencies"),
            description: "List directed project-to-project and package dependency edges.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectFilter": { "type": "string", "description": "Project name substring." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 50, "description": "Max edges." },
                    "type": { "type": "string", "enum": ["all", "runtime", "build"], "default": "all", "description": "Dependency scope." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_service_contracts",
            title: Some("Get Service Contracts and Flows"),
            description: "Inspect service ingress endpoints/topics, egress calls, entry points, and cross-service flows.",
            input_schema: json!({
                "type": "object",
                "required": ["serviceName"],
                "properties": {
                    "serviceName": { "type": "string", "description": "Service or project name." },
                    "direction": { "type": "string", "enum": ["all", "ingress", "egress", "entry_points", "flow"], "default": "all", "description": "Inspection mode." },
                    "entryPoint": { "type": "string", "description": "Route, topic, or handler anchor for flow mode." },
                    "maxDepth": { "type": "integer", "minimum": 1, "maximum": 10, "default": 3, "description": "Max cross-service hops." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_file_outline",
            title: Some("Get Structural File Outline"),
            description: "Extract AST symbols, line ranges, visibility, and complexity for a file or directory.",
            input_schema: json!({
                "type": "object",
                "required": ["filePath"],
                "properties": {
                    "filePath": { "type": "string", "description": "File or directory path." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "graph_grep",
            title: Some("Exhaustive Key-Only Graph Grep"),
            description: "Exhaustive key-only search across indexed files or symbols (no disk reads) with architectural layer/gate badges and completeness counts.",
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "Key terms (AND by default; supports OR and prefixes w:/r:/pub:/sub:/route:/decl:/ref:/path:)." },
                    "view": { "type": "string", "enum": ["files", "symbols"], "default": "files", "description": "Output granularity: deduplicated files or matching symbols with line numbers." },
                    "kind": { "type": "string", "enum": ["any", "decl", "ref", "data_write", "data_read", "queue", "route"], "default": "any", "description": "Key channel filter." },
                    "scope": { "type": "string", "enum": ["production", "tests", "all"], "default": "production", "description": "File scope filter." },
                    "pathPrefix": { "type": "string", "description": "Optional directory or project prefix." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 100, "description": "Max items returned." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "find_symbol",
            title: Some("Find Graph Symbols and Entities"),
            description: "Search indexed declarations and architectural entities (types, functions, endpoints, tables, topics, projects).",
            input_schema: json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": { "type": "string", "description": "Symbol, route fragment, or table name." },
                    "symbolType": {
                        "type": "string",
                        "enum": ["Class", "Interface", "Type", "Function", "Variable", "Member", "Endpoint", "Table", "Topic", "Project"],
                        "description": "Entity kind filter."
                    },
                    "matchMode": { "type": "string", "enum": ["substring", "hybrid"], "default": "substring", "description": "Search strategy." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 50, "description": "Max results." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_call_chain",
            title: Some("Trace Function Call Chain"),
            description: "Find directed call paths from startFunction to endFunction within maxDepth hops.",
            input_schema: json!({
                "type": "object",
                "required": ["startFunction", "endFunction"],
                "properties": {
                    "startFunction": { "type": "string", "description": "Originating caller function." },
                    "endFunction": { "type": "string", "description": "Destination callee function." },
                    "maxDepth": { "type": "integer", "minimum": 1, "maximum": 10, "default": 5, "description": "Max hop depth." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_callers",
            title: Some("Find Direct Inbound Callers"),
            description: "List 1-hop inbound callers, consumers, table/topic accessors, or concrete interface/DI implementations.",
            input_schema: json!({
                "type": "object",
                "required": ["target"],
                "properties": {
                    "target": { "type": "string", "description": "Target symbol, service, table, or topic." },
                    "methodName": { "type": "string", "description": "Interface/abstract method to resolve implementations." },
                    "file": { "type": "string", "description": "File path substring to disambiguate." },
                    "project": { "type": "string", "description": "Project name to disambiguate." },
                    "all": { "type": "boolean", "default": false, "description": "Merge across all matching projects." },
                    "includeTests": { "type": "boolean", "default": false, "description": "Include callers in test projects." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "analyze_code_impact",
            title: Some("Analyze Multi-Hop Blast Radius"),
            description: "Compute transitive blast radius: upstream callers, derived types, affected endpoints, and downstream projects.",
            input_schema: json!({
                "type": "object",
                "required": ["symbolName"],
                "properties": {
                    "symbolName": { "type": "string", "description": "Symbol, service, or table (supports `Project::Symbol` or `path::Symbol`)." },
                    "file": { "type": "string", "description": "File path substring to disambiguate." },
                    "project": { "type": "string", "description": "Project name to disambiguate." },
                    "all": { "type": "boolean", "default": false, "description": "Merge across all matching projects." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "inspect_data_lineage",
            title: Some("Inspect Table Data Lineage"),
            description: "Trace all readers, writers, ORM entities, and migrations touching a database table.",
            input_schema: json!({
                "type": "object",
                "required": ["tableName"],
                "properties": {
                    "tableName": { "type": "string", "description": "Database table or collection name." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_affected_tests",
            title: Some("Select Impacted Tests and Coverage"),
            description: "Find unit/integration tests impacted by file edits, gitDiff, or symbolName, or audit static coverage.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "filePath": { "type": "string", "description": "Modified file path." },
                    "filePaths": { "type": "array", "items": { "type": "string" }, "description": "Modified file paths." },
                    "gitDiff": { "type": "string", "description": "Unified git diff text." },
                    "symbolName": { "type": "string", "description": "Modified symbol name." },
                    "projectName": { "type": "string", "description": "Project filter for coverage mode." },
                    "pathPrefix": { "type": "string", "description": "Path prefix for coverage mode." },
                    "coverageStatus": { "type": "string", "enum": ["all", "covered", "uncovered"], "description": "Static coverage filter." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "description": "Max coverage entries." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "execute_custom_read_cypher",
            title: Some("Run Read-Only OpenCypher Query"),
            description: "Execute a read-only OpenCypher query against .ce/graph.db.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Read-only Cypher query (MATCH/RETURN)." },
                    "savedQuery": { "type": "string", "description": "Saved query name in .ce/queries/." },
                    "parameters": { "type": "string", "description": "YAML/JSON map for $param placeholders." },
                    "listSaved": { "type": "boolean", "default": false, "description": "List saved queries." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_taxonomy",
            title: Some("Get Graph Ontology Schema"),
            description: "Inspect node labels, edge types, counts, and sample properties in .ce/graph.db.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "description": "Node kind to inspect." },
                    "statusOnly": { "type": "boolean", "default": false, "description": "Return index status/counts only." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "fetch_code_snippets",
            title: Some("Fetch Source Code Snippets"),
            description: "Read 1-based inclusive line ranges from a YAML list of {file_path, start_line, end_line}.",
            input_schema: json!({
                "type": "object",
                "required": ["nodes"],
                "properties": {
                    "nodes": { "type": "string", "description": "YAML list of {file_path, start_line, end_line}." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "check_semantic_gates",
            title: Some("Evaluate Semantic Invariant Gates"),
            description: "Auto-refreshes modified files and runs architectural/platform SIG gates against the .ce/ ratchet baseline to catch net-new violations.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "gateId": { "type": "string", "description": "Single gate ID (e.g. 'SIG-P-B-001')." },
                    "category": { "type": "string", "enum": ["Architectural", "Platform"], "description": "Rule category." },
                    "platform": { "type": "string", "description": "Target platform." },
                    "scope": { "type": "string", "enum": ["Method", "Class", "Module", "Service", "System"], "description": "FOIM scope." },
                    "dimension": { "type": "string", "enum": ["Contract", "Rules", "Resources", "Boundaries"], "description": "FOIM dimension." },
                    "includeTolerated": { "type": "boolean", "default": false, "description": "Include baselined debt." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500, "default": 50, "description": "Max violations per gate." },
                    "fileFilter": { "type": "string", "description": "File path substring." },
                    "groupBy": { "type": "string", "enum": ["file", "symbol", "callee"], "description": "Group violations by dimension." },
                    "listOnly": { "type": "boolean", "default": false, "description": "List gate definitions without running." },
                    "anomalies": { "type": "string", "enum": ["all", "dead_code", "god_objects", "empty_catches"], "description": "Anomaly mode (requires projectName)." },
                    "projectName": { "type": "string", "description": "Project scope filter." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "scan_workspace",
            title: Some("Index Workspace Code Graph"),
            description: "Only needed for full --clear rebuilds, subfolder scans, or switching keyIndex; ce mcp auto-watches file edits and auto-refreshes before graph_grep and check_semantic_gates.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Subfolder scope." },
                    "clear": { "type": "boolean", "default": false, "description": "Full rebuild from scratch." },
                    "keyIndex": { "type": "string", "enum": ["standard", "extended"], "description": "Key index depth for graph_grep." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::WRITE_IDEMPOTENT,
        },
        ToolDefinition {
            name: "get_task_context",
            title: Some("Compile One-Shot Task Context Pack"),
            description: "Compile a compact task subgraph: focal symbols, call chains, SQL table owners, active SIG gates, and file read plan.",
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string", "description": "Task symptom, feature, route, or domain keywords." },
                    "maxAnchors": { "type": "integer", "minimum": 3, "maximum": 15, "default": 8, "description": "Max anchor symbols." },
                    "includeGates": { "type": "boolean", "default": true, "description": "Include active SIG gates for matched files." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_workspace_clusters",
            title: Some("Get Workspace Clusters or Slice"),
            description: "Partition projects into clusters/shared hubs or extract a ranked subgraph slice around seeds.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clusterName": { "type": "string", "description": "Cluster name to expand." },
                    "seeds": { "type": "array", "items": { "type": "string" }, "description": "1-5 seed names for slice mode." },
                    "resolution": { "type": "number", "minimum": 0.1, "maximum": 5.0, "default": 1.0, "description": "Cluster granularity." },
                    "hubThreshold": { "type": "number", "minimum": 0.0, "maximum": 1.0, "default": 0.15, "description": "Shared-library hub ratio." },
                    "maxUnits": { "type": "integer", "minimum": 1, "maximum": 100, "default": 10, "description": "Max slice units." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "manage_service_blueprint",
            title: Some("Manage Service Migration Blueprint"),
            description: "Run service rewrite lifecycle stages (extract, rearchitect, dump, status, next, verify) with parity checks.",
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": { "type": "string", "enum": ["extract", "rearchitect", "dump", "status", "next", "verify"], "description": "Lifecycle stage." },
                    "blueprintPath": { "type": "string", "description": "Path to blueprint.yaml." },
                    "targetLanguage": { "type": "string", "description": "Target language (e.g. rust, go, typescript)." },
                    "specPath": { "type": "string", "description": "Rearchitect spec YAML path." },
                    "specYaml": { "type": "string", "description": "Inline rearchitect spec YAML." },
                    "targetWorkspacePath": { "type": "string", "description": "Target workspace for dump/verify." },
                    "unitId": { "type": "string", "description": "Single WorkUnit ID for verify." },
                    "scan": { "type": "boolean", "default": false, "description": "Rescan target before verify." },
                    "overwrite": { "type": "boolean", "default": false, "description": "Overwrite scaffolded files on dump." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::WRITE_IDEMPOTENT,
        },
        ToolDefinition {
            name: "get_evidence",
            title: Some("Inspect Architectural Evidence"),
            description: "Inspect file:line provenance backing an edge, L4 resource node, or database.",
            input_schema: json!({
                "type": "object",
                "required": ["mode"],
                "properties": {
                    "mode": { "type": "string", "enum": ["edge", "node", "database"], "description": "Lookup mode." },
                    "sourceId": { "type": "string", "description": "Source ID/name (mode='edge')." },
                    "targetId": { "type": "string", "description": "Target ID/name (mode='edge')." },
                    "edgeKind": { "type": "string", "description": "Relationship kind filter." },
                    "nodeId": { "type": "string", "description": "Target node ID/name (mode='node'|'database')." },
                    "nodeKind": { "type": "string", "description": "Node kind filter (mode='node')." },
                    "service": { "type": "string", "description": "Service filter (mode='database')." },
                    "limit": { "type": "integer", "default": 50, "minimum": 1, "maximum": 200, "description": "Max items." },
                    "format": { "type": "string", "enum": ["text", "yaml"], "default": "text", "description": "Output format." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "run_architecture_xray",
            title: Some("Run Zero-Config Architecture X-Ray"),
            description: "Detect layer breaches, circular tangles, direct SQL leaks, calls in loops/locks, and clones.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10, "description": "Max findings per section." },
                    "emitGates": { "type": "boolean", "default": false, "description": "Write discovered SIG gates under .ce/gates/discovered/." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::WRITE_IDEMPOTENT,
        },
        ToolDefinition {
            name: "diagnose_workspace",
            title: Some("Diagnose Workspace Index Health"),
            description: "Report index counts, ScanIssue parse warnings, and unindexed file extension gaps.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "issuesOnly": { "type": "boolean", "default": false, "description": "Only return parse/enrichment warnings." },
                    "gapsOnly": { "type": "boolean", "default": false, "description": "Only return unindexed extension gaps." },
                    "workspacePath": ws_prop()
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
    ]
}
