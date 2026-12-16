//! Declarative Python semantic and scope profiles (`ce-semantics/src/python/profiles.rs`).

use ce_ontology::{CacheEngineKind, CqrsMessageRole, RelationshipKind};
use ce_uast::enricher::ScopeAnalysisProfile;

use crate::{LanguageSemanticProfile, ParameterNature};

pub const PYTHON_SCOPE_PROFILE: ScopeAnalysisProfile<'static> = ScopeAnalysisProfile {
    linear_scan_methods: &["index", "count", "remove"],
    functional_loop_methods: &["map", "filter"],
    ..ScopeAnalysisProfile::EMPTY
};

const COMMON_OBJECT_PROP_ROLES: &[(&str, ParameterNature)] = &[
    ("sql", ParameterNature::SqlQuery),
    ("commandText", ParameterNature::SqlQuery),
    ("rawSql", ParameterNature::SqlQuery),
    ("url", ParameterNature::UrlOrRoute),
    ("uri", ParameterNature::UrlOrRoute),
    ("requestUri", ParameterNature::UrlOrRoute),
    ("baseAddress", ParameterNature::UrlOrRoute),
    ("href", ParameterNature::UrlOrRoute),
    ("endpoint", ParameterNature::UrlOrRoute),
    ("baseURL", ParameterNature::UrlOrRoute),
    ("baseUrl", ParameterNature::UrlOrRoute),
    ("connectionString", ParameterNature::ConnectionString),
    ("dsn", ParameterNature::ConnectionString),
    ("topic", ParameterNature::TopicOrQueue),
    ("queue", ParameterNature::TopicOrQueue),
    ("routingKey", ParameterNature::TopicOrQueue),
    ("QueueUrl", ParameterNature::TopicOrQueue),
    ("TopicArn", ParameterNature::TopicOrQueue),
    ("headers", ParameterNature::SecretOrHeader),
    ("authorization", ParameterNature::SecretOrHeader),
    ("apiKey", ParameterNature::SecretOrHeader),
    ("filename", ParameterNature::FilePath),
    ("filePath", ParameterNature::FilePath),
];

const REDIS_CACHE_READ: &[&str] = &[
    "get",
    "getasync",
    "trygetvalue",
    "getstring",
    "getstringasync",
    "getbyte",
    "stringget",
    "stringgetasync",
    "hashget",
    "hashgetasync",
    "hashgetall",
    "hashgetallasync",
    "hget",
    "hgetall",
    "mget",
    "getbuffer",
];

const REDIS_CACHE_WRITE: &[&str] = &[
    "set",
    "setasync",
    "setstring",
    "setstringasync",
    "stringset",
    "stringsetasync",
    "hashset",
    "hashsetasync",
    "put",
    "putasync",
    "setex",
    "psetex",
    "hset",
    "mset",
];

const REDIS_CACHE_INVALIDATE: &[&str] = &[
    "remove",
    "removeasync",
    "keydelete",
    "keydeleteasync",
    "hashdelete",
    "hashdeleteasync",
    "delete",
    "deleteasync",
    "evict",
    "evictasync",
    "invalidate",
    "invalidateasync",
    "forget",
    "unlink",
    "del",
    "clearcache",
];

const PYTHON_BUILTIN_CALLABLES: &[&str] = &[
    "abs", "all", "any", "apply", "ascii", "basestring", "bin", "bool", "breakpoint", "buffer",
    "bytearray", "bytes", "callable", "chr", "classmethod", "cmp", "coerce", "compile", "complex",
    "delattr", "dict", "dir", "divmod", "enumerate", "eval", "exec", "execfile", "file", "filter",
    "float", "format", "frozenset", "getattr", "globals", "hasattr", "hash", "help", "hex", "id",
    "input", "int", "intern", "isinstance", "issubclass", "iter", "len", "list", "locals", "long",
    "map", "max", "memoryview", "min", "next", "object", "oct", "open", "ord", "pow", "print",
    "property", "range", "raw_input", "reduce", "reload", "repr", "reversed", "round", "set",
    "setattr", "slice", "sorted", "staticmethod", "str", "sum", "super", "tuple", "type",
    "unichr", "unicode", "vars", "xrange", "zip", "__import__",
];

pub static PYTHON_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("execute", 0, ParameterNature::SqlQuery),
        ("executemany", 0, ParameterNature::SqlQuery),
        ("text", 0, ParameterNature::SqlQuery),
        ("FileHandler", 0, ParameterNature::FilePath),
        ("RotatingFileHandler", 0, ParameterNature::FilePath),
        ("TimedRotatingFileHandler", 0, ParameterNature::FilePath),
        ("Popen", 0, ParameterNature::CommandOrScript),
        ("subprocess.run", 0, ParameterNature::CommandOrScript),
        ("publish", 0, ParameterNature::TopicOrQueue),
    ],
    object_prop_roles: COMMON_OBJECT_PROP_ROLES,
    sql_option_callees: &["execute", "query"],
    http_option_callees: &["request", "get", "post", "put", "delete", "patch"],
    test_annotations: &["test"],
    type_wrappers: &["Optional", "Awaitable"],
    cache_read_methods: REDIS_CACHE_READ,
    cache_write_methods: REDIS_CACHE_WRITE,
    cache_invalidate_methods: REDIS_CACHE_INVALIDATE,
    cache_attr_rules: &[("lru_cache", RelationshipKind::ReadsCache)],
    explicit_tx_methods: &["atomic", "begin"],
    contextual_tx_receivers: &["db", "session", "_session", "conn", "connection"],
    auth_annotations: &[
        "login_required",
        "permission_required",
        "IsAuthenticated",
        "Permissions",
    ],
    anonymous_annotations: &["AllowAny", "Public"],
    job_attr_rules: &[
        ("scheduled_job", "cron"),
        ("shared_task", "fire_and_forget"),
        ("WorkflowRun", "workflow"),
    ],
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
        ("redisclient", CacheEngineKind::Redis),
        ("memcache", CacheEngineKind::Memcached),
        ("memcached", CacheEngineKind::Memcached),
    ],
    cqrs_handler_annotations: &[
        ("query_handler", Some(CqrsMessageRole::Query), "cqrs"),
        ("command_handler", Some(CqrsMessageRole::Command), "cqrs"),
        ("event_handler", Some(CqrsMessageRole::Event), "cqrs"),
    ],
    cqrs_handler_methods: &["handle", "execute", "consume", "on"],
    cqrs_ignored_param_types: &[
        "context", "metadata", "string", "int", "bool", "uuid", "any",
    ],
    orm_collection_markers: &["List<", "list[", "Set<", "set["],
    orm_pk_annotations: &["primary", "id"],
    orm_fk_annotations: &["foreignkey"],
    orm_required_annotations: &["required", "notnull"],
    orm_unique_annotations: &["unique"],
    relative_import_suffixes: &[".py"],
    builtin_callables: PYTHON_BUILTIN_CALLABLES,
    non_sql_where_receivers: &[
        "np", "numpy", "pd", "pandas", "torch", "tf", "jax", "scipy", "pl", "polars", "xr",
        "xarray", "da", "dask", "cupy", "cp",
    ],
    worker_packages: &["celery", "dramatiq", "rq", "temporalio"],
    job_annotations: &["task", "shared_task"],
    ..LanguageSemanticProfile::EMPTY
};
