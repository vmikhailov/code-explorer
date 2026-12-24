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
    by_ext_indices: FxHashMap<String, Vec<usize>>,
    by_filename: FxHashMap<String, usize>,
    by_filename_indices: FxHashMap<String, Vec<usize>>,
    shared_ids: Vec<ParserId>,
    shared_indices: Vec<usize>,
    shared_path_matcher_indices: Vec<usize>,
    is_shared_flags: Vec<bool>,
    has_path_matcher_flags: Vec<bool>,
    path_matcher_indices: Vec<usize>,
    non_shared_path_matcher_indices: Vec<usize>,
    project_parsers: Vec<Arc<dyn ProjectParser>>,
    project_by_id: FxHashMap<ParserId, usize>,
    manifest_by_exact: FxHashMap<String, usize>,
    manifest_by_ext: FxHashMap<String, usize>,
    manifest_wildcards: Vec<(usize, &'static str)>,
    config_by_exact: FxHashMap<String, usize>,
    config_by_ext: FxHashMap<String, usize>,
    config_wildcards: Vec<(usize, &'static str)>,
    config_predicate_indices: Vec<usize>,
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
            self.by_extension.insert(clean.clone(), idx);
            self.by_ext_indices.entry(clean).or_default().push(idx);
        }
        for &fname in parser.filenames() {
            let low = fname.to_ascii_lowercase();
            self.by_filename.insert(low.clone(), idx);
            self.by_filename_indices.entry(low).or_default().push(idx);
        }
        self.is_shared_flags.push(is_shared);
        let has_matcher = parser.has_path_matcher() == Some(true);
        self.has_path_matcher_flags.push(has_matcher);
        if is_shared {
            self.shared_ids.push(id);
            self.shared_indices.push(idx);
            if has_matcher {
                self.shared_path_matcher_indices.push(idx);
            }
        } else if has_matcher {
            self.non_shared_path_matcher_indices.push(idx);
        }
        if has_matcher {
            self.path_matcher_indices.push(idx);
        }
        self.file_parsers.push(parser);
        self
    }

    /// Registers a concrete [`ProjectParser`].
    pub fn register_project_parser<P: ProjectParser + 'static>(&mut self, parser: P) -> &mut Self {
        let id = parser.id();
        let idx = self.project_parsers.len();
        self.project_by_id.insert(id, idx);
        for &pat in parser.manifest_patterns() {
            if !pat.contains('*') {
                self.manifest_by_exact
                    .entry(pat.to_ascii_lowercase())
                    .or_insert(idx);
            } else if let Some(ext_pat) = pat.strip_prefix("*.")
                && !ext_pat.contains('*')
            {
                self.manifest_by_ext
                    .entry(ext_pat.to_ascii_lowercase())
                    .or_insert(idx);
            } else {
                self.manifest_wildcards.push((idx, pat));
            }
        }
        let cfg_pats = parser.config_patterns();
        if cfg_pats.is_empty() {
            self.config_predicate_indices.push(idx);
        } else {
            for &pat in cfg_pats {
                if !pat.contains('*') {
                    self.config_by_exact
                        .entry(pat.to_ascii_lowercase())
                        .or_insert(idx);
                } else if let Some(ext_pat) = pat.strip_prefix("*.")
                    && !ext_pat.contains('*')
                {
                    self.config_by_ext
                        .entry(ext_pat.to_ascii_lowercase())
                        .or_insert(idx);
                } else {
                    self.config_wildcards.push((idx, pat));
                }
            }
        }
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
        with_lower_str(file_name, |fname_low| {
            if self.config_by_exact.contains_key(fname_low) {
                return true;
            }
            if let Some((_, ext_low)) = fname_low.rsplit_once('.')
                && self.config_by_ext.contains_key(ext_low)
            {
                return true;
            }
            if self
                .config_wildcards
                .iter()
                .any(|&(_, pat)| match_manifest_pattern(file_name, pat))
            {
                return true;
            }
            self.config_predicate_indices
                .iter()
                .any(|&idx| self.project_parsers[idx].is_config_file(file_name))
        })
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
        with_lower_str(fname, |fname_low| {
            let mut best: Option<usize> = self.manifest_by_exact.get(fname_low).copied();
            if let Some((_, ext_low)) = fname_low.rsplit_once('.')
                && let Some(&idx) = self.manifest_by_ext.get(ext_low)
            {
                best = Some(best.map_or(idx, |b| b.min(idx)));
            }
            for &(idx, pat) in &self.manifest_wildcards {
                if best.is_none_or(|b| idx < b) && match_manifest_pattern(fname, pat) {
                    best = Some(idx);
                }
            }
            best.map(|idx| &self.project_parsers[idx])
        })
    }

    /// Returns `true` when `rel_path` is a dual manifest+source file (`ProjectParser::manifest_is_also_source`).
    pub fn manifest_is_also_source(&self, rel_path: &str) -> bool {
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        self.match_manifest_parser(rel_path)
            .is_some_and(|pp| pp.manifest_is_also_source(fname))
    }

    /// Looks up a [`FileParser`] by file extension (case-insensitive, with or without leading `.`).
    pub fn get_by_extension(&self, ext: &str) -> Option<&Arc<dyn FileParser>> {
        let trimmed = ext.trim_start_matches('.');
        with_lower_str(trimmed, |clean| {
            self.by_extension.get(clean).map(|&i| &self.file_parsers[i])
        })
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
        with_lower_str(fname, |fname_low| {
            if let Some(&idx) = self.by_filename.get(fname_low) {
                return Some(&self.file_parsers[idx]);
            }
            let ext_low = fname_low.rsplit_once('.').map(|(_, e)| e);
            for &idx in &self.path_matcher_indices {
                let p = &self.file_parsers[idx];
                if path_matcher_ext_matches(p.as_ref(), ext_low) && p.matches_path(rel_path) {
                    return Some(p);
                }
            }
            ext_low.and_then(|e| self.by_extension.get(e).map(|&i| &self.file_parsers[i]))
        })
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
        let fname = rel_path.rsplit(['/', '\\']).next().unwrap_or(rel_path);
        with_lower_str(fname, |fname_low| {
            let ext_low = fname_low.rsplit_once('.').map(|(_, e)| e);
            let fn_matches = self.by_filename_indices.get(fname_low);

            if let Some(proj) = owner_project {
                for &pid in proj.preferred_parsers() {
                    if let Some(&idx) = self.by_id.get(&pid) {
                        if fn_matches.is_some_and(|v| v.contains(&idx)) {
                            return Some(&self.file_parsers[idx]);
                        }
                        let p = &self.file_parsers[idx];
                        if self.has_path_matcher_flags[idx]
                            && path_matcher_ext_matches(p.as_ref(), ext_low)
                            && p.matches_path(rel_path)
                        {
                            return Some(p);
                        }
                    }
                }
            }
            if let Some(v) = fn_matches {
                for &idx in v {
                    if self.is_shared_flags[idx] {
                        return Some(&self.file_parsers[idx]);
                    }
                }
            }
            for &idx in &self.shared_path_matcher_indices {
                let p = &self.file_parsers[idx];
                if path_matcher_ext_matches(p.as_ref(), ext_low) && p.matches_path(rel_path) {
                    return Some(p);
                }
            }

            if let Some(ext) = ext_low
                && let Some(ext_matches) = self.by_ext_indices.get(ext)
            {
                if let Some(proj) = owner_project {
                    for &pid in proj.preferred_parsers() {
                        if let Some(&idx) = self.by_id.get(&pid)
                            && ext_matches.contains(&idx)
                        {
                            return Some(&self.file_parsers[idx]);
                        }
                    }
                }
                for &idx in ext_matches {
                    if self.is_shared_flags[idx] {
                        return Some(&self.file_parsers[idx]);
                    }
                }
            }

            if let Some(&idx) = self.by_filename.get(fname_low) {
                return Some(&self.file_parsers[idx]);
            }
            for &idx in &self.non_shared_path_matcher_indices {
                let p = &self.file_parsers[idx];
                if path_matcher_ext_matches(p.as_ref(), ext_low) && p.matches_path(rel_path) {
                    return Some(p);
                }
            }
            ext_low.and_then(|e| self.by_extension.get(e).map(|&i| &self.file_parsers[i]))
        })
    }
}

#[inline]
fn path_matcher_ext_matches(parser: &dyn FileParser, ext_low: Option<&str>) -> bool {
    let hints = parser.path_matcher_extensions();
    hints.is_empty()
        || ext_low.is_some_and(|e| hints.iter().any(|h| h.eq_ignore_ascii_case(e)))
}

#[inline]
fn with_lower_str<R>(s: &str, f: impl FnOnce(&str) -> R) -> R {
    if !s.bytes().any(|b| b.is_ascii_uppercase()) {
        return f(s);
    }
    if s.len() <= 128 {
        let mut buf = [0u8; 128];
        for (dst, &src) in buf.iter_mut().zip(s.as_bytes()) {
            *dst = src.to_ascii_lowercase();
        }
        if let Ok(low) = std::str::from_utf8(&buf[..s.len()]) {
            return f(low);
        }
    }
    let owned = s.to_ascii_lowercase();
    f(&owned)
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
        fn has_path_matcher(&self) -> Option<bool> {
            Some(true)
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

    #[test]
    fn incremental_o1_manifest_config_and_path_hints_work_without_freeze() {
        struct HintPathParser(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl FileParser for HintPathParser {
            fn id(&self) -> ParserId {
                ParserId("hint_path")
            }
            fn extensions(&self) -> &'static [&'static str] {
                &[]
            }
            fn has_path_matcher(&self) -> Option<bool> {
                Some(true)
            }
            fn path_matcher_extensions(&self) -> &'static [&'static str] {
                &["yml"]
            }
            fn matches_path(&self, rel_path: &str) -> bool {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                rel_path.ends_with(".special.yml")
            }
            fn parse_to_uast(&self, _ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
                let mut a = UastArena::with_capacity(2);
                let r = a.alloc(
                    TextSpan::EMPTY,
                    NodePayload::Document {
                        children: NodeRange::EMPTY,
                    },
                );
                Ok((a, r))
            }
        }

        struct PureExtParser(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl FileParser for PureExtParser {
            fn id(&self) -> ParserId {
                ParserId("pure_ext")
            }
            fn extensions(&self) -> &'static [&'static str] {
                &["abc"]
            }
            fn has_path_matcher(&self) -> Option<bool> {
                Some(false)
            }
            fn matches_path(&self, _rel_path: &str) -> bool {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                false
            }
            fn parse_to_uast(&self, _ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
                let mut a = UastArena::with_capacity(2);
                let r = a.alloc(
                    TextSpan::EMPTY,
                    NodePayload::Document {
                        children: NodeRange::EMPTY,
                    },
                );
                Ok((a, r))
            }
        }

        struct StubProjectParser;
        impl ProjectParser for StubProjectParser {
            fn id(&self) -> ParserId {
                ParserId("stub.proj")
            }
            fn ecosystem(&self) -> &'static str {
                "stub"
            }
            fn manifest_patterns(&self) -> &'static [&'static str] {
                &["Stub.manifest", "*.wproj", "rules*.txt"]
            }
            fn config_patterns(&self) -> &'static [&'static str] {
                &["stub.cfg", "*.wcfg", "env*.ini"]
            }
            fn preferred_parsers(&self) -> &'static [ParserId] {
                &[ParserId("pure_ext")]
            }
            fn parse_manifest_to_uast(
                &self,
                _ctx: &ParseContext<'_>,
            ) -> ParseResult<(UastArena, NodeId)> {
                let mut a = UastArena::with_capacity(2);
                let r = a.alloc(
                    TextSpan::EMPTY,
                    NodePayload::Document {
                        children: NodeRange::EMPTY,
                    },
                );
                Ok((a, r))
            }
        }

        let hint_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let pure_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut reg = ParserRegistry::new();
        reg.register_shared_file_parser(StubExtParser);
        reg.register_shared_file_parser(HintPathParser(hint_calls.clone()));
        reg.register_file_parser(PureExtParser(pure_calls.clone()));
        reg.register_project_parser(StubProjectParser);

        let proj = reg.get_project_parser(ParserId("stub.proj")).unwrap().as_ref();
        assert_eq!(
            reg.resolve_file_parser("src/main.abc", Some(proj)).unwrap().id(),
            ParserId("pure_ext")
        );
        assert_eq!(pure_calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        // Extension hint skips `HintPathParser::matches_path` for `.abc` files.
        assert_eq!(hint_calls.load(std::sync::atomic::Ordering::Relaxed), 0);

        assert_eq!(
            reg.resolve_file_parser("deploy/app.special.yml", Some(proj)).unwrap().id(),
            ParserId("hint_path")
        );
        assert_eq!(hint_calls.load(std::sync::atomic::Ordering::Relaxed), 1);

        assert_eq!(
            reg.match_manifest_parser("sub/STUB.MANIFEST").unwrap().id(),
            ParserId("stub.proj")
        );
        assert_eq!(
            reg.match_manifest_parser("sub/app.WPROJ").unwrap().id(),
            ParserId("stub.proj")
        );
        assert_eq!(
            reg.match_manifest_parser("sub/rules-dev.txt").unwrap().id(),
            ParserId("stub.proj")
        );
        assert!(reg.match_manifest_parser("sub/other.txt").is_none());

        assert!(reg.is_known_config_file("STUB.CFG"));
        assert!(reg.is_known_config_file("app.WCFG"));
        assert!(reg.is_known_config_file("env.dev.ini"));
        assert!(!reg.is_known_config_file("other.ini"));
    }
}
