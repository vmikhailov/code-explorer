use std::sync::Arc;

use rustc_hash::FxHashMap;

use crate::traits::{FileParser, ParserId, PlatformPlugin, ProjectParser};

/// Central syntax-layer registry holding all registered [`FileParser`]s and [`ProjectParser`]s.
///
/// Supports:
/// - O(1) lookup by [`ParserId`], extension, or exact filename,
/// - `parsers_for_project` resolution of [`ProjectParser::preferred_parsers`],
/// - 3-tier file parser dispatch (§3.5 of `docs/architecture/parser-architecture.md`):
///   1. Project's `preferred_parsers()`,
///   2. Shared `common` + `infra` parsers,
///   3. Global registry fallback.
#[derive(Default)]
pub struct ParserRegistry {
    file_parsers: Vec<Arc<dyn FileParser>>,
    by_id: FxHashMap<ParserId, usize>,
    by_extension: FxHashMap<String, usize>,
    by_filename: FxHashMap<String, usize>,
    shared_ids: Vec<ParserId>,
    project_parsers: Vec<Arc<dyn ProjectParser>>,
    project_by_id: FxHashMap<ParserId, usize>,
}

impl ParserRegistry {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a [`PlatformPlugin`] (shared, infra, or platform crate).
    pub fn register_platform<P: PlatformPlugin>(&mut self, plugin: &P) -> &mut Self {
        plugin.register(self);
        self
    }

    /// Registers a concrete [`FileParser`].
    pub fn register_file_parser<P: FileParser + 'static>(&mut self, parser: P) -> &mut Self {
        self.register_file_parser_arc(Arc::new(parser), false)
    }

    /// Registers a shared (`common` / `infra`) [`FileParser`] included in Tier-2 dispatch.
    pub fn register_shared_file_parser<P: FileParser + 'static>(&mut self, parser: P) -> &mut Self {
        self.register_file_parser_arc(Arc::new(parser), true)
    }

    pub fn register_file_parser_arc(
        &mut self,
        parser: Arc<dyn FileParser>,
        is_shared: bool,
    ) -> &mut Self {
        let id = parser.id();
        let idx = self.file_parsers.len();
        self.by_id.insert(id, idx);
        for &ext in parser.extensions() {
            let clean = ext.trim_start_matches('.').to_ascii_lowercase();
            self.by_extension.insert(clean, idx);
        }
        for &fname in parser.filenames() {
            self.by_filename.insert(fname.to_ascii_lowercase(), idx);
        }
        if is_shared {
            self.shared_ids.push(id);
        }
        self.file_parsers.push(parser);
        self
    }

    /// Registers a concrete [`ProjectParser`].
    pub fn register_project_parser<P: ProjectParser + 'static>(&mut self, parser: P) -> &mut Self {
        let id = parser.id();
        let idx = self.project_parsers.len();
        self.project_by_id.insert(id, idx);
        self.project_parsers.push(Arc::new(parser));
        self
    }

    #[inline]
    pub fn get_file_parser(&self, id: ParserId) -> Option<&Arc<dyn FileParser>> {
        self.by_id.get(&id).map(|&i| &self.file_parsers[i])
    }

    #[inline]
    pub fn get_project_parser(&self, id: ParserId) -> Option<&Arc<dyn ProjectParser>> {
        self.project_by_id
            .get(&id)
            .map(|&i| &self.project_parsers[i])
    }

    #[inline]
    pub fn all_file_parsers(&self) -> &[Arc<dyn FileParser>] {
        &self.file_parsers
    }

    #[inline]
    pub fn all_project_parsers(&self) -> &[Arc<dyn ProjectParser>] {
        &self.project_parsers
    }

    /// Returns `true` when the registered [`FileParser`] for `id` emits UAST structures
    /// consumed by live Layer 4 UAST hooks.
    #[inline]
    pub fn supports_live_uast_hooks(&self, id: ParserId) -> bool {
        self.get_file_parser(id)
            .is_some_and(|p| p.supports_live_uast_hooks())
    }

    /// Returns `true` when the registered [`FileParser`] for `id` represents an
    /// executable/callable code language rather than a declarative/data/infra/script format.
    #[inline]
    pub fn is_callable_language(&self, id: ParserId) -> bool {
        self.get_file_parser(id)
            .is_some_and(|p| p.is_callable_language())
    }

    /// Resolves `project.preferred_parsers()` into references to registered [`FileParser`]s
    /// with zero duplicate `Arc` instantiation.
    pub fn parsers_for_project<'a>(
        &'a self,
        project: &dyn ProjectParser,
    ) -> Vec<&'a Arc<dyn FileParser>> {
        project
            .preferred_parsers()
            .iter()
            .filter_map(|&id| self.get_file_parser(id))
            .collect()
    }

    /// Returns `true` when any registered [`ProjectParser`] recognizes `file_name` as a platform
    /// configuration file (`ProjectParser::is_config_file`).
    pub fn is_known_config_file(&self, file_name: &str) -> bool {
        self.project_parsers
            .iter()
            .any(|p| p.is_config_file(file_name))
    }

    /// Returns `true` when `rel_path` should be skipped either by the universal stub/mock/scratch
    /// rule ([`crate::is_default_skipped_file`]) or by the matched [`FileParser::should_skip_file`].
    pub fn should_skip_file(&self, rel_path: &str, parser: &dyn FileParser) -> bool {
        crate::is_default_skipped_file(rel_path)
            || crate::is_scaffold_template_path(rel_path)
            || parser.should_skip_file(rel_path)
    }

    pub fn should_skip_content(&self, source: &str, parser: &dyn FileParser) -> bool {
        crate::is_git_symlink_stub(source) || parser.should_skip_content(source)
    }

    /// Matches a manifest file path against registered [`ProjectParser::manifest_patterns`].
    pub fn match_manifest_parser(&self, rel_path: &str) -> Option<&Arc<dyn ProjectParser>> {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        for pp in &self.project_parsers {
            for &pat in pp.manifest_patterns() {
                if match_manifest_pattern(fname, pat) {
                    return Some(pp);
                }
            }
        }
        None
    }

    /// Returns `true` when `rel_path` is a dual manifest+source file (`ProjectParser::manifest_is_also_source`).
    pub fn manifest_is_also_source(&self, rel_path: &str) -> bool {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        self.match_manifest_parser(rel_path)
            .is_some_and(|pp| pp.manifest_is_also_source(fname))
    }

    /// Looks up a [`FileParser`] by file extension (case-insensitive, with or without leading `.`).
    pub fn get_by_extension(&self, ext: &str) -> Option<&Arc<dyn FileParser>> {
        let clean = ext.trim_start_matches('.').to_ascii_lowercase();
        self.by_extension.get(&clean).map(|&i| &self.file_parsers[i])
    }

    /// Returns the registered [`FileParser`] for `rel_path` in O(1) when that parser uses
    /// implicit directory-scoped packages (`FileParser::shares_directory_package_scope`).
    #[inline]
    pub fn dir_package_scope_parser(&self, rel_path: &str) -> Option<&Arc<dyn FileParser>> {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        let (_, ext) = fname.rsplit_once('.')?;
        let parser = self.get_by_extension(ext)?;
        parser.shares_directory_package_scope().then_some(parser)
    }

    /// Global lookup by filename -> path matcher -> extension.
    pub fn get_for_path(&self, rel_path: &str) -> Option<&Arc<dyn FileParser>> {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        let fname_low = fname.to_ascii_lowercase();
        if let Some(&idx) = self.by_filename.get(&fname_low) {
            return Some(&self.file_parsers[idx]);
        }
        for p in &self.file_parsers {
            if p.matches_path(rel_path) {
                return Some(p);
            }
        }
        let (_, ext) = fname.rsplit_once('.')?;
        self.get_by_extension(ext)
    }

    /// 3-tier [`FileParser`] dispatch (§3.5 of `docs/architecture/parser-architecture.md`):
    /// 1. Specific filename / path-pattern matchers (`owner_project.preferred_parsers()`, then shared),
    /// 2. Extension matchers (`owner_project.preferred_parsers()`, then shared),
    /// 3. Global registry fallback.
    ///
    /// Evaluating specific matchers before extension matchers ensures specialized formats
    /// (e.g. CI workflows, OpenAPI specs, Docker Compose, Kubernetes, Ansible, CloudFormation)
    /// take precedence over generic extension-only parsers such as YAML or JSON.
    pub fn resolve_file_parser(
        &self,
        rel_path: &str,
        owner_project: Option<&dyn ProjectParser>,
    ) -> Option<&Arc<dyn FileParser>> {
        if let Some(proj) = owner_project {
            for &pid in proj.preferred_parsers() {
                if let Some(p) = self.get_file_parser(pid)
                    && parser_matches_specific(p.as_ref(), rel_path)
                {
                    return Some(p);
                }
            }
        }
        for &pid in &self.shared_ids {
            if let Some(p) = self.get_file_parser(pid)
                && parser_matches_specific(p.as_ref(), rel_path)
            {
                return Some(p);
            }
        }
        if let Some(proj) = owner_project {
            for &pid in proj.preferred_parsers() {
                if let Some(p) = self.get_file_parser(pid)
                    && parser_matches_extension(p.as_ref(), rel_path)
                {
                    return Some(p);
                }
            }
        }
        for &pid in &self.shared_ids {
            if let Some(p) = self.get_file_parser(pid)
                && parser_matches_extension(p.as_ref(), rel_path)
            {
                return Some(p);
            }
        }
        self.get_for_path(rel_path)
    }
}

fn parser_matches_specific(parser: &dyn FileParser, rel_path: &str) -> bool {
    let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    if parser
        .filenames()
        .iter()
        .any(|f| f.eq_ignore_ascii_case(fname))
    {
        return true;
    }
    parser.matches_path(rel_path)
}

fn parser_matches_extension(parser: &dyn FileParser, rel_path: &str) -> bool {
    let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
    if let Some((_, ext)) = fname.rsplit_once('.') {
        return parser
            .extensions()
            .iter()
            .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(ext));
    }
    false
}

/// Case-insensitive filename pattern matcher supporting exact names, `*.ext`, and `prefix*.ext`.
pub fn match_manifest_pattern(file_name: &str, pattern: &str) -> bool {
    let fname = file_name.as_bytes();
    if let Some(suffix) = pattern.strip_prefix('*') {
        let s = suffix.as_bytes();
        fname.len() >= s.len() && fname[fname.len() - s.len()..].eq_ignore_ascii_case(s)
    } else if let Some((prefix, suffix)) = pattern.split_once('*') {
        let p = prefix.as_bytes();
        let s = suffix.as_bytes();
        fname.len() >= p.len() + s.len()
            && fname[..p.len()].eq_ignore_ascii_case(p)
            && fname[fname.len() - s.len()..].eq_ignore_ascii_case(s)
    } else {
        file_name.eq_ignore_ascii_case(pattern)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ParseResult;
    use crate::traits::ParseContext;
    use ce_uast::{NodeId, NodePayload, NodeRange, TextSpan, UastArena};

    struct StubExtParser;
    impl FileParser for StubExtParser {
        fn id(&self) -> ParserId {
            ParserId("generic_ext")
        }
        fn extensions(&self) -> &'static [&'static str] {
            &["yml", "yaml"]
        }
        fn parse_to_uast(&self, _ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
            let mut a = UastArena::with_capacity(4);
            let r = a.alloc(
                TextSpan::EMPTY,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            Ok((a, r))
        }
    }

    struct StubPathParser;
    impl FileParser for StubPathParser {
        fn id(&self) -> ParserId {
            ParserId("specialized_path")
        }
        fn extensions(&self) -> &'static [&'static str] {
            &[]
        }
        fn matches_path(&self, rel_path: &str) -> bool {
            rel_path.contains(".github/workflows/") && rel_path.ends_with(".yml")
        }
        fn supports_live_uast_hooks(&self) -> bool {
            true
        }
        fn is_callable_language(&self) -> bool {
            false
        }
        fn parse_to_uast(&self, _ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
            let mut a = UastArena::with_capacity(4);
            let r = a.alloc(
                TextSpan::EMPTY,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            Ok((a, r))
        }
    }

    struct StubCodeParser;
    impl FileParser for StubCodeParser {
        fn id(&self) -> ParserId {
            ParserId("code_lang")
        }
        fn extensions(&self) -> &'static [&'static str] {
            &["code"]
        }
        fn runtime_family(&self) -> u8 {
            4
        }
        fn supports_live_uast_hooks(&self) -> bool {
            true
        }
        fn parse_to_uast(&self, _ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
            let mut a = UastArena::with_capacity(4);
            let r = a.alloc(
                TextSpan::EMPTY,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            Ok((a, r))
        }
    }

    #[test]
    fn match_manifest_pattern_handles_non_ascii_utf8_without_panic() {
        assert!(!match_manifest_pattern("中文.erl", "*.csproj"));
        assert!(!match_manifest_pattern("中文.erl", "rebar*.config"));
        assert!(match_manifest_pattern("中文.csproj", "*.csproj"));
        assert!(match_manifest_pattern("app中文.fsproj", "app*.fsproj"));
        assert!(!match_manifest_pattern("é.rs", "*.vcxproj"));
        assert!(match_manifest_pattern("Package.json", "package.json"));
    }

    #[test]
    fn resolve_file_parser_prefers_specific_path_matcher_over_generic_extension() {
        let mut reg = ParserRegistry::new();
        reg.register_shared_file_parser(StubExtParser);
        reg.register_shared_file_parser(StubPathParser);

        let picked = reg
            .resolve_file_parser(".github/workflows/ci.yml", None)
            .expect("should match");
        assert_eq!(picked.id(), ParserId("specialized_path"));

        let generic = reg
            .resolve_file_parser("config/settings.yml", None)
            .expect("should match generic");
        assert_eq!(generic.id(), ParserId("generic_ext"));
    }

    #[test]
    fn registry_exposes_live_uast_hooks_and_callable_capabilities() {
        let mut reg = ParserRegistry::new();
        reg.register_shared_file_parser(StubExtParser);
        reg.register_shared_file_parser(StubPathParser);
        reg.register_file_parser(StubCodeParser);

        assert!(!reg.supports_live_uast_hooks(ParserId("generic_ext")));
        assert!(reg.supports_live_uast_hooks(ParserId("specialized_path")));
        assert!(reg.supports_live_uast_hooks(ParserId("code_lang")));
        assert!(!reg.supports_live_uast_hooks(ParserId("missing")));

        assert!(!reg.is_callable_language(ParserId("generic_ext")));
        assert!(!reg.is_callable_language(ParserId("specialized_path")));
        assert!(reg.is_callable_language(ParserId("code_lang")));
        assert!(!reg.is_callable_language(ParserId("missing")));
    }
}
