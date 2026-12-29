//! Command-line argument definitions for `ce`.

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use std::fmt::Write as _;
use std::path::PathBuf;

/// Structural layout for root `ce --help`; grouped command sections are injected automatically
/// into `before_help` from `Command` attributes (`display_order`, `about`, `visible_alias`).
const ROOT_HELP_LAYOUT: &str = "\
{about-with-newline}
{usage-heading} {usage}

{before-help}Global Options:
{options}{after-help}";

/// Logical top-level help groups for `ce --help`.
///
/// Each visible [`Command`] variant declares both its group and intra-group order via
/// `#[command(display_order = HelpGroup::<Group>.order(<pos>))]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HelpGroup {
    Workspace = 0,
    Architecture = 1,
    Navigation = 2,
    TestingAndGates = 3,
    Servers = 4,
    Configuration = 5,
}

impl HelpGroup {
    pub const ALL: &'static [Self] = &[
        Self::Workspace,
        Self::Architecture,
        Self::Navigation,
        Self::TestingAndGates,
        Self::Servers,
        Self::Configuration,
    ];

    pub const fn heading(self) -> &'static str {
        match self {
            Self::Workspace => "Workspace & Indexing",
            Self::Architecture => "Architecture & Discovery",
            Self::Navigation => "Code Navigation & Impact",
            Self::TestingAndGates => "Testing, Gates & Queries",
            Self::Servers => "Servers & IDE Integrations",
            Self::Configuration => "Configuration & Advanced",
        }
    }

    /// Encodes `(group, position_within_group)` into a deterministic clap `display_order`.
    pub const fn order(self, pos: usize) -> usize {
        (self as usize + 1) * 100 + pos
    }

    pub const fn from_display_order(order: usize) -> Option<Self> {
        match order / 100 {
            1 => Some(Self::Workspace),
            2 => Some(Self::Architecture),
            3 => Some(Self::Navigation),
            4 => Some(Self::TestingAndGates),
            5 => Some(Self::Servers),
            6 => Some(Self::Configuration),
            _ => None,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "ce",
    version,
    about = "CodeExplorer — Graph-backed codebase intelligence CLI & MCP server",
    after_help = "Run `ce <command> --help` for detailed command usage and grouped options.",
    color = clap::ColorChoice::Never
)]
pub struct Cli {
    /// Custom workspace metadata directory name or path (defaults to `.ce`; also reads CE_DATA_DIR)
    #[arg(long = "data-dir", global = true, help_heading = "Workspace & Configuration")]
    pub data_dir: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,
}

impl Cli {
    /// Builds the root [`clap::Command`] with automatically grouped and ordered subcommand help.
    pub fn build_command() -> clap::Command {
        let cmd = <Self as CommandFactory>::command();
        let grouped = render_grouped_subcommands(&cmd);
        cmd.before_help(grouped).help_template(ROOT_HELP_LAYOUT)
    }

    /// Parses process arguments using [`Self::build_command`] so `-h`, `--help`, and `help`
    /// all render the automatically generated grouped command listing.
    pub fn parse_args() -> Self {
        let matches = Self::build_command().get_matches();
        <Self as FromArgMatches>::from_arg_matches(&matches).unwrap_or_else(|e| e.exit())
    }
}

fn render_grouped_subcommands(cmd: &clap::Command) -> String {
    let visible: Vec<&clap::Command> = cmd
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set() && sub.get_name() != "help")
        .collect();

    let col_width = visible
        .iter()
        .map(|s| s.get_name().len())
        .max()
        .unwrap_or(12)
        .max(12)
        + 2;

    let mut out = String::new();
    for &group in HelpGroup::ALL {
        let mut items: Vec<&clap::Command> = visible
            .iter()
            .copied()
            .filter(|s| HelpGroup::from_display_order(s.get_display_order()) == Some(group))
            .collect();
        if items.is_empty() {
            continue;
        }
        items.sort_by(|a, b| {
            a.get_display_order()
                .cmp(&b.get_display_order())
                .then_with(|| a.get_name().cmp(b.get_name()))
        });
        write_group_section(&mut out, group.heading(), &items, col_width);
    }

    let mut ungrouped: Vec<&clap::Command> = visible
        .iter()
        .copied()
        .filter(|s| HelpGroup::from_display_order(s.get_display_order()).is_none())
        .collect();
    if !ungrouped.is_empty() {
        ungrouped.sort_by(|a, b| {
            a.get_display_order()
                .cmp(&b.get_display_order())
                .then_with(|| a.get_name().cmp(b.get_name()))
        });
        write_group_section(&mut out, "Other Commands", &ungrouped, col_width);
    }

    // Trim trailing blank line so `ROOT_HELP_LAYOUT` separates `Global Options:` with one empty line.
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

fn write_group_section(
    out: &mut String,
    heading: &str,
    items: &[&clap::Command],
    col_width: usize,
) {
    if !out.is_empty() {
        out.push('\n');
    }
    let _ = writeln!(out, "{heading}:");
    for sub in items {
        let name = sub.get_name();
        let about = sub
            .get_about()
            .map(|s| s.to_string())
            .unwrap_or_default();
        let aliases: Vec<&str> = sub.get_visible_aliases().collect();
        let _ = write!(out, "  {name:<col_width$}{about}");
        match aliases.as_slice() {
            [] => {}
            [single] => {
                let _ = write!(out, " [alias: {single}]");
            }
            many => {
                let _ = write!(out, " [aliases: {}]", many.join(", "));
            }
        }
        out.push('\n');
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    Text,
    Yaml,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum QueryOutputFormat {
    Text,
    Yaml,
    Json,
    Csv,
    Tsv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MapOutputFormat {
    Text,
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
    /// Lean architectural & symbol graph (omits CallLiteral, Scope, CallArgument)
    Arch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum KeyIndexModeArg {
    /// Declarations + resolved graph edges (default, compact)
    Standard,
    /// Superset of standard: also indexes unresolved call targets and structured call literals
    Extended,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProgressDetailArg {
    /// Suppress intermediate progress output
    Quiet,
    /// Console-friendly phase boundaries and coarse checkpoints (default)
    Summary,
    /// Smooth real-time progress updates (~1% / 80ms) and per-pass L5 updates
    Standard,
    /// Maximum granularity (every phase, pass, and file update)
    Verbose,
}

impl From<ProgressDetailArg> for ce_indexing::ProgressDetail {
    fn from(arg: ProgressDetailArg) -> Self {
        match arg {
            ProgressDetailArg::Quiet => Self::Quiet,
            ProgressDetailArg::Summary => Self::Summary,
            ProgressDetailArg::Standard => Self::Standard,
            ProgressDetailArg::Verbose => Self::Verbose,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DiagnosticsLevelArg {
    /// Standard scan summary only (default)
    None,
    /// Per-phase timings, Layer 5 pass timings/deltas, and SQLite write breakdown
    Timings,
    /// Full profiling: timings plus Layer 5 scratch input counts and intra-pass sub-stage timings
    Profile,
}

impl From<DiagnosticsLevelArg> for ce_indexing::DiagnosticsLevel {
    fn from(arg: DiagnosticsLevelArg) -> Self {
        match arg {
            DiagnosticsLevelArg::None => Self::None,
            DiagnosticsLevelArg::Timings => Self::Timings,
            DiagnosticsLevelArg::Profile => Self::Profile,
        }
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum XrayOutputFormat {
    Text,
    Markdown,
    Yaml,
    Json,
}

#[derive(Debug, clap::Args)]
pub struct XrayArgs {
    /// Optional workspace directory path
    pub path: Option<PathBuf>,
    /// Optional project name filter to scope X-Ray analysis to a single project
    #[arg(long = "project", help_heading = "Scope")]
    pub project: Option<String>,
    /// Maximum findings per detector section
    #[arg(short = 'l', long, default_value_t = 10, help_heading = "Output Options")]
    pub limit: usize,
    /// Output format (text, markdown, yaml, json)
    #[arg(short = 'f', long, value_enum, default_value_t = XrayOutputFormat::Text, help_heading = "Output Options")]
    pub format: XrayOutputFormat,
    /// Write discovered 99%-pure layer & data-ownership laws as SIG YAML gates under .ce/gates/discovered/
    #[arg(long = "emit-gates", default_value_t = false, help_heading = "Gate Discovery")]
    pub emit_gates: bool,
    /// Path to workspace directory (auto-discovered if omitted)
    #[arg(long, short = 'd', help_heading = "Workspace & Configuration")]
    pub dir: Option<PathBuf>,
    /// Path to .ce/graph.db (auto-discovered if omitted)
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct MapArgs {
    /// Optional positional project name filter
    pub project_pos: Option<String>,
    /// Architecture viewpoint (overview, c1, c2, c3, layers, domain, bounded-context, services, database, project-map, class-map)
    #[arg(long, default_value = "overview", help_heading = "View Options")]
    pub view: String,
    /// Optional project name filter
    #[arg(long, help_heading = "View Options")]
    pub project: Option<String>,
    /// Include shared libraries alongside deployable services
    #[arg(long = "include-libs", default_value_t = false, help_heading = "View Options")]
    pub include_libs: bool,
    /// Output format (text, yaml, json, mermaid, c4)
    #[arg(short = 'f', long, value_enum, default_value_t = MapOutputFormat::Text, help_heading = "Output Options")]
    pub format: MapOutputFormat,
    /// Path to workspace directory (auto-discovered if omitted)
    #[arg(long, short = 'd', help_heading = "Workspace & Configuration")]
    pub dir: Option<PathBuf>,
    /// Path to .ce/graph.db (auto-discovered if omitted)
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct DepsArgs {
    /// Optional positional project filter
    pub project_pos: Option<String>,
    /// Optional project name substring filter
    #[arg(long, help_heading = "Filters")]
    pub project: Option<String>,
    /// Dependency type filter: all, runtime, build
    #[arg(long = "type", default_value = "all", help_heading = "Filters")]
    pub dep_type: String,
    /// Maximum number of edges to return
    #[arg(long, default_value_t = 50, help_heading = "Output Options")]
    pub limit: usize,
    /// Output format (text, yaml, json)
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text, help_heading = "Output Options")]
    pub format: OutputFormat,
    /// Path to workspace directory (auto-discovered if omitted)
    #[arg(long, short = 'd', help_heading = "Workspace & Configuration")]
    pub dir: Option<PathBuf>,
    /// Path to .ce/graph.db (auto-discovered if omitted)
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct FindArgs {
    /// Symbol name or substring to search
    pub symbol: String,
    /// Optional node kind filter (e.g. Type, Function, Endpoint, Table)
    #[arg(long, alias = "type", help_heading = "Search Filters")]
    pub kind: Option<String>,
    /// Optional project name filter
    #[arg(long, help_heading = "Search Filters")]
    pub project: Option<String>,
    /// Search mode: substring or hybrid
    #[arg(long, default_value = "substring", help_heading = "Search Filters")]
    pub mode: String,
    /// Maximum number of matches to return
    #[arg(long, default_value_t = 50, help_heading = "Output Options")]
    pub limit: usize,
    /// Output format (text, yaml, json)
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text, help_heading = "Output Options")]
    pub format: OutputFormat,
    /// Path to workspace directory (auto-discovered if omitted)
    #[arg(long, short = 'd', help_heading = "Workspace & Configuration")]
    pub dir: Option<PathBuf>,
    /// Path to .ce/graph.db (auto-discovered if omitted)
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct ExportArgs {
    /// Diagram type: architecture, lineage, er, cqrs, domain, bounded-contexts
    #[arg(long = "type", short = 't', default_value = "architecture", help_heading = "Diagram Options")]
    pub diagram_type: String,
    /// Optional project filter
    #[arg(long, help_heading = "Diagram Options")]
    pub project: Option<String>,
    /// Include shared libraries
    #[arg(long = "include-libs", default_value_t = false, help_heading = "Diagram Options")]
    pub include_libs: bool,
    /// Output format: mermaid or c4
    #[arg(long, short = 'f', default_value = "mermaid", help_heading = "Output Options")]
    pub format: String,
    /// Optional output file path (writes to stdout if omitted)
    #[arg(long, short = 'o', help_heading = "Output Options")]
    pub out: Option<PathBuf>,
    /// Path to workspace directory
    #[arg(long, short = 'd', help_heading = "Workspace & Configuration")]
    pub dir: Option<PathBuf>,
    /// Path to graph.db
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct CallersArgs {
    /// Target symbol, service, table, or topic (supports `Project::Symbol` or `path::Symbol`)
    pub target: String,
    /// Optional interface/abstract method name
    #[arg(short = 'm', long)]
    pub method: Option<String>,
    /// Optional file path substring to disambiguate identically named symbols
    #[arg(long)]
    pub file: Option<String>,
    /// Optional project name to disambiguate identically named symbols
    #[arg(short = 'p', long)]
    pub project: Option<String>,
    /// Merge callers across all matching projects when a bare symbol name is ambiguous
    #[arg(long, default_value_t = false)]
    pub all: bool,
    /// Include callers from test projects
    #[arg(long = "include-tests", default_value_t = false)]
    pub include_tests: bool,
    /// Output format (text, yaml, json)
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
    pub format: OutputFormat,
    /// Path to workspace directory
    #[arg(long, short = 'd')]
    pub dir: Option<PathBuf>,
    /// Path to graph.db
    #[arg(long, alias = "db-path")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct CoverageArgs {
    /// Filter analysis to a specific project name
    #[arg(short = 'p', long, help_heading = "Coverage Filters")]
    pub project: Option<String>,
    /// Filter analysis to files matching path prefix
    #[arg(long = "path", alias = "path-prefix", help_heading = "Coverage Filters")]
    pub path_prefix: Option<String>,
    /// Coverage status filter: all, covered, or uncovered
    #[arg(long, help_heading = "Coverage Filters")]
    pub status: Option<String>,
    /// Display only uncovered classes and methods
    #[arg(long = "uncovered-only", default_value_t = false, help_heading = "Coverage Filters")]
    pub uncovered_only: bool,
    /// Display only covered classes and methods
    #[arg(long = "covered-only", default_value_t = false, help_heading = "Coverage Filters")]
    pub covered_only: bool,
    /// Minimum acceptable method coverage percentage for CI gating
    #[arg(long, help_heading = "CI Enforcement")]
    pub threshold: Option<f64>,
    /// Maximum number of symbol coverage entries to return (1 to 500)
    #[arg(short = 'l', long, default_value_t = 100, help_heading = "Output Options")]
    pub limit: usize,
    /// Output format: text, yaml, or json
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text, help_heading = "Output Options")]
    pub format: OutputFormat,
    /// Path to workspace directory
    #[arg(long, short = 'd', help_heading = "Workspace & Configuration")]
    pub dir: Option<PathBuf>,
    /// Path to graph.db
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct DomainArgs {
    /// Action: list (default), add, remove, assign, unassign
    #[arg(default_value = "list")]
    pub action: String,
    /// Domain name (for add/remove) or service name (for assign/unassign)
    pub target: Option<String>,
    /// Target domain name when assigning a service
    #[arg(short = 'd', long, help_heading = "Assignment Options")]
    pub domain: Option<String>,
    /// Bounded context name when assigning a service
    #[arg(short = 'c', long, help_heading = "Assignment Options")]
    pub context: Option<String>,
    /// Target domain to reassign services to when removing a domain
    #[arg(long = "reassign", help_heading = "Assignment Options")]
    pub reassign_to: Option<String>,
    /// Human-readable display name for the domain
    #[arg(long = "display", help_heading = "Metadata Options")]
    pub display_name: Option<String>,
    /// Description of the domain's business capabilities
    #[arg(long = "desc", help_heading = "Metadata Options")]
    pub description: Option<String>,
    /// Emoji or icon identifier
    #[arg(long, help_heading = "Metadata Options")]
    pub icon: Option<String>,
    /// Hex color code for visualization
    #[arg(long, help_heading = "Metadata Options")]
    pub color: Option<String>,
    /// Output format (text, yaml, json)
    #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text, help_heading = "Output Options")]
    pub format: OutputFormat,
    /// Workspace root directory
    #[arg(short = 'r', long, alias = "dir", help_heading = "Workspace & Configuration")]
    pub root: Option<PathBuf>,
    /// Path to graph.db
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct IntentArgs {
    /// Distill bounded-context domains heuristically without requiring an external LLM
    #[arg(long = "domains-only", default_value_t = false)]
    pub domains_only: bool,
    /// Stop any background intent distillation process
    #[arg(long, default_value_t = false)]
    pub stop: bool,
    /// Clear cached architectural intent records
    #[arg(long, default_value_t = false)]
    pub clear: bool,
    /// Reset error counters on failed files
    #[arg(long = "reset-errors", default_value_t = false)]
    pub reset_errors: bool,
    /// Optional OpenAI-compatible LLM endpoint URL
    #[arg(long)]
    pub endpoint: Option<String>,
    /// Optional LLM model identifier
    #[arg(long)]
    pub model: Option<String>,
    /// Optional API key for LLM endpoint
    #[arg(long = "api-key")]
    pub api_key: Option<String>,
    /// Path to workspace directory
    #[arg(long, short = 'd')]
    pub dir: Option<PathBuf>,
    /// Path to graph.db
    #[arg(long, alias = "db-path")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct ServeArgs {
    /// Bind host address
    #[arg(long, default_value = "127.0.0.1", help_heading = "Server Options")]
    pub host: String,
    /// TCP port to bind (0 = ephemeral OS port)
    #[arg(long, default_value_t = 0, help_heading = "Server Options")]
    pub port: u16,
    /// Idle shutdown timeout in seconds (0 = disabled)
    #[arg(long = "idle-timeout", default_value_t = 0, help_heading = "Server Options")]
    pub idle_timeout: u64,
    /// Suppress non-handshake console output
    #[arg(long, default_value_t = false, help_heading = "Output Options")]
    pub quiet: bool,
    /// Path to workspace root (auto-discovered if omitted)
    #[arg(long, alias = "workspace", alias = "dir", help_heading = "Workspace & Configuration")]
    pub root: Option<PathBuf>,
    /// Explicit path to graph.db (optional)
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct ScanArgs {
    /// Path to scan and index (defaults to current working directory)
    pub path: Option<PathBuf>,
    /// Automatically initialize workspace (.ce) if not found
    #[arg(long, alias = "auto-init", default_value_t = false, help_heading = "Scan Behavior")]
    pub init: bool,
    /// Clear previous database before scanning
    #[arg(long, alias = "clean", default_value_t = false, help_heading = "Scan Behavior")]
    pub clear: bool,
    /// Continuously watch workspace files and incrementally re-index on changes
    #[arg(long, short = 'w', default_value_t = false, help_heading = "Scan Behavior")]
    pub watch: bool,
    /// Storage detail profile: full (SIG-grade AST) or arch (lean architecture graph)
    #[arg(long, value_enum, help_heading = "Indexing Depth")]
    pub profile: Option<ScanProfileArg>,
    /// Maximum analysis layer to execute (1-5; use 3 for Layer 1-3 parity)
    #[arg(long, help_heading = "Indexing Depth")]
    pub max_layer: Option<u8>,
    /// Key-index breadth for graph_grep: standard (default) or extended (adds unresolved calls & literals)
    #[arg(long, value_enum, help_heading = "Indexing Depth")]
    pub key_index: Option<KeyIndexModeArg>,
    /// Output format for scan summary (text prints human-readable breakdown)
    #[arg(long, value_enum, default_value_t = ScanOutputFormat::Text, help_heading = "Output & Diagnostics")]
    pub format: ScanOutputFormat,
    /// Progress notification detail level (summary by default for console; env: CE_PROGRESS)
    #[arg(
        long,
        value_enum,
        env = "CE_PROGRESS",
        default_value_t = ProgressDetailArg::Summary,
        help_heading = "Output & Diagnostics"
    )]
    pub progress: ProgressDetailArg,
    /// Post-scan diagnostic telemetry level (none, timings, profile; env: CE_DIAGNOSTICS)
    #[arg(
        long,
        value_enum,
        env = "CE_DIAGNOSTICS",
        default_value_t = DiagnosticsLevelArg::None,
        help_heading = "Output & Diagnostics"
    )]
    pub diagnostics: DiagnosticsLevelArg,
    /// Path to workspace root (alias for positional path)
    #[arg(long, alias = "dir", help_heading = "Workspace & Configuration")]
    pub workspace: Option<PathBuf>,
    /// Explicit output path for graph.db (bypasses .ce lookup when set)
    #[arg(long, short = 'o', help_heading = "Workspace & Configuration")]
    pub output: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct QueryArgs {
    /// OpenCypher query string (e.g. "MATCH (p:Project) RETURN p.name LIMIT 10")
    pub cypher: Option<String>,
    /// OpenCypher query string (alternative to positional argument)
    #[arg(short = 'q', long = "query", help_heading = "Query Source")]
    pub query_opt: Option<String>,
    /// Path to a .cypher file to execute
    #[arg(short = 'f', long = "file", help_heading = "Query Source")]
    pub file: Option<PathBuf>,
    /// Execute a saved query by name
    #[arg(short = 'n', long, help_heading = "Saved Queries")]
    pub name: Option<String>,
    /// List saved queries in .ce/queries/
    #[arg(short = 'l', long, default_value_t = false, help_heading = "Saved Queries")]
    pub list: bool,
    /// Display the Cypher source code of a saved query by name
    #[arg(long, help_heading = "Saved Queries")]
    pub show: Option<String>,
    /// Key=value parameters to pass to the Cypher query (repeatable)
    #[arg(short = 'p', long = "param", help_heading = "Query Source")]
    pub params: Vec<String>,
    /// Maximum number of rows to return
    #[arg(long, help_heading = "Output Options")]
    pub limit: Option<usize>,
    /// Output format (text, yaml, json, csv, tsv)
    #[arg(long, value_enum, default_value_t = QueryOutputFormat::Text, help_heading = "Output Options")]
    pub format: QueryOutputFormat,
    /// Path to workspace directory (auto-discovered if omitted)
    #[arg(long, short = 'd', help_heading = "Workspace & Configuration")]
    pub dir: Option<PathBuf>,
    /// Path to .ce/graph.db (auto-discovered if omitted)
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct TestArgs {
    /// Optional subcommand ('impact' or 'coverage') or modified file path
    #[arg(value_name = "MODE_OR_FILE")]
    pub subcommand: Option<String>,
    /// Modified file path(s) (repeatable or comma-separated)
    #[arg(long = "file", alias = "files", help_heading = "Change Selection")]
    pub files: Vec<String>,
    /// Inspect working git diff against HEAD
    #[arg(long, default_value_t = false, help_heading = "Change Selection")]
    pub git: bool,
    /// Base branch or commit for git diff (e.g. 'origin/main', 'HEAD~1')
    #[arg(long = "git-base", help_heading = "Change Selection")]
    pub git_base: Option<String>,
    /// Modified symbol name(s)
    #[arg(long, alias = "symbols", help_heading = "Change Selection")]
    pub symbol: Option<String>,
    /// Maximum call traversal depth
    #[arg(long = "max-depth", help_heading = "Change Selection")]
    pub max_depth: Option<usize>,
    /// Project filter for coverage mode
    #[arg(short = 'p', long, help_heading = "Coverage Filters & CI")]
    pub project: Option<String>,
    /// Path prefix filter for coverage mode
    #[arg(long = "path-prefix", alias = "path", help_heading = "Coverage Filters & CI")]
    pub path_prefix: Option<String>,
    /// Coverage filter: all, covered, uncovered
    #[arg(long = "coverage-status", alias = "status", help_heading = "Coverage Filters & CI")]
    pub coverage_status: Option<String>,
    /// Display only uncovered items (coverage mode)
    #[arg(long = "uncovered-only", default_value_t = false, help_heading = "Coverage Filters & CI")]
    pub uncovered_only: bool,
    /// Display only covered items (coverage mode)
    #[arg(long = "covered-only", default_value_t = false, help_heading = "Coverage Filters & CI")]
    pub covered_only: bool,
    /// Minimum required coverage percentage (fails with exit code 1 if below)
    #[arg(long, help_heading = "Coverage Filters & CI")]
    pub threshold: Option<f64>,
    /// Maximum entries to return
    #[arg(short = 'l', long, help_heading = "Output Options")]
    pub limit: Option<usize>,
    /// Output format ('text', 'yaml', 'json', 'list', 'commands')
    #[arg(short = 'f', long, default_value = "text", help_heading = "Output Options")]
    pub format: String,
    /// Path to workspace directory
    #[arg(long, short = 'd', help_heading = "Workspace & Configuration")]
    pub dir: Option<PathBuf>,
    /// Path to graph.db
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct GateCheckArgs {
    /// Optional single Gate ID to evaluate
    #[arg(short = 'g', long, help_heading = "Gate Filters")]
    pub gate: Option<String>,
    /// Optional category filter (Architectural | Platform)
    #[arg(short = 'c', long, help_heading = "Gate Filters")]
    pub category: Option<String>,
    /// Optional platform filter
    #[arg(short = 'p', long, help_heading = "Gate Filters")]
    pub platform: Option<String>,
    /// Optional scope filter (Method | Class | Module | Service | System)
    #[arg(short = 's', long, help_heading = "Gate Filters")]
    pub scope: Option<String>,
    /// Optional dimension filter (Boundaries | Rules | Contract | Resources)
    #[arg(long, help_heading = "Gate Filters")]
    pub dimension: Option<String>,
    /// Filter violations to a specific workspace project (by project name or directory)
    #[arg(long = "project", help_heading = "Violation Filters")]
    pub project_filter: Option<String>,
    /// Filter violations by file path substring
    #[arg(long = "file", help_heading = "Violation Filters")]
    pub file_filter: Option<String>,
    /// Filter violations by caller symbol substring
    #[arg(long = "symbol", help_heading = "Violation Filters")]
    pub symbol_filter: Option<String>,
    /// Filter violations by target/callee substring
    #[arg(long = "target", help_heading = "Violation Filters")]
    pub target_filter: Option<String>,
    /// Include baseline-tolerated technical debt violations
    #[arg(long, alias = "all", default_value_t = false, help_heading = "Violation Filters")]
    pub include_tolerated: bool,
    /// Treat any warning or tolerated debt as a failure
    #[arg(long, default_value_t = false, help_heading = "CI Enforcement")]
    pub strict: bool,
    /// Exit with non-zero code when any gate produces a warning
    #[arg(long = "fail-on-warning", default_value_t = false, help_heading = "CI Enforcement")]
    pub fail_on_warning: bool,
    /// Maximum allowed warning gates before failing
    #[arg(long = "max-warnings", help_heading = "CI Enforcement")]
    pub max_warnings: Option<usize>,
    /// Output format (default: table, matching C# ce gate check)
    #[arg(short = 'f', long, value_enum, default_value_t = GateOutputFormat::Table, help_heading = "Output Options")]
    pub format: GateOutputFormat,
    /// Maximum violations to show per gate
    #[arg(short = 'l', long, default_value_t = 50, help_heading = "Output Options")]
    pub limit: usize,
    /// Offset for pagination of violations
    #[arg(short = 'o', long, default_value_t = 0, help_heading = "Output Options")]
    pub offset: usize,
    /// Group violation counts by file, symbol, or callee
    #[arg(long = "group-by", help_heading = "Output Options")]
    pub group_by: Option<String>,
    /// Path to workspace root (auto-discovered if omitted)
    #[arg(short = 'd', long, alias = "dir", help_heading = "Workspace & Configuration")]
    pub workspace: Option<PathBuf>,
    /// Path to .ce/graph.db (auto-discovered if omitted)
    #[arg(long, alias = "db-path", help_heading = "Workspace & Configuration")]
    pub db: Option<PathBuf>,
    /// Explicit path to a `.ce/gates` directory (overrides workspace gate discovery)
    #[arg(long, help_heading = "Workspace & Configuration")]
    pub gates_dir: Option<PathBuf>,
    /// Automatically initialize workspace (.ce) and starter gates if not found
    #[arg(long, alias = "auto-init", default_value_t = false, help_heading = "Workspace & Configuration")]
    pub init: bool,
    /// Scan and index the workspace before evaluating gates
    #[arg(long, alias = "auto-scan", default_value_t = false, help_heading = "Workspace & Configuration")]
    pub scan: bool,
    /// Clear previous database before scanning (implies --scan)
    #[arg(long, alias = "clean", default_value_t = false, help_heading = "Workspace & Configuration")]
    pub clear: bool,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Initialize a workspace in the current or specified directory
    #[command(display_order = HelpGroup::Workspace.order(1))]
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
    #[command(visible_alias = "queries", display_order = HelpGroup::TestingAndGates.order(4))]
    Query(Box<QueryArgs>),

    /// Display populated node/edge kinds, counts, and sample properties
    #[command(display_order = HelpGroup::Architecture.order(5))]
    Taxonomy {
        /// Path to .ce/graph.db (auto-discovered if omitted)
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
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Display workspace architecture map (overview, c1-c3, layers, domain, db...)
    #[command(display_order = HelpGroup::Architecture.order(1))]
    Map(Box<MapArgs>),

    /// Display directed project and package dependencies
    #[command(name = "dependencies", visible_alias = "deps", display_order = HelpGroup::Architecture.order(2))]
    Deps(Box<DepsArgs>),

    /// Find code declarations and ontology entities
    #[command(name = "symbol", visible_alias = "find", display_order = HelpGroup::Navigation.order(1))]
    Find(Box<FindArgs>),

    /// Fuzzy/hybrid identifier search across the workspace graph
    #[command(display_order = HelpGroup::Navigation.order(2))]
    Search {
        /// Search query
        query: String,
        /// Path to .ce/graph.db (auto-discovered if omitted)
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
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Partition workspace into architectural clusters & shared libraries
    #[command(visible_alias = "domains", display_order = HelpGroup::Architecture.order(3))]
    Clusters {
        /// Optional cluster name to expand
        #[arg(short = 'c', long)]
        cluster: Option<String>,
        /// Inbound dependent-unit ratio threshold for shared libraries
        #[arg(long = "hub-threshold", default_value_t = 0.15)]
        hub_threshold: f64,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Extract a ranked architectural neighborhood slice around seed entities
    #[command(display_order = HelpGroup::Navigation.order(9))]
    Slice {
        /// Seed unit names, routes, or table names
        #[arg(required = true)]
        seeds: Vec<String>,
        /// Maximum number of selected units
        #[arg(long = "max-units", alias = "max-repos", default_value_t = 10)]
        max_units: usize,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Export architecture, lineage, ER, CQRS, or domain diagrams (Mermaid / C4)
    #[command(display_order = HelpGroup::Architecture.order(6))]
    Export(Box<ExportArgs>),

    /// Inspect service contracts, entry points, and cross-service flows
    #[command(display_order = HelpGroup::Architecture.order(4))]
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
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Extract structural AST outline of a file or directory
    #[command(display_order = HelpGroup::Navigation.order(3))]
    Outline {
        /// File or directory path (defaults to '.')
        #[arg(default_value = ".")]
        path: String,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Fetch exact source code line ranges by file:start-end or --nodes YAML
    #[command(display_order = HelpGroup::Navigation.order(4))]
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
    #[command(display_order = HelpGroup::Navigation.order(5))]
    Callers(Box<CallersArgs>),

    /// Trace function-to-function call chains
    #[command(display_order = HelpGroup::Navigation.order(6))]
    Trace {
        /// Starting caller function
        start: String,
        /// Destination callee function
        end: String,
        /// Maximum hop depth
        #[arg(long = "max-depth", default_value_t = 5)]
        max_depth: usize,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Analyze multi-hop refactoring blast radius for a symbol
    #[command(display_order = HelpGroup::Navigation.order(7))]
    Impact {
        /// Symbol, service, or table name (supports `Project::Symbol` or `path::Symbol`)
        symbol: String,
        /// Optional file path substring to disambiguate identically named symbols
        #[arg(long)]
        file: Option<String>,
        /// Optional project name to disambiguate identically named symbols
        #[arg(short = 'p', long)]
        project: Option<String>,
        /// Merge blast radius across all matching projects when a bare symbol name is ambiguous
        #[arg(long, default_value_t = false)]
        all: bool,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Trace database table data lineage (readers, writers, migrations)
    #[command(display_order = HelpGroup::Navigation.order(8))]
    Lineage {
        /// Database table name
        table: String,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Select affected tests for code changes or audit static test coverage
    #[command(display_order = HelpGroup::TestingAndGates.order(1))]
    Test(Box<TestArgs>),

    /// Analyze static test reachability coverage with optional CI threshold
    #[command(display_order = HelpGroup::TestingAndGates.order(2))]
    Coverage(Box<CoverageArgs>),

    /// Manage architectural domains, metadata, and service-to-domain overrides
    #[command(display_order = HelpGroup::Configuration.order(1))]
    Domain(Box<DomainArgs>),

    /// Show workspace summary and index health
    #[command(visible_alias = "info", display_order = HelpGroup::Workspace.order(3))]
    Status {
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Clear indexed workspace graph database
    #[command(display_order = HelpGroup::Workspace.order(5))]
    Clear {
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Evaluate, scaffold, and ratchet Semantic Invariant Gates (SIG)
    #[command(display_order = HelpGroup::TestingAndGates.order(3))]
    Gate {
        #[command(subcommand)]
        action: Option<Box<GateCommand>>,
    },

    /// Scan and index a workspace into local graph.db
    #[command(visible_aliases = ["index", "ingest"], display_order = HelpGroup::Workspace.order(2))]
    Scan(Box<ScanArgs>),

    /// Diagnose index health, parse issues, and unindexed extensions
    #[command(display_order = HelpGroup::Workspace.order(4))]
    Doctor {
        /// Show only ScanIssue parse/enrichment warnings
        #[arg(long, default_value_t = false)]
        issues: bool,
        /// Show only unindexed extension gaps
        #[arg(long, default_value_t = false)]
        gaps: bool,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// List, validate, or export JSON schema for custom Layer 4 YAML detectors
    #[command(display_order = HelpGroup::Configuration.order(2))]
    Detector {
        #[command(subcommand)]
        action: Option<DetectorAction>,
        /// Path to workspace directory
        #[arg(long, short = 'd', alias = "workspace", global = true)]
        dir: Option<PathBuf>,
    },

    /// Auto-configure CodeExplorer MCP server for Cursor, Claude, Antigravity, VS Code, or Windsurf
    #[command(display_order = HelpGroup::Servers.order(3))]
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
    #[command(name = "context", visible_alias = "task", display_order = HelpGroup::Navigation.order(10))]
    Context {
        /// Task symptom, feature description, or domain keywords
        query: String,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to .ce/graph.db (auto-discovered if omitted)
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
        /// Optional project name filter
        #[arg(long)]
        project: Option<String>,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Start the Model Context Protocol (MCP) JSON-RPC 2.0 stdio server
    #[command(display_order = HelpGroup::Servers.order(1))]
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
        /// Tool surface advertised in MCP tools/list: 'coding' (10 core tools, low token overhead; default) or 'full' (all 21 tools)
        #[arg(long, env = "CE_MCP_PROFILE", default_value = "coding")]
        profile: String,
        /// Disable background workspace file watching during the MCP session
        #[arg(long = "no-watch", default_value_t = false)]
        no_watch: bool,
    },

    /// Distill or manage architectural domain intents (experimental)
    #[command(display_order = HelpGroup::Configuration.order(4))]
    Intent(Box<IntentArgs>),

    /// Manage local AI intent distillation model status (experimental)
    #[command(display_order = HelpGroup::Configuration.order(5))]
    Model {
        #[command(subcommand)]
        action: Option<ModelAction>,
    },

    /// Start the HTTP REST & WebSocket server for VS Code Extension
    #[command(display_order = HelpGroup::Servers.order(2))]
    Serve(Box<ServeArgs>),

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
    #[command(display_order = HelpGroup::Configuration.order(3))]
    Blueprint {
        #[command(subcommand)]
        action: Option<Box<BlueprintCommand>>,
    },

    /// Inspect creation-time file:line evidence backing architectural edges, nodes, and databases
    #[command(display_order = HelpGroup::Architecture.order(9))]
    Evidence {
        #[command(subcommand)]
        action: Option<Box<EvidenceCommand>>,
    },

    /// Run zero-config Architecture X-Ray (layer violations, dependency cycles, DB ownership, loop I/O, duplicates)
    #[command(visible_alias = "discover", display_order = HelpGroup::Architecture.order(10))]
    Xray(Box<XrayArgs>),
}

#[derive(Debug, Subcommand)]
pub enum EvidenceCommand {
    /// Inspect symbol-level evidence backing a directed edge (`source -> target`)
    Edge {
        /// Source service, project, or type ID/name
        source: String,
        /// Target service, external service, topic, database, or table ID/name
        target: String,
        /// Optional relationship kind filter (e.g. SERVICE_CALL, USES_DB, PUBLISHES_TO)
        #[arg(short = 'k', long)]
        kind: Option<String>,
        /// Maximum evidence items to return
        #[arg(short = 'l', long, default_value_t = 50)]
        limit: usize,
        /// Output format ('text', 'json', 'yaml')
        #[arg(short = 'f', long, default_value = "text")]
        format: String,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to .ce/graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Inspect symbol-level evidence backing a semantic resource or service node
    Node {
        /// Target node ID or name
        id: String,
        /// Optional node kind filter (e.g. ExternalService, Table, Topic, Service)
        #[arg(short = 'k', long)]
        kind: Option<String>,
        /// Maximum evidence items to return
        #[arg(short = 'l', long, default_value_t = 50)]
        limit: usize,
        /// Output format ('text', 'json', 'yaml')
        #[arg(short = 'f', long, default_value = "text")]
        format: String,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to .ce/graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// Inspect code/config evidence backing database usage
    #[command(visible_alias = "database")]
    Db {
        /// Database ID or name
        database: String,
        /// Optional service or project filter
        #[arg(short = 's', long)]
        service: Option<String>,
        /// Maximum evidence items to return
        #[arg(short = 'l', long, default_value_t = 50)]
        limit: usize,
        /// Output format ('text', 'json', 'yaml')
        #[arg(short = 'f', long, default_value = "text")]
        format: String,
        /// Path to workspace directory
        #[arg(long, short = 'd')]
        dir: Option<PathBuf>,
        /// Path to .ce/graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum GateCommand {
    /// Evaluate Semantic Invariant Gates against the workspace ratchet baseline (summary view)
    Check(Box<GateCheckArgs>),

    /// Show detailed Semantic Invariant Gate violations, rule descriptions, and remediation steps
    #[command(visible_alias = "violations")]
    Details(Box<GateCheckArgs>),

    /// Scaffold starter Semantic Invariant Gate YAML definitions in .ce/gates/
    Init {
        /// Path to workspace root
        #[arg(short = 'd', long, alias = "dir")]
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
        /// Write updated baseline files to .ce/gates/baselines/
        #[arg(short = 'u', long, default_value_t = false)]
        update: bool,
        /// Optional single Gate ID to ratchet
        #[arg(short = 'g', long)]
        gate: Option<String>,
        /// Path to workspace root
        #[arg(short = 'd', long, alias = "dir")]
        workspace: Option<PathBuf>,
        /// Path to graph.db
        #[arg(long, alias = "db-path")]
        db: Option<PathBuf>,
    },

    /// List configured Semantic Invariant Gate definitions
    List {
        /// Path to workspace root
        #[arg(short = 'd', long, alias = "dir")]
        workspace: Option<PathBuf>,
        /// Optional category filter
        #[arg(short = 'c', long)]
        category: Option<String>,
        /// Optional platform filter
        #[arg(short = 'p', long)]
        platform: Option<String>,
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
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
        /// Output format (text, yaml, json)
        #[arg(short = 'f', long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Path to workspace root
        #[arg(short = 'd', long, alias = "dir")]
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
    /// Print JSON Schema for .ce/detectors/*.yaml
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
        /// Explicit path to source .ce/graph.db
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
        /// Output blueprint YAML path (defaults to <workspace>/.ce/blueprint.yaml)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        /// Output summary format (text, yaml, json)
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Stage 2: Apply declarative rearchitecture (splits, merges, renames, spine additions, layer rules, drops)
    Rearchitect {
        /// Path to input blueprint.yaml (or directory containing .ce/blueprint.yaml)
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
        /// Output summary format (text, yaml, json)
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Stage 3: Materialize target workspace manifests, SIG boundary gates, BLUEPRINT_MAP.md, and .ce/blueprint.yaml
    Dump {
        /// Path to blueprint.yaml (or directory containing .ce/blueprint.yaml)
        blueprint: Option<PathBuf>,
        /// Target workspace root directory to scaffold
        #[arg(short = 't', long)]
        target: PathBuf,
        /// Overwrite existing scaffolded manifest/stub files
        #[arg(short = 'f', long, default_value_t = false)]
        overwrite: bool,
        /// Output summary format (text, yaml, json)
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Stage 4: Show blueprint implementation progress, contract parity counts, and next unblocked WorkUnit
    Status {
        /// Path to blueprint.yaml or target workspace directory
        blueprint: Option<PathBuf>,
        /// Output format (text, yaml, json)
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Stage 4: Print detailed contract & boundary brief for the next unblocked bottom-up WorkUnit
    Next {
        /// Path to blueprint.yaml or target workspace directory
        blueprint: Option<PathBuf>,
        /// Output format (text, yaml, json)
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Stage 4: Verify target workspace graph & SIG gates against the blueprint (exits non-zero on drift)
    Verify {
        /// Path to blueprint.yaml or target workspace directory
        blueprint: Option<PathBuf>,
        /// Target workspace root directory (defaults to blueprint's workspace directory)
        #[arg(short = 't', long)]
        target: Option<PathBuf>,
        /// Explicit path to target .ce/graph.db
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
        /// Output format (text, yaml, json)
        #[arg(long, value_enum, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
