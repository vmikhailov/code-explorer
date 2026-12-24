use std::sync::LazyLock;

use ce_uast::{NodeId, TextSpan, UastArena};
use rustc_hash::FxHashSet;

use crate::error::ParseResult;
use crate::registry::ParserRegistry;

/// Maximum recursion depth for composite/embedded parsers (e.g. Razor `@code`, SFC `<script>`,
/// Markdown fenced blocks) invoking sibling parsers through [`ParseContext::registry`].
pub const MAX_EMBED_DEPTH: u8 = 4;

/// Strongly-typed parser identifier exported as `pub const ID: ParserId` by every [`FileParser`]
/// and [`ProjectParser`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParserId(pub &'static str);

impl ParserId {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl std::fmt::Display for ParserId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// Zero-copy, I/O-free context passed into [`FileParser::parse_to_uast`] and
/// [`ProjectParser::parse_manifest_to_uast`].
#[derive(Clone, Copy)]
pub struct ParseContext<'a> {
    /// Forward-slash normalized relative path within the workspace (e.g. `"src/Program.cs"`).
    pub file_path: &'a str,
    /// Full UTF-8 source text of the file or manifest.
    pub source: &'a str,
    /// Optional owning project name (Layer 2).
    pub project_name: Option<&'a str>,
    /// True when the owning project was classified as a test suite by Layer 2.
    pub is_test_project: bool,
    /// Current nesting depth for composite/embedded parsing (guarded by [`MAX_EMBED_DEPTH`]).
    pub embed_depth: u8,
    /// Optional read-only registry handle for lazy cross-platform embedded parsing.
    pub registry: Option<&'a ParserRegistry>,
}

impl<'a> ParseContext<'a> {
    #[inline]
    pub const fn new(file_path: &'a str, source: &'a str) -> Self {
        Self {
            file_path,
            source,
            project_name: None,
            is_test_project: false,
            embed_depth: 0,
            registry: None,
        }
    }

    #[inline]
    pub const fn with_project_name(mut self, project_name: &'a str) -> Self {
        self.project_name = Some(project_name);
        self
    }

    #[inline]
    pub const fn with_test_project(mut self, is_test_project: bool) -> Self {
        self.is_test_project = is_test_project;
        self
    }

    #[inline]
    pub const fn with_registry(mut self, registry: &'a ParserRegistry) -> Self {
        self.registry = Some(registry);
        self
    }

    /// Creates a child context for parsing an embedded block (incrementing `embed_depth`).
    /// Returns `None` if `MAX_EMBED_DEPTH` would be exceeded.
    #[inline]
    pub const fn child_embedded(&self, source: &'a str) -> Option<Self> {
        if self.embed_depth >= MAX_EMBED_DEPTH {
            return None;
        }
        Some(Self {
            file_path: self.file_path,
            source,
            project_name: self.project_name,
            is_test_project: self.is_test_project,
            embed_depth: self.embed_depth + 1,
            registry: self.registry,
        })
    }

    /// Extracts the file basename from `self.file_path`.
    #[inline]
    pub fn file_name(&self) -> &'a str {
        self.file_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(self.file_path)
    }

    /// Extracts the file stem (filename without final extension).
    #[inline]
    pub fn file_stem(&self) -> &'a str {
        let fname = self.file_name();
        fname.rsplit_once('.').map(|(s, _)| s).unwrap_or(fname)
    }
}

/// Declarative per-file extraction capabilities bitmask telling Layer 3 which AST nodes
/// and L5 scratch signals to collect (or skip) for a file parsed by a [`FileParser`].
///
/// When [`ExtractionPolicy::is_empty`] is `true`, Layer 3 short-circuits completely
/// (skipping file read and parsing while keeping the Layer 1 `File` node intact).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ExtractionPolicy(u16);

impl ExtractionPolicy {
    /// Extract nothing on Layer 3 (short-circuit read & parse; keep Layer 1 `File` node only).
    pub const NONE: Self = Self(0);
    /// Core symbols (`Type`, `Function`, `Member`) and cross-reference edges (`CALLS`, `USES_TYPE`, `DEPENDS_ON`).
    pub const SYMBOLS: Self = Self(1 << 0);
    /// Inter-procedural call argument slices (`scratch.call_slices`).
    pub const CALL_SLICES: Self = Self(1 << 1);
    /// `CallLiteral` nodes & `PASSES_LITERAL` edges.
    pub const CALL_LITERALS: Self = Self(1 << 2);
    /// `CallArgument` nodes & `PASSES_ARGUMENT` edges.
    pub const CALL_ARGUMENTS: Self = Self(1 << 3);
    /// `Scope` nodes & `CONTAINS` edges.
    pub const SCOPES: Self = Self(1 << 4);
    /// `Parameter` nodes & `HAS_PARAMETER` edges.
    pub const PARAMETERS: Self = Self(1 << 5);
    /// Local & exported constant table entries (`scratch.const_tables`).
    pub const CONST_TABLES: Self = Self(1 << 6);
    /// Configuration key-value entries (`scratch.config_kv`).
    pub const CONFIG_KV: Self = Self(1 << 7);
    /// Local variable/parameter type bindings for receiver call resolution (`scratch.var_bindings`).
    pub const VAR_BINDINGS: Self = Self(1 << 8);

    /// Default policy for production source code parsers.
    pub const CODE_DEFAULT: Self = Self(
        Self::SYMBOLS.0
            | Self::CALL_SLICES.0
            | Self::CALL_LITERALS.0
            | Self::CALL_ARGUMENTS.0
            | Self::SCOPES.0
            | Self::PARAMETERS.0
            | Self::CONST_TABLES.0
            | Self::VAR_BINDINGS.0,
    );

    /// Lean policy for any test context (test project, test file, or `@Test`/`#[test]` function):
    /// keeps symbols, call edges, and receiver variable bindings needed for `get_affected_tests`
    /// and coverage, while skipping fine-grained arguments, literals, scopes, parameters, and constants.
    pub const TEST_MINIMAL: Self = Self(Self::SYMBOLS.0 | Self::VAR_BINDINGS.0);

    /// Configuration-only policy (emits `config_kv` without code AST constructs).
    pub const CONFIG_KV_ONLY: Self = Self(Self::CONFIG_KV.0);

    /// Declarative infrastructure / CI parsers (`Terraform`, `Kubernetes`, `Docker`, `CiPipeline`,
    /// `Ansible`, `CloudFormation`, `Bicep`): keeps structural symbols and semantic annotations
    /// without emitting spurious code `CallLiteral`, `CallArgument`, `call_slices`, or `config_kv`.
    pub const INFRA_DECLARATIVE: Self = Self(Self::SYMBOLS.0);

    /// API / schema contract parsers (`OpenAPI`, `Proto`, `GraphQL`, `Thrift`, `Prisma`).
    pub const CONTRACT_SPEC: Self = Self(Self::SYMBOLS.0);

    /// Documentation parsers (`Markdown`).
    pub const DOCS_ONLY: Self = Self(Self::SYMBOLS.0);

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub const fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    #[inline]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    #[inline]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Downgrades this policy when entering an inline test scope (`@Test`, `#[test]`, `#[cfg(test)]`).
    #[inline]
    pub const fn for_test_scope(self) -> Self {
        self.intersection(Self::TEST_MINIMAL)
    }
}

/// Lightweight file classification context passed to [`FileParser::extraction_policy`]
/// before reading or parsing a file on Layer 3.
#[derive(Debug, Clone, Copy)]
pub struct ExtractionContext<'a> {
    /// Forward-slash normalized relative path within the workspace.
    pub rel_path: &'a str,
    /// Lowercase or original file basename (e.g. `"application.yml"`).
    pub file_name: &'a str,
    /// True when the owning project was classified as a test suite by Layer 2.
    pub is_test_project: bool,
    /// True when [`FileParser::is_test_file`] classified this file as a test file.
    pub is_test_file: bool,
    /// True when any [`ProjectParser::is_config_file`] claimed this filename.
    pub is_project_config: bool,
}

impl<'a> ExtractionContext<'a> {
    /// Returns `true` when this file lives in any test context (test project or test file).
    #[inline]
    pub const fn is_test(&self) -> bool {
        self.is_test_project || self.is_test_file
    }
}

/// Pure, stateless single-file parser: `1 file (&str) -> ParseResult<(UastArena, NodeId)>`.
///
/// Must perform zero disk I/O (`std::fs`) and drop all raw frontend ASTs before returning.
pub trait FileParser: Send + Sync {
    /// Strongly-typed canonical identifier (e.g. `ParserId("csharp")`).
    fn id(&self) -> ParserId;

    /// Supported lowercase file extensions without leading dot (e.g. `&["cs"]`).
    fn extensions(&self) -> &'static [&'static str];

    /// Optional exact filenames matched case-insensitively (e.g. `&["Dockerfile", "Makefile"]`).
    fn filenames(&self) -> &'static [&'static str] {
        &[]
    }

    /// Optional custom relative-path matcher for files not disambiguated by extension alone.
    fn matches_path(&self, _rel_path: &str) -> bool {
        false
    }

    /// Declarative hint indicating whether [`FileParser::matches_path`] is overridden.
    ///
    /// - `Some(true)`: custom path-pattern matcher (`matches_path` evaluated during dispatch),
    /// - `None` / `Some(false)`: pure filename/extension parser (uses O(1) maps only).
    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        None
    }

    /// Optional lowercase extension hints (without leading dot) restricting when
    /// [`FileParser::matches_path`] needs to be evaluated. Empty by default.
    #[inline]
    fn path_matcher_extensions(&self) -> &'static [&'static str] {
        &[]
    }

    /// Optional content matcher for files whose extension is generic (e.g. `.yaml` Kubernetes
    /// manifests living outside conventional `k8s/` directories).
    fn matches_content(&self, _rel_path: &str, _source: &str) -> bool {
        false
    }

    /// Returns `true` when `rel_path` is a test file according to this language's conventions.
    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    /// Returns `true` when `rel_path` is a generated/minified/stub artifact that should be skipped.
    ///
    /// Defaults to [`is_default_skipped_file`] (universal stub/mock/scratch patterns).
    fn should_skip_file(&self, rel_path: &str) -> bool {
        is_default_skipped_file(rel_path)
    }

    /// Returns `true` when loaded file contents indicate a generated/minified bundle that should
    /// not be parsed into syntax symbols (e.g. minified webpack/UMD JS bundles without `.min.`).
    fn should_skip_content(&self, _source: &str) -> bool {
        false
    }

    /// Runtime language family identifier (`0` = unknown/infra; `1` = JS/TS, `2` = Python,
    /// `3` = Go, `4` = .NET, `5` = JVM, `6` = Rust, `7` = PHP, ...).
    fn runtime_family(&self) -> u8 {
        0
    }

    /// Returns `true` when this parser emits UAST structures consumed by live Layer 4 UAST hooks
    /// (so Layer 3->4 incremental/cache paths preserve or re-parse `(UastArena, NodeId)`).
    fn supports_live_uast_hooks(&self) -> bool {
        false
    }

    /// Returns `true` when this parser represents an executable/callable code language rather than
    /// a declarative/data/infra/script format (replaces hardcoded `NON_CALLABLE_LANGUAGES` in HTTP).
    fn is_callable_language(&self) -> bool {
        self.runtime_family() != 0
    }

    /// Returns `true` when non-test source files in the same directory implicitly share a single
    /// package/module scope without explicit intra-directory imports (e.g. Go packages).
    fn shares_directory_package_scope(&self) -> bool {
        false
    }

    /// Declarative extraction policy instructing Layer 3 which AST nodes and L5 scratch signals
    /// to collect for this file (or [`ExtractionPolicy::NONE`] to short-circuit parsing entirely).
    ///
    /// Code parsers inherit the default (`CODE_DEFAULT` in production, `TEST_MINIMAL` in test
    /// contexts). Non-code parsers (generic YAML/JSON/TOML, infra, OpenAPI, CI, Markdown)
    /// override this to opt out of irrelevant constructs without hardcoded extractor checks.
    fn extraction_policy(&self, ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        if ctx.is_test() {
            ExtractionPolicy::TEST_MINIMAL
        } else {
            ExtractionPolicy::CODE_DEFAULT
        }
    }

    /// The sole parsing method: lowers `ctx.source` into a canonical `(UastArena, NodeId)`.
    /// Syntax errors MUST produce a best-effort partial `UastArena`; return `Err` only on fatal failures.
    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)>;
}

/// Pure, stateless project/workspace manifest parser + declarative collection of preferred
/// [`FileParser`] IDs.
///
/// Must perform zero disk I/O (`std::fs`) and never walk directories.
pub trait ProjectParser: Send + Sync {
    /// Strongly-typed manifest parser identifier (e.g. `ParserId("dotnet.csproj")`).
    fn id(&self) -> ParserId;

    /// Ecosystem label (e.g. `"dotnet"`, `"js"`, `"rust"`, `"jvm"`).
    fn ecosystem(&self) -> &'static str;

    /// Glob/filename patterns identifying manifests handled by this parser
    /// (e.g. `&["*.csproj", "*.fsproj", "*.vbproj", "Directory.Build.props", "Directory.Packages.props"]`).
    fn manifest_patterns(&self) -> &'static [&'static str];

    /// Returns `true` for aggregator / workspace manifests (e.g. `.sln`, `.slnx`, `go.work`,
    /// `pnpm-workspace.yaml`) that link projects without directly owning child project files.
    fn is_aggregator_manifest(&self, _file_name: &str) -> bool {
        false
    }

    /// Returns `true` for platform config files owned by projects of this ecosystem
    /// (e.g. `appsettings.json`, `web.config`, `wrangler.toml`).
    fn is_config_file(&self, _file_name: &str) -> bool {
        false
    }

    /// Optional declarative filename / glob patterns (`exact`, `*.ext`, `prefix*.ext`) for
    /// [`ProjectParser::is_config_file`], indexed in O(1) by [`ParserRegistry`]. Empty by default.
    #[inline]
    fn config_patterns(&self) -> &'static [&'static str] {
        &[]
    }

    /// Returns `true` when a manifest file matched by `manifest_patterns()` also contains
    /// source code that should be parsed by Layer 3/4 file parsers (e.g. `*.tf`, `Application.cfc`,
    /// `Makefile.PL`).
    fn manifest_is_also_source(&self, _file_name: &str) -> bool {
        false
    }

    /// Build output / vendor directories to skip under projects of this ecosystem.
    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[]
    }

    /// Declarative collection of file parsers preferred for files owned by projects of this kind.
    fn preferred_parsers(&self) -> &'static [ParserId];

    /// Parses a single manifest file into canonical project/workspace UAST nodes (zero `std::fs`).
    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)>;
}

/// Entry point implemented once per platform crate (`parsers/<platform>/src/lib.rs`).
pub trait PlatformPlugin {
    fn name(&self) -> &'static str;
    fn register(&self, registry: &mut ParserRegistry);
}

/// Universal rule for skipping synthetic stubs, mocks, and scratch/debug files
/// (mirrors `ce1` `IFileParser.DefaultShouldSkipFileName`).
pub fn is_default_skipped_file(rel_path: &str) -> bool {
    let fname = rel_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(rel_path)
        .to_ascii_lowercase();
    if fname.contains("mock") {
        return true;
    }
    fname.starts_with("scratch")
        || fname.contains(".scratch.")
        || fname.contains("_scratch.")
        || fname.starts_with("temp_")
        || fname.starts_with("tmp_")
        || fname.starts_with("debug_")
        || fname.contains("playground")
        || fname.contains("scratchpad")
}

/// Returns `true` when `rel_path` lies inside a project-generator scaffold directory
/// (Cookiecutter `{{cookiecutter.*}}` or Maven `archetype-resources`), whose `.java`/`.cs`/`.js`
/// files are unexpanded generator templates rather than compilable source code.
pub fn is_scaffold_template_path(rel_path: &str) -> bool {
    rel_path.split(['/', '\\']).any(|seg| {
        (seg.contains("{{") && seg.contains("}}"))
            || seg.eq_ignore_ascii_case("archetype-resources")
    })
}

/// Returns `true` when `source` is a 1-line Windows Git symlink stub (`core.symlinks = false`),
/// e.g. `../../../aws-sdk/src/core/auth.ts`.
pub fn is_git_symlink_stub(source: &str) -> bool {
    let trimmed = source.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 260
        && !trimmed.contains('\n')
        && !trimmed.contains('\r')
        && !trimmed.chars().any(char::is_whitespace)
        && (trimmed.starts_with("../") || trimmed.starts_with("./"))
        && !trimmed.contains([';', '{', '}', '(', ')', '='])
}

/// Returns `true` when a source file intended for a general-purpose code parser (`.cs`, `.java`,
/// `.kt`, `.js`, `.ts`) contains unexpanded Velocity/Jinja/Liquid/Cookiecutter template directives
/// (e.g. leading `#set(...)` or standalone `{% ... %}` lines).
pub fn is_unexpanded_template_source(source: &str) -> bool {
    let mut non_empty_checked = 0usize;
    for line in source.lines().take(120) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if non_empty_checked == 0 && trimmed.starts_with("#set(") {
            return true;
        }
        if trimmed.starts_with("{%") && trimmed.ends_with("%}") {
            return true;
        }
        if trimmed.contains("{{") && trimmed.contains("cookiecutter.") {
            return true;
        }
        if trimmed.starts_with("package {{")
            || (trimmed.starts_with("{{#") && trimmed.ends_with("}}"))
            || (trimmed.contains("%%") && has_double_percent_placeholder(trimmed))
        {
            return true;
        }
        non_empty_checked += 1;
        if non_empty_checked >= 80 {
            break;
        }
    }
    false
}

/// Detects `%%PLACEHOLDER%%` template tokens (e.g. Swagger/http4k `%%URL%%` placeholders).
fn has_double_percent_placeholder(line: &str) -> bool {
    let mut rest = line;
    while let Some(open) = rest.find("%%") {
        let after = &rest[open + 2..];
        let Some(close) = after.find("%%") else {
            return false;
        };
        let inner = &after[..close];
        if !inner.is_empty()
            && inner.len() <= 48
            && inner
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            && inner.bytes().any(|b| b.is_ascii_alphabetic())
        {
            return true;
        }
        rest = &after[close + 2..];
    }
    false
}

struct GenericTestDirRules {
    exact: FxHashSet<&'static str>,
    suffixes: Vec<&'static str>,
}

static GENERIC_TEST_DIR_RULES: LazyLock<GenericTestDirRules> = LazyLock::new(|| {
    let mut exact = FxHashSet::default();
    let mut suffixes = Vec::new();
    for line in include_str!("generic_test_dirs.txt").lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(suf) = line.strip_prefix("suffix:") {
            let suf = suf.trim();
            if !suf.is_empty() {
                suffixes.push(suf);
            }
        } else {
            exact.insert(line);
        }
    }
    GenericTestDirRules { exact, suffixes }
});

/// Generic test-directory check shared across language parsers.
pub fn is_generic_test_dir(rel_path: &str) -> bool {
    let rules = &*GENERIC_TEST_DIR_RULES;
    for seg in rel_path.split(['/', '\\']) {
        let low = seg.to_ascii_lowercase();
        if rules.exact.contains(low.as_str())
            || rules.suffixes.iter().any(|suf| low.ends_with(suf))
        {
            return true;
        }
    }
    false
}

/// Generic language-agnostic test-file path check (directory segments + common stem conventions).
/// Language-specific suffixes (e.g. `tests.cs`, `.t`, `testdata`) belong in each [`FileParser::is_test_file`].
pub fn is_test_file_path(rel_path: &str) -> bool {
    if is_generic_test_dir(rel_path) {
        return true;
    }
    let fname = rel_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(rel_path)
        .to_ascii_lowercase();
    let stem = fname.rsplit_once('.').map_or(fname.as_str(), |(s, _)| s);
    fname.contains(".test.")
        || fname.contains(".spec.")
        || fname.starts_with("test_")
        || stem == "test"
        || stem == "tests"
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
}

/// Strips an optional leading UTF-8 BOM (`\u{feff}`, 3 bytes) from `source`, returning
/// `(stripped, byte_offset)` where `byte_offset` is `3` when a BOM was present and `0` otherwise.
///
/// Initialize line-scanning byte cursors with `byte_offset` (or call [`subslice_offset`] against
/// the original `source`) so emitted [`ce_uast::SourceSlice`] and [`TextSpan`] byte ranges remain
/// exact indices into the unmodified input buffer.
#[inline]
pub fn strip_utf8_bom(source: &str) -> (&str, usize) {
    match source.strip_prefix('\u{feff}') {
        Some(rest) => (rest, '\u{feff}'.len_utf8()),
        None => (source, 0),
    }
}

/// Computes the UTF-8 byte offset of `child` inside `parent` (`child` must be a subslice of `parent`).
#[inline]
pub fn subslice_offset(parent: &str, child: &str) -> usize {
    (child.as_ptr() as usize).saturating_sub(parent.as_ptr() as usize)
}

/// Constructs a single-line `TextSpan` from byte offsets and 0-based line number.
#[inline]
pub fn line_span(start_byte: usize, end_byte: usize, line_0based: u32) -> TextSpan {
    TextSpan {
        start_byte: start_byte as u32,
        end_byte: end_byte as u32,
        start_line: line_0based,
        start_col: 0,
        end_line: line_0based,
        end_col: end_byte.saturating_sub(start_byte) as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_utf8_bom_preserves_subslice_offsets() {
        let with_bom = "\u{feff}hello\nworld";
        let (stripped, off) = strip_utf8_bom(with_bom);
        assert_eq!(stripped, "hello\nworld");
        assert_eq!(off, 3);
        assert_eq!(subslice_offset(with_bom, stripped), 3);

        let plain = "hello";
        assert_eq!(strip_utf8_bom(plain), ("hello", 0));
        assert_eq!(strip_utf8_bom(""), ("", 0));
    }

    #[test]
    fn is_test_file_path_detects_rust_and_common_test_stems() {
        assert!(is_test_file_path("crates/ce-uast/src/tests.rs"));
        assert!(is_test_file_path("crates/ce-uast/src/test.rs"));
        assert!(is_test_file_path("crates/ce-analysis/src/unit_tests.rs"));
        assert!(is_test_file_path("crates/ce-cli/tests/integration.rs"));
        assert!(is_test_file_path("pkg/service_test.go"));
        assert!(is_test_file_path("src/app.spec.ts"));

        assert!(!is_test_file_path("crates/ce-storage/src/store.rs"));
        assert!(!is_test_file_path("crates/ce-analysis/src/attestation.rs"));
        assert!(!is_test_file_path("crates/ce-analysis/src/contest.rs"));
        assert!(!is_test_file_path("crates/ce-analysis/src/latest.rs"));
        assert!(is_generic_test_dir("Orders.Tests/OrderTests.cs"));
        assert!(is_generic_test_dir("src/__tests__/app.ts"));
        assert!(!is_generic_test_dir("src/attestation/service.rs"));
    }
}
