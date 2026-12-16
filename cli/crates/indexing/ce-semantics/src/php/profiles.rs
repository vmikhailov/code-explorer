//! Declarative PHP semantic profile (`ce-semantics/src/php/profiles.rs`).

use ce_ontology::{CacheEngineKind, CqrsMessageRole};

use crate::{LanguageSemanticProfile, ParameterNature};

pub static PHP_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("query", 0, ParameterNature::SqlQuery),
        ("prepare", 0, ParameterNature::SqlQuery),
        ("exec", 0, ParameterNature::SqlQuery),
        ("select", 0, ParameterNature::SqlQuery),
        ("statement", 0, ParameterNature::SqlQuery),
        ("error_log", 2, ParameterNature::FilePath),
    ],
    object_prop_roles: &[
        ("sql", ParameterNature::SqlQuery),
        ("url", ParameterNature::UrlOrRoute),
        ("uri", ParameterNature::UrlOrRoute),
    ],
    sql_option_callees: &["query", "prepare"],
    http_option_callees: &["request", "get", "post"],
    test_annotations: &["Test", "test"],
    type_wrappers: &[],
    cache_read_methods: &["get", "hget", "mget"],
    cache_write_methods: &["put", "set", "setex", "forever"],
    cache_invalidate_methods: &["forget", "del", "flush"],
    cache_attr_rules: &[],
    explicit_tx_methods: &["beginTransaction", "transaction"],
    contextual_tx_receivers: &["db", "pdo", "conn", "entitymanager"],
    auth_annotations: &["IsGranted", "Security"],
    anonymous_annotations: &["Public"],
    job_attr_rules: &[],
    recurring_job_calls: &[],
    fire_forget_job_calls: &[],
    cache_read_through_methods: &["remember", "rememberforever"],
    cache_type_engines: &[
        ("redis", CacheEngineKind::Redis),
        ("memcached", CacheEngineKind::Memcached),
        ("memorycache", CacheEngineKind::Memory),
        ("cachemanager", CacheEngineKind::Memory),
    ],
    cache_receiver_engines: &[
        ("Cache::", CacheEngineKind::Memory),
        ("cache", CacheEngineKind::Memory),
        ("redis", CacheEngineKind::Redis),
        ("memcache", CacheEngineKind::Memcached),
        ("memcached", CacheEngineKind::Memcached),
    ],
    cqrs_handler_annotations: &[
        ("asmessagehandler", None, "symfony-messenger"),
        ("queryhandler", Some(CqrsMessageRole::Query), "cqrs"),
        ("commandhandler", Some(CqrsMessageRole::Command), "cqrs"),
        ("eventhandler", Some(CqrsMessageRole::Event), "cqrs"),
    ],
    cqrs_contract_markers: &[
        ("MessageHandler", None, "symfony-messenger"),
        ("QueryHandler", Some(CqrsMessageRole::Query), "cqrs"),
        ("CommandHandler", Some(CqrsMessageRole::Command), "cqrs"),
        ("EventSubscriber", Some(CqrsMessageRole::Event), "cqrs"),
    ],
    cqrs_handler_methods: &["__invoke", "handle", "execute"],
    orm_pk_annotations: &["id", "primary"],
    orm_fk_annotations: &["joincolumn", "manytoone", "onetoone"],
    orm_unique_annotations: &["unique"],
    relative_import_suffixes: &[".php"],
    standalone_web_service_packages: &[
        "symfony/symfony",
        "symfony/framework-bundle",
        "laravel/framework",
    ],
    ..LanguageSemanticProfile::EMPTY
};
