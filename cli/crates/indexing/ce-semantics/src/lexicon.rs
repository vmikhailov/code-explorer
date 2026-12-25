//! Externalized semantic lookup tables and catalog rules loaded once in `LazyLock`.

use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::LazyLock;

const SEMANTIC_LEXICON_RAW: &str = include_str!("semantic_lexicon.txt");
const CLOUD_CATALOG_RAW: &str = include_str!("cloud_catalog.txt");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatchMode {
    Exact,
    Prefix,
    Suffix,
    Contains,
}

impl MatchMode {
    fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "exact" => Some(Self::Exact),
            "prefix" => Some(Self::Prefix),
            "ends_with" => Some(Self::Suffix),
            "contains" => Some(Self::Contains),
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn matches(self, haystack: &str, pattern: &str) -> bool {
        match self {
            Self::Exact => haystack == pattern,
            Self::Prefix => haystack.starts_with(pattern),
            Self::Suffix => haystack.ends_with(pattern),
            Self::Contains => haystack.contains(pattern),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PatternRule {
    pub mode: MatchMode,
    pub pattern: &'static str,
    pub value: &'static str,
}

impl PatternRule {
    #[inline]
    pub(crate) fn matches(self, haystack: &str) -> bool {
        self.mode.matches(haystack, self.pattern)
    }
}

#[inline]
pub(crate) fn first_rule_match(rules: &[PatternRule], haystack: &str) -> Option<&'static str> {
    rules
        .iter()
        .find(|rule| rule.matches(haystack))
        .map(|rule| rule.value)
}

#[inline]
pub(crate) fn matches_glob_token(pattern: &str, text: &str) -> bool {
    let lead = pattern.starts_with('*');
    let trail = pattern.ends_with('*');
    let inner = pattern.trim_matches('*');
    match (lead, trail) {
        (true, true) => text.contains(inner),
        (false, true) => text.starts_with(inner),
        (true, false) => text.ends_with(inner),
        (false, false) => text == inner,
    }
}

pub(crate) type Sections = FxHashMap<&'static str, Vec<&'static str>>;

static SEMANTIC_SECTIONS: LazyLock<Sections> =
    LazyLock::new(|| parse_ini_sections(SEMANTIC_LEXICON_RAW));

static CLOUD_SECTIONS: LazyLock<Sections> =
    LazyLock::new(|| parse_ini_sections(CLOUD_CATALOG_RAW));

pub(crate) fn parse_ini_sections(raw: &'static str) -> Sections {
    let mut sections: Sections = FxHashMap::default();
    let mut current: &'static str = "";
    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current = name.trim();
            sections.entry(current).or_default();
        } else if !current.is_empty() {
            sections.entry(current).or_default().push(line);
        }
    }
    sections
}

fn leak_slice<T>(vec: Vec<T>) -> &'static [T] {
    Box::leak(vec.into_boxed_slice())
}

pub(crate) fn words_set(sections: &Sections, name: &str) -> FxHashSet<&'static str> {
    let mut set = FxHashSet::default();
    if let Some(lines) = sections.get(name) {
        for line in lines {
            for word in line.split_whitespace() {
                set.insert(word);
            }
        }
    }
    set
}

pub(crate) fn words_list(sections: &Sections, name: &str) -> &'static [&'static str] {
    let mut items = Vec::new();
    if let Some(lines) = sections.get(name) {
        for line in lines {
            for word in line.split_whitespace() {
                items.push(word);
            }
        }
    }
    leak_slice(items)
}

fn raw_lines(sections: &Sections, name: &str) -> &'static [&'static str] {
    let items = sections.get(name).cloned().unwrap_or_default();
    leak_slice(items)
}

fn kv_map(sections: &Sections, name: &str) -> FxHashMap<&'static str, &'static str> {
    let mut map = FxHashMap::default();
    if let Some(lines) = sections.get(name) {
        for line in lines {
            if let Some((k, v)) = line.split_once('=') {
                map.insert(k.trim(), v.trim());
            }
        }
    }
    map
}

fn pattern_rules(sections: &Sections, name: &str) -> &'static [PatternRule] {
    let mut rules = Vec::new();
    if let Some(lines) = sections.get(name) {
        for line in lines {
            let parsed = if line.contains('|') {
                let mut parts = line.splitn(3, '|').map(str::trim);
                (parts.next(), parts.next(), parts.next())
            } else {
                let mut parts = line.split_whitespace();
                (parts.next(), parts.next(), parts.next())
            };
            if let (Some(mode_s), Some(pattern), Some(value)) = parsed
                && let Some(mode) = MatchMode::parse(mode_s)
            {
                rules.push(PatternRule {
                    mode,
                    pattern,
                    value,
                });
            }
        }
    }
    leak_slice(rules)
}

fn callee_arg_map(sections: &Sections, name: &str) -> FxHashMap<(&'static str, usize), &'static str> {
    let mut map = FxHashMap::default();
    if let Some(lines) = sections.get(name) {
        for line in lines {
            let mut parts = line.split_whitespace();
            if let (Some(callee), Some(idx_s), Some(nature)) =
                (parts.next(), parts.next(), parts.next())
                && let Ok(idx) = idx_s.parse::<usize>()
            {
                map.insert((callee, idx), nature);
            }
        }
    }
    map
}

pub(crate) struct AstHttpLexicon {
    pub non_service_hosts: FxHashSet<&'static str>,
    pub non_service_host_prefixes: &'static [&'static str],
    pub non_service_host_suffixes: &'static [&'static str],
    pub ambiguous_http_verbs: FxHashSet<&'static str>,
    pub http_receiver_hints: &'static [&'static str],
    pub declarative_sdk_schemes: FxHashSet<&'static str>,
}

impl AstHttpLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            non_service_hosts: words_set(s, "non_service_hosts"),
            non_service_host_prefixes: words_list(s, "non_service_host_prefixes"),
            non_service_host_suffixes: words_list(s, "non_service_host_suffixes"),
            ambiguous_http_verbs: words_set(s, "ambiguous_http_verbs"),
            http_receiver_hints: words_list(s, "http_receiver_hints"),
            declarative_sdk_schemes: words_set(s, "declarative_sdk_schemes"),
        }
    }
}

struct ExternalServiceNoiseLexicon {
    exact: FxHashSet<&'static str>,
    prefixes: &'static [&'static str],
    suffixes: &'static [&'static str],
    case_suffixes: &'static [&'static str],
}

impl ExternalServiceNoiseLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            exact: words_set(s, "external_service_noise_exact"),
            prefixes: words_list(s, "external_service_noise_prefixes"),
            suffixes: words_list(s, "external_service_noise_suffixes"),
            case_suffixes: words_list(s, "external_service_noise_case_suffixes"),
        }
    }
}

pub(crate) struct AstCallLiteralLexicon {
    pub decorator_roles: FxHashMap<&'static str, &'static str>,
    pub method_roles: FxHashMap<&'static str, &'static str>,
    pub event_methods: FxHashSet<&'static str>,
    pub nature_callees: FxHashMap<(&'static str, usize), &'static str>,
    pub nature_keywords: &'static [PatternRule],
}

impl AstCallLiteralLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            decorator_roles: kv_map(s, "call_literal_decorator_roles"),
            method_roles: kv_map(s, "call_literal_method_roles"),
            event_methods: words_set(s, "call_literal_event_methods"),
            nature_callees: callee_arg_map(s, "call_literal_nature_callees"),
            nature_keywords: pattern_rules(s, "call_literal_nature_keywords"),
        }
    }
}

pub(crate) struct AstRawVarLexicon {
    pub config_substrings: &'static [&'static str],
    pub config_words: FxHashSet<&'static str>,
    pub config_inits: &'static [&'static str],
    pub etl_words: FxHashSet<&'static str>,
    pub sql_leads: FxHashSet<&'static str>,
}

impl AstRawVarLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            config_substrings: words_list(s, "raw_var_config_substrings"),
            config_words: words_set(s, "raw_var_config_words"),
            config_inits: words_list(s, "raw_var_config_inits"),
            etl_words: words_set(s, "raw_var_etl_words"),
            sql_leads: words_set(s, "raw_var_sql_leads"),
        }
    }
}

pub(crate) struct FluentLexicon {
    pub ds_packages: &'static [&'static str],
    pub write_terminals: FxHashSet<&'static str>,
    pub read_terminals: FxHashSet<&'static str>,
    pub non_table_types: FxHashSet<&'static str>,
    pub msg_packages: &'static [&'static str],
}

impl FluentLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            ds_packages: words_list(s, "fluent_ds_packages"),
            write_terminals: words_set(s, "fluent_write_terminals"),
            read_terminals: words_set(s, "fluent_read_terminals"),
            non_table_types: words_set(s, "fluent_non_table_types"),
            msg_packages: words_list(s, "fluent_msg_packages"),
        }
    }
}

pub(crate) struct CanonicalLexicon {
    pub route_param_types: FxHashMap<&'static str, &'static str>,
    pub dsn_engine_aliases: FxHashMap<&'static str, &'static str>,
    pub expr_prefixes: &'static [&'static str],
    pub non_topic_expr_tokens: FxHashSet<&'static str>,
}

impl CanonicalLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            route_param_types: kv_map(s, "route_param_types"),
            dsn_engine_aliases: kv_map(s, "dsn_engine_aliases"),
            expr_prefixes: words_list(s, "template_expr_prefixes"),
            non_topic_expr_tokens: words_set(s, "non_topic_expr_tokens"),
        }
    }
}

pub(crate) struct BridgeOntologyLexicon {
    pub type_kinds: FxHashMap<&'static str, &'static str>,
    pub function_kinds: FxHashMap<&'static str, &'static str>,
    pub member_kinds: FxHashMap<&'static str, &'static str>,
    pub literal_kinds: FxHashMap<&'static str, &'static str>,
    pub call_literal_roles: FxHashMap<&'static str, &'static str>,
}

impl BridgeOntologyLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            type_kinds: kv_map(s, "type_kinds"),
            function_kinds: kv_map(s, "function_kinds"),
            member_kinds: kv_map(s, "member_kinds"),
            literal_kinds: kv_map(s, "literal_kinds"),
            call_literal_roles: kv_map(s, "call_literal_roles"),
        }
    }
}

pub(crate) struct BridgeDbLexicon {
    pub visibility_kinds: FxHashMap<&'static str, &'static str>,
    pub conn_str_engines: &'static [PatternRule],
    pub non_db_conn_str_values: &'static [PatternRule],
    pub non_db_conn_str_keys: &'static [&'static str],
    pub cache_invalidate_method_tokens: &'static [&'static str],
    pub db_package_engines: &'static [PatternRule],
    pub generic_orm_db_names: FxHashSet<&'static str>,
    pub primitive_types: FxHashSet<&'static str>,
}

impl BridgeDbLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            visibility_kinds: kv_map(s, "visibility_kinds"),
            conn_str_engines: pattern_rules(s, "conn_str_engines"),
            non_db_conn_str_values: pattern_rules(s, "non_db_conn_str_values"),
            non_db_conn_str_keys: words_list(s, "non_db_conn_str_keys"),
            cache_invalidate_method_tokens: words_list(s, "cache_invalidate_method_tokens"),
            db_package_engines: pattern_rules(s, "db_package_engines"),
            generic_orm_db_names: words_set(s, "generic_orm_db_names"),
            primitive_types: words_set(s, "primitive_types"),
        }
    }
}

pub(crate) struct BridgeRoleLexicon {
    pub field_sensitivity: &'static [PatternRule],
    pub param_nature_rules: &'static [PatternRule],
    pub entrypoint_roles: &'static [PatternRule],
    pub placeholder_project_names: FxHashSet<&'static str>,
    pub generic_project_folders: FxHashSet<&'static str>,
    pub browser_storage_packages: FxHashSet<&'static str>,
    pub env_access_prefixes: &'static [&'static str],
}

impl BridgeRoleLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            field_sensitivity: pattern_rules(s, "field_sensitivity"),
            param_nature_rules: pattern_rules(s, "param_nature_rules"),
            entrypoint_roles: pattern_rules(s, "entrypoint_roles"),
            placeholder_project_names: words_set(s, "placeholder_project_names"),
            generic_project_folders: words_set(s, "generic_project_folders"),
            browser_storage_packages: words_set(s, "browser_storage_packages"),
            env_access_prefixes: words_list(s, "env_access_prefixes"),
        }
    }
}

pub(crate) struct BridgeServiceLexicon {
    pub stem_env_prefixes: &'static [&'static str],
    pub stem_role_prefixes: &'static [&'static str],
    pub stem_suffixes: &'static [&'static str],
    pub generic_service_stems: FxHashSet<&'static str>,
    pub explicit_service_affixes: &'static [&'static str],
}

impl BridgeServiceLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            stem_env_prefixes: words_list(s, "service_stem_env_prefixes"),
            stem_role_prefixes: words_list(s, "service_stem_role_prefixes"),
            stem_suffixes: words_list(s, "service_stem_suffixes"),
            generic_service_stems: words_set(s, "generic_service_stems"),
            explicit_service_affixes: words_list(s, "explicit_service_affixes"),
        }
    }
}

pub(crate) struct BridgeMiscLexicon {
    pub config_db_key_markers: &'static [&'static str],
    pub config_db_generic_leaves: FxHashSet<&'static str>,
    pub generated_source_markers: &'static [&'static str],
    pub uast_wrapper_types: FxHashSet<&'static str>,
    pub uast_non_domain_types: FxHashSet<&'static str>,
    pub event_base_type_names: FxHashSet<&'static str>,
    pub event_publisher_method_tokens: &'static [&'static str],
}

impl BridgeMiscLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            config_db_key_markers: words_list(s, "config_db_key_markers"),
            config_db_generic_leaves: words_set(s, "config_db_generic_leaves"),
            generated_source_markers: raw_lines(s, "generated_source_markers"),
            uast_wrapper_types: words_set(s, "uast_wrapper_types"),
            uast_non_domain_types: words_set(s, "uast_non_domain_types"),
            event_base_type_names: words_set(s, "event_base_type_names"),
            event_publisher_method_tokens: words_list(s, "event_publisher_method_tokens"),
        }
    }
}

pub(crate) struct VocabLexicon {
    pub default_ignore_dirs: &'static [&'static str],
    pub predicate_linear_scan_methods: &'static [&'static str],
    pub bounded_source_suffixes: &'static [&'static str],
    pub unpartitioned_lookup_suffixes: &'static [&'static str],
    pub unpartitioned_global_tokens: &'static [&'static str],
}

impl VocabLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            default_ignore_dirs: words_list(s, "default_ignore_dirs"),
            predicate_linear_scan_methods: words_list(s, "predicate_linear_scan_methods"),
            bounded_source_suffixes: words_list(s, "bounded_source_suffixes"),
            unpartitioned_lookup_suffixes: words_list(s, "unpartitioned_lookup_suffixes"),
            unpartitioned_global_tokens: words_list(s, "unpartitioned_global_tokens"),
        }
    }
}

pub(crate) struct UastLexicon {
    pub builtin_type_keywords: FxHashSet<&'static str>,
    pub callback_scope_methods: FxHashSet<&'static str>,
    pub callback_hop_methods: FxHashSet<&'static str>,
}

impl UastLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            builtin_type_keywords: words_set(s, "uast_builtin_type_keywords"),
            callback_scope_methods: words_set(s, "callback_scope_methods"),
            callback_hop_methods: words_set(s, "callback_hop_methods"),
        }
    }
}

pub(crate) struct UriLexicon {
    pub remote_rpc_schemes: FxHashSet<&'static str>,
    pub local_hosts: FxHashSet<&'static str>,
    pub local_prefixes: &'static [&'static str],
    pub local_suffixes: &'static [&'static str],
    pub authority_schemes: FxHashSet<&'static str>,
}

impl UriLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            remote_rpc_schemes: words_set(s, "uri_remote_rpc_schemes"),
            local_hosts: words_set(s, "uri_local_hosts"),
            local_prefixes: words_list(s, "uri_local_prefixes"),
            local_suffixes: words_list(s, "uri_local_suffixes"),
            authority_schemes: words_set(s, "uri_authority_schemes"),
        }
    }
}

pub(crate) struct FluentMsgLexicon {
    pub send_methods: FxHashSet<&'static str>,
    pub topic_methods: FxHashSet<&'static str>,
    pub recv_hints: &'static [&'static str],
}

impl FluentMsgLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            send_methods: words_set(s, "fluent_msg_send_methods"),
            topic_methods: words_set(s, "fluent_msg_topic_methods"),
            recv_hints: words_list(s, "fluent_msg_recv_hints"),
        }
    }
}

struct IndexingTokenLexicon {
    bool_or_null_literal_tokens: FxHashSet<&'static str>,
    anonymous_policy_tokens: FxHashSet<&'static str>,
    type_route_prefix_attrs: FxHashSet<&'static str>,
    probe_endpoint_paths: FxHashSet<&'static str>,
}

impl IndexingTokenLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            bool_or_null_literal_tokens: words_set(s, "bool_or_null_literal_tokens"),
            anonymous_policy_tokens: words_set(s, "anonymous_policy_tokens"),
            type_route_prefix_attrs: words_set(s, "type_route_prefix_attrs"),
            probe_endpoint_paths: words_set(s, "probe_endpoint_paths"),
        }
    }
}

struct WorkspaceScopeLexicon {
    container_or_support_top_dirs: FxHashSet<&'static str>,
    rust_stdlib_crate_roots: FxHashSet<&'static str>,
    rust_intra_crate_roots: FxHashSet<&'static str>,
    self_or_base_receivers: FxHashSet<&'static str>,
}

impl WorkspaceScopeLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            container_or_support_top_dirs: words_set(s, "container_or_support_top_dirs"),
            rust_stdlib_crate_roots: words_set(s, "rust_stdlib_crate_roots"),
            rust_intra_crate_roots: words_set(s, "rust_intra_crate_roots"),
            self_or_base_receivers: words_set(s, "self_or_base_receivers"),
        }
    }
}

pub(crate) struct CloudCatalog {
    pub external_rules: &'static [PatternRule],
    pub database_rules: &'static [PatternRule],
}

impl CloudCatalog {
    fn load(s: &Sections) -> Self {
        Self {
            external_rules: pattern_rules(s, "external"),
            database_rules: pattern_rules(s, "database"),
        }
    }
}

static AST_HTTP: LazyLock<AstHttpLexicon> =
    LazyLock::new(|| AstHttpLexicon::load(&SEMANTIC_SECTIONS));
static AST_CALL_LITERAL: LazyLock<AstCallLiteralLexicon> =
    LazyLock::new(|| AstCallLiteralLexicon::load(&SEMANTIC_SECTIONS));
static AST_RAW_VAR: LazyLock<AstRawVarLexicon> =
    LazyLock::new(|| AstRawVarLexicon::load(&SEMANTIC_SECTIONS));
static FLUENT: LazyLock<FluentLexicon> =
    LazyLock::new(|| FluentLexicon::load(&SEMANTIC_SECTIONS));
static CANONICAL: LazyLock<CanonicalLexicon> =
    LazyLock::new(|| CanonicalLexicon::load(&SEMANTIC_SECTIONS));
static BRIDGE_ONTOLOGY: LazyLock<BridgeOntologyLexicon> =
    LazyLock::new(|| BridgeOntologyLexicon::load(&SEMANTIC_SECTIONS));
static BRIDGE_DB: LazyLock<BridgeDbLexicon> =
    LazyLock::new(|| BridgeDbLexicon::load(&SEMANTIC_SECTIONS));
static BRIDGE_ROLE: LazyLock<BridgeRoleLexicon> =
    LazyLock::new(|| BridgeRoleLexicon::load(&SEMANTIC_SECTIONS));
static BRIDGE_SERVICE: LazyLock<BridgeServiceLexicon> =
    LazyLock::new(|| BridgeServiceLexicon::load(&SEMANTIC_SECTIONS));
static BRIDGE_MISC: LazyLock<BridgeMiscLexicon> =
    LazyLock::new(|| BridgeMiscLexicon::load(&SEMANTIC_SECTIONS));
static VOCAB: LazyLock<VocabLexicon> =
    LazyLock::new(|| VocabLexicon::load(&SEMANTIC_SECTIONS));
static CLOUD_CATALOG: LazyLock<CloudCatalog> =
    LazyLock::new(|| CloudCatalog::load(&CLOUD_SECTIONS));
static UAST: LazyLock<UastLexicon> = LazyLock::new(|| UastLexicon::load(&SEMANTIC_SECTIONS));
static URI: LazyLock<UriLexicon> = LazyLock::new(|| UriLexicon::load(&SEMANTIC_SECTIONS));
static FLUENT_MSG: LazyLock<FluentMsgLexicon> =
    LazyLock::new(|| FluentMsgLexicon::load(&SEMANTIC_SECTIONS));
static INDEXING_TOKENS: LazyLock<IndexingTokenLexicon> =
    LazyLock::new(|| IndexingTokenLexicon::load(&SEMANTIC_SECTIONS));
static WORKSPACE_SCOPE_TOKENS: LazyLock<WorkspaceScopeLexicon> =
    LazyLock::new(|| WorkspaceScopeLexicon::load(&SEMANTIC_SECTIONS));
static TEST_PATH_LEXICON: LazyLock<TestPathLexicon> =
    LazyLock::new(|| TestPathLexicon::load(&SEMANTIC_SECTIONS));
static DOCS_EXAMPLE_PATH_LEXICON: LazyLock<DocsExamplePathLexicon> =
    LazyLock::new(|| DocsExamplePathLexicon::load(&SEMANTIC_SECTIONS));
static NOISE_FILTER: LazyLock<NoiseFilterLexicon> =
    LazyLock::new(|| NoiseFilterLexicon::load(&SEMANTIC_SECTIONS));
static NETWORK_HYGIENE: LazyLock<NetworkHygieneLexicon> =
    LazyLock::new(|| NetworkHygieneLexicon::load(&SEMANTIC_SECTIONS));

struct TestPathLexicon {
    generic_test_dirs: FxHashSet<&'static str>,
    generic_test_dir_suffixes: &'static [&'static str],
    generic_test_dir_case_suffixes: &'static [&'static str],
    sample_or_example_dirs: FxHashSet<&'static str>,
    sample_or_example_dir_suffixes: &'static [&'static str],
    sample_or_example_dir_prefixes: &'static [&'static str],
}

impl TestPathLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            generic_test_dirs: words_set(s, "generic_test_dirs"),
            generic_test_dir_suffixes: words_list(s, "generic_test_dir_suffixes"),
            generic_test_dir_case_suffixes: words_list(s, "generic_test_dir_case_suffixes"),
            sample_or_example_dirs: words_set(s, "sample_or_example_dirs"),
            sample_or_example_dir_suffixes: words_list(s, "sample_or_example_dir_suffixes"),
            sample_or_example_dir_prefixes: words_list(s, "sample_or_example_dir_prefixes"),
        }
    }
}

struct DocsExamplePathLexicon {
    example_pkg_parents: FxHashSet<&'static str>,
    docs_dirs: FxHashSet<&'static str>,
    docs_or_example_dirs: FxHashSet<&'static str>,
    non_sample_docs_example_dirs: FxHashSet<&'static str>,
    docs_script_config_dirs: FxHashSet<&'static str>,
    docs_script_config_name_tokens: &'static [&'static str],
}

impl DocsExamplePathLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            example_pkg_parents: words_set(s, "example_pkg_parents"),
            docs_dirs: words_set(s, "docs_dirs"),
            docs_or_example_dirs: words_set(s, "docs_or_example_dirs"),
            non_sample_docs_example_dirs: words_set(s, "non_sample_docs_example_dirs"),
            docs_script_config_dirs: words_set(s, "docs_script_config_dirs"),
            docs_script_config_name_tokens: words_list(s, "docs_script_config_name_tokens"),
        }
    }
}

struct NoiseFilterLexicon {
    explicit_memory_cache_receivers: FxHashSet<&'static str>,
    db_canonical_merge_aliases: FxHashMap<&'static str, &'static str>,
    primitive_message_noise: FxHashSet<&'static str>,
    mime_type_routes: FxHashSet<&'static str>,
    android_intent_noise_prefixes: &'static [&'static str],
    test_db_name_suffixes: &'static [&'static str],
}

impl NoiseFilterLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            explicit_memory_cache_receivers: words_set(s, "explicit_memory_cache_receivers"),
            db_canonical_merge_aliases: kv_map(s, "db_canonical_merge_aliases"),
            primitive_message_noise: words_set(s, "primitive_message_noise"),
            mime_type_routes: words_set(s, "mime_type_routes"),
            android_intent_noise_prefixes: words_list(s, "android_intent_noise_prefixes"),
            test_db_name_suffixes: words_list(s, "test_db_name_suffixes"),
        }
    }
}

struct NetworkHygieneLexicon {
    passive_metadata_files: FxHashSet<&'static str>,
    passive_metadata_exts: &'static [&'static str],
    passive_metadata_dirs: FxHashSet<&'static str>,
    private_local_host_prefixes: &'static [&'static str],
    private_local_host_suffixes: &'static [&'static str],
}

impl NetworkHygieneLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            passive_metadata_files: words_set(s, "passive_metadata_files"),
            passive_metadata_exts: words_list(s, "passive_metadata_exts"),
            passive_metadata_dirs: words_set(s, "passive_metadata_dirs"),
            private_local_host_prefixes: words_list(s, "private_local_host_prefixes"),
            private_local_host_suffixes: words_list(s, "private_local_host_suffixes"),
        }
    }
}

struct TopologyHostLexicon {
    disallowed_loopback_hosts: FxHashSet<&'static str>,
    loopback_hosts: FxHashSet<&'static str>,
    generic_host_tokens: FxHashSet<&'static str>,
    common_tlds_or_envs: FxHashSet<&'static str>,
    config_host_prefixes: FxHashSet<&'static str>,
    internal_host_suffixes: FxHashSet<&'static str>,
}

impl TopologyHostLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            disallowed_loopback_hosts: words_set(s, "disallowed_loopback_hosts"),
            loopback_hosts: words_set(s, "loopback_hosts"),
            generic_host_tokens: words_set(s, "generic_host_tokens"),
            common_tlds_or_envs: words_set(s, "common_tlds_or_envs"),
            config_host_prefixes: words_set(s, "config_host_prefixes"),
            internal_host_suffixes: words_set(s, "internal_host_suffixes"),
        }
    }
}

struct IndexingCodeLexicon {
    orm_write_verbs: FxHashSet<&'static str>,
    orm_read_verbs: FxHashSet<&'static str>,
    trivial_numeric_literals: FxHashSet<&'static str>,
    parallel_batch_callees: FxHashSet<&'static str>,
    file_log_sink_callees: FxHashSet<&'static str>,
    file_log_sink_leaf_suffixes: &'static [&'static str],
    build_tool_scripts: FxHashSet<&'static str>,
}

impl IndexingCodeLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            orm_write_verbs: words_set(s, "orm_write_verbs"),
            orm_read_verbs: words_set(s, "orm_read_verbs"),
            trivial_numeric_literals: words_set(s, "trivial_numeric_literals"),
            parallel_batch_callees: words_set(s, "parallel_batch_callees"),
            file_log_sink_callees: words_set(s, "file_log_sink_callees"),
            file_log_sink_leaf_suffixes: words_list(s, "file_log_sink_leaf_suffixes"),
            build_tool_scripts: words_set(s, "build_tool_scripts"),
        }
    }
}

struct ProvenanceLexicon {
    non_value_ident_keywords: FxHashSet<&'static str>,
    http_client_callees: FxHashSet<&'static str>,
    http_client_receiver_hints: &'static [&'static str],
    config_getter_callees: FxHashSet<&'static str>,
    url_property_keys: FxHashSet<&'static str>,
    base_url_property_keys: FxHashSet<&'static str>,
    url_accessor_properties: FxHashSet<&'static str>,
}

impl ProvenanceLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            non_value_ident_keywords: words_set(s, "non_value_ident_keywords"),
            http_client_callees: words_set(s, "http_client_callees"),
            http_client_receiver_hints: words_list(s, "http_client_receiver_hints"),
            config_getter_callees: words_set(s, "config_getter_callees"),
            url_property_keys: words_set(s, "url_property_keys"),
            base_url_property_keys: words_set(s, "base_url_property_keys"),
            url_accessor_properties: words_set(s, "url_accessor_properties"),
        }
    }
}

struct DomainRuleLexicon {
    cqrs_query_tokens: FxHashSet<&'static str>,
    cqrs_command_tokens: FxHashSet<&'static str>,
    cqrs_event_tokens: FxHashSet<&'static str>,
    podman_compose_manifests: FxHashSet<&'static str>,
    broker_rabbitmq_host_suffixes: &'static [&'static str],
    broker_default_topic_suffixes: &'static [&'static str],
}

impl DomainRuleLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            cqrs_query_tokens: words_set(s, "cqrs_query_tokens"),
            cqrs_command_tokens: words_set(s, "cqrs_command_tokens"),
            cqrs_event_tokens: words_set(s, "cqrs_event_tokens"),
            podman_compose_manifests: words_set(s, "podman_compose_manifests"),
            broker_rabbitmq_host_suffixes: words_list(s, "broker_rabbitmq_host_suffixes"),
            broker_default_topic_suffixes: words_list(s, "broker_default_topic_suffixes"),
        }
    }
}

static EXTERNAL_SERVICE_NOISE: LazyLock<ExternalServiceNoiseLexicon> =
    LazyLock::new(|| ExternalServiceNoiseLexicon::load(&SEMANTIC_SECTIONS));
static TOPOLOGY_HOSTS: LazyLock<TopologyHostLexicon> =
    LazyLock::new(|| TopologyHostLexicon::load(&SEMANTIC_SECTIONS));
static INDEXING_CODE: LazyLock<IndexingCodeLexicon> =
    LazyLock::new(|| IndexingCodeLexicon::load(&SEMANTIC_SECTIONS));
static PROVENANCE_LEX: LazyLock<ProvenanceLexicon> =
    LazyLock::new(|| ProvenanceLexicon::load(&SEMANTIC_SECTIONS));
static DOMAIN_RULES: LazyLock<DomainRuleLexicon> =
    LazyLock::new(|| DomainRuleLexicon::load(&SEMANTIC_SECTIONS));

#[inline]
pub(crate) fn ast_http() -> &'static AstHttpLexicon {
    &AST_HTTP
}

#[inline]
pub(crate) fn ast_call_literal() -> &'static AstCallLiteralLexicon {
    &AST_CALL_LITERAL
}

#[inline]
pub(crate) fn ast_raw_var() -> &'static AstRawVarLexicon {
    &AST_RAW_VAR
}

#[inline]
pub(crate) fn fluent() -> &'static FluentLexicon {
    &FLUENT
}

#[inline]
pub(crate) fn canonical() -> &'static CanonicalLexicon {
    &CANONICAL
}

#[inline]
pub(crate) fn bridge_ontology() -> &'static BridgeOntologyLexicon {
    &BRIDGE_ONTOLOGY
}

#[inline]
pub(crate) fn bridge_db() -> &'static BridgeDbLexicon {
    &BRIDGE_DB
}

#[inline]
pub(crate) fn bridge_role() -> &'static BridgeRoleLexicon {
    &BRIDGE_ROLE
}

#[inline]
pub(crate) fn bridge_service() -> &'static BridgeServiceLexicon {
    &BRIDGE_SERVICE
}

#[inline]
pub(crate) fn bridge_misc() -> &'static BridgeMiscLexicon {
    &BRIDGE_MISC
}

#[inline]
pub(crate) fn vocab() -> &'static VocabLexicon {
    &VOCAB
}

#[inline]
pub(crate) fn cloud_catalog() -> &'static CloudCatalog {
    &CLOUD_CATALOG
}

#[inline]
pub(crate) fn uast() -> &'static UastLexicon {
    &UAST
}

#[inline]
pub(crate) fn uri() -> &'static UriLexicon {
    &URI
}

#[inline]
pub(crate) fn fluent_msg() -> &'static FluentMsgLexicon {
    &FLUENT_MSG
}

/// Returns `true` for boolean/null literal tokens (`true`, `false`, `null`, `none`, `nil`,
/// `undefined`, `nan`, case-insensitive).
#[inline]
pub fn is_bool_or_null_literal_token(s: &str) -> bool {
    let low = s.trim().to_ascii_lowercase();
    INDEXING_TOKENS
        .bool_or_null_literal_tokens
        .contains(low.as_str())
}

/// Returns `true` for anonymous/public authorization policy names (`allowanonymous`,
/// `permitall`, `public`, `anonymousallowed`, `allowany`, `anonymous`, case-insensitive).
#[inline]
pub fn is_anonymous_policy_token(s: &str) -> bool {
    let low = s.trim().to_ascii_lowercase();
    INDEXING_TOKENS
        .anonymous_policy_tokens
        .contains(low.as_str())
}

/// Returns `true` for type-level HTTP route/controller prefix attributes (`Route`,
/// `RequestMapping`, `Controller`, `RestController`, `Path`, `RoutePrefix`).
#[inline]
pub fn is_type_route_prefix_attr(short: &str) -> bool {
    INDEXING_TOKENS
        .type_route_prefix_attrs
        .contains(short.trim())
}

/// Returns `true` for health/readiness/liveness probe endpoint path tokens (`ping`, `health`,
/// `healthz`, `ready`, `readyz`, `live`, case-insensitive).
#[inline]
pub fn is_probe_endpoint_path(clean_path: &str) -> bool {
    let low = clean_path.trim().trim_matches('/').to_ascii_lowercase();
    INDEXING_TOKENS.probe_endpoint_paths.contains(low.as_str())
}

/// Returns `true` for workspace structural container/support top-level directory names (`src`,
/// `packages`, `crates`, `apps`, `services`, `tests`, `test`, `docs`, `lib`, case-insensitive).
#[inline]
pub fn is_container_or_support_top_dir(seg: &str) -> bool {
    let low = seg.trim().to_ascii_lowercase();
    WORKSPACE_SCOPE_TOKENS
        .container_or_support_top_dirs
        .contains(low.as_str())
}

/// Returns `true` for Rust stdlib/toolchain crate roots (`std`, `core`, `alloc`, `proc_macro`, `test`).
#[inline]
pub fn is_rust_stdlib_crate_root(ident: &str) -> bool {
    WORKSPACE_SCOPE_TOKENS
        .rust_stdlib_crate_roots
        .contains(ident.trim())
}

/// Returns `true` for Rust intra-crate module path roots (`crate`, `self`, `super`).
#[inline]
pub fn is_rust_intra_crate_root(ident: &str) -> bool {
    WORKSPACE_SCOPE_TOKENS
        .rust_intra_crate_roots
        .contains(ident.trim())
}

/// Returns `true` for implicit self/base call receivers (`self`, `Self`, `this`, `cls`, `me`,
/// `super`, `base`, `@this`).
#[inline]
pub fn is_self_or_base_receiver(recv: &str) -> bool {
    WORKSPACE_SCOPE_TOKENS
        .self_or_base_receivers
        .contains(recv.trim())
}

/// Extracts the leading lowercase alphanumeric identifier word (stopping at camelCase boundary).
pub fn leading_ident_word(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for ch in s.chars() {
        if !ch.is_ascii_alphanumeric() {
            break;
        }
        if prev_lower && ch.is_ascii_uppercase() {
            break;
        }
        prev_lower = ch.is_ascii_lowercase();
        out.push(ch.to_ascii_lowercase());
    }
    out
}

/// Returns `true` when an ORM/repository method name begins with a write verb (`save`, `update`,
/// `insert`, `delete`, `remove`, `upsert`).
#[inline]
pub fn is_orm_write_verb(short: &str) -> bool {
    let word = leading_ident_word(short);
    INDEXING_CODE.orm_write_verbs.contains(word.as_str())
}

/// Returns `true` when an ORM/repository method name begins with a read verb (`find`, `get`,
/// `count`, `exists`).
#[inline]
pub fn is_orm_read_verb(short: &str) -> bool {
    let word = leading_ident_word(short);
    INDEXING_CODE.orm_read_verbs.contains(word.as_str())
}

/// Returns `true` for trivial numeric constant literals (`0`, `1`, `2`, `-1`, `0.0`, `1.0`).
#[inline]
pub fn is_trivial_numeric_literal(s: &str) -> bool {
    INDEXING_CODE.trivial_numeric_literals.contains(s.trim())
}

/// Returns `true` for parallel/concurrent batch coordination calls (`Task.WhenAll`, `Promise.all`,
/// `Parallel.ForEach`, `asyncio.gather`, etc.) given `(receiver, method)`.
#[inline]
pub fn is_parallel_batch_call(recv: &str, meth: &str) -> bool {
    let r = recv.trim().to_ascii_lowercase();
    let m = meth.trim().to_ascii_lowercase();
    let key = format!("{r}.{m}");
    INDEXING_CODE.parallel_batch_callees.contains(key.as_str())
}

/// Returns `true` for dotted parallel/concurrent batch callees (e.g. `"Task.WhenAll"`,
/// `"Promise.all"`, `"asyncio.gather"`).
#[inline]
pub fn is_parallel_batch_callee(callee: &str) -> bool {
    let low = callee.trim().to_ascii_lowercase();
    INDEXING_CODE.parallel_batch_callees.contains(low.as_str())
}

/// Returns `true` for unspecified/IPv6-loopback placeholder hosts (`0.0.0.0`, `::1`, `[::1]`).
#[inline]
pub fn is_disallowed_loopback_host(host: &str) -> bool {
    let low = host.trim().to_ascii_lowercase();
    TOPOLOGY_HOSTS.disallowed_loopback_hosts.contains(low.as_str())
}

/// Returns `true` for any loopback host (`localhost`, `127.0.0.1`, `0.0.0.0`, `::1`, `[::1]`).
#[inline]
pub fn is_loopback_host(host: &str) -> bool {
    let low = host.trim().to_ascii_lowercase();
    TOPOLOGY_HOSTS.loopback_hosts.contains(low.as_str())
}

/// Returns `true` for generic non-descriptive external host placeholder tokens (`""`, `*`, `app`,
/// `api`, `svc`, `service`, loopback hosts, `unknown-service`).
#[inline]
pub fn is_generic_host_token(s: &str) -> bool {
    let low = s.trim().to_ascii_lowercase();
    low.is_empty() || TOPOLOGY_HOSTS.generic_host_tokens.contains(low.as_str())
}

/// Returns `true` for common domain TLDs and environment labels excluded when synthesizing
/// short service names from dotted hostnames.
#[inline]
pub fn is_common_tld_or_env(label: &str) -> bool {
    let low = label.trim().to_ascii_lowercase();
    TOPOLOGY_HOSTS.common_tlds_or_envs.contains(low.as_str())
}

/// Returns `true` for leading configuration namespace host labels (`environment`, `env`, `config`).
#[inline]
pub fn is_config_host_prefix(first_label: &str) -> bool {
    let low = first_label.trim().to_ascii_lowercase();
    TOPOLOGY_HOSTS.config_host_prefixes.contains(low.as_str())
}

/// Returns `true` for cluster-internal domain suffixes (`internal`, `local`, `svc`).
#[inline]
pub fn is_internal_host_suffix(last_label: &str) -> bool {
    let low = last_label.trim().to_ascii_lowercase();
    TOPOLOGY_HOSTS.internal_host_suffixes.contains(low.as_str())
}

/// Returns `true` when `(recv, method)` denotes a file-based logging sink (`error_log`,
/// `WriteTo.File`, `transports.File`, `pino.destination`, `*FileAppender`, `*FileHandler`, `*AddFile`).
pub fn is_file_log_sink_call(recv: &str, method: &str) -> bool {
    let r = recv.trim().to_ascii_lowercase();
    let m = method.trim().to_ascii_lowercase();
    if INDEXING_CODE.file_log_sink_callees.contains(m.as_str()) {
        return true;
    }
    if !r.is_empty() {
        let r_leaf = r.rsplit('.').next().unwrap_or(r.as_str());
        let pair = format!("{r_leaf}.{m}");
        if INDEXING_CODE.file_log_sink_callees.contains(pair.as_str()) {
            return true;
        }
    }
    INDEXING_CODE
        .file_log_sink_leaf_suffixes
        .iter()
        .any(|suf| m.ends_with(suf))
}

/// Returns `true` for CQRS message role indicator tokens (`query`, `command`, `cmd`, `event`,
/// `notification`, case-insensitive).
#[inline]
pub fn is_cqrs_role_token(tok: &str) -> bool {
    classify_cqrs_role_token(tok).is_some()
}

/// Maps a single normalized/raw token (`query`, `command`/`cmd`, `event`/`notification`) to its
/// canonical [`ce_ontology::CqrsMessageRole`].
#[inline]
pub fn classify_cqrs_role_token(tok: &str) -> Option<ce_ontology::CqrsMessageRole> {
    let low = tok.trim().to_ascii_lowercase();
    if DOMAIN_RULES.cqrs_query_tokens.contains(low.as_str()) {
        Some(ce_ontology::CqrsMessageRole::Query)
    } else if DOMAIN_RULES.cqrs_command_tokens.contains(low.as_str()) {
        Some(ce_ontology::CqrsMessageRole::Command)
    } else if DOMAIN_RULES.cqrs_event_tokens.contains(low.as_str()) {
        Some(ce_ontology::CqrsMessageRole::Event)
    } else {
        None
    }
}

/// Finds the first matching [`ce_ontology::CqrsMessageRole`] across a sequence of tokens.
pub fn classify_cqrs_role_tokens<'a>(
    tokens: impl IntoIterator<Item = &'a str>,
) -> Option<ce_ontology::CqrsMessageRole> {
    tokens.into_iter().find_map(classify_cqrs_role_token)
}

/// Returns `true` for Podman Compose manifest filenames (`podman-compose.yml`, `podman-compose.yaml`).
#[inline]
pub fn is_podman_compose_manifest(name: &str) -> bool {
    let fname = name.trim().rsplit(['/', '\\']).next().unwrap_or(name.trim());
    let low = fname.to_ascii_lowercase();
    DOMAIN_RULES.podman_compose_manifests.contains(low.as_str())
}

/// Classification of a messaging/broker-related config KV key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrokerConfigKvKind {
    RabbitMqHost,
    DefaultTopic {
        broker: Option<ce_ontology::BrokerKind>,
    },
}

/// Classifies broker configuration keys (`*.rabbitmq.host`, `*.default-topic`, `default-topic`).
pub fn classify_broker_config_kv(key: &str) -> Option<BrokerConfigKvKind> {
    let low = key.trim().to_ascii_lowercase();
    if DOMAIN_RULES
        .broker_rabbitmq_host_suffixes
        .iter()
        .any(|s| low.ends_with(s))
    {
        return Some(BrokerConfigKvKind::RabbitMqHost);
    }
    if DOMAIN_RULES
        .broker_default_topic_suffixes
        .iter()
        .any(|s| low == *s || low.ends_with(s))
    {
        let broker = low
            .split(['.', '-', '_'])
            .rev()
            .find_map(ce_ontology::BrokerKind::from_label);
        return Some(BrokerConfigKvKind::DefaultTopic { broker });
    }
    None
}

/// Returns `true` for standard build-tool and task-runner manifest scripts (`Makefile`,
/// `GNUmakefile`, `CMakeLists.txt`, `gulpfile.js`, `Gruntfile.js`, `Rakefile`, `Justfile`, etc.).
#[inline]
pub fn is_build_tool_script(name: &str) -> bool {
    let fname = name.trim().rsplit(['/', '\\']).next().unwrap_or(name.trim());
    INDEXING_CODE.build_tool_scripts.contains(fname)
}

/// Returns `true` for non-value literal keywords (`null`, `undefined`, `none`, `nil`, `true`, `false`).
#[inline]
pub fn is_non_value_ident_keyword(s: &str) -> bool {
    PROVENANCE_LEX
        .non_value_ident_keywords
        .contains(s.trim().to_ascii_lowercase().as_str())
}

/// Returns `true` when `callee` is an HTTP client method (typed `EndpointVerb` or `http_client_callees`).
#[inline]
pub fn is_http_client_callee(callee: &str) -> bool {
    if ce_ontology::EndpointVerb::from_token_ci(callee)
        .is_some_and(|v| !matches!(v, ce_ontology::EndpointVerb::Any | ce_ontology::EndpointVerb::All))
    {
        return true;
    }
    PROVENANCE_LEX
        .http_client_callees
        .contains(callee.trim().to_ascii_lowercase().as_str())
}

/// Returns `true` when a lowercase receiver expression identifies an HTTP client instance.
#[inline]
pub fn is_http_client_receiver(recv_lower: &str) -> bool {
    !recv_lower.is_empty()
        && PROVENANCE_LEX
            .http_client_receiver_hints
            .iter()
            .any(|h| recv_lower.contains(h))
}

/// Returns `true` when `callee` is a configuration/environment getter method (`get`, `getenv`, `getOrThrow`, ...).
#[inline]
pub fn is_config_getter_callee(callee: &str) -> bool {
    PROVENANCE_LEX
        .config_getter_callees
        .contains(callee.trim().to_ascii_lowercase().as_str())
}

/// Returns `true` for canonical URL/endpoint carrier property names (`url`, `baseURL`, `uri`, `href`, ...).
#[inline]
pub fn is_url_property_key(key: &str) -> bool {
    PROVENANCE_LEX
        .url_property_keys
        .contains(key.trim().to_ascii_lowercase().as_str())
}

/// Returns `true` for canonical HTTP client base-URL option keys (`baseURL`, `base_url`, `prefixUrl`).
#[inline]
pub fn is_base_url_property_key(key: &str) -> bool {
    PROVENANCE_LEX
        .base_url_property_keys
        .contains(key.trim().to_ascii_lowercase().as_str())
}

/// Returns `true` for WHATWG `URL` string-projection accessor properties (`href`, `origin`, `pathname`).
#[inline]
pub fn is_url_accessor_property(key: &str) -> bool {
    PROVENANCE_LEX
        .url_accessor_properties
        .contains(key.trim().to_ascii_lowercase().as_str())
}

/// Returns `true` when an `ExternalService` candidate name/host is config-key, placeholder,
/// member-access, version-string, or whitespace noise rather than a real external service.
pub fn is_external_service_noise(target: &str) -> bool {
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return true;
    }
    let no_v = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    if no_v.contains('.')
        && trimmed.parse::<std::net::Ipv4Addr>().is_err()
        && no_v
            .split('.')
            .all(|seg| !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()))
    {
        return true;
    }
    let lex = &*EXTERNAL_SERVICE_NOISE;
    if lex.case_suffixes.iter().any(|s| trimmed.ends_with(s)) {
        return true;
    }
    let low = trimmed.to_ascii_lowercase();
    lex.exact.contains(low.as_str())
        || lex.prefixes.iter().any(|p| low.starts_with(p))
        || lex.suffixes.iter().any(|s| low.ends_with(s))
}

/// Returns `true` when `rel_path` sits inside a language-agnostic test directory segment.
pub fn is_generic_test_dir(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/");
    let lex = &*TEST_PATH_LEXICON;
    norm.split('/').any(|raw_seg| {
        if raw_seg.len() > 5
            && lex
                .generic_test_dir_case_suffixes
                .iter()
                .any(|s| raw_seg.ends_with(s))
        {
            return true;
        }
        let seg = raw_seg.to_ascii_lowercase();
        lex.generic_test_dirs.contains(seg.as_str())
            || lex.generic_test_dir_suffixes.iter().any(|s| seg.ends_with(s))
    })
}

/// Returns `true` when `rel_path` sits inside a sample, example, demo, or playground folder,
/// avoiding Java/Kotlin package paths such as `com/example/...`.
pub fn is_sample_or_example_dir(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let lex = &*TEST_PATH_LEXICON;
    let mut prev: Option<&str> = None;
    for seg in lower.split('/') {
        // Inside JVM/Android source roots (`src/<sourceSet>/(java|kotlin|groovy|scala)/...`),
        // subsequent segments are reverse-DNS package namespaces (e.g. `com/google/samples/...`,
        // `org/springframework/samples/...`), never sample/example project folders.
        if (seg == "main" && prev == Some("src"))
            || (prev.is_some() && matches!(seg, "java" | "kotlin" | "groovy" | "scala"))
        {
            break;
        }
        if lex.sample_or_example_dirs.contains(seg)
            || lex
                .sample_or_example_dir_suffixes
                .iter()
                .any(|s| seg.ends_with(s))
            || lex
                .sample_or_example_dir_prefixes
                .iter()
                .any(|p| seg.starts_with(p))
        {
            return true;
        }
        if seg == "example" && !prev.is_some_and(|p| DOCS_EXAMPLE_PATH_LEXICON.example_pkg_parents.contains(p)) {
            return true;
        }
        if !seg.is_empty() {
            prev = Some(seg);
        }
    }
    false
}

/// Returns `true` when `rel_path` sits inside documentation, examples, tutorials, or playground dirs.
pub fn is_docs_or_example_dir(rel_path: &str) -> bool {
    if is_non_sample_docs_or_example_path(rel_path) {
        return true;
    }
    let lex = &*DOCS_EXAMPLE_PATH_LEXICON;
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let mut prev: Option<&str> = None;
    for seg in lower.split('/') {
        if (seg == "main" && prev == Some("src"))
            || (prev.is_some() && matches!(seg, "java" | "kotlin" | "groovy" | "scala"))
        {
            break;
        }
        if lex.docs_dirs.contains(seg) || lex.docs_or_example_dirs.contains(seg) {
            return true;
        }
        if !seg.is_empty() {
            prev = Some(seg);
        }
    }
    false
}

/// Returns `true` for docs/example/benchmark/e2e directories excluding `samples/`.
pub fn is_non_sample_docs_or_example_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    let lex = &*DOCS_EXAMPLE_PATH_LEXICON;
    let mut prev: Option<&str> = None;
    for seg in lower.split('/') {
        if (seg == "main" && prev == Some("src"))
            || (prev.is_some() && matches!(seg, "java" | "kotlin" | "groovy" | "scala"))
        {
            break;
        }
        if lex.non_sample_docs_example_dirs.contains(seg) {
            return true;
        }
        if seg == "example" && !prev.is_some_and(|p| lex.example_pkg_parents.contains(p)) {
            return true;
        }
        if !seg.is_empty() {
            prev = Some(seg);
        }
    }
    false
}

/// Returns `true` when a project path or name represents documentation, scripts, or shared config.
pub fn is_docs_script_or_config_project(rel_path: &str, lower_name: &str) -> bool {
    let lex = &*DOCS_EXAMPLE_PATH_LEXICON;
    let p = rel_path.replace('\\', "/").to_ascii_lowercase();
    if !p.is_empty() && p.split('/').any(|seg| lex.docs_script_config_dirs.contains(seg)) {
        return true;
    }
    lex.docs_script_config_name_tokens
        .iter()
        .any(|tok| lower_name.contains(tok))
}

/// Returns `true` for explicit in-memory cache receiver identifiers (`IMemoryCache`, `Caffeine`, etc.).
pub fn is_explicit_memory_cache_receiver(receiver: &str) -> bool {
    let leaf = receiver.rsplit(['.', ':']).next().unwrap_or(receiver).trim();
    let norm: String = leaf
        .chars()
        .filter(|c| *c != '_')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    NOISE_FILTER
        .explicit_memory_cache_receivers
        .contains(norm.as_str())
}

/// Returns the canonical lowercase merge key for common database engine aliases.
pub fn canonical_db_merge_key(name: &str) -> String {
    let low = name.trim().to_ascii_lowercase();
    if low == "sql server" {
        return "sqlserver".to_owned();
    }
    NOISE_FILTER
        .db_canonical_merge_aliases
        .get(low.as_str())
        .map(|&s| s.to_owned())
        .unwrap_or(low)
}

/// Returns `true` when `name` is a primitive/built-in type name rather than a domain `Message`.
#[inline]
pub fn is_primitive_message_noise(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    NOISE_FILTER.primitive_message_noise.contains(low.as_str())
}

/// Returns `true` when a database name carries an explicit test database suffix (`*_test`, `*_unit_test`).
#[inline]
pub fn is_test_database_name(name: &str) -> bool {
    let low = name.trim().to_ascii_lowercase();
    NOISE_FILTER
        .test_db_name_suffixes
        .iter()
        .any(|s| low.ends_with(s))
}

/// Returns `true` when a candidate HTTP route is actually a MIME media type (`text/html`, etc.).
pub fn is_mime_type_route(route: &str) -> bool {
    let stripped = route
        .trim()
        .split_once(':')
        .filter(|(verb, _)| ce_ontology::EndpointVerb::from_token_ci(verb.trim()).is_some())
        .map(|(_, rest)| rest)
        .unwrap_or(route);
    let trimmed = stripped.trim().trim_start_matches('/').to_ascii_lowercase();
    NOISE_FILTER.mime_type_routes.contains(trimmed.as_str())
}

/// Returns `true` when a REST route is an Android OS broadcast/widget intent action.
pub fn is_android_intent_noise_route(route: &str) -> bool {
    let trimmed = route.trim().trim_start_matches('/').to_ascii_lowercase();
    NOISE_FILTER
        .android_intent_noise_prefixes
        .iter()
        .any(|p| trimmed.starts_with(p))
}

/// Returns `true` when `path` is a passive build metadata, docs, or scratch HTTP script file.
pub fn is_passive_metadata_or_script_path(path: &str) -> bool {
    let lex = &*NETWORK_HYGIENE;
    let norm = path.replace('\\', "/").to_ascii_lowercase();
    let fname = norm.rsplit('/').next().unwrap_or(&norm);
    lex.passive_metadata_files.contains(fname)
        || lex.passive_metadata_exts.iter().any(|ext| fname.ends_with(ext))
        || norm.split('/').any(|seg| lex.passive_metadata_dirs.contains(seg))
}

/// Returns `true` for RFC1918 private IPs or local/test development hostnames.
pub fn is_private_or_local_dev_host(host_key: &str) -> bool {
    let lex = &*NETWORK_HYGIENE;
    lex.private_local_host_prefixes
        .iter()
        .any(|p| host_key.starts_with(p))
        || lex
            .private_local_host_suffixes
            .iter()
            .any(|s| host_key.ends_with(s))
        || (host_key.ends_with(".local") && !host_key.contains(".svc."))
}

static CLOUD_RESOURCE_ENGINE_RULES: LazyLock<&'static [PatternRule]> =
    LazyLock::new(|| pattern_rules(&CLOUD_SECTIONS, "cloud_resource_engines"));

/// Maps cloud object-storage or secret-manager engine labels (`AWS-S3`, `AzureBlob`, `Gcs`, etc.)
/// to their canonical lowercase cloud provider (`"aws"`, `"azure"`, `"gcp"`).
#[inline]
pub fn cloud_resource_provider(engine: &str) -> Option<&'static str> {
    let low = engine.trim().to_ascii_lowercase();
    first_rule_match(&CLOUD_RESOURCE_ENGINE_RULES, &low)
}

static CONTAINER_IMAGE_INFRA_RULES: LazyLock<&'static [PatternRule]> =
    LazyLock::new(|| pattern_rules(&CLOUD_SECTIONS, "container_image_infra"));

/// Classifies a container image reference (e.g. `postgres:16`, `redis:7-alpine`, `rabbitmq:3`)
/// into `(category, engine_or_broker)` such as `("db", "PostgreSQL")`, `("cache", "Redis")`,
/// or `("broker", "rabbitmq")`.
#[inline]
pub fn classify_container_image_infra(image: &str) -> Option<(&'static str, &'static str)> {
    let repo_part = image
        .trim()
        .split('@')
        .next()
        .unwrap_or(image)
        .split(':')
        .next()
        .unwrap_or(image)
        .rsplit('/')
        .next()
        .unwrap_or(image)
        .to_ascii_lowercase();
    let mapped = first_rule_match(&CONTAINER_IMAGE_INFRA_RULES, &repo_part)?;
    mapped.split_once(':')
}

static COMPILED_BINARY_ECOSYSTEMS: LazyLock<FxHashSet<&'static str>> =
    LazyLock::new(|| words_set(&SEMANTIC_SECTIONS, "compiled_binary_ecosystems"));

/// Returns `true` when `ecosystem` represents a compiled binary ecosystem where an unreferenced
/// executable `main` entrypoint indicates a standalone `CliTool` binary.
#[inline]
pub fn is_compiled_binary_ecosystem(ecosystem: &str) -> bool {
    let low = ecosystem.trim().to_ascii_lowercase();
    COMPILED_BINARY_ECOSYSTEMS.contains(low.as_str())
}

static STATIC_ASSET_EXTENSIONS: LazyLock<FxHashSet<&'static str>> =
    LazyLock::new(|| words_set(&SEMANTIC_SECTIONS, "static_asset_extensions"));

/// Returns `true` when a relative URL path ends with a static document or asset file extension.
#[inline]
pub fn is_static_asset_path(path: &str) -> bool {
    let Some(last_seg) = path.rsplit('/').next() else {
        return false;
    };
    let Some((_, ext)) = last_seg.rsplit_once('.') else {
        return false;
    };
    let low = ext.to_ascii_lowercase();
    STATIC_ASSET_EXTENSIONS.contains(low.as_str())
}

static TABLE_PARAMETER_TOKENS: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    words_set(&SEMANTIC_SECTIONS, "table_parameter_tokens")
        .into_iter()
        .collect()
});

/// Returns `true` when a function parameter name explicitly identifies a database table or collection.
#[inline]
pub fn is_table_parameter_name(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    TABLE_PARAMETER_TOKENS.iter().any(|tok| low.contains(tok))
}

static CACHE_DEPENDENCY_PACKAGES: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    words_set(&SEMANTIC_SECTIONS, "cache_dependency_packages")
        .into_iter()
        .collect()
});

/// Returns `true` when `pkg_name` identifies a known cache/Redis client or caching framework package.
#[inline]
pub fn is_cache_dependency_package(pkg_name: &str) -> bool {
    let low = pkg_name.trim().to_ascii_lowercase();
    let leaf = low.rsplit('/').next().unwrap_or(&low);
    CACHE_DEPENDENCY_PACKAGES
        .iter()
        .any(|pat| low == *pat || leaf == *pat || low.contains(pat))
}

static BUILD_SCRIPT_FILES: LazyLock<FxHashSet<&'static str>> =
    LazyLock::new(|| words_set(&SEMANTIC_SECTIONS, "build_script_files"));

/// Returns `true` when `path` refers to a build-time or test-harness script (`build.rs`,
/// `setup.py`, `conftest.py`) whose `main()` must never be promoted to a runtime CLI entrypoint.
#[inline]
pub fn is_build_script_file(path: &str) -> bool {
    let fname = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .trim()
        .to_ascii_lowercase();
    BUILD_SCRIPT_FILES.contains(fname.as_str())
}

struct TypeResolverLexicon {
    transparent_type_wrappers: FxHashSet<&'static str>,
    generic_collection_containers: FxHashSet<&'static str>,
    generic_map_containers: FxHashSet<&'static str>,
    non_callable_generic_bound_markers: FxHashSet<&'static str>,
    self_returning_scope_methods: FxHashSet<(&'static str, &'static str)>,
}

impl TypeResolverLexicon {
    fn load(s: &Sections) -> Self {
        let self_returning_scope_methods = words_set(s, "self_returning_scope_methods")
            .into_iter()
            .filter_map(|tok| tok.split_once(':'))
            .collect();
        Self {
            transparent_type_wrappers: words_set(s, "transparent_type_wrappers"),
            generic_collection_containers: words_set(s, "generic_collection_containers"),
            generic_map_containers: words_set(s, "generic_map_containers"),
            non_callable_generic_bound_markers: words_set(s, "non_callable_generic_bound_markers"),
            self_returning_scope_methods,
        }
    }
}

static TYPE_RESOLVER_LEXICON: LazyLock<TypeResolverLexicon> =
    LazyLock::new(|| TypeResolverLexicon::load(&SEMANTIC_SECTIONS));

/// Returns `true` when `outer_type` is a transparent generic wrapper (`Task<T>`, `Lazy<T>`,
/// `Option<T>`, `Arc<T>`, `Promise<T>`) whose inner type should be unwrapped for receiver typing.
#[inline]
pub fn is_transparent_type_wrapper(outer_type: &str) -> bool {
    let low = outer_type.trim().to_ascii_lowercase();
    TYPE_RESOLVER_LEXICON
        .transparent_type_wrappers
        .contains(low.as_str())
}

/// Returns `true` when `outer_type` is a standard generic collection container (`List<T>`,
/// `IEnumerable<T>`, `Vec<T>`, `MutableList<T>`, `Array<T>`) whose first type argument is its
/// element type.
#[inline]
pub fn is_generic_collection_container(outer_type: &str) -> bool {
    let low = outer_type.trim().to_ascii_lowercase();
    TYPE_RESOLVER_LEXICON
        .generic_collection_containers
        .contains(low.as_str())
}

/// Returns `true` when `outer_type` is a standard generic map/dictionary container (`dict[K, V]`,
/// `Map<K, V>`, `HashMap<K, V>`, `Dictionary<K, V>`) whose second type argument is its value type.
#[inline]
pub fn is_generic_map_container(outer_type: &str) -> bool {
    let low = outer_type.trim().to_ascii_lowercase();
    TYPE_RESOLVER_LEXICON
        .generic_map_containers
        .contains(low.as_str())
}

/// Returns `true` when `bound` is a non-callable marker trait or generic constraint (`Sized`,
/// `Send`, `Sync`, `Clone`, `class`, `struct`, `Object`, etc.) that should be skipped in favor
/// of behavioral trait/interface bounds.
#[inline]
pub fn is_non_callable_generic_bound_marker(bound: &str) -> bool {
    TYPE_RESOLVER_LEXICON
        .non_callable_generic_bound_markers
        .contains(bound.trim())
}

/// Returns `true` when `(language, method)` is a standard library scope/tap method that always
/// returns its receiver unchanged (e.g., Kotlin `apply` / `also`, Ruby `tap`).
#[inline]
pub fn is_self_returning_scope_method(language: &str, method: &str) -> bool {
    TYPE_RESOLVER_LEXICON
        .self_returning_scope_methods
        .contains(&(language, method))
}

static NON_DATASTORE_RECEIVER_TYPES: LazyLock<FxHashSet<&'static str>> =
    LazyLock::new(|| words_set(&SEMANTIC_SECTIONS, "non_datastore_receiver_types"));

/// Returns `true` when a resolved receiver type (e.g. `HttpClient`, `ILookupClient`) must never
/// trigger non-HTTP data-store or message-broker rules.
#[inline]
pub fn is_non_datastore_receiver_type(ty_lower: &str) -> bool {
    NON_DATASTORE_RECEIVER_TYPES.contains(ty_lower)
}

struct ExternalDomainLexicon {
    non_service_domains: FxHashSet<&'static str>,
    non_service_exact_domains: FxHashSet<&'static str>,
    meta_url_hosts: FxHashSet<&'static str>,
    non_bus_dto_suffixes: &'static [&'static str],
    static_sdk_service_labels: FxHashSet<&'static str>,
}

impl ExternalDomainLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            non_service_domains: words_set(s, "non_service_domains"),
            non_service_exact_domains: words_set(s, "non_service_exact_domains"),
            meta_url_hosts: words_set(s, "meta_url_hosts"),
            non_bus_dto_suffixes: words_list(s, "non_bus_dto_suffixes"),
            static_sdk_service_labels: words_set(s, "static_sdk_service_labels"),
        }
    }
}

struct SqlNoiseLexicon {
    sql_reserved_words: FxHashSet<&'static str>,
    non_table_identifiers: FxHashSet<&'static str>,
    rollback_migration_markers: &'static [&'static str],
    declarative_schema_markers: &'static [&'static str],
}

impl SqlNoiseLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            sql_reserved_words: words_set(s, "sql_reserved_words"),
            non_table_identifiers: words_set(s, "non_table_identifiers"),
            rollback_migration_markers: words_list(s, "rollback_migration_markers"),
            declarative_schema_markers: words_list(s, "declarative_schema_markers"),
        }
    }
}

struct ProjectRoleLexicon {
    infra_ecosystems: FxHashSet<&'static str>,
    infra_packages: FxHashSet<&'static str>,
    docs_ecosystems: FxHashSet<&'static str>,
    docs_packages: FxHashSet<&'static str>,
    docs_project_affixes: &'static [&'static str],
    script_ecosystems: FxHashSet<&'static str>,
    script_dirs: FxHashSet<&'static str>,
    vendor_dir_names: FxHashSet<&'static str>,
    library_packaging_kinds: FxHashSet<&'static str>,
}

impl ProjectRoleLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            infra_ecosystems: words_set(s, "infra_ecosystems"),
            infra_packages: words_set(s, "infra_packages"),
            docs_ecosystems: words_set(s, "docs_ecosystems"),
            docs_packages: words_set(s, "docs_packages"),
            docs_project_affixes: words_list(s, "docs_project_affixes"),
            script_ecosystems: words_set(s, "script_ecosystems"),
            script_dirs: words_set(s, "script_dirs"),
            vendor_dir_names: words_set(s, "vendor_dir_names"),
            library_packaging_kinds: words_set(s, "library_packaging_kinds"),
        }
    }
}

struct RuntimeFrameworkLexicon {
    worker_frameworks: FxHashSet<&'static str>,
    app_frameworks: FxHashSet<&'static str>,
}

impl RuntimeFrameworkLexicon {
    fn load(s: &Sections) -> Self {
        Self {
            worker_frameworks: words_set(s, "worker_frameworks"),
            app_frameworks: words_set(s, "app_frameworks"),
        }
    }
}

static EXTERNAL_DOMAIN: LazyLock<ExternalDomainLexicon> =
    LazyLock::new(|| ExternalDomainLexicon::load(&SEMANTIC_SECTIONS));
static SQL_NOISE: LazyLock<SqlNoiseLexicon> =
    LazyLock::new(|| SqlNoiseLexicon::load(&SEMANTIC_SECTIONS));
static PROJECT_ROLE_LEXICON: LazyLock<ProjectRoleLexicon> =
    LazyLock::new(|| ProjectRoleLexicon::load(&SEMANTIC_SECTIONS));
static RUNTIME_FRAMEWORK_LEXICON: LazyLock<RuntimeFrameworkLexicon> =
    LazyLock::new(|| RuntimeFrameworkLexicon::load(&SEMANTIC_SECTIONS));

fn extract_normalized_host(host_or_url: &str) -> String {
    let low = host_or_url.trim().to_ascii_lowercase();
    let after_scheme = low.split_once("://").map(|(_, rest)| rest).unwrap_or(&low);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    let host = if host_port.starts_with('[') {
        host_port
            .split(']')
            .next()
            .map(|h| format!("{h}]"))
            .unwrap_or_else(|| host_port.to_owned())
    } else {
        host_port
            .split(':')
            .next()
            .unwrap_or(host_port)
            .to_owned()
    };
    host.trim_end_matches('.').to_owned()
}

fn host_matches_domain_set(host: &str, set: &FxHashSet<&'static str>) -> bool {
    if host.is_empty() {
        return false;
    }
    let mut rem = host;
    loop {
        if set.contains(rem) {
            return true;
        }
        match rem.split_once('.') {
            Some((_, tail)) => rem = tail,
            None => return false,
        }
    }
}

/// Returns `true` when `host_or_url` resolves to a metadata/schema/badge/documentation host
/// (e.g. `schema.org`, `w3.org`, `shields.io`).
pub fn is_meta_url_host(host_or_url: &str) -> bool {
    let host = extract_normalized_host(host_or_url);
    host_matches_domain_set(&host, &EXTERNAL_DOMAIN.meta_url_hosts)
}

/// Returns `true` when `host_or_url` belongs to a non-service placeholder, code-hosting,
/// package-registry, local loopback, or meta/schema domain rather than a live runtime API.
pub fn is_non_service_domain(host_or_url: &str) -> bool {
    let host = extract_normalized_host(host_or_url);
    EXTERNAL_DOMAIN.non_service_exact_domains.contains(host.as_str())
        || host_matches_domain_set(&host, &EXTERNAL_DOMAIN.non_service_domains)
        || host_matches_domain_set(&host, &EXTERNAL_DOMAIN.meta_url_hosts)
}

/// Returns `true` when `name` ends with or equals a generic non-bus RPC/configuration DTO suffix
/// (`Params`, `Options`, `Config`, `Settings`, `Request`, `Response`, `Dto`, `Payload`, `Metadata`, etc.).
pub fn is_non_bus_dto_name(name: &str) -> bool {
    let base = name.split(['<', '[']).next().unwrap_or(name);
    let leaf = base.rsplit(['.', ':']).next().unwrap_or(base).trim();
    if leaf.is_empty() {
        return false;
    }
    let low = leaf.to_ascii_lowercase();
    EXTERNAL_DOMAIN
        .non_bus_dto_suffixes
        .iter()
        .any(|&suf| low == suf || low.ends_with(suf))
}

/// Returns `true` when `label` matches a static SaaS/cloud SDK service target label
/// (`stripe`, `auth-oidc`, `cloudflare-api`, `aws`, `azure`).
#[inline]
pub fn is_static_sdk_service_label_lex(label: &str) -> bool {
    let low = label.trim().to_ascii_lowercase();
    EXTERNAL_DOMAIN.static_sdk_service_labels.contains(low.as_str())
}

/// Returns `true` when `ident` is a SQL reserved keyword or data-type token that must not
/// materialize as an unquoted `Table` node.
#[inline]
pub fn is_sql_reserved_word(ident: &str) -> bool {
    let low = ident.trim().to_ascii_lowercase();
    SQL_NOISE.sql_reserved_words.contains(low.as_str())
}

/// Returns `true` when `ident` is an ORM/driver internal, system catalog view, migration
/// tracking table, or SQL reserved word / syntax-highlighter token rather than a user `Table`.
#[inline]
pub fn is_sql_non_table_identifier(ident: &str) -> bool {
    let low = ident.trim().to_ascii_lowercase();
    SQL_NOISE.non_table_identifiers.contains(low.as_str())
        || SQL_NOISE.sql_reserved_words.contains(low.as_str())
}

/// Returns `true` when `ecosystem` represents an Infrastructure-as-Code / provisioning ecosystem
/// (e.g. `terraform`, `ansible`, `pulumi`, `helm`, `bicep`, `cloudformation`).
#[inline]
pub fn is_infra_ecosystem(ecosystem: &str) -> bool {
    let low = ecosystem.trim().to_ascii_lowercase();
    PROJECT_ROLE_LEXICON.infra_ecosystems.contains(low.as_str())
}

/// Returns `true` when `pkg` is a recognized IaC provisioning SDK/package (e.g. `pulumi`,
/// `aws-cdk-lib`, `ansible`).
#[inline]
pub fn is_infra_package(pkg: &str) -> bool {
    let low = pkg.trim().to_ascii_lowercase();
    PROJECT_ROLE_LEXICON.infra_packages.contains(low.as_str())
}

/// Returns `true` when `ecosystem` represents a documentation generator or docs site format
/// (e.g. `mkdocs`, `docusaurus`, `sphinx`, `vitepress`, `mintlify`, `markdown`).
#[inline]
pub fn is_docs_ecosystem(ecosystem: &str) -> bool {
    let low = ecosystem.trim().to_ascii_lowercase();
    PROJECT_ROLE_LEXICON.docs_ecosystems.contains(low.as_str())
}

/// Returns `true` when `pkg` is a recognized documentation toolchain package
/// (e.g. `mintlify`, `@mdx-js/mdx`, `docusaurus`, `vitepress`, `mkdocs`, `sphinx`).
#[inline]
pub fn is_docs_package(pkg: &str) -> bool {
    let low = pkg.trim().to_ascii_lowercase();
    PROJECT_ROLE_LEXICON.docs_packages.contains(low.as_str())
}

/// Returns `true` when a project path or lowercase name identifies a documentation site/module.
pub fn is_docs_project(rel_path: &str, lower_name: &str) -> bool {
    let p = rel_path.replace('\\', "/").to_ascii_lowercase();
    let lex = &*PROJECT_ROLE_LEXICON;
    if !p.is_empty()
        && p.split('/').any(|seg| {
            !lex.script_dirs.contains(seg)
                && (lex.docs_ecosystems.contains(seg)
                    || (DOCS_EXAMPLE_PATH_LEXICON.docs_dirs.contains(seg)
                        && !seg.starts_with('.')))
        })
    {
        return true;
    }
    let clean_name = lower_name.trim();
    lex.docs_ecosystems.contains(clean_name)
        || lex
            .docs_project_affixes
            .iter()
            .any(|aff| clean_name.starts_with(aff) || clean_name.ends_with(aff))
}

/// Returns `true` when `ecosystem` represents a shell, task-runner, or build-script ecosystem.
#[inline]
pub fn is_script_ecosystem(ecosystem: &str) -> bool {
    let low = ecosystem.trim().to_ascii_lowercase();
    PROJECT_ROLE_LEXICON.script_ecosystems.contains(low.as_str())
}

/// Returns `true` when a project path or lowercase name identifies a standalone script/automation project.
pub fn is_script_project(rel_path: &str, lower_name: &str) -> bool {
    let p = rel_path.replace('\\', "/").to_ascii_lowercase();
    let lex = &*PROJECT_ROLE_LEXICON;
    if !p.is_empty() && p.split('/').any(|seg| lex.script_dirs.contains(seg)) {
        return true;
    }
    let clean_name = lower_name.trim();
    lex.script_dirs.contains(clean_name) || lex.script_ecosystems.contains(clean_name)
}

/// Returns `true` when `pkg` is a recognized background-worker, queue, or scheduler framework.
#[inline]
pub fn is_worker_framework(pkg: &str) -> bool {
    let low = pkg.trim().to_ascii_lowercase();
    let leaf = low.rsplit('/').next().unwrap_or(&low);
    RUNTIME_FRAMEWORK_LEXICON.worker_frameworks.contains(low.as_str())
        || RUNTIME_FRAMEWORK_LEXICON.worker_frameworks.contains(leaf)
}

/// Returns `true` when `pkg` is a recognized frontend/desktop/mobile UI application framework.
#[inline]
pub fn is_app_framework(pkg: &str) -> bool {
    let low = pkg.trim().to_ascii_lowercase();
    RUNTIME_FRAMEWORK_LEXICON.app_frameworks.contains(low.as_str())
}

/// Returns `true` when `dir_name` is a vendored, build-output, or dependency cache directory name.
#[inline]
pub fn is_vendor_dir_name(dir_name: &str) -> bool {
    let low = dir_name.trim().to_ascii_lowercase();
    PROJECT_ROLE_LEXICON.vendor_dir_names.contains(low.as_str())
}

/// Returns `true` when `path` matches a rollback/down SQL migration artifact (`down.sql`,
/// `*.down.sql`, `*/revert/*`, etc.) whose DDL/DML must not materialize active schema `Table`s.
pub fn is_rollback_migration_file(path: &str) -> bool {
    let low = path.replace('\\', "/").to_ascii_lowercase();
    let leaf = low.rsplit('/').next().unwrap_or(&low);
    for &marker in SQL_NOISE.rollback_migration_markers {
        if let Some(root_pref) = marker.strip_prefix('/') {
            if low.contains(marker) || low.starts_with(root_pref) {
                return true;
            }
        } else if marker.starts_with('.') || marker.starts_with('_') || marker.starts_with('-') {
            if leaf.ends_with(marker) {
                return true;
            }
        } else if leaf == marker {
            return true;
        }
    }
    false
}

/// Returns `true` when `kind` represents an explicit library-packaging entrypoint or manifest
/// target (`package-export`, `lib`, `library`, `sharedlibrary`, `rlib`, `cdylib`, `staticlib`).
#[inline]
pub fn is_library_packaging_kind(kind: &str) -> bool {
    let low = kind.trim().to_ascii_lowercase();
    PROJECT_ROLE_LEXICON
        .library_packaging_kinds
        .contains(low.as_str())
}

/// Returns `true` when `path` or `lang` identifies a declarative schema/DDL file
/// (e.g. `.prisma`, `.sql` outside rollback/test files).
pub fn is_declarative_schema_file(path: &str, lang: Option<&str>) -> bool {
    let low_path = path.replace('\\', "/").to_ascii_lowercase();
    let low_lang = lang.unwrap_or("").trim().to_ascii_lowercase();
    for &marker in SQL_NOISE.declarative_schema_markers {
        if marker.starts_with('.') {
            if low_path.ends_with(marker) {
                return true;
            }
        } else if (!low_lang.is_empty() && low_lang == marker) || low_path.ends_with(marker) {
            return true;
        }
    }
    false
}

/// Returns `true` when `pkg` exactly matches a known DB driver, generic ORM, worker framework,
/// frontend app framework, IaC framework, or docs generator package.
pub fn is_exact_known_framework_or_db_package(pkg: &str) -> bool {
    let low = pkg.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    BRIDGE_DB
        .db_package_engines
        .iter()
        .any(|r| r.mode == MatchMode::Exact && r.pattern == low.as_str())
        || BRIDGE_DB.generic_orm_db_names.contains(low.as_str())
        || RUNTIME_FRAMEWORK_LEXICON.worker_frameworks.contains(low.as_str())
        || RUNTIME_FRAMEWORK_LEXICON.app_frameworks.contains(low.as_str())
        || PROJECT_ROLE_LEXICON.infra_packages.contains(low.as_str())
        || PROJECT_ROLE_LEXICON.docs_packages.contains(low.as_str())
}
