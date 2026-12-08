//! Per-language [`LanguageSemanticProfile`] definitions for Tier-2 languages.

use ce_ontology::{CacheEngineKind, CqrsMessageRole, RelationshipKind};
use ce_parsers_shared::{LanguageSemanticProfile, ParameterNature};

pub static KOTLIN_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("prepareStatement", 0, ParameterNature::SqlQuery),
        ("executeQuery", 0, ParameterNature::SqlQuery),
        ("executeUpdate", 0, ParameterNature::SqlQuery),
        ("createNativeQuery", 0, ParameterNature::SqlQuery),
        ("rawQuery", 0, ParameterNature::SqlQuery),
        ("execSQL", 0, ParameterNature::SqlQuery),
    ],
    object_prop_roles: &[
        ("sql", ParameterNature::SqlQuery),
        ("url", ParameterNature::UrlOrRoute),
        ("uri", ParameterNature::UrlOrRoute),
    ],
    sql_option_callees: &["query", "execute"],
    http_option_callees: &["request", "get", "post"],
    test_annotations: &["Test", "ParameterizedTest", "RepeatedTest"],
    type_wrappers: &["Deferred", "Flow"],
    cache_read_methods: &["get"],
    cache_write_methods: &["put", "set"],
    cache_invalidate_methods: &["evict", "remove", "clearcache"],
    cache_attr_rules: &[
        ("Cacheable", RelationshipKind::ReadsCache),
        ("CachePut", RelationshipKind::WritesCache),
        ("CacheEvict", RelationshipKind::InvalidatesCache),
    ],
    explicit_tx_methods: &["beginTransaction", "runInTransaction"],
    contextual_tx_receivers: &["db", "database", "entitymanager", "transactiontemplate"],
    auth_annotations: &["PreAuthorize", "Secured", "RolesAllowed"],
    anonymous_annotations: &["PermitAll"],
    job_attr_rules: &[("Scheduled", "cron")],
    recurring_job_calls: &[],
    fire_forget_job_calls: &[],
    cache_type_engines: &[
        ("redis", CacheEngineKind::Redis),
        ("redisson", CacheEngineKind::Redis),
        ("memcached", CacheEngineKind::Memcached),
        ("memorycache", CacheEngineKind::Memory),
        ("cachemanager", CacheEngineKind::Memory),
    ],
    cache_receiver_engines: &[
        ("cache", CacheEngineKind::Memory),
        ("redis", CacheEngineKind::Redis),
        ("redistemplate", CacheEngineKind::Redis),
        ("stringredistemplate", CacheEngineKind::Redis),
        ("cachemanager", CacheEngineKind::Memory),
    ],
    cqrs_handler_annotations: &[
        ("queryhandler", Some(CqrsMessageRole::Query), "cqrs"),
        ("commandhandler", Some(CqrsMessageRole::Command), "cqrs"),
        ("eventhandler", Some(CqrsMessageRole::Event), "cqrs"),
        ("eventlistener", Some(CqrsMessageRole::Event), "cqrs"),
    ],
    cqrs_contract_markers: &[
        ("QueryHandler", Some(CqrsMessageRole::Query), "cqrs"),
        ("CommandHandler", Some(CqrsMessageRole::Command), "cqrs"),
        ("EventHandler", Some(CqrsMessageRole::Event), "cqrs"),
    ],
    cqrs_handler_methods: &["handle", "execute", "on"],
    orm_collection_markers: &["List<", "Set<", "Collection<"],
    orm_pk_annotations: &["id", "primary"],
    orm_fk_annotations: &["joincolumn", "manytoone", "onetoone"],
    orm_required_annotations: &["notnull", "required"],
    orm_unique_annotations: &["unique"],
    relative_import_suffixes: &[".kt"],
    ..LanguageSemanticProfile::EMPTY
};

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
    ..LanguageSemanticProfile::EMPTY
};

pub static GENERIC_CODE_TIER2_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    ..LanguageSemanticProfile::EMPTY
};
