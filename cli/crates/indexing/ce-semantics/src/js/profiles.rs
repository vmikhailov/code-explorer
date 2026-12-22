//! Declarative JS/TS semantic and scope profiles (`ce-semantics/src/js/profiles.rs`).

use ce_ontology::{CacheEngineKind, CqrsMessageRole, RelationshipKind};
use ce_uast::enricher::ScopeAnalysisProfile;

use crate::{LanguageSemanticProfile, ParameterNature};

pub const TS_SCOPE_PROFILE: ScopeAnalysisProfile<'static> = ScopeAnalysisProfile {
    linear_scan_methods: &[
        "find",
        "findIndex",
        "findLast",
        "some",
        "every",
        "includes",
        "indexOf",
        "lastIndexOf",
        "filter",
    ],
    functional_loop_methods: &["forEach", "map", "flatMap", "reduce"],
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

const CACHE_READ_THROUGH: &[&str] = &[
    "getorcreate",
    "getorcreateasync",
    "getorset",
    "getorsetasync",
    "remember",
    "rememberforever",
];

pub static TYPESCRIPT_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("Query", 0, ParameterNature::SqlQuery),
        ("Execute", 0, ParameterNature::SqlQuery),
        ("Exec", 0, ParameterNature::SqlQuery),
        ("prepareStatement", 0, ParameterNature::SqlQuery),
        ("prepareCall", 0, ParameterNature::SqlQuery),
        ("executeQuery", 0, ParameterNature::SqlQuery),
        ("executeUpdate", 0, ParameterNature::SqlQuery),
        ("createNativeQuery", 0, ParameterNature::SqlQuery),
        ("raw", 0, ParameterNature::SqlQuery),
        ("sql", 0, ParameterNature::SqlQuery),
        ("$queryRaw", 0, ParameterNature::SqlQuery),
        ("$queryRawUnsafe", 0, ParameterNature::SqlQuery),
        ("$executeRaw", 0, ParameterNature::SqlQuery),
        ("$executeRawUnsafe", 0, ParameterNature::SqlQuery),
        ("queryRaw", 0, ParameterNature::SqlQuery),
        ("executeRaw", 0, ParameterNature::SqlQuery),
        ("gql", 0, ParameterNature::GraphQuery),
        ("graphql", 0, ParameterNature::GraphQuery),
        ("fetch", 0, ParameterNature::UrlOrRoute),
        ("axios", 0, ParameterNature::UrlOrRoute),
        ("axios.get", 0, ParameterNature::UrlOrRoute),
        ("axios.post", 0, ParameterNature::UrlOrRoute),
        ("axios.put", 0, ParameterNature::UrlOrRoute),
        ("axios.delete", 0, ParameterNature::UrlOrRoute),
        ("axios.patch", 0, ParameterNature::UrlOrRoute),
        ("axios.request", 0, ParameterNature::UrlOrRoute),
        ("http.get", 0, ParameterNature::UrlOrRoute),
        ("http.post", 0, ParameterNature::UrlOrRoute),
        ("http.request", 0, ParameterNature::UrlOrRoute),
        ("https.get", 0, ParameterNature::UrlOrRoute),
        ("https.request", 0, ParameterNature::UrlOrRoute),
        ("createConnection", 0, ParameterNature::ConnectionString),
        ("createPool", 0, ParameterNature::ConnectionString),
        ("readFile", 0, ParameterNature::FilePath),
        ("readFileSync", 0, ParameterNature::FilePath),
        ("writeFile", 0, ParameterNature::FilePath),
        ("writeFileSync", 0, ParameterNature::FilePath),
        ("transports.File", 0, ParameterNature::FilePath),
        ("winston.transports.File", 0, ParameterNature::FilePath),
        ("pino.destination", 0, ParameterNature::FilePath),
        ("execSync", 0, ParameterNature::CommandOrScript),
        ("spawn", 0, ParameterNature::CommandOrScript),
        ("spawnSync", 0, ParameterNature::CommandOrScript),
        ("publish", 0, ParameterNature::TopicOrQueue),
        ("sendToQueue", 0, ParameterNature::TopicOrQueue),
    ],
    object_prop_roles: COMMON_OBJECT_PROP_ROLES,
    sql_option_callees: &[
        "query", "execute", "raw", "prepare", "all", "get", "run", "one", "many", "none",
    ],
    http_option_callees: &[
        "request", "axios", "fetch", "get", "post", "put", "delete", "patch", "got", "ky",
    ],
    test_annotations: &["Test"],
    type_wrappers: &["Promise", "Readonly", "Partial"],
    cache_read_methods: REDIS_CACHE_READ,
    cache_write_methods: REDIS_CACHE_WRITE,
    cache_invalidate_methods: REDIS_CACHE_INVALIDATE,
    cache_attr_rules: &[
        ("Cacheable", RelationshipKind::ReadsCache),
        ("CachePut", RelationshipKind::WritesCache),
        ("CacheEvict", RelationshipKind::InvalidatesCache),
    ],
    explicit_tx_methods: &[
        "startTransaction",
        "$transaction",
        "beginTransaction",
        "wrapInTransaction",
    ],
    contextual_tx_receivers: &[
        "db",
        "_db",
        "database",
        "datasource",
        "_datasource",
        "entitymanager",
        "manager",
        "queryrunner",
        "prisma",
        "_prisma",
        "sequelize",
        "knex",
        "pool",
        "_pool",
        "session",
        "conn",
        "connection",
    ],
    auth_annotations: &[
        "Authorize",
        "UseGuards",
        "Roles",
        "Permissions",
        "HasPermission",
        "IsAuthenticated",
    ],
    anonymous_annotations: &["Public", "AllowAnonymous", "AllowAny"],
    job_attr_rules: &[
        ("Cron", "cron"),
        ("Interval", "recurring"),
        ("Timeout", "recurring"),
        ("Processor", "fire_and_forget"),
        ("WorkflowRun", "workflow"),
    ],
    recurring_job_calls: &[],
    fire_forget_job_calls: &[],
    cache_read_through_methods: CACHE_READ_THROUGH,
    cache_type_engines: &[
        ("redis", CacheEngineKind::Redis),
        ("redisson", CacheEngineKind::Redis),
        ("hybridcache", CacheEngineKind::Hybrid),
        ("distributedcache", CacheEngineKind::Distributed),
        ("memcached", CacheEngineKind::Memcached),
        ("memorycache", CacheEngineKind::Memory),
        ("cachemanager", CacheEngineKind::Memory),
    ],
    cache_receiver_engines: &[
        ("cache", CacheEngineKind::Memory),
        ("redis", CacheEngineKind::Redis),
        ("redisclient", CacheEngineKind::Redis),
        ("cachemanager", CacheEngineKind::Memory),
        ("memcache", CacheEngineKind::Memcached),
        ("memcached", CacheEngineKind::Memcached),
    ],
    cqrs_handler_annotations: &[
        ("queryhandler", Some(CqrsMessageRole::Query), "cqrs"),
        ("commandhandler", Some(CqrsMessageRole::Command), "cqrs"),
        ("eventshandler", Some(CqrsMessageRole::Event), "cqrs"),
        ("eventhandler", Some(CqrsMessageRole::Event), "cqrs"),
        ("eventlistener", Some(CqrsMessageRole::Event), "cqrs"),
    ],
    cqrs_contract_markers: &[
        ("QueryHandler", Some(CqrsMessageRole::Query), "cqrs"),
        ("CommandHandler", Some(CqrsMessageRole::Command), "cqrs"),
        ("EventHandler", Some(CqrsMessageRole::Event), "cqrs"),
    ],
    cqrs_handler_methods: &["execute", "handle", "on"],
    cqrs_ignored_handler_suffixes: &[
        "errorhandler",
        "routehandler",
        "websockethandler",
        "exceptionhandler",
    ],
    cqrs_ignored_param_types: &[
        "context", "metadata", "string", "any", "unknown", "object", "uuid",
    ],
    orm_collection_markers: &["Array<", "Set<", "[]"],
    orm_pk_annotations: &["primary", "id"],
    orm_fk_annotations: &["joincolumn", "manytoone", "onetoone"],
    orm_required_annotations: &["required", "notnull"],
    orm_unique_annotations: &["unique"],
    relative_import_suffixes: &[
        ".ts",
        ".tsx",
        ".js",
        ".jsx",
        ".mjs",
        "/index.ts",
        "/index.tsx",
        "/index.js",
    ],
    frontend_app_packages: &[
        "@angular/core",
        "@angular/platform-browser",
        "react-dom",
        "react-native",
        "expo",
        "vue",
        "svelte",
        "next",
        "nuxt",
        "astro",
        "solid-js",
        "@ionic/angular",
        "@ionic/react",
        "electron",
    ],
    worker_packages: &["agenda", "bullmq", "bull", "temporalio"],
    ..LanguageSemanticProfile::EMPTY
};

/// Returns `true` when a file's language tag or path belongs to the JavaScript/TypeScript family.
pub fn is_js_ts_language(language: Option<&str>, path: Option<&str>) -> bool {
    if language.is_some_and(|l| {
        l.eq_ignore_ascii_case("typescript")
            || l.eq_ignore_ascii_case("javascript")
            || l.eq_ignore_ascii_case("tsx")
            || l.eq_ignore_ascii_case("jsx")
    }) {
        return true;
    }
    path.is_some_and(|p| {
        let low = p.to_ascii_lowercase();
        low.ends_with(".ts")
            || low.ends_with(".tsx")
            || low.ends_with(".mts")
            || low.ends_with(".cts")
            || low.ends_with(".js")
            || low.ends_with(".jsx")
            || low.ends_with(".mjs")
            || low.ends_with(".cjs")
    })
}

/// Maps TypeScript ESM (`moduleResolution: "nodenext" | "bundler"`) emitted JS extensions
/// back to their corresponding TypeScript source extensions.
pub fn ts_source_extensions_for_js_spec(low: &str) -> Option<(&str, &'static [&'static str])> {
    if let Some(base) = low.strip_suffix(".js") {
        Some((base, &[".ts", ".tsx", ".d.ts", ".mts", ".cts"]))
    } else if let Some(base) = low.strip_suffix(".jsx") {
        Some((base, &[".tsx", ".ts"]))
    } else if let Some(base) = low.strip_suffix(".mjs") {
        Some((base, &[".mts", ".d.mts"]))
    } else if let Some(base) = low.strip_suffix(".cjs") {
        Some((base, &[".cts", ".d.cts"]))
    } else {
        None
    }
}

/// Strips common tsconfig/bundler path-alias prefixes (`@/`, `~/`, `#/`) from a lowercase specifier.
pub fn strip_ts_alias_prefix(spec_low: &str) -> &str {
    spec_low
        .strip_prefix("@/")
        .or_else(|| spec_low.strip_prefix("~/"))
        .or_else(|| spec_low.strip_prefix("#/"))
        .unwrap_or(spec_low)
}

/// Returns `true` for Node.js built-in module specifiers (`node:*` or bare stdlib roots such as
/// `path`, `fs/promises`, `inspector`) so they never fuzzy-match unrelated workspace files.
pub fn is_node_builtin_module(spec_low: &str) -> bool {
    if spec_low.starts_with("node:") {
        return true;
    }
    let root = spec_low.split('/').next().unwrap_or(spec_low);
    matches!(
        root,
        "assert"
            | "async_hooks"
            | "buffer"
            | "child_process"
            | "cluster"
            | "console"
            | "constants"
            | "crypto"
            | "dgram"
            | "diagnostics_channel"
            | "dns"
            | "domain"
            | "events"
            | "fs"
            | "http"
            | "http2"
            | "https"
            | "inspector"
            | "module"
            | "net"
            | "os"
            | "path"
            | "perf_hooks"
            | "process"
            | "punycode"
            | "querystring"
            | "readline"
            | "repl"
            | "sqlite"
            | "stream"
            | "string_decoder"
            | "sys"
            | "test"
            | "timers"
            | "tls"
            | "trace_events"
            | "tty"
            | "url"
            | "util"
            | "v8"
            | "vm"
            | "wasi"
            | "worker_threads"
            | "zlib"
    )
}
