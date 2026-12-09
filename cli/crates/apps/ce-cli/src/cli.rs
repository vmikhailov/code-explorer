//! Command-line argument definitions for `ce`.

use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "ce",
    version,
    about = "CodeExplorer — Graph-backed codebase intelligence CLI & MCP server",
    color = clap::ColorChoice::Never
)]
pub struct Cli {
    /// Custom workspace metadata directory name or path (defaults to `.codeexplorer`; also reads CE_DATA_DIR)
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Yaml,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum QueryOutputFormat {
    Yaml,
    Json,
    Csv,
    Tsv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MapOutputFormat {
    Yaml,
    Json,
    Mermaid,
    C4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ScanOutputFormat {
    Text,
    Yaml,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ScanProfileArg {
    /// Full lossless graph including all AST scopes, call arguments, and literals
    Full,
    /// Compact full graph (strips test/formatting/punctuation CallLiteral noise)
    Compact,
    /// Lean architectural & symbol graph (omits CallLiteral, Scope, CallArgument)
    Arch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GateOutputFormat {
    Table,
    Yaml,
    Json,
    Markdown,
    Sarif,
    Github,
}

#[derive(Debug, clap::Args)]
pub struct QueryArgs {
    /// OpenCypher query string (e.g. "MATCH (p:Project) RETURN p.name LIMIT 10")
    pub cypher: Option<String>,
    /// OpenCypher query string (alternative to positional argument)
    #[arg(short = 'q', long = "query")]
    pub query_opt: Option<String>,
    /// Path to a .cypher file to execute
    #[arg(short = 'f', long = "file")]
    pub file: Option<PathBuf>,
    /// Path to .codeexplorer/graph.db (auto-discovered if omitted)
    #[arg(long, alias = "db-path")]
    pub db: Option<PathBuf>,
    /// Path to workspace directory (auto-discovered if omitted)
    #[arg(long, short = 'd')]
    pub dir: Option<PathBuf>,
    /// List saved queries in .codeexplorer/queries/
    #[arg(short = 'l', long, default_value_t = false)]
    pub list: bool,
    /// Execute a saved query by name
    #[arg(short = 'n', long)]
    pub name: Option<String>,
    /// Display the Cypher source code of a saved query by name
    #[arg(long)]
    pub show: Option<String>,
    /// Key=value parameters to pass to the Cypher query (repeatable)
    #[arg(short = 'p', long = "param")]
    pub params: Vec<String>,
    /// Maximum number of rows to return
    #[arg(long)]
    pub limit: Option<usize>,
    /// Output format (yaml, json, csv, tsv)
    #[arg(long, value_enum, default_value_t = QueryOutputFormat::Yaml)]
    pub format: QueryOutputFormat,
}

#[derive(Debug, clap::Args)]
pub struct TestArgs {
    /// Optional subcommand ('impact' or 'coverage') or modified file path
    #[arg(value_name = "MODE_OR_FILE")]
    pub subcommand: Option<String>,
    /// Modified file path(s) (repeatable or comma-separated)
    #[arg(long = "file", alias = "files")]
    pub files: Vec<String>,
    /// Inspect working git diff against HEAD
    #[arg(long, default_value_t = false)]
    pub git: bool,
    /// Base branch or commit for git diff (e.g. 'origin/main', 'HEAD~1')
    #[arg(long = "git-base")]
    pub git_base: Option<String>,
    /// Modified symbol name(s)
    #[arg(long, alias = "symbols")]
    pub symbol: Option<String>,
    /// Maximum call traversal depth
    #[arg(long = "max-depth")]
    pub max_depth: Option<usize>,
    /// Project filter for coverage mode
    #[arg(short = 'p', long)]
    pub project: Option<String>,
    /// Path prefix filter for coverage mode
    #[arg(long = "path-prefix", alias = "path")]
    pub path_prefix: Option<String>,
    /// Coverage filter: all, covered, uncovered
    #[arg(long = "coverage-status", alias = "status")]
    pub coverage_status: Option<String>,
    /// Display only uncovered items (coverage mode)
    #[arg(long = "uncovered-only", default_value_t = false)]
    pub uncovered_only: bool,
    /// Display only covered items (coverage mode)
    #[arg(long = "covered-only", default_value_t = false)]
    pub covered_only: bool,
    /// Minimum required coverage percentage (fails with exit code 1 if below)
    #[arg(long)]
    pub threshold: Option<f64>,
    /// Maximum entries to return
    #[arg(short = 'l', long)]
    pub limit: Option<usize>,
    /// Output format ('yaml', 'json', 'list', 'commands')
    #[arg(short = 'f', long, default_value = "yaml")]
    pub format: String,
    /// Path to workspace directory
    #[arg(long, short = 'd')]
    pub dir: Option<PathBuf>,
    /// Path to graph.db
    #[arg(long, alias = "db-path")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct GateCheckArgs {
    /// Path to workspace root (auto-discovered if omitted)
    #[arg(long, alias = "dir")]
    pub workspace: Option<PathBuf>,
    /// Path to .codeexplorer/graph.db (auto-discovered if omitted)
    #[arg(long, alias = "db-path")]
    pub db: Option<PathBuf>,
    /// Explicit path to a `.codeexplorer/gates` directory (overrides workspace gate discovery)
    #[arg(long)]
    pub gates_dir: Option<PathBuf>,
    /// Optional single Gate ID to evaluate
    #[arg(short = 'g', long)]
    pub gate: Option<String>,
    /// Optional category filter (Architectural | Platform)
    #[arg(short = 'c', long)]
    pub category: Option<String>,
    /// Optional platform filter
    #[arg(short = 'p', long)]
    pub platform: Option<String>,
    /// Optional scope filter (Method | Class | Module | Service | System)
    #[arg(short = 's', long)]
    pub scope: Option<String>,
    /// Optional dimension filter (Boundaries | Rules | Contract | Resources)
    #[arg(long)]
    pub dimension: Option<String>,
    /// Include baseline-tolerated technical debt violations
    #[arg(long, alias = "all", default_value_t = false)]
    pub include_tolerated: bool,
    /// Maximum violations to show per gate
    #[arg(short = 'l', long, default_value_t = 50)]
    pub limit: usize,
    /// Offset for pagination of violations
    #[arg(short = 'o', long, default_value_t = 0)]
    pub offset: usize,
    /// Filter violations by file path substring
    #[arg(long = "file")]
    pub file_filter: Option<String>,
    /// Filter violations by caller symbol substring
    #[arg(long = "symbol")]
    pub symbol_filter: Option<String>,
    /// Filter violations by target/callee substring
    #[arg(long = "target")]
    pub target_filter: Option<String>,
    /// Group violation counts by file, symbol, or callee
    #[arg(long = "group-by")]
    pub group_by: Option<String>,
    /// Treat any warning or tolerated debt as a failure
    #[arg(long, default_value_t = false)]
    pub strict: bool,
    /// Exit with non-zero code when any gate produces a warning
    #[arg(long = "fail-on-warning", default_value_t = false)]
    pub fail_on_warning: bool,
    /// Maximum allowed warning gates before failing
    #[arg(long = "max-warnings")]
    pub max_warnings: Option<usize>,
    /// Output format (default: table, matching C# ce gate check)
    #[arg(short = 'f', long, value_enum, default_value_t = GateOutputFormat::Table)]
    pub format: GateOutputFormat,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Initialize a .ce workspace in the current or specified directory
    Init {
        /// Workspace name (defaults to current folder name; or target directory path)
        name: Option<String>,
        /// Target directory to initialize (defaults to current working directory)
        #[arg(short = 'd', long)]
        dir: Option<PathBuf>,
        /// Reinitialize workspace and overwrite existing database if already present
        #[arg(short = 'f', long, default_value_t = false)]
        force: bool,
    },

    /// Execute a read-only or saved OpenCypher query against graph.db
    #[command(visible_alias = "queries")]
    Query(Box<QueryArgs>),

    /// Display populated node kinds, relationship kinds, counts, and sample properties
    Taxonomy {
        /// Path to .codeexplorer/graph.db (auto-discovered if omitted)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Path to workspace directory (auto-discovered if omitted)
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Optional ontology node kind name to inspect
        #[arg(long)]
        kind: Option<String>,
        /// Report workspace initialization health and counts only
        #[arg(long, default_value_t = false)]
        status: bool,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Display workspace architecture map
    Map {
        /// Optional positional project name filter
        project_pos: Option<String>,
        /// Path to .codeexplorer/graph.db (auto-discovered if omitted)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Path to workspace directory (auto-discovered if omitted)
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Architecture viewpoint
        #[arg(long, default_value = "overview")]
        view: String,
        /// Optional project name filter
        #[arg(long)]
        project: Option<String>,
        /// Include shared libraries alongside deployable services
        #[arg(long = "include-libs", default_value_t = false)]
        include_libs: bool,
        /// Output format (yaml, json, mermaid, c4)
        #[arg(long, value_enum, default_value_t = MapOutputFormat::Yaml)]
        format: MapOutputFormat,
    },

    /// Display directed project and package dependencies
    #[command(name = "dependencies", visible_alias = "deps")]
    Deps {
        /// Optional positional project filter
        project_pos: Option<String>,
        /// Path to .codeexplorer/graph.db (auto-discovered if omitted)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Path to workspace directory (auto-discovered if omitted)
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Optional project name substring filter
        #[arg(long)]
        project: Option<String>,
        /// Dependency type filter: all, runtime, build
        #[arg(long = "type", default_value = "all")]
        dep_type: String,
        /// Maximum number of edges to return
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Find code declarations and ontology entities
    #[command(name = "symbol", visible_alias = "find")]
    Find {
        /// Symbol name or substring to search
        symbol: String,
        /// Path to .codeexplorer/graph.db (auto-discovered if omitted)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Path to workspace directory (auto-discovered if omitted)
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Optional node kind filter (e.g. Type, Function, Endpoint, Table)
        #[arg(long, alias = "type")]
        kind: Option<String>,
        /// Optional project name filter
        #[arg(long)]
        project: Option<String>,
        /// Search mode: substring or hybrid
        #[arg(long, default_value = "substring")]
        mode: String,
        /// Maximum number of matches to return
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Fuzzy/hybrid identifier search across the workspace graph
    Search {
        /// Search query
        query: String,
        /// Path to .codeexplorer/graph.db (auto-discovered if omitted)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Path to workspace directory (auto-discovered if omitted)
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Optional node kind filter
        #[arg(long = "type", alias = "kind")]
        kind: Option<String>,
        /// Maximum number of matches to return
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Partition workspace into architectural clusters & shared libraries
    #[command(alias = "domains")]
    Clusters {
        /// Optional cluster name to expand
        #[arg(short = 'c', long)]
        cluster: Option<String>,
        /// Inbound dependent-unit ratio threshold for shared libraries
        #[arg(long = "hub-threshold", default_value_t = 0.15)]
        hub_threshold: f64,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Extract a Personalized PageRank neighborhood slice around seed units/routes/tables
    Slice {
        /// Seed unit names, routes, or table names
        #[arg(required = true)]
        seeds: Vec<String>,
        /// Maximum number of selected units
        #[arg(long = "max-units", alias = "max-repos", default_value_t = 10)]
        max_units: usize,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Export architecture, lineage, ER, CQRS, or domain diagrams as Mermaid or C4 DSL
    Export {
        /// Diagram type: architecture, lineage, er, cqrs, domain, bounded-contexts
        #[arg(long = "type", short = 't', default_value = "architecture")]
        diagram_type: String,
        /// Output format: mermaid or c4
        #[arg(long, short = 'f', default_value = "mermaid")]
        format: String,
        /// Optional project filter
        #[arg(long)]
        project: Option<String>,
        /// Include shared libraries
        #[arg(long = "include-libs", default_value_t = false)]
        include_libs: bool,
        /// Optional output file path (writes to stdout if omitted)
        #[arg(long, short = 'o')]
        out: Option<PathBuf>,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Inspect service contracts, entry points, and cross-service flows
    Contracts {
        /// Service or project name
        service: String,
        /// Direction: all, ingress, egress, entry_points, flow
        #[arg(long, default_value = "all")]
        direction: String,
        /// Optional route/handler anchor for flow mode
        #[arg(long = "entry-point")]
        entry_point: Option<String>,
        /// Maximum hop depth for flow mode
        #[arg(long = "max-depth", default_value_t = 3)]
        max_depth: usize,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Extract structural AST outline of a file or directory
    Outline {
        /// File or directory path (defaults to '.')
        #[arg(default_value = ".")]
        path: String,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Fetch exact source code line ranges by file:start-end or --nodes YAML
    Snippets {
        /// Range specs in file:start-end format
        ranges: Vec<String>,
        /// Raw YAML list of {file_path, start_line, end_line} objects
        #[arg(long)]
        nodes: Option<String>,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
    },

    /// Find inbound callers or resolve interface implementations
    Callers {
        /// Target symbol, service, table, or topic
        target: String,
        /// Optional interface/abstract method name
        #[arg(short = 'm', long)]
        method: Option<String>,
        /// Include callers from test projects
        #[arg(long = "include-tests", default_value_t = false)]
        include_tests: bool,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Trace function-to-function call chains
    Trace {
        /// Starting caller function
        start: String,
        /// Destination callee function
        end: String,
        /// Maximum hop depth
        #[arg(long = "max-depth", default_value_t = 5)]
        max_depth: usize,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Analyze multi-hop refactoring blast radius for a symbol
    Impact {
        /// Symbol, service, or table name
        symbol: String,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Trace database table data lineage (readers, writers, migrations)
    Lineage {
        /// Database table name
        table: String,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Select affected tests for code changes or audit static test coverage
    Test(Box<TestArgs>),

    /// Analyze static test reachability coverage: list covered and uncovered classes & methods
    Coverage {
        /// Filter analysis to a specific project name
        #[arg(short = 'p', long)]
        project: Option<String>,
        /// Filter analysis to files matching path prefix
        #[arg(long = "path", alias = "path-prefix")]
        path_prefix: Option<String>,
        /// Coverage status filter: all, covered, or uncovered
        #[arg(long)]
        status: Option<String>,
        /// Maximum number of symbol coverage entries to return (1 to 500)
        #[arg(short = 'l', long, default_value_t = 100)]
        limit: usize,
        /// Display only uncovered classes and methods
        #[arg(long = "uncovered-only", default_value_t = false)]
        uncovered_only: bool,
        /// Display only covered classes and methods
        #[arg(long = "covered-only", default_value_t = false)]
        covered_only: bool,
        /// Minimum acceptable method coverage percentage for CI gating
        #[arg(long)]
        threshold: Option<f64>,
        /// Output format: yaml or json
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Manage architectural domains, metadata, and service-to-domain overrides
    Domain {
        /// Action: list (default), add, remove, assign, unassign
        #[arg(default_value = "list")]
        action: String,
        /// Domain name (for add/remove) or service name (for assign/unassign)
        target: Option<String>,
        /// Target domain name when assigning a service
        #[arg(short = 'd', long)]
        domain: Option<String>,
        /// Bounded context name when assigning a service
        #[arg(short = 'c', long)]
        context: Option<String>,
        /// Human-readable display name for the domain
        #[arg(long = "display")]
        display_name: Option<String>,
        /// Description of the domain's business capabilities
        #[arg(long = "desc")]
        description: Option<String>,
        /// Emoji or icon identifier
        #[arg(long)]
        icon: Option<String>,
        /// Hex color code for visualization
        #[arg(long)]
        color: Option<String>,
        /// Target domain to reassign services to when removing a domain
        #[arg(long = "reassign")]
        reassign_to: Option<String>,
        /// Workspace root directory
        #[arg(short = 'r', long, alias = "dir")]
        root: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Show workspace summary and index health
    #[command(visible_alias = "info")]
    Status {
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Clear indexed workspace graph database
    Clear {
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Semantic Invariant Gates commands
    Gate {
        #[command(subcommand)]
        action: Box<GateCommand>,
    },

    /// Scan and index a workspace into a local graph.db v7 SQLite cache
    #[command(visible_alias = "index", alias = "ingest")]
    Scan {
        /// Path to scan and index (defaults to current working directory)
        path: Option<PathBuf>,
        /// Path to workspace root (alias for positional path)
        #[arg(long, alias = "dir")]
        workspace: Option<PathBuf>,
        /// Explicit output path for graph.db (bypasses .ce lookup when set)
        #[arg(long, short = 'o')]
        output: Option<PathBuf>,
        /// Automatically initialize workspace (.ce) if not found
        #[arg(long, alias = "auto-init", default_value_t = false)]
        init: bool,
        /// Clear previous database before scanning
        #[arg(long, alias = "clean", default_value_t = false)]
        clear: bool,
        /// Storage detail profile: full (SIG-grade AST) or arch (compact web/architecture graph)
        #[arg(long, value_enum, default_value_t = ScanProfileArg::Full)]
        profile: ScanProfileArg,
        /// Maximum analysis layer to execute (1-5; use 3 for Layer 1-3 parity)
        #[arg(long, default_value_t = 5)]
        max_layer: u8,
        /// Continuously watch workspace files and incrementally re-index on changes
        #[arg(long, short = 'w', default_value_t = false)]
        watch: bool,
        /// Output format for scan summary (text prints human-readable breakdown)
        #[arg(long, value_enum, default_value_t = ScanOutputFormat::Text)]
        format: ScanOutputFormat,
    },

    /// Diagnose workspace index health, parse issues, and unindexed file extensions
    Doctor {
        /// Show only ScanIssue parse/enrichment warnings
        #[arg(long, default_value_t = false)]
        issues: bool,
        /// Show only unindexed extension gaps
        #[arg(long, default_value_t = false)]
        gaps: bool,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// List, validate, or export JSON schema for custom Layer 4 YAML detectors
    Detector {
        #[command(subcommand)]
        action: DetectorAction,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
    },

    /// Auto-configure CodeExplorer MCP server for Cursor, Claude, Antigravity, VS Code, or Windsurf
    Configure {
        /// Target AI tool (antigravity, cursor, claude, vscode, windsurf)
        target: Option<String>,
        /// Configuration scope: workspace or global
        #[arg(long, default_value = "workspace")]
        scope: String,
        /// Remove CodeExplorer MCP entry
        #[arg(long, default_value_t = false)]
        remove: bool,
        /// Preview configuration JSON without writing to disk
        #[arg(long = "dry-run", default_value_t = false)]
        dry_run: bool,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
    },

    /// Compile a task-focused architectural context pack
    #[command(name = "context", visible_alias = "task")]
    Context {
        /// Task symptom, feature description, or domain keywords
        query: String,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to .codeexplorer/graph.db (auto-discovered if omitted)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Optional project name filter
        #[arg(long)]
        project: Option<String>,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Start the Model Context Protocol (MCP) JSON-RPC 2.0 stdio server
    Mcp {
        /// Path to workspace root (auto-discovered or read from WORKSPACE_ROOT if omitted)
        #[arg(long, alias = "dir")]
        workspace: Option<PathBuf>,
        /// Explicit path to graph.db (optional)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Suppress startup diagnostic banners (stdio compatibility flag for VS Code / MCP hosts)
        #[arg(short = 'q', long, default_value_t = false)]
        quiet: bool,
    },

    /// Distill or manage architectural domain intents for bounded contexts
    Intent {
        /// Distill bounded-context domains heuristically without requiring an external LLM
        #[arg(long = "domains-only", default_value_t = false)]
        domains_only: bool,
        /// Stop any background intent distillation process
        #[arg(long, default_value_t = false)]
        stop: bool,
        /// Clear cached architectural intent records
        #[arg(long, default_value_t = false)]
        clear: bool,
        /// Reset error counters on failed files
        #[arg(long = "reset-errors", default_value_t = false)]
        reset_errors: bool,
        /// Optional OpenAI-compatible LLM endpoint URL
        #[arg(long)]
        endpoint: Option<String>,
        /// Optional LLM model identifier
        #[arg(long)]
        model: Option<String>,
        /// Optional API key for LLM endpoint
        #[arg(long = "api-key")]
        api_key: Option<String>,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Manage local AI intent distillation model status
    Model {
        #[command(subcommand)]
        action: ModelAction,
    },

    /// Start the HTTP REST & WebSocket server for VS Code Extension
    Serve {
        /// Path to workspace root (auto-discovered if omitted)
        #[arg(long, alias = "workspace", alias = "dir")]
        root: Option<PathBuf>,
        /// TCP port to bind (0 = ephemeral OS port)
        #[arg(long, default_value_t = 0)]
        port: u16,
        /// Idle shutdown timeout in seconds (0 = disabled)
        #[arg(long = "idle-timeout", default_value_t = 0)]
        idle_timeout: u64,
        /// Bind host address
        #[arg(long, default_value = "127.0.0.1")]
        host: String,
        /// Suppress non-handshake console output
        #[arg(long, default_value_t = false)]
        quiet: bool,
        /// Explicit path to graph.db (optional)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Dump canonical UAST JSONL for a manifest of source files (differential parity oracle)
    #[command(name = "dump-uast", hide = true)]
    DumpUast {
        /// Root directory containing the source files
        #[arg(long)]
        root: PathBuf,
        /// Path to newline-delimited manifest of relative file paths
        #[arg(long)]
        manifest: PathBuf,
        /// Output JSONL path
        #[arg(long)]
        out: PathBuf,
    },

    /// Service Blueprint & Cross-Graph Parity workflow (Extract -> Rearchitect -> Dump -> Follow)
    Blueprint {
        #[command(subcommand)]
        action: Box<BlueprintCommand>,
    },
}

#[derive(Debug, Subcommand)]
pub enum GateCommand {
    /// Evaluate Semantic Invariant Gates against the workspace ratchet baseline
    #[command(visible_alias = "details", visible_alias = "violations")]
    Check(Box<GateCheckArgs>),

    /// Scaffold starter Semantic Invariant Gate YAML definitions in .codeexplorer/gates/
    Init {
        /// Path to workspace root
        #[arg(long, alias = "dir")]
        workspace: Option<PathBuf>,
        /// Optional platform filter (e.g. rust, dotnet, typescript)
        #[arg(short = 'p', long)]
        platform: Option<String>,
        /// Overwrite existing gate YAML files
        #[arg(short = 'f', long, default_value_t = false)]
        force: bool,
    },

    /// Update ratchet baselines to lock in resolved technical debt
    Ratchet {
        /// Write updated baseline files to .codeexplorer/gates/baselines/
        #[arg(short = 'u', long, default_value_t = false)]
        update: bool,
        /// Optional single Gate ID to ratchet
        #[arg(short = 'g', long)]
        gate: Option<String>,
        /// Path to workspace root
        #[arg(long, alias = "dir")]
        workspace: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// List configured Semantic Invariant Gate definitions
    List {
        /// Path to workspace root
        #[arg(long, alias = "dir")]
        workspace: Option<PathBuf>,
        /// Optional category filter
        #[arg(short = 'c', long)]
        category: Option<String>,
        /// Optional platform filter
        #[arg(short = 'p', long)]
        platform: Option<String>,
    },

    /// Run structural anomaly detection (dead_code, god_objects, empty_catches, all)
    Anomalies {
        /// Anomaly mode: all, dead_code, god_objects, empty_catches
        #[arg(long, default_value = "all")]
        mode: String,
        /// Target project name
        #[arg(long)]
        project: String,
        /// Maximum entries to return
        #[arg(short = 'l', long, default_value_t = 50)]
        limit: usize,
        /// Path to workspace root
        #[arg(long, alias = "dir")]
        workspace: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum DetectorAction {
    /// List discovered custom YAML detectors
    List,
    /// Validate custom YAML detector syntax and ontology kinds
    Validate,
    /// Print JSON Schema for .codeexplorer/detectors/*.yaml
    Schema,
}

#[derive(Debug, Subcommand)]
pub enum ModelAction {
    /// Check or prepare local intent model status
    Download {
        #[arg(long, short = 'f', default_value_t = false)]
        force: bool,
    },
    /// Show model status
    Status,
}

#[derive(Debug, Subcommand)]
pub enum BlueprintCommand {
    /// Stage 1: Extract service blueprint (modules, conceptual spine, contracts, topological units) from graph.db
    Extract {
        /// Source workspace directory (auto-discovered if omitted)
        #[arg(short = 'd', long)]
        dir: Option<PathBuf>,
        /// Explicit path to source .codeexplorer/graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Target implementation language (e.g. rust, csharp, go, typescript)
        #[arg(long = "target-lang")]
        target_lang: Option<String>,
        /// Maximum public symbols per topological WorkUnit
        #[arg(long = "max-symbols", default_value_t = 12)]
        max_symbols: usize,
        /// Minimum cross-reference fan-in for Conceptual Spine type detection
        #[arg(long = "spine-fan-in", default_value_t = 3)]
        spine_fan_in: usize,
        /// Output blueprint YAML path (defaults to <workspace>/.codeexplorer/blueprint.yaml)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        /// Output summary format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Stage 2: Apply declarative rearchitecture (splits, merges, renames, spine additions, layer rules, drops)
    Rearchitect {
        /// Path to input blueprint.yaml (or directory containing .codeexplorer/blueprint.yaml)
        blueprint: Option<PathBuf>,
        /// Path to declarative rearchitect YAML/JSON specification
        #[arg(short = 's', long)]
        spec: PathBuf,
        /// Optional target language override
        #[arg(long = "target-lang")]
        target_lang: Option<String>,
        /// Output blueprint YAML path (overwrites input blueprint in-place if omitted)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        /// Output summary format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Stage 3: Materialize target workspace manifests, SIG boundary gates, BLUEPRINT_MAP.md, and .codeexplorer/blueprint.yaml
    Dump {
        /// Path to blueprint.yaml (or directory containing .codeexplorer/blueprint.yaml)
        blueprint: Option<PathBuf>,
        /// Target workspace root directory to scaffold
        #[arg(short = 't', long)]
        target: PathBuf,
        /// Overwrite existing scaffolded manifest/stub files
        #[arg(short = 'f', long, default_value_t = false)]
        overwrite: bool,
        /// Output summary format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Stage 4: Show blueprint implementation progress, contract parity counts, and next unblocked WorkUnit
    Status {
        /// Path to blueprint.yaml or target workspace directory
        blueprint: Option<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Stage 4: Print detailed contract & boundary brief for the next unblocked bottom-up WorkUnit
    Next {
        /// Path to blueprint.yaml or target workspace directory
        blueprint: Option<PathBuf>,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },

    /// Stage 4: Verify target workspace graph & SIG gates against the blueprint (exits non-zero on drift)
    Verify {
        /// Path to blueprint.yaml or target workspace directory
        blueprint: Option<PathBuf>,
        /// Target workspace root directory (defaults to blueprint's workspace directory)
        #[arg(short = 't', long)]
        target: Option<PathBuf>,
        /// Explicit path to target .codeexplorer/graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Verify only a single WorkUnit ID (verifies full service blueprint when omitted)
        #[arg(short = 'u', long)]
        unit: Option<String>,
        /// Re-index target workspace before running parity verification
        #[arg(long, default_value_t = false)]
        scan: bool,
        /// Do not persist updated Verified/Drifted statuses back to blueprint.yaml
        #[arg(long = "no-save", default_value_t = false)]
        no_save: bool,
        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Yaml)]
        format: OutputFormat,
    },
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
