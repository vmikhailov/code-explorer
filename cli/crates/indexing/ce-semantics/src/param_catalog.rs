//! Declarative per-language semantic profile (`LanguageSemanticProfile`).
//!
//! Keeps `ce-parsers-shared`, `ce-indexing/post_index`, and `ce-indexing/resolver` 100%
//! language-agnostic (`SIG-RS-B-007` & `SIG-RS-C-003`): each concrete `LanguageParser` in
//! `ce-parsers-tier1` / `ce-parsers-tier2` supplies its own ecosystem's sink methods,
//! annotations, type wrappers, cache/transaction/job/auth rules via [`LanguageSemanticProfile`].

use ce_ontology::{CacheEngineKind, CacheOperationKind, CqrsMessageRole, RelationshipKind};

use crate::ir::ParameterNature;

/// Declarative per-language semantic classification tables owned by each `LanguageParser`.
#[derive(Debug, Clone, Copy)]
pub struct LanguageSemanticProfile {
    pub is_code_language: bool,
    pub sink_methods: &'static [(&'static str, u32, ParameterNature)],
    pub object_prop_roles: &'static [(&'static str, ParameterNature)],
    pub sql_option_callees: &'static [&'static str],
    pub http_option_callees: &'static [&'static str],
    pub test_annotations: &'static [&'static str],
    pub type_wrappers: &'static [&'static str],
    pub cache_read_through_methods: &'static [&'static str],
    pub cache_read_methods: &'static [&'static str],
    pub cache_write_methods: &'static [&'static str],
    pub cache_invalidate_methods: &'static [&'static str],
    pub cache_attr_rules: &'static [(&'static str, RelationshipKind)],
    /// `(lowercase_substring_or_suffix, CacheEngineKind)` matched against field/param/var type names.
    pub cache_type_engines: &'static [(&'static str, CacheEngineKind)],
    /// `(lowercase_exact_receiver, CacheEngineKind)` fallback when explicit type info is absent.
    pub cache_receiver_engines: &'static [(&'static str, CacheEngineKind)],
    pub explicit_tx_methods: &'static [&'static str],
    pub contextual_tx_receivers: &'static [&'static str],
    /// Substrings matching transaction pipeline behavior contracts (e.g. `PipelineBehavior` in C#).
    pub tx_pipeline_contracts: &'static [&'static str],
    pub auth_annotations: &'static [&'static str],
    pub anonymous_annotations: &'static [&'static str],
    pub job_attr_rules: &'static [(&'static str, &'static str)],
    pub recurring_job_calls: &'static [&'static str],
    pub fire_forget_job_calls: &'static [&'static str],
    /// `(annotation_substring, optional_role, framework_label)` for CQRS handler annotations.
    pub cqrs_handler_annotations: &'static [(&'static str, Option<CqrsMessageRole>, &'static str)],
    /// `(contract_substring, optional_role, framework_label)` for CQRS handler interfaces/bases.
    pub cqrs_contract_markers: &'static [(&'static str, Option<CqrsMessageRole>, &'static str)],
    pub cqrs_handler_methods: &'static [&'static str],
    pub cqrs_ignored_handler_suffixes: &'static [&'static str],
    pub cqrs_ignored_param_types: &'static [&'static str],
    pub allow_cqrs_folder_fallback: bool,
    /// ORM member classification rules owned by this language's ORM ecosystem.
    pub orm_collection_markers: &'static [&'static str],
    pub orm_pk_annotations: &'static [&'static str],
    pub orm_fk_annotations: &'static [&'static str],
    pub orm_required_annotations: &'static [&'static str],
    pub orm_unique_annotations: &'static [&'static str],
    /// File/index suffixes tried when resolving relative module imports in this language.
    pub relative_import_suffixes: &'static [&'static str],
    /// Global built-in callables (e.g. Python `open`, `type`, `len`) that must not resolve to
    /// unrelated workspace functions or class methods when called unqualified.
    pub builtin_callables: &'static [&'static str],
    /// Scientific/array receiver names (e.g. `np`, `pandas`, `torch`, `polars`) whose `.where(...)`
    /// calls are tensor/DataFrame masks rather than SQL query builders.
    pub non_sql_where_receivers: &'static [&'static str],
    /// Ecosystem package names identifying frontend SPA/UI applications.
    pub frontend_app_packages: &'static [&'static str],
    /// Ecosystem package names (exact or prefix ending in `*`) identifying background-job/queue workers.
    pub worker_packages: &'static [&'static str],
    /// Ecosystem package names/patterns identifying HTTP/web-server frameworks.
    pub web_service_packages: &'static [&'static str],
    /// Ecosystem package names/patterns that promote a manifest-Library project to `Service` standalone.
    pub standalone_web_service_packages: &'static [&'static str],
    /// Lowercase annotation names designating a background/scheduled `Job`.
    pub job_annotations: &'static [&'static str],
    /// Short base type/interface names designating a background worker `Job`.
    pub job_base_types: &'static [&'static str],
    /// Repository/ORM leading write verb prefixes for this ecosystem (empty falls back to shared lexicon).
    pub orm_write_verbs: &'static [&'static str],
    /// Repository/ORM leading read verb prefixes for this ecosystem (empty falls back to shared lexicon).
    pub orm_read_verbs: &'static [&'static str],
}

impl LanguageSemanticProfile {
    pub const EMPTY: Self = Self {
        is_code_language: false,
        sink_methods: &[],
        object_prop_roles: &[],
        sql_option_callees: &[],
        http_option_callees: &[],
        test_annotations: &[],
        type_wrappers: &[],
        cache_read_through_methods: &[],
        cache_read_methods: &[],
        cache_write_methods: &[],
        cache_invalidate_methods: &[],
        cache_attr_rules: &[],
        cache_type_engines: &[],
        cache_receiver_engines: &[],
        explicit_tx_methods: &[],
        contextual_tx_receivers: &[],
        tx_pipeline_contracts: &[],
        auth_annotations: &[],
        anonymous_annotations: &[],
        job_attr_rules: &[],
        recurring_job_calls: &[],
        fire_forget_job_calls: &[],
        cqrs_handler_annotations: &[],
        cqrs_contract_markers: &[],
        cqrs_handler_methods: &[],
        cqrs_ignored_handler_suffixes: &[],
        cqrs_ignored_param_types: &[],
        allow_cqrs_folder_fallback: false,
        orm_collection_markers: &[],
        orm_pk_annotations: &[],
        orm_fk_annotations: &[],
        orm_required_annotations: &[],
        orm_unique_annotations: &[],
        relative_import_suffixes: &[],
        builtin_callables: &[],
        non_sql_where_receivers: &[],
        frontend_app_packages: &[],
        worker_packages: &[],
        web_service_packages: &[],
        standalone_web_service_packages: &[],
        job_annotations: &[],
        job_base_types: &[],
        orm_write_verbs: &[],
        orm_read_verbs: &[],
    };

    #[inline]
    pub const fn empty_ref() -> &'static Self {
        &Self::EMPTY
    }

    /// Resolves the semantic [`ParameterNature`] for `(callee, arg_index)` using exact match
    /// first, then dot-separated suffixes.
    pub fn resolve_parameter_nature(&self, callee: &str, arg_index: u32) -> Option<ParameterNature> {
        let trimmed = callee.trim();
        if trimmed.is_empty() || self.sink_methods.is_empty() {
            return None;
        }
        if let Some(nature) = self.lookup_method_sink(trimmed, arg_index) {
            return Some(nature);
        }
        let mut rest = trimmed;
        while let Some(dot_idx) = rest.find('.') {
            let suffix = &rest[dot_idx + 1..];
            if suffix.is_empty() {
                break;
            }
            if let Some(nature) = self.lookup_method_sink(suffix, arg_index) {
                return Some(nature);
            }
            rest = suffix;
        }
        None
    }

    #[inline]
    fn lookup_method_sink(&self, name: &str, arg_index: u32) -> Option<ParameterNature> {
        self.sink_methods
            .iter()
            .find(|&&(m, idx, _)| idx == arg_index && m.eq_ignore_ascii_case(name))
            .map(|&(_, _, nature)| nature)
    }

    /// Infers the semantic [`ParameterNature`] of a named property inside an options object or
    /// property assignment (`cmd.CommandText = sql`, `client.query({ text: sql })`).
    pub fn resolve_object_property_nature(
        &self,
        callee: &str,
        property_key: &str,
    ) -> Option<ParameterNature> {
        let key = property_key.trim();
        if key.is_empty() {
            return None;
        }
        if !callee.is_empty()
            && crate::classify_call_literal_role_generic(callee, "", false)
                == crate::CallLiteralRole::Logging
        {
            return None;
        }
        if let Some(&(_, nature)) = self
            .object_prop_roles
            .iter()
            .find(|&&(k, _)| k.eq_ignore_ascii_case(key))
        {
            return Some(nature);
        }
        let short_callee = callee.rsplit('.').next().unwrap_or(callee);
        const SQL_OPT_KEYS: &[&str] = &["text", "query", "statement"];
        if SQL_OPT_KEYS.iter().any(|k| key.eq_ignore_ascii_case(k))
            && (self
                .sql_option_callees
                .iter()
                .any(|m| m.eq_ignore_ascii_case(short_callee))
                || self.resolve_parameter_nature(callee, 0) == Some(ParameterNature::SqlQuery))
        {
            return Some(ParameterNature::SqlQuery);
        }
        const HTTP_OPT_KEYS: &[&str] = &["path", "pathname"];
        if HTTP_OPT_KEYS.iter().any(|k| key.eq_ignore_ascii_case(k))
            && (self
                .http_option_callees
                .iter()
                .any(|m| m.eq_ignore_ascii_case(short_callee))
                || self.resolve_parameter_nature(callee, 0) == Some(ParameterNature::UrlOrRoute))
        {
            return Some(ParameterNature::UrlOrRoute);
        }
        None
    }

    /// Checks whether `raw_attr` matches one of this language's test annotations.
    pub fn is_test_annotation(&self, raw_attr: &str) -> bool {
        if self.test_annotations.is_empty() {
            return false;
        }
        let clean = raw_attr
            .trim()
            .trim_start_matches(['@', '#', '['])
            .trim_end_matches(']');
        let head = clean.split('(').next().unwrap_or(clean).trim();
        let short = head.rsplit(['.', ':']).next().unwrap_or(head);
        let short = short.strip_suffix("Attribute").unwrap_or(short);
        self.test_annotations.contains(&short)
    }

    #[inline]
    pub fn is_type_wrapper(&self, wrapper: &str) -> bool {
        self.type_wrappers.contains(&wrapper)
    }

    pub fn classify_cache_method(&self, method_lower: &str) -> Option<RelationshipKind> {
        if self
            .cache_read_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method_lower))
        {
            Some(RelationshipKind::ReadsCache)
        } else if self
            .cache_write_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method_lower))
        {
            Some(RelationshipKind::WritesCache)
        } else if self
            .cache_invalidate_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method_lower))
        {
            Some(RelationshipKind::InvalidatesCache)
        } else {
            None
        }
    }

    pub fn classify_cache_operation(&self, method: &str) -> Option<CacheOperationKind> {
        if self
            .cache_read_through_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method))
        {
            Some(CacheOperationKind::ReadThrough)
        } else if self
            .cache_read_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method))
        {
            Some(CacheOperationKind::ReadOnly)
        } else if self
            .cache_write_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method))
        {
            Some(CacheOperationKind::Write)
        } else if self
            .cache_invalidate_methods
            .iter()
            .any(|m| m.eq_ignore_ascii_case(method))
        {
            Some(CacheOperationKind::Invalidate)
        } else {
            None
        }
    }

    pub fn classify_cache_engine_from_type(&self, type_name: &str) -> Option<CacheEngineKind> {
        if self.cache_type_engines.is_empty() {
            return None;
        }
        let lower = type_name.to_ascii_lowercase();
        for &(needle, engine) in self.cache_type_engines {
            if let Some(suf) = needle.strip_prefix('*') {
                if lower.ends_with(suf) {
                    return Some(engine);
                }
            } else if lower.contains(needle) {
                return Some(engine);
            }
        }
        None
    }

    pub fn classify_cache_engine_from_receiver(&self, receiver: &str) -> Option<CacheEngineKind> {
        classify_cache_engine_from_receiver_table(self.cache_receiver_engines, receiver)
    }

    pub fn classify_cqrs_handler_annotation(
        &self,
        attr: &str,
    ) -> Option<(Option<CqrsMessageRole>, &'static str)> {
        let lower = attr.to_ascii_lowercase();
        for &(needle, role, fw) in self.cqrs_handler_annotations {
            if lower.contains(needle) {
                return Some((role, fw));
            }
        }
        None
    }

    pub fn classify_cqrs_contract_text(
        &self,
        contracts: &str,
    ) -> Option<(Option<CqrsMessageRole>, &'static str)> {
        for &(needle, role, fw) in self.cqrs_contract_markers {
            if contracts.contains(needle) {
                return Some((role, fw));
            }
        }
        None
    }

    #[inline]
    pub fn is_cqrs_handler_method_name(&self, short_name: &str) -> bool {
        self.cqrs_handler_methods.contains(&short_name)
    }

    pub fn is_non_cqrs_framework_handler(&self, type_name: &str) -> bool {
        let lower = type_name.to_ascii_lowercase();
        self.cqrs_ignored_handler_suffixes
            .iter()
            .any(|suf| lower.ends_with(suf))
    }

    pub fn is_ignored_cqrs_param_type(&self, clean_type: &str) -> bool {
        let lower = clean_type.to_ascii_lowercase();
        self.cqrs_ignored_param_types.contains(&lower.as_str())
    }

    pub fn is_transaction_pipeline_behavior(&self, type_name: &str, contracts: &str) -> bool {
        if self.tx_pipeline_contracts.is_empty()
            || !self
                .tx_pipeline_contracts
                .iter()
                .any(|c| contracts.contains(c))
        {
            return false;
        }
        let lower = type_name.to_ascii_lowercase();
        lower.contains("transaction") || lower.contains("unitofwork")
    }

    pub fn is_orm_collection_type(&self, raw_type: &str) -> bool {
        self.orm_collection_markers
            .iter()
            .any(|m| raw_type.contains(m))
    }

    pub fn is_orm_primary_key(&self, member_name: &str, entity_name: &str, attrs: &[&str]) -> bool {
        if member_name.eq_ignore_ascii_case("id")
            || member_name.eq_ignore_ascii_case(&format!("{entity_name}Id"))
        {
            return true;
        }
        attrs.iter().any(|a| {
            let l = a.to_ascii_lowercase();
            self.orm_pk_annotations
                .iter()
                .any(|p| l == *p || l.contains(p))
        })
    }

    pub fn is_orm_nullable(&self, raw_type: &str, attrs: &[&str]) -> bool {
        if attrs.iter().any(|a| {
            let l = a.to_ascii_lowercase();
            self.orm_required_annotations.iter().any(|r| l.contains(r))
        }) {
            return false;
        }
        let lower = raw_type.to_ascii_lowercase();
        const OPT_PREFIXES: &[&str] = &["Optional[", "Option<"];
        const NULL_UNIONS: &[&str] = &["| null", "| undefined"];
        raw_type.ends_with('?')
            || OPT_PREFIXES.iter().any(|p| raw_type.starts_with(p))
            || NULL_UNIONS.iter().any(|u| lower.contains(u))
    }

    pub fn is_orm_unique(&self, attrs: &[&str]) -> bool {
        attrs.iter().any(|a| {
            let l = a.to_ascii_lowercase();
            self.orm_unique_annotations.iter().any(|u| l.contains(u))
        })
    }

    pub fn has_orm_fk_attribute(&self, attrs: &[&str]) -> bool {
        attrs.iter().any(|a| {
            let l = a.to_ascii_lowercase();
            self.orm_fk_annotations.iter().any(|f| l.contains(f))
        })
    }

    pub fn is_orm_write_method(&self, short: &str) -> bool {
        if self.orm_write_verbs.is_empty() {
            return crate::lexicon::is_orm_write_verb(short);
        }
        let word = crate::lexicon::leading_ident_word(short);
        self.orm_write_verbs
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&word))
    }

    pub fn is_orm_read_method(&self, short: &str) -> bool {
        if self.orm_read_verbs.is_empty() {
            return crate::lexicon::is_orm_read_verb(short);
        }
        let word = crate::lexicon::leading_ident_word(short);
        self.orm_read_verbs
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&word))
    }
}

impl Default for &'static LanguageSemanticProfile {
    #[inline]
    fn default() -> Self {
        &LanguageSemanticProfile::EMPTY
    }
}

/// Classifies a cache receiver expression against a declarative `(pattern, CacheEngineKind)` table.
///
/// Rejects ALL_CAPS module constants (e.g. `_PROMPT_CACHE_AFFINITY`) and non-cache property nouns
/// (e.g. `cache_creation`, `cache_profiles`), while matching exact receivers (`_cache`, `redis_client`)
/// and compound cache suffixes (`redisCache`, `contributorCache`, `user_cache`).
pub fn classify_cache_engine_from_receiver_table(
    table: &[(&str, CacheEngineKind)],
    receiver: &str,
) -> Option<CacheEngineKind> {
    if table.is_empty() {
        return None;
    }
    let leaf = receiver
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(receiver)
        .trim();
    if leaf.is_empty() {
        return None;
    }
    let has_alpha = leaf.bytes().any(|b| b.is_ascii_alphabetic());
    let has_lower = leaf.bytes().any(|b| b.is_ascii_lowercase());
    if has_alpha && !has_lower && leaf.contains('_') {
        return None;
    }
    for &(pattern, engine) in table {
        if pattern.eq_ignore_ascii_case(receiver) || pattern.eq_ignore_ascii_case(leaf) {
            return Some(engine);
        }
    }
    let norm: String = leaf
        .chars()
        .filter(|c| *c != '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if norm.is_empty() {
        return None;
    }
    for &(pattern, engine) in table {
        let pat_norm: String = pattern
            .chars()
            .filter(|c| *c != '_' && *c != ':')
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if !pat_norm.is_empty() && norm == pat_norm {
            return Some(engine);
        }
    }
    let mut suffix_engine: Option<CacheEngineKind> = None;
    let mut specific_engine: Option<CacheEngineKind> = None;
    for &(pattern, engine) in table {
        let pat_norm: String = pattern
            .chars()
            .filter(|c| *c != '_' && *c != ':')
            .map(|c| c.to_ascii_lowercase())
            .collect();
        if pat_norm.len() < 4 {
            continue;
        }
        if norm.ends_with(&pat_norm) {
            suffix_engine = Some(engine);
        }
        if engine != CacheEngineKind::Memory && norm.contains(&pat_norm) {
            specific_engine = Some(engine);
        }
    }
    suffix_engine.map(|fallback| specific_engine.unwrap_or(fallback))
}
