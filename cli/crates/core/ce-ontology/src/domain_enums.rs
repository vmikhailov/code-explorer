//! Pure ontology domain enums for `Cache` engines/operations, CQRS `Message` roles,
//! `Database` engines/categories, and `Topic` message brokers.

use crate::{NodeKind, RelationshipKind};

/// Canonical `Database` storage category (`relational`, `analytics`, `cache`, `document`, `search`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DatabaseCategoryKind {
    Relational,
    Analytics,
    Cache,
    Document,
    Search,
}

impl DatabaseCategoryKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Relational => "relational",
            Self::Analytics => "analytics",
            Self::Cache => "cache",
            Self::Document => "document",
            Self::Search => "search",
        }
    }

    #[inline]
    pub const fn is_sql_compatible(self) -> bool {
        matches!(self, Self::Relational | Self::Analytics)
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "relational" => Some(Self::Relational),
            "analytics" => Some(Self::Analytics),
            "cache" => Some(Self::Cache),
            "document" => Some(Self::Document),
            "search" => Some(Self::Search),
            _ => None,
        }
    }
}

/// Canonical `Database` backing engine ontology enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DatabaseEngineKind {
    PostgreSql,
    MySql,
    MariaDb,
    ClickHouse,
    BigQuery,
    Redis,
    MongoDb,
    Sqlite,
    SqlServer,
    DynamoDb,
    Elasticsearch,
    OpenSearch,
    Snowflake,
    D1,
    Redshift,
    DuckDb,
    Athena,
    Trino,
    Presto,
    Memcached,
    Dragonfly,
    Valkey,
    KeyDb,
    Firestore,
    CosmosDb,
    CouchDb,
    Couchbase,
    Meilisearch,
    Typesense,
    Algolia,
    Solr,
    H2,
    HsqlDb,
    Lmdb,
    Oracle,
    Db2,
    CockroachDb,
    Neo4j,
    Cassandra,
    YugabyteDb,
    ChromaDb,
    Qdrant,
    Milvus,
    Weaviate,
    Pinecone,
    Vespa,
    MapDb,
}

impl DatabaseEngineKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PostgreSql => "PostgreSQL",
            Self::MySql => "MySQL",
            Self::MariaDb => "MariaDB",
            Self::ClickHouse => "ClickHouse",
            Self::BigQuery => "BigQuery",
            Self::Redis => "Redis",
            Self::MongoDb => "MongoDB",
            Self::Sqlite => "SQLite",
            Self::SqlServer => "SQL Server",
            Self::DynamoDb => "DynamoDB",
            Self::Elasticsearch => "Elasticsearch",
            Self::OpenSearch => "OpenSearch",
            Self::Snowflake => "Snowflake",
            Self::D1 => "D1",
            Self::Redshift => "Redshift",
            Self::DuckDb => "DuckDB",
            Self::Athena => "Athena",
            Self::Trino => "Trino",
            Self::Presto => "Presto",
            Self::Memcached => "Memcached",
            Self::Dragonfly => "Dragonfly",
            Self::Valkey => "Valkey",
            Self::KeyDb => "KeyDB",
            Self::Firestore => "Firestore",
            Self::CosmosDb => "CosmosDB",
            Self::CouchDb => "CouchDB",
            Self::Couchbase => "Couchbase",
            Self::Meilisearch => "Meilisearch",
            Self::Typesense => "Typesense",
            Self::Algolia => "Algolia",
            Self::Solr => "Solr",
            Self::H2 => "H2",
            Self::HsqlDb => "HSQLDB",
            Self::Lmdb => "LMDB",
            Self::Oracle => "Oracle",
            Self::Db2 => "Db2",
            Self::CockroachDb => "CockroachDB",
            Self::Neo4j => "Neo4j",
            Self::Cassandra => "Cassandra",
            Self::YugabyteDb => "YugabyteDB",
            Self::ChromaDb => "ChromaDB",
            Self::Qdrant => "Qdrant",
            Self::Milvus => "Milvus",
            Self::Weaviate => "Weaviate",
            Self::Pinecone => "Pinecone",
            Self::Vespa => "Vespa",
            Self::MapDb => "MapDB",
        }
    }

    #[inline]
    pub const fn category(self) -> DatabaseCategoryKind {
        match self {
            Self::BigQuery
            | Self::ClickHouse
            | Self::Snowflake
            | Self::Redshift
            | Self::DuckDb
            | Self::Athena
            | Self::Trino
            | Self::Presto => DatabaseCategoryKind::Analytics,
            Self::Redis
            | Self::Memcached
            | Self::Dragonfly
            | Self::Valkey
            | Self::KeyDb => DatabaseCategoryKind::Cache,
            Self::MongoDb
            | Self::DynamoDb
            | Self::Firestore
            | Self::CosmosDb
            | Self::CouchDb
            | Self::Couchbase
            | Self::Lmdb
            | Self::Neo4j
            | Self::Cassandra
            | Self::MapDb => DatabaseCategoryKind::Document,
            Self::Elasticsearch
            | Self::OpenSearch
            | Self::Meilisearch
            | Self::Typesense
            | Self::Algolia
            | Self::Solr
            | Self::ChromaDb
            | Self::Qdrant
            | Self::Milvus
            | Self::Weaviate
            | Self::Pinecone
            | Self::Vespa => DatabaseCategoryKind::Search,
            Self::PostgreSql
            | Self::MySql
            | Self::MariaDb
            | Self::Sqlite
            | Self::SqlServer
            | Self::D1
            | Self::H2
            | Self::HsqlDb
            | Self::Oracle
            | Self::Db2
            | Self::CockroachDb
            | Self::YugabyteDb => DatabaseCategoryKind::Relational,
        }
    }

    #[inline]
    pub const fn is_sql_compatible(self) -> bool {
        self.category().is_sql_compatible()
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "postgresql" | "postgres" | "pg" | "pgsql" | "npgsql" => Some(Self::PostgreSql),
            "mysql" => Some(Self::MySql),
            "mariadb" => Some(Self::MariaDb),
            "clickhouse" => Some(Self::ClickHouse),
            "bigquery" => Some(Self::BigQuery),
            "redis" => Some(Self::Redis),
            "mongodb" | "mongo" => Some(Self::MongoDb),
            "sqlite" | "sqlite3" => Some(Self::Sqlite),
            "sqlserver" | "mssql" | "sql server" => Some(Self::SqlServer),
            "dynamodb" => Some(Self::DynamoDb),
            "elasticsearch" => Some(Self::Elasticsearch),
            "opensearch" => Some(Self::OpenSearch),
            "snowflake" => Some(Self::Snowflake),
            "d1" => Some(Self::D1),
            "redshift" => Some(Self::Redshift),
            "duckdb" => Some(Self::DuckDb),
            "athena" => Some(Self::Athena),
            "trino" => Some(Self::Trino),
            "presto" => Some(Self::Presto),
            "memcached" => Some(Self::Memcached),
            "dragonfly" => Some(Self::Dragonfly),
            "valkey" => Some(Self::Valkey),
            "keydb" => Some(Self::KeyDb),
            "firestore" => Some(Self::Firestore),
            "cosmosdb" => Some(Self::CosmosDb),
            "couchdb" => Some(Self::CouchDb),
            "couchbase" => Some(Self::Couchbase),
            "meilisearch" => Some(Self::Meilisearch),
            "typesense" => Some(Self::Typesense),
            "algolia" => Some(Self::Algolia),
            "solr" => Some(Self::Solr),
            "h2" | "h2database" => Some(Self::H2),
            "hsqldb" | "hsql" => Some(Self::HsqlDb),
            "lmdb" => Some(Self::Lmdb),
            "oracle" | "oracledb" => Some(Self::Oracle),
            "db2" | "ibmdb2" => Some(Self::Db2),
            "cockroachdb" | "cockroach" => Some(Self::CockroachDb),
            "neo4j" => Some(Self::Neo4j),
            "cassandra" => Some(Self::Cassandra),
            "yugabytedb" | "yugabyte" => Some(Self::YugabyteDb),
            "chromadb" | "chroma" => Some(Self::ChromaDb),
            "qdrant" => Some(Self::Qdrant),
            "milvus" => Some(Self::Milvus),
            "weaviate" => Some(Self::Weaviate),
            "pinecone" => Some(Self::Pinecone),
            "vespa" => Some(Self::Vespa),
            "mapdb" => Some(Self::MapDb),
            _ => None,
        }
    }
}

/// Canonical `Topic` message broker ontology enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrokerKind {
    Gcp,
    RabbitMq,
    Kafka,
    Nats,
    Sqs,
    Sns,
    BullMq,
    Spring,
    EventBus,
    MediatR,
    CqrsBus,
    Pulsar,
    Generic,
    EventEmitter,
    SocketIo,
}

impl BrokerKind {
    /// Canonical list of lowercase broker labels classified as in-process (never external `Topic`s).
    pub const IN_PROCESS_SQL_IN: &'static str =
        "'mediatr', 'cqrs-bus', 'eventemitter', 'socketio', 'in-memory'";

    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gcp => "gcp",
            Self::RabbitMq => "rabbitmq",
            Self::Kafka => "kafka",
            Self::Nats => "nats",
            Self::Sqs => "sqs",
            Self::Sns => "sns",
            Self::BullMq => "bullmq",
            Self::Spring => "spring",
            Self::EventBus => "eventbus",
            Self::MediatR => "mediatr",
            Self::CqrsBus => "cqrs-bus",
            Self::Pulsar => "pulsar",
            Self::Generic => "queue",
            Self::EventEmitter => "eventemitter",
            Self::SocketIo => "socketio",
        }
    }

    #[inline]
    pub const fn is_in_process(self) -> bool {
        matches!(
            self,
            Self::MediatR | Self::CqrsBus | Self::EventEmitter | Self::SocketIo
        )
    }

    #[inline]
    pub fn is_in_process_label(raw: &str) -> bool {
        Self::from_label(raw).is_some_and(Self::is_in_process)
    }

    #[inline]
    pub const fn broker_type_str(self) -> &'static str {
        match self {
            Self::BullMq | Self::Generic => "generic",
            other => other.as_str(),
        }
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "gcp" | "pubsub" | "gcp-pubsub" => Some(Self::Gcp),
            "rabbitmq" | "amqp" => Some(Self::RabbitMq),
            "kafka" => Some(Self::Kafka),
            "nats" => Some(Self::Nats),
            "sqs" | "aws-sqs" => Some(Self::Sqs),
            "sns" | "aws-sns" => Some(Self::Sns),
            "spring" => Some(Self::Spring),
            "eventbus" | "event_bus" => Some(Self::EventBus),
            "mediatr" => Some(Self::MediatR),
            "cqrs-bus" | "cqrs_bus" | "nestjs-cqrs" => Some(Self::CqrsBus),
            "pulsar" => Some(Self::Pulsar),
            "bullmq" => Some(Self::BullMq),
            "queue" | "generic" => Some(Self::Generic),
            "eventemitter" | "event-emitter" | "in-memory" | "in_memory" => Some(Self::EventEmitter),
            "socketio" => Some(Self::SocketIo),
            _ => None,
        }
    }
}

/// Canonical `Cache` backing engine classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CacheEngineKind {
    Redis,
    Hybrid,
    Distributed,
    Memcached,
    Memory,
    HttpOutput,
}

impl CacheEngineKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Redis => "redis",
            Self::Hybrid => "hybrid",
            Self::Distributed => "distributed",
            Self::Memcached => "memcached",
            Self::Memory => "memory",
            Self::HttpOutput => "http-output",
        }
    }

    #[inline]
    pub const fn default_framework(self) -> &'static str {
        match self {
            Self::Redis => "redis",
            Self::Hybrid => "hybrid-cache",
            Self::Distributed => "distributed-cache",
            Self::Memcached => "memcached",
            Self::Memory => "memory-cache",
            Self::HttpOutput => "http-output-cache",
        }
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "redis" => Some(Self::Redis),
            "hybrid" | "hybrid-cache" => Some(Self::Hybrid),
            "distributed" | "distributed-cache" => Some(Self::Distributed),
            "memcached" => Some(Self::Memcached),
            "memory" | "memory-cache" | "inmemory" | "memorycache" => Some(Self::Memory),
            "http-output" | "http-output-cache" | "outputcache" => Some(Self::HttpOutput),
            _ => None,
        }
    }
}

/// Cache operation polarity emitted as `ReadsCache`, `WritesCache`, or `InvalidatesCache`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheOperationKind {
    ReadOnly,
    ReadThrough,
    Write,
    Invalidate,
}

impl CacheOperationKind {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read",
            Self::ReadThrough => "read_through",
            Self::Write => "write",
            Self::Invalidate => "invalidate",
        }
    }
}

/// Canonical CQRS `Message` operation role (`Query`, `Command`, `Event`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CqrsMessageRole {
    Query,
    Command,
    Event,
}

impl CqrsMessageRole {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Command => "command",
            Self::Event => "event",
        }
    }

    #[inline]
    pub const fn handles_rel(self) -> RelationshipKind {
        match self {
            Self::Query => RelationshipKind::HandlesQuery,
            Self::Command => RelationshipKind::HandlesCommand,
            Self::Event => RelationshipKind::HandlesEvent,
        }
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "query" => Some(Self::Query),
            "command" => Some(Self::Command),
            "event" | "notification" => Some(Self::Event),
            _ => None,
        }
    }
}

/// Canonical project architectural role stored on `ProjectProps.{role, primary_role, all_roles}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectRole {
    Service,
    App,
    Worker,
    CliTool,
    Library,
    SharedLibrary,
    TestSuite,
    Docs,
    Infra,
    Script,
}

impl ProjectRole {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Service => "Service",
            Self::App => "App",
            Self::Worker => "Worker",
            Self::CliTool => "CliTool",
            Self::Library => "Library",
            Self::SharedLibrary => "SharedLibrary",
            Self::TestSuite => "TestSuite",
            Self::Docs => "Docs",
            Self::Infra => "Infra",
            Self::Script => "Script",
        }
    }

    pub fn from_label(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        match lower.as_str() {
            "service" => Some(Self::Service),
            "app" | "frontendapp" => Some(Self::App),
            "worker" => Some(Self::Worker),
            "clitool" | "cli" => Some(Self::CliTool),
            "library" | "lib" => Some(Self::Library),
            "sharedlibrary" | "shared_library" => Some(Self::SharedLibrary),
            "testsuite" | "test" => Some(Self::TestSuite),
            "docs" | "doc" | "documentation" => Some(Self::Docs),
            "infra" | "infrastructure" | "iac" => Some(Self::Infra),
            "script" | "scripts" => Some(Self::Script),
            _ => None,
        }
    }

    #[inline]
    pub const fn is_runtime_workload(self) -> bool {
        matches!(self, Self::Service | Self::App | Self::Worker | Self::CliTool)
    }

    #[inline]
    pub const fn is_non_runtime_artifact(self) -> bool {
        matches!(
            self,
            Self::Docs | Self::Infra | Self::Script | Self::TestSuite
        )
    }

    #[inline]
    pub const fn to_child_node_kind(self) -> Option<NodeKind> {
        match self {
            Self::Service => Some(NodeKind::Service),
            Self::App => Some(NodeKind::App),
            Self::Worker => Some(NodeKind::Worker),
            Self::CliTool => Some(NodeKind::CliTool),
            Self::Library => Some(NodeKind::Library),
            Self::SharedLibrary => Some(NodeKind::SharedLibrary),
            Self::TestSuite => Some(NodeKind::TestSuite),
            Self::Docs | Self::Infra | Self::Script => None,
        }
    }
}
