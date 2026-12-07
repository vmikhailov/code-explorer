use std::sync::Arc;

use ce_ontology::CallLiteralRole;
use rustc_hash::FxHashMap;

use crate::error::ParseResult;
use crate::ids;
use crate::ir::ParsedFile;

/// Zero-copy context passed into `LanguageParser::parse`.
#[derive(Debug, Clone, Copy)]
pub struct ParseContext<'a> {
    /// Forward-slash normalized relative path within the workspace (e.g. `"src/lib.rs"`).
    pub file_path: &'a str,
    /// Full UTF-8 source text of the file.
    pub source: &'a str,
    /// Optional owning `Project` node ID (e.g. `"ws:p:crates/ce-storage:"`).
    pub project_id: Option<&'a str>,
    /// Optional owning project name (e.g. `"ce-storage"`).
    pub project_name: Option<&'a str>,
    /// True when the owning project was classified as a test suite by Layer 2.
    pub is_test_project: bool,
}

impl<'a> ParseContext<'a> {
    #[inline]
    pub const fn new(file_path: &'a str, source: &'a str) -> Self {
        Self {
            file_path,
            source,
            project_id: None,
            project_name: None,
            is_test_project: false,
        }
    }

    #[inline]
    pub const fn with_project(
        mut self,
        project_id: &'a str,
        project_name: &'a str,
    ) -> Self {
        self.project_id = Some(project_id);
        self.project_name = Some(project_name);
        self
    }

    #[inline]
    pub const fn with_test_project(mut self, is_test_project: bool) -> Self {
        self.is_test_project = is_test_project;
        self
    }

    /// Returns the deterministic `File` node ID (`ws:f:<file_path>`) for this file.
    #[inline]
    pub fn file_id(&self) -> String {
        ids::file_id(self.file_path)
    }

    /// Returns the raw UTF-8 source bytes.
    #[inline]
    pub const fn source_bytes(&self) -> &'a [u8] {
        self.source.as_bytes()
    }

    /// Extracts the file basename from `self.file_path`.
    #[inline]
    pub fn file_name(&self) -> &'a str {
        self.file_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(self.file_path)
    }
}

/// Trait implemented by all Tier-1 and Tier-2 language/config parsers.
///
/// Implementations must be `Send + Sync` so `WorkspaceScanner` can invoke `parse`
/// concurrently across rayon worker threads.
pub trait LanguageParser: Send + Sync {
    /// Canonical lowercase language identifier (e.g. `"csharp"`, `"typescript"`, `"rust"`).
    fn name(&self) -> &'static str;

    /// Supported lowercase file extensions **without** a leading dot (e.g. `&["cs"]`, `&["ts", "tsx"]`).
    fn extensions(&self) -> &'static [&'static str];

    /// Optional exact filenames matched case-insensitively (e.g. `&["Dockerfile", "Makefile"]`).
    fn filenames(&self) -> &'static [&'static str] {
        &[]
    }

    /// Returns `true` if this parser implements custom path/filename pattern matching via [`Self::matches_path`].
    fn has_path_matcher(&self) -> bool {
        false
    }

    /// Custom relative-path matcher for files that cannot be disambiguated by extension alone
    /// (e.g. `Dockerfile.*`, `.github/workflows/*.yml`, `docker-compose*.yml`, `openapi*.yaml`).
    fn matches_path(&self, _rel_path: &str) -> bool {
        false
    }

    /// Returns `true` when `rel_path` is a test file according to this language's naming conventions.
    fn is_test_file(&self, rel_path: &str) -> bool {
        crate::is_generic_test_dir(rel_path)
    }

    /// Returns `true` when `file_name` is a generated/minified artifact that this language skips.
    fn should_skip_file(&self, _file_name: &str) -> bool {
        false
    }

    /// Classifies a literal argument passed to `callee` using language-specific rules.
    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        crate::classify_call_literal_role_generic(callee, value, is_numeric)
    }

    /// File-level CST -> UAST lowering hook for the universal Layer 3 UAST engine.
    ///
    /// Defaults to projecting the parser's `ParsedFile` into a canonical `UastArena` `Document`
    /// so **every** registered language & infra parser emits UAST; parsers with full expression-level
    /// CST-to-UAST converters override this method directly.
    fn parse_to_uast(
        &self,
        ctx: &ParseContext<'_>,
    ) -> Option<(ce_uast::UastArena, ce_uast::NodeId)> {
        let pf = self.parse(ctx).ok()?;
        Some(crate::uast_bridge::build_uast_from_parsed_file(&pf, ctx.source))
    }

    /// Optional language-specific scope-analysis profile (linear-scan and functional-loop
    /// method names) passed into `ce_uast::enricher::analyze_function_body_scopes_with_profile`.
    fn scope_profile(&self) -> ce_uast::enricher::ScopeAnalysisProfile<'static> {
        ce_uast::enricher::ScopeAnalysisProfile::default()
    }

    /// Declarative semantic profile (sink methods, test annotations, type wrappers, cache/tx/job/auth rules).
    fn semantic_profile(&self) -> &'static crate::param_catalog::LanguageSemanticProfile {
        &crate::param_catalog::LanguageSemanticProfile::EMPTY
    }

    /// Runtime language family identifier (`0` = unknown/infra; `1` = JS/TS, `2` = Python,
    /// `3` = Go, `4` = .NET, `5` = JVM, `6` = Rust, `7` = PHP, `8` = Perl, `9` = ColdFusion,
    /// `10` = C/C++, `11` = Ruby, `12` = Swift). Cross-language calls across distinct non-zero
    /// families are rejected by `SymbolTable`, mirroring C# `Layer5SymbolVisibilityResolver`.
    fn runtime_family(&self) -> u8 {
        0
    }

    /// Parses a single source file into `ParsedFile` IR.
    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile>;
}

/// Registry mapping file extensions and exact filenames to `LanguageParser` implementations.
#[derive(Default)]
pub struct ParserRegistry {
    parsers: Vec<Arc<dyn LanguageParser>>,
    by_extension: FxHashMap<String, usize>,
    by_filename: FxHashMap<String, usize>,
    by_name: FxHashMap<&'static str, usize>,
    path_matchers: Vec<usize>,
}

impl ParserRegistry {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a concrete parser instance.
    pub fn register<P: LanguageParser + 'static>(&mut self, parser: P) -> &mut Self {
        self.register_arc(Arc::new(parser))
    }

    /// Registers a shared parser trait object.
    pub fn register_arc(&mut self, parser: Arc<dyn LanguageParser>) -> &mut Self {
        let idx = self.parsers.len();
        self.by_name.insert(parser.name(), idx);
        for &ext in parser.extensions() {
            let clean = ext.trim_start_matches('.').to_ascii_lowercase();
            self.by_extension.insert(clean, idx);
        }
        for &fname in parser.filenames() {
            self.by_filename.insert(fname.to_ascii_lowercase(), idx);
        }
        if parser.has_path_matcher() {
            self.path_matchers.push(idx);
        }
        self.parsers.push(parser);
        self
    }

    /// Looks up a parser by file extension (with or without leading `.`, case-insensitive).
    pub fn get_by_extension(&self, ext: &str) -> Option<&Arc<dyn LanguageParser>> {
        let clean = ext.trim_start_matches('.');
        if clean.is_empty() {
            return None;
        }
        // Zero-alloc stack lowercase fast path for typical extensions <= 32 bytes.
        if clean.len() <= 32 && clean.is_ascii() {
            let mut buf = [0u8; 32];
            for (i, &b) in clean.as_bytes().iter().enumerate() {
                buf[i] = b.to_ascii_lowercase();
            }
            let key = std::str::from_utf8(&buf[..clean.len()]).ok()?;
            return self.by_extension.get(key).map(|&i| &self.parsers[i]);
        }
        let lower = clean.to_ascii_lowercase();
        self.by_extension.get(&lower).map(|&i| &self.parsers[i])
    }

    /// Looks up a parser by exact filename (case-insensitive).
    pub fn get_by_filename(&self, filename: &str) -> Option<&Arc<dyn LanguageParser>> {
        if filename.is_empty() {
            return None;
        }
        if filename.len() <= 64 && filename.is_ascii() {
            let mut buf = [0u8; 64];
            for (i, &b) in filename.as_bytes().iter().enumerate() {
                buf[i] = b.to_ascii_lowercase();
            }
            let key = std::str::from_utf8(&buf[..filename.len()]).ok()?;
            return self.by_filename.get(key).map(|&i| &self.parsers[i]);
        }
        let lower = filename.to_ascii_lowercase();
        self.by_filename.get(&lower).map(|&i| &self.parsers[i])
    }

    /// Looks up a parser for a file path (checks exact filename, then path matchers, then extension).
    pub fn get_for_path(&self, path: &str) -> Option<&Arc<dyn LanguageParser>> {
        let filename = path.rsplit(['/', '\\']).next().unwrap_or(path);
        if let Some(p) = self.get_by_filename(filename) {
            return Some(p);
        }
        for &idx in &self.path_matchers {
            let p = &self.parsers[idx];
            if p.matches_path(path) {
                return Some(p);
            }
        }
        let (_, ext) = filename.rsplit_once('.')?;
        self.get_by_extension(ext)
    }

    /// Looks up a parser by its canonical `name()`.
    #[inline]
    pub fn get_by_name(&self, name: &str) -> Option<&Arc<dyn LanguageParser>> {
        self.by_name.get(name).map(|&i| &self.parsers[i])
    }

    /// Returns the [`crate::param_catalog::LanguageSemanticProfile`] for a language label or extension
    /// (e.g. `"typescript"`, `"javascript"`, `"tsx"`, `"csharp"`).
    pub fn semantic_profile_for_language(
        &self,
        lang: &str,
    ) -> &'static crate::param_catalog::LanguageSemanticProfile {
        if let Some(p) = self.get_by_name(lang) {
            return p.semantic_profile();
        }
        if (lang.eq_ignore_ascii_case("javascript") || lang.eq_ignore_ascii_case("jsx"))
            && let Some(p) = self.get_by_extension("js")
        {
            return p.semantic_profile();
        }
        if let Some(p) = self.get_by_extension(lang) {
            return p.semantic_profile();
        }
        &crate::param_catalog::LanguageSemanticProfile::EMPTY
    }

    /// Returns the [`crate::param_catalog::LanguageSemanticProfile`] for a file path.
    pub fn semantic_profile_for_path(
        &self,
        path: &str,
    ) -> &'static crate::param_catalog::LanguageSemanticProfile {
        self.get_for_path(path)
            .map(|p| p.semantic_profile())
            .unwrap_or(&crate::param_catalog::LanguageSemanticProfile::EMPTY)
    }

    /// Returns `true` if `path` maps to a registered programming-language parser (`is_code_language`).
    pub fn is_code_file(&self, path: &str) -> bool {
        self.get_for_path(path)
            .is_some_and(|p| p.semantic_profile().is_code_language)
    }

    /// Returns `true` if any registered language profile declares `wrapper` as a generic/async wrapper type.
    pub fn is_any_type_wrapper(&self, wrapper: &str) -> bool {
        self.parsers
            .iter()
            .any(|p| p.semantic_profile().is_type_wrapper(wrapper))
    }

    /// Dispatches `ctx` to the matching parser for `ctx.file_path`, if any.
    pub fn parse(&self, ctx: &ParseContext<'_>) -> Option<ParseResult<ParsedFile>> {
        let parser = self.get_for_path(ctx.file_path)?;
        Some(parser.parse(ctx))
    }

    /// Number of registered parsers.
    #[inline]
    pub fn len(&self) -> usize {
        self.parsers.len()
    }

    /// Returns `true` if no parsers are registered.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.parsers.is_empty()
    }

    /// Returns all registered parsers in registration order.
    #[inline]
    pub fn parsers(&self) -> &[Arc<dyn LanguageParser>] {
        &self.parsers
    }

    /// Returns a sorted list of all registered extensions.
    pub fn supported_extensions(&self) -> Vec<&str> {
        let mut exts: Vec<&str> = self.by_extension.keys().map(String::as_str).collect();
        exts.sort_unstable();
        exts
    }
}
