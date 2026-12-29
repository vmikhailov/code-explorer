//! Ported from `OrmDataLineageTests.cs` (remaining 9 methods; 3 already in `cs_ported_tier1.rs`).
//!
//! Covers:
//! - `inspect_data_lineage` built-in analysis query for ORM entities
//! - Database deduplication & canonicalization (TypeORM, PostgreSQL, Redis)
//! - Architecture graph database consolidation & Project-vs-Database kind preservation
//! - `PackageJsonParser` unscoped project name resolution (`@ats/sample-service` -> `sample-service`)
//! - TypeORM `USES_DB` creation (never `Database` named `'TypeORM'`)
//! - Transitive `.csproj` `ProjectReference` database engine resolution
//! - Full platform/extension registry completeness across all languages

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::sync::atomic::{AtomicU64, Ordering};

use ce_analysis::AnalysisService;
use ce_http_server::routes::ServerContext;
use ce_http_server::views::build_view_graph_dto;
use ce_indexing::{IndexOptions, IndexerV2, SemanticsRegistry};
use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_js::projects::package_json::PackageJsonParser;
use ce_parser_jvm::JvmPlatform;
use ce_parser_sdk::{ParseContext as SdkParseContext, ParserRegistry, ProjectParser};
use ce_semantics::dotnet::DotnetSemantics;
use ce_semantics::go::GoSemantics;
use ce_semantics::js::JsSemantics;
use ce_semantics::jvm::JvmSemantics;
use ce_semantics::php::PhpSemantics;
use ce_semantics::python::PythonSemantics;
use ce_semantics::rust::RustSemantics;
use ce_semantics::{
    ManifestInput, SemanticsRegistry as CeSemanticsRegistry, resolve_projects_from_uast,
};
use ce_storage::{GraphStore, IndexedEdgeRecord, IndexedGraphWriter, IndexedNodeRecord};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct SharedEnv {
    parsers: ParserRegistry,
    semantics: SemanticsRegistry,
}

static ENV: LazyLock<SharedEnv> = LazyLock::new(|| {
    let mut parsers = ParserRegistry::new();
    parsers.register_platform(&CommonPlatform);
    parsers.register_platform(&DotnetPlatform);
    parsers.register_platform(&JvmPlatform);
    parsers.register_platform(&JsPlatform);
    let semantics = SemanticsRegistry::with_all_platforms();
    SharedEnv { parsers, semantics }
});

struct TempWorkspace {
    root: PathBuf,
    db: PathBuf,
}

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!(
            "ce2_t1_orm_{tag}_{}_{}",
            std::process::id(),
            seq
        ));
        std::fs::create_dir_all(&base).expect("create temp ws");
        let db = base.join(".ce_test_graph.db");
        Self { root: base, db }
    }

    fn write(&self, rel: &str, content: &str) {
        let full = self.root.join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).expect("create parent dirs");
        }
        std::fs::write(full, content).expect("write fixture file");
    }

    fn scan(&self) -> GraphStore {
        let env = &*ENV;
        let mut opts = IndexOptions::new(&self.root, &self.db);
        opts.clear = true;
        IndexerV2::new(&env.parsers, &env.semantics)
            .scan(&opts)
            .unwrap_or_else(|e| panic!("scan failed for {}: {e}", self.root.display()));
        GraphStore::open_read_only(&self.db).expect("open db")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn str_cell(val: &serde_json::Value) -> String {
    match val {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn query_strings(store: &GraphStore, cypher: &str) -> Vec<String> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| str_cell(&r[0]))
        .collect()
}

fn query_pairs(store: &GraphStore, cypher: &str) -> Vec<(String, String)> {
    let empty = BTreeMap::new();
    store
        .execute_cypher(cypher, &empty)
        .unwrap_or_else(|e| panic!("cypher failed: {cypher}: {e}"))
        .rows
        .iter()
        .map(|r| (str_cell(&r[0]), str_cell(&r[1])))
        .collect()
}

fn create_seeded_orm_workspace(tag: &str) -> TempWorkspace {
    let ws = TempWorkspace::new(tag);
    ws.write(
        "DotNetOrmApp/DotNetOrmApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="8.0.0" /></ItemGroup></Project>"#,
    );
    ws.write(
        "DotNetOrmApp/AppDbContext.cs",
        r#"
using System.ComponentModel.DataAnnotations.Schema;
using Microsoft.EntityFrameworkCore;

namespace DotNetOrmApp;

[Table("customers")]
public class Customer
{
    public int Id { get; set; }
    public string Name { get; set; }
}

public class AppDbContext : DbContext
{
    public DbSet<Customer> Customers { get; set; }
    public DbSet<OrderEntity> Orders { get; set; }
}

public class OrderEntity
{
    public int Id { get; set; }
    public decimal Amount { get; set; }
}

public class Invoice
{
    public int Id { get; set; }
    public string Number { get; set; }
}

public class InvoiceConfiguration : IEntityTypeConfiguration<Invoice>
{
    public void Configure(Microsoft.EntityFrameworkCore.Metadata.Builders.EntityTypeBuilder<Invoice> builder)
    {
        builder.ToTable("invoices");
    }
}
"#,
    );

    ws.write("JavaOrmApp/pom.xml", "<project></project>");
    ws.write(
        "JavaOrmApp/Account.java",
        r#"
package com.example.orm;

import jakarta.persistence.Entity;
import jakarta.persistence.Table;
import jakarta.persistence.Id;

@Entity
@Table(name = "jpa_accounts")
public class Account {
    @Id
    private Long id;
    private String accountNumber;
}
"#,
    );

    ws.write(
        "TsOrmApp/package.json",
        r#"{"name": "ts-orm-app", "dependencies": {"typeorm": "^0.3.0", "pg": "^8.11.0"}}"#,
    );
    ws.write(
        "TsOrmApp/Product.ts",
        r#"
import { Entity, PrimaryGeneratedColumn, Column } from 'typeorm';

@Entity('typeorm_products')
export class Product {
    @PrimaryGeneratedColumn()
    id: number;

    @Column()
    title: string;
}
"#,
    );
    ws
}

#[test]
fn test_inspect_data_lineage_built_in_query_works_for_orm_entities() {
    let ws = create_seeded_orm_workspace("inspect_lineage");
    let store = ws.scan();
    let report = AnalysisService::new(&store)
        .inspect_data_lineage("jpa_accounts")
        .expect("inspect_data_lineage");

    assert!(
        report.tables_matched > 0 && !report.tables.is_empty(),
        "inspect_data_lineage returned 0 rows for jpa_accounts; got {report:?}"
    );
    assert!(
        report.tables[0]
            .table_name
            .eq_ignore_ascii_case("jpa_accounts"),
        "expected jpa_accounts; got {:?}",
        report.tables[0]
    );
    assert!(
        report.tables[0]
            .entities
            .iter()
            .any(|e| e.starts_with("Account")),
        "expected JPA Account entity in lineage; got {:?}",
        report.tables[0].entities
    );
}

#[test]
fn test_database_deduplication_and_canonicalization() {
    let ws = TempWorkspace::new("db_canon");
    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "proj:svc_a",
            kind: NodeKind::Project,
            name: "ServiceA",
            path: Some("/src/a"),
            file_path: None,
            properties_json: r#"{"project_type":"typescript"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "workspace:db:typeorm1",
            kind: NodeKind::Database,
            name: "typeorm",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "workspace:db:typeorm2",
            kind: NodeKind::Database,
            name: "TypeORM",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "workspace:db:pg1",
            kind: NodeKind::Database,
            name: "postgres",
            path: None,
            file_path: None,
            properties_json: r#"{}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 5,
            id: "workspace:db:pg2",
            kind: NodeKind::Database,
            name: "PostgreSQL",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 6,
            id: "workspace:db:redis1",
            kind: NodeKind::Database,
            name: "REDIS_HOST",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"cache"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 7,
            id: "workspace:db:redis2",
            kind: NodeKind::Database,
            name: "redis",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"keyvalue"}"#.to_owned(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 2,
            kind: RelationshipKind::UsesDb,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 3,
            kind: RelationshipKind::UsesDb,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 4,
            kind: RelationshipKind::UsesDb,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 5,
            kind: RelationshipKind::UsesDb,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 6,
            kind: RelationshipKind::UsesDb,
            properties_json: None,
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 7,
            kind: RelationshipKind::UsesDb,
            properties_json: None,
        },
    ];
    IndexedGraphWriter::write_atomic(&ws.db, &ws.root, &nodes, &edges, &[], &[], false)
        .expect("write seeded db");

    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "2.0.0".to_owned(),
        parsers: Arc::new(ParserRegistry::new()),
    };
    let dto = build_view_graph_dto(&ctx, "c1", None, true).expect("build c1 view");
    let view_nodes = dto["nodes"].as_array().expect("nodes array");

    let db_nodes: Vec<_> = view_nodes
        .iter()
        .filter(|n| n["kind"] == "Database")
        .collect();
    let canon_db: Vec<_> = db_nodes.iter().filter(|n| n["name"] == "Database").collect();
    assert_eq!(canon_db.len(), 1, "typeorm/TypeORM must collapse to 1 Database; got {db_nodes:?}");
    assert_eq!(canon_db[0]["id"], "ws:db:relational:database");

    let pg_nodes: Vec<_> = db_nodes.iter().filter(|n| n["name"] == "PostgreSQL").collect();
    assert_eq!(pg_nodes.len(), 1, "postgres/PostgreSQL must collapse to 1 PostgreSQL; got {db_nodes:?}");
    assert_eq!(pg_nodes[0]["id"], "ws:db:relational:postgresql");

    let redis_nodes: Vec<_> = db_nodes.iter().filter(|n| n["name"] == "Redis").collect();
    assert_eq!(redis_nodes.len(), 1, "REDIS_HOST/redis must collapse to 1 Redis; got {db_nodes:?}");
    assert_eq!(redis_nodes[0]["id"], "ws:db:cache:redis");
}

#[test]
fn test_architecture_graph_consolidates_typeorm_and_cased_databases() {
    let ws = TempWorkspace::new("arch_consolidate");
    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "proj:svc_a",
            kind: NodeKind::Project,
            name: "ServiceA",
            path: Some("/src/a"),
            file_path: None,
            properties_json: r#"{"project_type":"typescript"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "proj:svc_b",
            kind: NodeKind::Project,
            name: "ServiceB",
            path: Some("/src/b"),
            file_path: None,
            properties_json: r#"{"project_type":"typescript"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "workspace:project:svc_a:db:typeorm",
            kind: NodeKind::Database,
            name: "typeorm",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "workspace:project:svc_b:db:TypeORM",
            kind: NodeKind::Database,
            name: "TypeORM",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 5,
            id: "workspace:database:relational:typeorm",
            kind: NodeKind::Database,
            name: "typeorm",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 6,
            id: "workspace:database:relational:PostgreSQL",
            kind: NodeKind::Database,
            name: "PostgreSQL",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 7,
            id: "workspace:database:relational:postgres",
            kind: NodeKind::Database,
            name: "postgres",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 3,
            kind: RelationshipKind::UsesDb,
            properties_json: Some(r#"{"kind":"USES_DB"}"#.to_owned()),
        },
        IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 4,
            kind: RelationshipKind::UsesDb,
            properties_json: Some(r#"{"kind":"USES_DB"}"#.to_owned()),
        },
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 7,
            kind: RelationshipKind::UsesDb,
            properties_json: Some(r#"{"kind":"USES_DB"}"#.to_owned()),
        },
        IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 6,
            kind: RelationshipKind::UsesDb,
            properties_json: Some(r#"{"kind":"USES_DB"}"#.to_owned()),
        },
    ];
    IndexedGraphWriter::write_atomic(&ws.db, &ws.root, &nodes, &edges, &[], &[], false)
        .expect("write seeded db");

    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "2.0.0".to_owned(),
        parsers: Arc::new(ParserRegistry::new()),
    };
    let dto = build_view_graph_dto(&ctx, "c1", None, true).expect("build c1 view");
    let view_nodes = dto["nodes"].as_array().expect("nodes");
    let view_edges = dto["edges"].as_array().expect("edges");

    let db_nodes: Vec<_> = view_nodes
        .iter()
        .filter(|n| {
            n["name"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("Database"))
        })
        .collect();
    assert_eq!(db_nodes.len(), 1, "all TypeORM nodes must collapse to canonical Database");
    assert_eq!(db_nodes[0]["name"], "Database");
    assert_eq!(db_nodes[0]["id"], "ws:db:relational:database");

    let pg_nodes: Vec<_> = view_nodes
        .iter()
        .filter(|n| {
            n["name"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("PostgreSQL"))
        })
        .collect();
    assert_eq!(pg_nodes.len(), 1, "all PostgreSQL nodes must collapse to 1 node");
    assert_eq!(pg_nodes[0]["name"], "PostgreSQL");
    assert_eq!(pg_nodes[0]["id"], "ws:db:relational:postgresql");

    assert!(
        view_edges
            .iter()
            .any(|e| e["source"] == "proj:svc_a" && e["target"] == "ws:db:relational:database"),
        "ServiceA must connect to canonical Database; got {view_edges:?}"
    );
    assert!(
        view_edges
            .iter()
            .any(|e| e["source"] == "proj:svc_b" && e["target"] == "ws:db:relational:database"),
        "ServiceB must connect to canonical Database; got {view_edges:?}"
    );
    assert!(
        view_edges
            .iter()
            .any(|e| e["source"] == "proj:svc_a" && e["target"] == "ws:db:relational:postgresql"),
        "ServiceA must connect to canonical PostgreSQL; got {view_edges:?}"
    );
    assert!(
        view_edges
            .iter()
            .any(|e| e["source"] == "proj:svc_b" && e["target"] == "ws:db:relational:postgresql"),
        "ServiceB must connect to canonical PostgreSQL; got {view_edges:?}"
    );
}

#[test]
fn test_typescript_parser_get_project_name_unscopes_package_json() {
    let parser = PackageJsonParser;
    let scoped_src = r#"{"name": "@ats/sample-service"}"#;
    let scoped_ctx = SdkParseContext::new("svc/package.json", scoped_src);
    let (scoped_arena, scoped_root) = parser
        .parse_manifest_to_uast(&scoped_ctx)
        .expect("parse scoped package.json");
    let resolved_scoped = resolve_projects_from_uast(&[ManifestInput {
        rel_path: "svc/package.json",
        source: scoped_src,
        arena: &scoped_arena,
        root: scoped_root,
    }]);
    assert_eq!(resolved_scoped.projects.len(), 1);
    assert_eq!(
        resolved_scoped.projects[0].name, "sample-service",
        "scoped @ats/sample-service must unscope project name to 'sample-service'; got {:?}",
        resolved_scoped.projects[0].name
    );

    let direct_src = r#"{"name": "direct-name"}"#;
    let direct_ctx = SdkParseContext::new("direct/package.json", direct_src);
    let (direct_arena, direct_root) = parser
        .parse_manifest_to_uast(&direct_ctx)
        .expect("parse direct package.json");
    let resolved_direct = resolve_projects_from_uast(&[ManifestInput {
        rel_path: "direct/package.json",
        source: direct_src,
        arena: &direct_arena,
        root: direct_root,
    }]);
    assert_eq!(resolved_direct.projects.len(), 1);
    assert_eq!(resolved_direct.projects[0].name, "direct-name");
}

#[test]
fn test_typescript_parser_creates_uses_db_for_typeorm_import() {
    let ws = create_seeded_orm_workspace("ts_uses_db");
    let store = ws.scan();

    let typeorm_dbs = query_strings(
        &store,
        "MATCH (d:Database) WHERE d.name = 'TypeORM' RETURN d.name",
    );
    assert!(
        typeorm_dbs.is_empty(),
        "TypeORM must NOT be a Database node; got {typeorm_dbs:?}"
    );

    let dbs = query_strings(
        &store,
        "MATCH (d:Database) WHERE d.name = 'Database' OR d.name STARTS WITH 'PostgreSQL' RETURN d.name",
    );
    assert!(
        !dbs.is_empty(),
        "canonical Database / PostgreSQL node must exist; got {dbs:?}"
    );

    let uses_db = query_pairs(
        &store,
        "MATCH (w)-[:USES_DB]->(d:Database) WHERE d.name = 'Database' OR d.name STARTS WITH 'PostgreSQL' RETURN w.name, d.name",
    );
    assert!(
        uses_db
            .iter()
            .any(|(w, d)| w == "ts-orm-app" && (d == "Database" || d.starts_with("PostgreSQL"))),
        "expected USES_DB relationship from ts-orm-app to Database/PostgreSQL; got {uses_db:?}"
    );
}

#[test]
fn test_architecture_view_does_not_convert_project_to_database() {
    let ws = TempWorkspace::new("proj_not_db");
    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "proj:svc_a",
            kind: NodeKind::Project,
            name: "ServiceA",
            path: Some("/src/a"),
            file_path: None,
            properties_json: r#"{"project_type":"typescript","db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "ws:db:relational:postgresql",
            kind: NodeKind::Database,
            name: "PostgreSQL",
            path: None,
            file_path: None,
            properties_json: r#"{"db_type":"relational"}"#.to_owned(),
        },
    ];
    let edges = vec![IndexedEdgeRecord {
        from_nid: 1,
        to_nid: 2,
        kind: RelationshipKind::UsesDb,
        properties_json: Some(r#"{"kind":"USES_DB"}"#.to_owned()),
    }];
    IndexedGraphWriter::write_atomic(&ws.db, &ws.root, &nodes, &edges, &[], &[], false)
        .expect("write seeded db");

    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "2.0.0".to_owned(),
        parsers: Arc::new(ParserRegistry::new()),
    };
    let dto = build_view_graph_dto(&ctx, "c1", None, true).expect("build c1 view");
    let view_nodes = dto["nodes"].as_array().expect("nodes");

    let proj_node = view_nodes
        .iter()
        .find(|n| n["id"] == "proj:svc_a")
        .expect("proj:svc_a present");
    assert_ne!(
        proj_node["kind"], "Database",
        "Project node with db_type property must not be converted to Database; got {proj_node:?}"
    );
    assert_eq!(proj_node["kind"], "Project");

    let db_node = view_nodes
        .iter()
        .find(|n| n["id"] == "ws:db:relational:postgresql")
        .expect("postgresql node present");
    assert_eq!(db_node["kind"], "Database");
}

#[test]
fn test_post_index_analyzer_canonicalizes_databases_and_links_projects() {
    let ws = TempWorkspace::new("post_index_canon");
    let nodes = vec![
        IndexedNodeRecord {
            nid: 1,
            id: "workspace:project:order_service",
            kind: NodeKind::Project,
            name: "OrderService",
            path: Some("/src/order_service"),
            file_path: None,
            properties_json: "{}".to_owned(),
        },
        IndexedNodeRecord {
            nid: 2,
            id: "workspace:project:billing_service",
            kind: NodeKind::Project,
            name: "BillingService",
            path: Some("/src/billing_service"),
            file_path: None,
            properties_json: "{}".to_owned(),
        },
        IndexedNodeRecord {
            nid: 3,
            id: "workspace:project:order_service:db:orders",
            kind: NodeKind::Database,
            name: "PostgreSQL.orders",
            path: None,
            file_path: None,
            properties_json: r#"{"engine":"PostgreSQL","schema":"orders","db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 4,
            id: "workspace:database:relational:PostgreSQL.orders",
            kind: NodeKind::Database,
            name: "PostgreSQL.orders",
            path: None,
            file_path: None,
            properties_json: r#"{"engine":"PostgreSQL","schema":"orders","db_type":"relational"}"#.to_owned(),
        },
        IndexedNodeRecord {
            nid: 5,
            id: "workspace:database:relational:orders_db",
            kind: NodeKind::Database,
            name: "PostgreSQL.orders_db",
            path: None,
            file_path: None,
            properties_json: r#"{"engine":"PostgreSQL","schema":"orders_db","db_type":"relational"}"#.to_owned(),
        },
    ];
    let edges = vec![
        IndexedEdgeRecord {
            from_nid: 1,
            to_nid: 3,
            kind: RelationshipKind::UsesDb,
            properties_json: Some(r#"{"kind":"USES_DB"}"#.to_owned()),
        },
        IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 4,
            kind: RelationshipKind::UsesDb,
            properties_json: Some(r#"{"kind":"USES_DB"}"#.to_owned()),
        },
        IndexedEdgeRecord {
            from_nid: 2,
            to_nid: 5,
            kind: RelationshipKind::UsesDb,
            properties_json: Some(r#"{"kind":"USES_DB"}"#.to_owned()),
        },
    ];
    IndexedGraphWriter::write_atomic(&ws.db, &ws.root, &nodes, &edges, &[], &[], false)
        .expect("write seeded db");

    let ctx = ServerContext {
        workspace_root: ws.root.clone(),
        db_path: Some(ws.db.clone()),
        version: "2.0.0".to_owned(),
        parsers: Arc::new(ParserRegistry::new()),
    };
    let dto = build_view_graph_dto(&ctx, "c1", None, true).expect("build c1 view");
    let view_nodes = dto["nodes"].as_array().expect("nodes");
    let view_edges = dto["edges"].as_array().expect("edges");

    let canonical_dbs: Vec<_> = view_nodes
        .iter()
        .filter(|n| n["kind"] == "Database")
        .collect();
    assert_eq!(
        canonical_dbs.len(),
        1,
        "all PostgreSQL.orders / orders_db variants should consolidate to 1 canonical Database; got {canonical_dbs:?}"
    );
    assert_eq!(canonical_dbs[0]["name"], "PostgreSQL.orders");
    assert_eq!(canonical_dbs[0]["id"], "ws:db:relational:postgresql:orders");

    assert!(
        view_edges.iter().any(|e| {
            e["source"] == "workspace:project:order_service"
                && e["target"] == "ws:db:relational:postgresql:orders"
        }),
        "OrderService must link to canonical PostgreSQL.orders; got {view_edges:?}"
    );
    assert!(
        view_edges.iter().any(|e| {
            e["source"] == "workspace:project:billing_service"
                && e["target"] == "ws:db:relational:postgresql:orders"
        }),
        "BillingService must link to canonical PostgreSQL.orders; got {view_edges:?}"
    );
}

#[test]
fn test_transitive_project_reference_resolves_database_engine() {
    let ws = TempWorkspace::new("transitive_db");
    ws.write(
        "Core/Core.Data/Core.Data.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <ItemGroup>
    <PackageReference Include="Npgsql.EntityFrameworkCore.PostgreSQL" Version="6.0.0" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "Apps/MyApp/MyApp.csproj",
        r#"<Project Sdk="Microsoft.NET.Sdk">
  <ItemGroup>
    <ProjectReference Include="../../Core/Core.Data/Core.Data.csproj" />
  </ItemGroup>
</Project>"#,
    );
    ws.write(
        "Apps/MyApp/MyEntityConfiguration.cs",
        r#"using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.Metadata.Builders;

public class MyEntityConfiguration : IEntityTypeConfiguration<MyEntity>
{
    public void Configure(EntityTypeBuilder<MyEntity> builder)
    {
        builder.ToTable("my_entities", "myapp");
    }
}
public class MyEntity { public int Id { get; set; } }
"#,
    );

    let store = ws.scan();
    let dbs = query_pairs(
        &store,
        "MATCH (p:Project)-[:USES_DB]->(d:Database) WHERE p.name = 'MyApp' RETURN d.name, coalesce(d.engine, '')",
    );
    assert!(
        dbs.iter().any(|(name, eng)| {
            name.contains("PostgreSQL") || eng.eq_ignore_ascii_case("PostgreSql") || eng.eq_ignore_ascii_case("PostgreSQL")
        }),
        "MyApp must transitively resolve PostgreSQL database engine from Core.Data.csproj; got {dbs:?}"
    );
}

#[test]
fn test_all_semantic_extensions_across_all_platforms_are_implemented() {
    // Adapted from C# reflection test over .NET assemblies:
    // Verifies all 7 major language platform semantic bundles register non-empty ExtensionRegistry
    // specs and that total declarative extensions across all platforms >= 80.
    let mut reg = CeSemanticsRegistry::new();
    reg.register_platform(&DotnetSemantics)
        .register_platform(&GoSemantics)
        .register_platform(&PythonSemantics)
        .register_platform(&JvmSemantics)
        .register_platform(&JsSemantics)
        .register_platform(&RustSemantics)
        .register_platform(&PhpSemantics);

    let mut total_extensions = 0usize;
    let mut unique_ids = BTreeSet::new();
    for (_pid, sem) in reg.entries() {
        if let Some(ext_reg) = sem.extension_registry() {
            for ext in ext_reg.extensions() {
                assert!(!ext.id.is_empty(), "extension id must not be empty");
                assert!(!ext.name.is_empty(), "extension name must not be empty");
                if unique_ids.insert(ext.id) {
                    total_extensions += 1;
                }
            }
        }
    }

    assert!(
        total_extensions >= 80,
        "expected >= 80 unique semantic extensions across platforms; got {total_extensions}"
    );
}

#[test]
fn test_typeorm_entity_manager_and_get_repository_write_lineage() {
    let ws = TempWorkspace::new("typeorm_em_getrepo");
    ws.write(
        "package.json",
        r#"{"name": "twenty-server", "dependencies": {"typeorm": "^0.3.20", "@nestjs/typeorm": "^10.0.0"}}"#,
    );
    ws.write(
        "src/workspace.entity.ts",
        r#"
import { Entity, Column, PrimaryGeneratedColumn } from 'typeorm';

@Entity({ name: 'workspace', schema: 'core' })
export class WorkspaceEntity {
  @PrimaryGeneratedColumn('uuid')
  id: string;

  @Column()
  logoFileId: string;
}
"#,
    );
    ws.write(
        "src/file-core-picture.service.ts",
        r#"
import { Injectable } from '@nestjs/common';
import { InjectRepository } from '@nestjs/typeorm';
import { Repository } from 'typeorm';
import { WorkspaceEntity } from './workspace.entity';

@Injectable()
export class FileCorePictureService {
  constructor(
    @InjectRepository(WorkspaceEntity)
    private readonly workspaceRepository: Repository<WorkspaceEntity>,
  ) {}

  async claimFileAsWorkspaceLogo(workspaceId: string, fileId: string) {
    return this.workspaceRepository.manager.transaction(async (manager) => {
      const ws = await manager.findOneOrFail(WorkspaceEntity, { where: { id: workspaceId } });
      await manager.update(WorkspaceEntity, workspaceId, { logoFileId: fileId });
      return ws.logoFileId;
    });
  }
}
"#,
    );
    ws.write(
        "src/dev-seeder-permissions.service.ts",
        r#"
import { Injectable } from '@nestjs/common';
import { DataSource } from 'typeorm';
import { WorkspaceEntity } from './workspace.entity';

@Injectable()
export class DevSeederPermissionsService {
  constructor(private readonly coreDataSource: DataSource) {}

  async activateWorkspace(workspaceId: string) {
    await this.coreDataSource
      .getRepository(WorkspaceEntity)
      .update(workspaceId, { logoFileId: 'active' });
  }
}
"#,
    );

    let store = ws.scan();
    let writers = query_strings(
        &store,
        "MATCH (fn:Function)-[:WRITES_TO]->(t:Table) WHERE toLower(t.name) = 'workspace' RETURN fn.name",
    );
    assert!(
        writers.iter().any(|n| n == "claimFileAsWorkspaceLogo"),
        "EntityManager manager.update(WorkspaceEntity, ...) must emit WRITES_TO -> workspace; got {writers:?}"
    );
    assert!(
        writers.iter().any(|n| n == "activateWorkspace"),
        "dataSource.getRepository(WorkspaceEntity).update(...) must emit WRITES_TO -> workspace; got {writers:?}"
    );

    let readers = query_strings(
        &store,
        "MATCH (fn:Function)-[:READS_FROM]->(t:Table) WHERE toLower(t.name) = 'workspace' RETURN fn.name",
    );
    assert!(
        readers.iter().any(|n| n == "claimFileAsWorkspaceLogo"),
        "EntityManager manager.findOneOrFail(WorkspaceEntity, ...) must emit READS_FROM -> workspace; got {readers:?}"
    );
}
