//! Static MCP tool schemas for CodeExplorer.

use crate::protocol::{ToolAnnotations, ToolDefinition};
use serde_json::{Value, json};
use std::sync::LazyLock;

static TOOL_DEFINITIONS: LazyLock<Vec<ToolDefinition>> = LazyLock::new(build_tool_definitions);
static TOOLS_LIST_PAYLOAD: LazyLock<Value> = LazyLock::new(|| {
    json!({
        "tools": &*TOOL_DEFINITIONS
    })
});

/// Returns the static list of MCP tool definitions.
pub fn tool_definitions() -> &'static [ToolDefinition] {
    &TOOL_DEFINITIONS
}

/// Returns the pre-built `tools/list` JSON-RPC result payload.
pub fn tools_list_result() -> &'static Value {
    &TOOLS_LIST_PAYLOAD
}

fn build_tool_definitions() -> Vec<ToolDefinition> {
    vec![
        ToolDefinition {
            name: "get_architecture_map",
            title: "Get Workspace Architecture Map and Diagrams",
            description: "Inspect workspace architecture as structured YAML inventory of projects, languages, dependencies, databases, endpoints, and external services.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectName": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional case-insensitive project or service name filter."
                    },
                    "view": {
                        "type": "string",
                        "enum": [
                            "overview",
                            "c1",
                            "c2",
                            "c3",
                            "layers",
                            "tiers",
                            "domain",
                            "bounded-context",
                            "services",
                            "database",
                            "project-map",
                            "class-map",
                            "clusters",
                            "lineage",
                            "cqrs"
                        ],
                        "default": "overview",
                        "description": "Architecture viewpoint to project (default: 'overview')."
                    },
                    "format": {
                        "type": "string",
                        "enum": ["yaml", "mermaid", "c4"],
                        "default": "yaml",
                        "description": "Output representation (default: 'yaml')."
                    },
                    "includeLibraries": {
                        "type": "boolean",
                        "default": false,
                        "description": "Whether to include shared libraries alongside deployable services."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_project_dependencies",
            title: "Get Project and Package Dependencies",
            description: "List directed project-to-project references and external package dependencies from the workspace graph.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "projectFilter": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional case-insensitive project name substring to filter dependencies."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 500,
                        "default": 50,
                        "description": "Maximum number of dependency edges to return (1 to 500, default: 50)."
                    },
                    "type": {
                        "type": "string",
                        "enum": ["all", "runtime", "build"],
                        "default": "all",
                        "description": "Dependency scope filter: 'all', 'runtime', or 'build'."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_service_contracts",
            title: "Get Service Contracts and Cross-Service Flows",
            description: "Inspect service boundaries including ingress endpoints/topics, egress external services, entry points, and multi-hop cross-service flows.",
            input_schema: json!({
                "type": "object",
                "required": ["serviceName"],
                "properties": {
                    "serviceName": {
                        "type": "string",
                        "description": "Required service or project name (case-insensitive exact or substring match)."
                    },
                    "direction": {
                        "type": "string",
                        "enum": ["all", "ingress", "egress", "entry_points", "flow"],
                        "default": "all",
                        "description": "Boundary inspection mode (default: 'all')."
                    },
                    "entryPoint": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional URL route substring, topic name, or handler method name to anchor flow traversal."
                    },
                    "maxDepth": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 10,
                        "default": 3,
                        "description": "Maximum cross-service hop depth when direction='flow' (default: 3)."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_file_outline",
            title: "Get Structural AST Outline of File or Directory",
            description: "Extract structural AST outline (types, functions, members, endpoints, line ranges, visibility, complexity) for a file or directory.",
            input_schema: json!({
                "type": "object",
                "required": ["filePath"],
                "properties": {
                    "filePath": {
                        "type": "string",
                        "description": "Required file or directory path to outline (workspace-relative, absolute, or '.')."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "find_symbol",
            title: "Find Code Symbols and Ontology Identifiers",
            description: "Search the indexed workspace graph for code declarations and architectural entities (Class, Interface, Type, Function, Member, Endpoint, Table, Topic, Project).",
            input_schema: json!({
                "type": "object",
                "required": ["name"],
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "Required symbol name, substring, route fragment, or table name."
                    },
                    "symbolType": {
                        "type": ["string", "null"],
                        "default": null,
                        "enum": ["Class", "Interface", "Type", "Function", "Variable", "Member", "Endpoint", "Table", "Topic", "Project"],
                        "description": "Optional entity kind filter."
                    },
                    "matchMode": {
                        "type": "string",
                        "enum": ["substring", "hybrid"],
                        "default": "substring",
                        "description": "Search strategy: 'substring' or 'hybrid'."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 500,
                        "default": 50,
                        "description": "Maximum number of matching symbols to return (1 to 500, default: 50)."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_call_chain",
            title: "Trace Function-to-Function Call Chain",
            description: "Find directed function-to-function call paths connecting startFunction to endFunction within maxDepth hops.",
            input_schema: json!({
                "type": "object",
                "required": ["startFunction", "endFunction"],
                "properties": {
                    "startFunction": {
                        "type": "string",
                        "description": "Required originating caller function or method name."
                    },
                    "endFunction": {
                        "type": "string",
                        "description": "Required destination callee function or method name."
                    },
                    "maxDepth": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 10,
                        "default": 5,
                        "description": "Maximum call-graph hop depth (1 to 10, default: 5)."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_callers",
            title: "Find Inbound Callers or Interface Implementations",
            description: "List all direct 1-hop inbound callers, references, service consumers, or table/topic accessors targeting a named symbol or resource.",
            input_schema: json!({
                "type": "object",
                "required": ["target"],
                "properties": {
                    "target": {
                        "type": "string",
                        "description": "Required target symbol, service, project, table, or topic name."
                    },
                    "includeTests": {
                        "type": "boolean",
                        "default": false,
                        "description": "Whether to include callers located in test projects."
                    },
                    "methodName": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional interface or abstract method name to resolve concrete implementations."
                    },
                    "file": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional file path substring to disambiguate identically named symbols."
                    },
                    "project": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional project name to disambiguate identically named symbols."
                    },
                    "all": {
                        "type": "boolean",
                        "default": false,
                        "description": "Merge callers across all matching projects when a bare symbol name is ambiguous."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "analyze_code_impact",
            title: "Analyze Multi-Hop Refactoring Blast Radius",
            description: "Compute the multi-hop transitive blast radius of modifying a symbol, aggregating upstream callers, derived types, affected endpoints, and downstream projects.",
            input_schema: json!({
                "type": "object",
                "required": ["symbolName"],
                "properties": {
                    "symbolName": {
                        "type": "string",
                        "description": "Required name of the symbol, service, or database table being modified (supports `Project::Symbol` or `path::Symbol`)."
                    },
                    "file": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional file path substring to disambiguate identically named symbols."
                    },
                    "project": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional project name to disambiguate identically named symbols."
                    },
                    "all": {
                        "type": "boolean",
                        "default": false,
                        "description": "Merge blast radius across all matching projects when a bare symbol name is ambiguous."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "inspect_data_lineage",
            title: "Inspect Database Table Data Lineage",
            description: "Trace end-to-end data lineage for a database table, identifying all readers, writers, and migrations touching tableName.",
            input_schema: json!({
                "type": "object",
                "required": ["tableName"],
                "properties": {
                    "tableName": {
                        "type": "string",
                        "description": "Required database table or collection name to trace."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_affected_tests",
            title: "Analyze Affected Tests and Static Test Coverage",
            description: "Select unit and integration tests impacted by code edits via filePath, filePaths, gitDiff, or symbolName, or audit static test coverage.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "filePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional single modified file path."
                    },
                    "filePaths": {
                        "type": ["array", "null"],
                        "items": { "type": ["string", "null"] },
                        "default": null,
                        "description": "Optional array of modified file paths."
                    },
                    "gitDiff": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional raw git unified diff text from which modified files are parsed."
                    },
                    "symbolName": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional modified function, class, or interface name."
                    },
                    "projectName": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional project name filter for static test coverage mode."
                    },
                    "pathPrefix": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional workspace-relative path prefix filter for static test coverage mode."
                    },
                    "coverageStatus": {
                        "type": ["string", "null"],
                        "enum": ["all", "covered", "uncovered"],
                        "default": null,
                        "description": "Optional static coverage filter: 'all', 'covered', or 'uncovered'."
                    },
                    "limit": {
                        "type": ["integer", "null"],
                        "minimum": 1,
                        "maximum": 500,
                        "default": null,
                        "description": "Optional maximum number of symbol coverage entries to return."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "execute_custom_read_cypher",
            title: "Execute Read-Only OpenCypher Query",
            description: "Execute an ad-hoc or saved read-only OpenCypher query against the workspace SQLite knowledge graph.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional ad-hoc read-only OpenCypher query string (MATCH/RETURN only)."
                    },
                    "savedQuery": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional identifier of a saved query in .ce/queries/ to execute."
                    },
                    "parameters": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional YAML/JSON key-value mapping of parameter values for $param placeholders."
                    },
                    "listSaved": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true, lists all saved OpenCypher queries in .ce/queries/."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_taxonomy",
            title: "Get Graph Ontology Schema and Workspace Status",
            description: "Inspect the populated node labels, relationship types, counts, and sample property keys in .ce/graph.db.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "kind": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional ontology node kind name to inspect."
                    },
                    "statusOnly": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true, reports workspace initialization health and counts."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "fetch_code_snippets",
            title: "Fetch Exact Source Code Snippets",
            description: "Read exact 1-based inclusive line ranges from workspace files specified as a YAML list of {file_path, start_line, end_line} objects.",
            input_schema: json!({
                "type": "object",
                "required": ["nodes"],
                "properties": {
                    "nodes": {
                        "type": "string",
                        "description": "Required YAML list of snippet request objects with file_path, start_line, and end_line."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "check_semantic_gates",
            title: "Evaluate Semantic Invariant Gates",
            description: "Evaluate Semantic Invariant Gates (architectural and platform rules) against the ratchet baseline in .ce/.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "gateId": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional single Gate ID to evaluate (e.g. 'SIG-P-B-001')."
                    },
                    "category": {
                        "type": ["string", "null"],
                        "default": null,
                        "enum": ["Architectural", "Platform"],
                        "description": "Optional rule category filter."
                    },
                    "platform": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional target platform filter."
                    },
                    "scope": {
                        "type": ["string", "null"],
                        "default": null,
                        "enum": ["Method", "Class", "Module", "Service", "System"],
                        "description": "Optional FOIM scope filter."
                    },
                    "dimension": {
                        "type": ["string", "null"],
                        "default": null,
                        "enum": ["Contract", "Rules", "Resources", "Boundaries"],
                        "description": "Optional FOIM dimension filter."
                    },
                    "includeTolerated": {
                        "type": "boolean",
                        "default": false,
                        "description": "Whether to include baseline-tolerated technical debt violations."
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 500,
                        "default": 50,
                        "description": "Maximum number of violation entries per gate (default: 50)."
                    },
                    "fileFilter": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional case-insensitive file path substring filter."
                    },
                    "groupBy": {
                        "type": ["string", "null"],
                        "default": null,
                        "enum": ["file", "symbol", "callee"],
                        "description": "Optional aggregation dimension for grouping violations."
                    },
                    "listOnly": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true, lists configured gate definitions without executing queries."
                    },
                    "anomalies": {
                        "type": ["string", "null"],
                        "default": null,
                        "enum": ["all", "dead_code", "god_objects", "empty_catches"],
                        "description": "Optional structural anomaly detection mode (requires projectName)."
                    },
                    "projectName": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional project name to scope gate evaluation (or required when anomalies is specified)."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "scan_workspace",
            title: "Initialize and Index Workspace into Code Graph",
            description: "Scan workspace source files, project manifests, AST symbols, call graphs, database schemas, and service contracts into a local .ce/graph.db SQLite cache.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional workspace-relative subfolder path to scope the scan."
                    },
                    "clear": {
                        "type": "boolean",
                        "default": false,
                        "description": "Whether to rebuild the graph database from scratch."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "get_task_context",
            title: "Compile One-Shot Task Subgraph Context Pack",
            description: "Compile a compact architectural context pack for a coding, bugfix, or refactoring task by matching task keywords against graph symbols, files, architecture clusters, call neighborhoods, and data entities.",
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Required task symptom, feature description, route, or domain keywords."
                    },
                    "maxAnchors": {
                        "type": "integer",
                        "minimum": 3,
                        "maximum": 15,
                        "default": 8,
                        "description": "Maximum number of diversified anchor symbols to include (default: 8)."
                    },
                    "includeGates": {
                        "type": "boolean",
                        "default": true,
                        "description": "When true, includes active Semantic Invariant Gates for the matched subgraph files."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "get_workspace_clusters",
            title: "Partition Workspace into Architectural Clusters or Subgraph Slice",
            description: "Partition workspace projects into architectural clusters and shared-library hubs, or extract a ranked subgraph slice around seed entities.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "clusterName": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional cluster name to expand in detail (or 'shared-libraries')."
                    },
                    "seeds": {
                        "type": ["array", "null"],
                        "items": { "type": ["string", "null"] },
                        "default": null,
                        "description": "Optional list of 1-5 seed names to extract a ranked subgraph slice."
                    },
                    "resolution": {
                        "type": "number",
                        "minimum": 0.1,
                        "maximum": 5.0,
                        "default": 1.0,
                        "description": "Cluster granularity resolution parameter (default: 1.0)."
                    },
                    "hubThreshold": {
                        "type": "number",
                        "minimum": 0.0,
                        "maximum": 1.0,
                        "default": 0.15,
                        "description": "Inbound dependent-unit ratio threshold for shared libraries (default: 0.15)."
                    },
                    "maxUnits": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "default": 10,
                        "description": "Maximum number of ranked units to return in seed slice mode (default: 10)."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "manage_service_blueprint",
            title: "Extract, Rearchitect, Dump, and Verify Service Blueprint",
            description: "Drive 100%-fidelity service rewrites and migrations across 4 stages ('extract', 'rearchitect', 'dump', 'status', 'next', 'verify') enforcing conceptual spine liveness, external/public contracts, parameter parity, anti-stub complexity, and SIG layer boundaries.",
            input_schema: json!({
                "type": "object",
                "required": ["action"],
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["extract", "rearchitect", "dump", "status", "next", "verify"],
                        "description": "Blueprint lifecycle stage to execute."
                    },
                    "blueprintPath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional path to blueprint.yaml (defaults to <workspacePath>/.ce/blueprint.yaml)."
                    },
                    "targetLanguage": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional target language (e.g. 'rust', 'csharp', 'go', 'typescript') for 'extract' or 'rearchitect'."
                    },
                    "specPath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Path to declarative rearchitect YAML file when action='rearchitect'."
                    },
                    "specYaml": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Inline YAML specification for action='rearchitect' (alternative to specPath)."
                    },
                    "targetWorkspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Target workspace directory for action='dump' or action='verify'."
                    },
                    "unitId": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional single WorkUnit ID to verify when action='verify'."
                    },
                    "scan": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true on action='verify', re-indexes targetWorkspacePath before checking parity."
                    },
                    "overwrite": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true on action='dump', overwrites existing scaffolded manifests and stub files."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "get_evidence",
            title: "Inspect Creation-Time Architectural Evidence",
            description: "Inspect exact file:line symbol-level provenance backing an architectural edge (`mode='edge'`), semantic resource or service node (`mode='node'`), or database (`mode='database'`). Answers why a service calls an external service, endpoint, topic, or database with confidence='recorded'|'inferred'.",
            input_schema: json!({
                "type": "object",
                "required": ["mode"],
                "properties": {
                    "mode": {
                        "type": "string",
                        "enum": ["edge", "node", "database"],
                        "description": "Evidence lookup mode: 'edge' (source -> target provenance), 'node' (L4 resource or service provenance), or 'database' (database usage provenance)."
                    },
                    "sourceId": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Source service/project/type ID or name (required when mode='edge')."
                    },
                    "targetId": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Target service/external-service/topic/database/table ID or name (required when mode='edge')."
                    },
                    "edgeKind": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional relationship kind filter (e.g. 'SERVICE_CALL', 'USES_DB', 'PUBLISHES_TO', 'SUBSCRIBES_TO', 'DEPENDS_ON')."
                    },
                    "nodeId": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Target node ID or name (required when mode='node' or mode='database')."
                    },
                    "nodeKind": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional node kind filter when mode='node' (e.g. 'ExternalService', 'Table', 'Topic', 'Service')."
                    },
                    "service": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional service/project filter when mode='database'."
                    },
                    "limit": {
                        "type": "integer",
                        "default": 50,
                        "minimum": 1,
                        "maximum": 200,
                        "description": "Maximum evidence items to return."
                    },
                    "format": {
                        "type": "string",
                        "enum": ["text", "yaml"],
                        "default": "text",
                        "description": "Output format: compact 'text' (default, token-efficient) or structured 'yaml'."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
        ToolDefinition {
            name: "run_architecture_xray",
            title: "Run Zero-Config Architecture X-Ray",
            description: "Analyze the workspace graph for layer boundary breaches, circular import tangles with surgical cut edges, direct SQL table access / missing paired writes, DB/network calls inside loops or locks, misplaced files, and structural code clones with missing peer calls. Returns compact YAML.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 50,
                        "default": 10,
                        "description": "Maximum findings per detector section (default: 10)."
                    },
                    "emitGates": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true, writes discovered architectural boundary & table-ownership laws as SIG YAML gates under .ce/gates/discovered/."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations {
                read_only_hint: false,
                destructive_hint: false,
                idempotent_hint: true,
                open_world_hint: false,
            },
        },
        ToolDefinition {
            name: "diagnose_workspace",
            title: "Diagnose Workspace Index Health and Parse Gaps",
            description: "Inspect index health, total graph node/edge counts, ScanIssue parse or enrichment warnings, and unindexed source file extensions on disk. Returns compact YAML.",
            input_schema: json!({
                "type": "object",
                "properties": {
                    "issuesOnly": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true, returns only ScanIssue parse/enrichment warnings."
                    },
                    "gapsOnly": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true, returns only unindexed file extension gaps."
                    },
                    "workspacePath": {
                        "type": ["string", "null"],
                        "default": null,
                        "description": "Optional absolute path to the target workspace root directory."
                    }
                }
            }),
            annotations: ToolAnnotations::READ_ONLY,
        },
    ]
}
