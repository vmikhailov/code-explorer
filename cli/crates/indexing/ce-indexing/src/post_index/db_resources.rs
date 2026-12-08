//! Layer 4/5 Database, DataSet, and Table materialization & reconciliation.
//!
//! Direct port of C# `ResourceSemanticAnalyzer` (`Drivers.cs`, `Resources.cs`),
//! `NestedSqlParser.BuildSqlHierarchy`, and canonical `Table` ID reconciliation.

use ce_ontology::{DatabaseEngineKind, NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, extract_sql_table_ops, ids};
use rustc_hash::{FxHashMap, FxHashSet};

const PREFIX_WS_PROJ: &str = "ws:p:";
const PREFIX_WS_PKG: &str = "ws:pkg:";
const EXT_SQL: &str = ".sql";

const ORM_IMPORT_PROVIDERS: &[(&str, &str)] = &[
    ("@nestjs/typeorm", "TypeORM"),
    ("typeorm", "TypeORM"),
    ("@nestjs/sequelize", "Sequelize"),
    ("sequelize-typescript", "Sequelize"),
    ("sequelize", "Sequelize"),
    ("@prisma/client", "Prisma"),
    ("prisma", "Prisma"),
    ("drizzle-orm", "Drizzle"),
    ("knex", "Knex"),
    ("entityframeworkcore", "EF Core"),
    ("dapper", "Dapper"),
    ("gorm.io/gorm", "GORM"),
    ("sqlalchemy", "SQLAlchemy"),
    ("peewee", "Peewee"),
    ("jakarta.persistence", "JPA"),
    ("javax.persistence", "JPA"),
    ("org.hibernate", "Hibernate"),
    ("jmoiron/sqlx", "sqlx"),
    ("sea_orm", "SeaORM"),
    ("diesel", "Diesel"),
];

const DIRECT_DB_IMPORT_DRIVERS: &[(&str, &str, &str)] = &[
    ("pg-promise", "PostgreSQL", "relational"),
    ("@types/pg", "PostgreSQL", "relational"),
    ("tokio_postgres", "PostgreSQL", "relational"),
    ("tokio-postgres", "PostgreSQL", "relational"),
    ("npgsql", "PostgreSQL", "relational"),
    ("psycopg", "PostgreSQL", "relational"),
    ("asyncpg", "PostgreSQL", "relational"),
    ("jackc/pgx", "PostgreSQL", "relational"),
    ("lib/pq", "PostgreSQL", "relational"),
    ("postgres", "PostgreSQL", "relational"),
    ("mysql2", "MySQL", "relational"),
    ("pymysql", "MySQL", "relational"),
    ("go-sql-driver/mysql", "MySQL", "relational"),
    ("mysql", "MySQL", "relational"),
    ("sqlclient", "SQL Server", "relational"),
    ("tedious", "SQL Server", "relational"),
    ("mssql", "SQL Server", "relational"),
    ("better-sqlite3", "SQLite", "relational"),
    ("go-sqlite3", "SQLite", "relational"),
    ("rusqlite", "SQLite", "relational"),
    ("sqlite3", "SQLite", "relational"),
    ("@google-cloud/bigquery", "BigQuery", "analytics"),
    ("cloud.google.com/go/bigquery", "BigQuery", "analytics"),
    ("clickhouse-go", "ClickHouse", "analytics"),
    ("@clickhouse/client", "ClickHouse", "analytics"),
    ("clickhouse", "ClickHouse", "analytics"),
    ("mongo-driver", "MongoDB", "document"),
    ("mongoose", "MongoDB", "document"),
    ("pymongo", "MongoDB", "document"),
    ("mongodb", "MongoDB", "document"),
    ("ioredis", "Redis", "cache"),
    ("redis", "Redis", "cache"),
];

const SCHEMA_STOP_WORDS: &[&str] = &[
    "defaultschemaname", "defaultschema", "schemaname", "schema", "string", "str", "true",
    "false", "null", "none", "undefined", "database", "db", "dbname", "db_name", "dataset",
    "example", "localhost", "select", "from", "where", "table", "index", "into", "update",
    "delete", "insert",
];

fn classify_manifest_pkg_driver(pkg: &str) -> Option<(&'static str, &'static str)> {
    let p = pkg.to_ascii_lowercase();
    if p == "pg" {
        return Some(("PostgreSQL", "relational"));
    }
    DIRECT_DB_IMPORT_DRIVERS
        .iter()
        .find(|&&(t, _, _)| p.contains(t))
        .map(|&(_, eng, dt)| (eng, dt))
}

fn detect_file_db_driver(imports: &[String]) -> Option<(&'static str, &'static str)> {
    imports.iter().find_map(|imp| classify_manifest_pkg_driver(imp))
}

fn infer_relational_engine_from_imports(imports: &[String]) -> &'static str {
    detect_file_db_driver(imports)
        .filter(|&(_, dt)| dt == "relational")
        .map(|(eng, _)| eng)
        .unwrap_or("PostgreSQL")
}

fn match_file_db_imports(
    imports: &[String],
) -> Vec<(&'static str, &'static str, bool, bool, &'static str)> {
    let mut out: Vec<(&'static str, &'static str, bool, bool, &'static str)> = Vec::new();
    for imp in imports {
        let low = imp.to_ascii_lowercase();
        if let Some(&(_, prov)) = ORM_IMPORT_PROVIDERS.iter().find(|&&(t, _)| low.contains(t)) {
            if !out.iter().any(|(_, _, orm, _, _)| *orm) {
                out.push(("ORM", "relational", true, false, prov));
            }
            continue;
        }
        if matches!(low.as_str(), "database/sql" | "java.sql") {
            if !out.iter().any(|(_, _, _, is_gen, _)| *is_gen) {
                out.push(("SQL", "relational", false, true, "SQL"));
            }
            continue;
        }
        if let Some((eng, dt)) = classify_manifest_pkg_driver(&low)
            && !out.iter().any(|(e, _, _, _, _)| *e == eng)
        {
            out.push((eng, dt, false, false, eng));
        }
    }
    out
}

fn concrete_non_orm_query_engine(raw: &str) -> Option<&'static str> {
    if crate::projects::is_orm_placeholder_db_name(raw)
        || matches!(raw, "ORM" | "SQL" | "Database" | "default")
    {
        return None;
    }
    ids::canonical_db_engine_name(raw)
}

fn detect_nested_sql_engine<'a>(raw_sql: &str, fp: &str, fallback_rel: &'a str) -> &'a str {
    let low_sql = raw_sql.to_ascii_lowercase();
    let low_fp = fp.to_ascii_lowercase();
    if low_sql.contains("_table_suffix")
        || low_sql.contains("bigquery")
        || low_sql.contains("bq.driver")
        || low_fp.contains("bq-")
        || low_fp.contains("bigquery")
    {
        "BigQuery"
    } else if low_sql.contains("mergetree")
        || low_sql.contains("clickhouse")
        || low_fp.contains("clickhouse")
    {
        "ClickHouse"
    } else if low_sql.contains("snowflake")
        || low_sql.contains("account_usage")
        || low_fp.contains("snowflake")
    {
        "Snowflake"
    } else {
        fallback_rel
    }
}

fn default_schema_for_engine(eng: &str, db_type: &str) -> String {
    let low = eng.to_ascii_lowercase();
    let s = if low.contains("sqlserver") || low.contains("sql server") || low.contains("mssql") {
        "dbo"
    } else if low.contains("sqlite") {
        "main"
    } else if low.contains("redis") || db_type == "cache" {
        "cache"
    } else if low.contains("mongo") {
        "default"
    } else if low.contains("bigquery") {
        "defaults"
    } else {
        "public"
    };
    s.to_owned()
}

fn clean_project_name_to_domain(project_name: &str) -> String {
    let mut cleaned = project_name
        .trim()
        .rsplit('.')
        .next()
        .unwrap_or(project_name)
        .to_ascii_lowercase()
        .replace('_', "-");
    if !cleaned.ends_with("bff") {
        for suf in ["-service", "-api", "-srv", "-app", "-worker"] {
            if let Some(rest) = cleaned.strip_suffix(suf)
                && !rest.is_empty()
            {
                cleaned = rest.to_owned();
                break;
            }
        }
    }
    cleaned.trim_matches(['-', '_']).to_owned()
}

fn is_default_schema_token(s: &str) -> bool {
    matches!(
        s.to_ascii_lowercase().as_str(),
        "" | "public" | "dbo" | "default" | "main" | "cache"
    )
}

const PROP_DISPLAY_NAME: &str = "display_name";
const PROP_ENGINE: &str = "engine";
const PROP_DB_TYPE: &str = "db_type";
const PROP_SCHEMA: &str = "schema";
const PROP_PROVIDER: &str = "provider";
const PROP_TECHNOLOGY: &str = "technology";
const PROP_ROLE: &str = "role";
const PROP_IS_EXPLICIT_SCHEMA: &str = "is_explicit_schema";
const PROP_IS_IMPLICIT_SCHEMA: &str = "is_implicit_schema";
const PROP_IS_CANONICAL: &str = "is_canonical";
const PROP_IS_SEMANTIC_ENTITY: &str = "is_semantic_entity";
const PROP_LAYER: &str = "layer";
const PROP_LAYER_ID: &str = "layerId";
const PROP_LAYER_NAME: &str = "layerName";
const PROP_LAYER_COLOR: &str = "layerColor";
const PROP_LAYER_ICON: &str = "layerIcon";
const VAL_ROLE_DATABASE: &str = "database";
const VAL_LAYER_FOUNDATION: &str = "layer_foundation";
const VAL_LAYER_FOUNDATION_NAME: &str = "Storage & Foundation";
const VAL_LAYER_FOUNDATION_COLOR: &str = "#34d399";
const VAL_LAYER_FOUNDATION_ICON: &str = "🗄️";

const PLACEHOLDER_DATASET_IDENTS: &[&str] = &[
    "dataset_id",
    "datasetid",
    "modelnames",
    "requestid",
    "projectid",
    "project_id",
];

#[derive(Clone, Default)]
struct ProjectDbMeta {
    name: String,
    dir: String,
    is_library: bool,
    is_test: bool,
    driver: Option<(&'static str, &'static str)>,
    sql_schemas: Vec<String>,
    has_sql_lit: bool,
    cfg_dbs: Vec<(String, String)>, // (engine, schema)
}

#[derive(Clone)]
struct FileDbInput {
    path: String,
    proj_id: String,
    imports: Vec<String>,
    has_entity: bool,
    has_sql_call: bool,
    has_sql_lit: bool,
    declared_schemas: Vec<String>,
    sql_schemas: Vec<String>,
}

pub(super) fn materialize_databases_and_sql_hierarchy(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    let mut projects = collect_project_db_meta(nodes, edges);
    let proj_dirs = build_sorted_proj_dirs(&projects);
    let proj_consts = collect_project_constants(nodes, &proj_dirs);
    let proj_topo_order = collect_project_syntax_order(nodes);
    let mut files = collect_file_db_inputs(nodes, &proj_dirs, &mut projects);
    files.sort_by(|a, b| {
        let oa = proj_topo_order.get(a.proj_id.as_str()).copied().unwrap_or(usize::MAX);
        let ob = proj_topo_order.get(b.proj_id.as_str()).copied().unwrap_or(usize::MAX);
        oa.cmp(&ob).then_with(|| a.path.cmp(&b.path))
    });

    let mut existing_ids: FxHashSet<String> = nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();
    let mut new_nodes: Vec<ExtractedNode> = Vec::new();
    let mut first_relational_engine: Option<String> = None;
    let mut first_rel_or_analytics_engine: Option<String> = None;
    let mut proj_rel_engine: FxHashMap<String, String> = FxHashMap::default();
    let mut schema_alias_registry: FxHashMap<String, (String, String)> = FxHashMap::default();
    let mut provider_by_db_id: FxHashMap<String, &'static str> = FxHashMap::default();
    let mut table_schema_engine: FxHashMap<(String, String), String> = FxHashMap::default();
    let mut proj_table_qualified: FxHashMap<(String, String), String> = FxHashMap::default();

    // Group inline `Query` nodes by normalized file path so Layer 4 runs `EndpointSemanticAnalyzer`
    // (`NestedSqlParser`) and `ResourceSemanticAnalyzer` interleaved file-by-file in topological project order!
    let mut queries_by_file: FxHashMap<&str, Vec<&ExtractedNode>> = FxHashMap::default();
    for n in nodes.iter() {
        if n.kind == NodeKind::Query {
            let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
            if !fp.is_empty()
                && !fp.to_ascii_lowercase().ends_with(EXT_SQL)
                && !ce_parsers_shared::is_test_file_path(fp)
            {
                queries_by_file.entry(fp).or_default().push(n);
            }
        }
    }

    let mut seen_cfg_projs: FxHashSet<&str> = FxHashSet::default();
    for f in &files {
        let Some(pm) = projects.get(&f.proj_id) else {
            continue;
        };
        if pm.is_test {
            continue;
        }
        // Step 1 (`Layer4SemanticAnalyzer.cs:901-907`): Project-level config DBs enter ResourceRegistry first.
        if seen_cfg_projs.insert(f.proj_id.as_str()) {
            for (cfg_eng, cfg_sch) in &pm.cfg_dbs {
                if let Some(canon_eng) = ids::canonical_db_engine_name(cfg_eng) {
                    let dt = ids::infer_db_type(canon_eng);
                    if (dt == "relational" || dt == "analytics")
                        && first_rel_or_analytics_engine.is_none()
                    {
                        first_rel_or_analytics_engine = Some(canon_eng.to_owned());
                    }
                    if dt == "relational" {
                        if first_relational_engine.is_none() {
                            first_relational_engine = Some(canon_eng.to_owned());
                        }
                        proj_rel_engine
                            .entry(f.proj_id.clone())
                            .or_insert_with(|| canon_eng.to_owned());
                    }
                    let sch_key = cfg_sch.to_ascii_lowercase();
                    if !is_default_schema_token(&sch_key) {
                        schema_alias_registry
                            .entry(sch_key)
                            .or_insert_with(|| (canon_eng.to_owned(), dt.to_owned()));
                    }
                }
            }
        }

        // Step 2 (`Layer4SemanticAnalyzer.cs:921`): `EndpointSemanticAnalyzer` (`NestedSqlParser`) on this file.
        if let Some(f_queries) = queries_by_file.remove(f.path.as_str()) {
            let ctx_rel = first_relational_engine.as_deref().unwrap_or("default");
            let ctx_any = first_rel_or_analytics_engine.as_deref().unwrap_or(ctx_rel);
            materialize_inline_queries(
                &f_queries,
                &proj_dirs,
                ctx_rel,
                ctx_any,
                &proj_rel_engine,
                &mut existing_ids,
                &mut seen_edges,
                &mut new_nodes,
                edges,
                &mut table_schema_engine,
                &mut proj_table_qualified,
            );
        }

        // Step 3 (`Layer4SemanticAnalyzer.cs:929`): `ResourceSemanticAnalyzer` on this file.
        run_resource_analyzer_for_file(
            f,
            pm,
            &proj_consts,
            &mut first_relational_engine,
            &mut first_rel_or_analytics_engine,
            &mut proj_rel_engine,
            &mut schema_alias_registry,
            &mut provider_by_db_id,
            &mut existing_ids,
            &mut seen_edges,
            &mut new_nodes,
            edges,
        );
    }

    // Any remaining inline queries in files that had no `FileDbInput` entry:
    let default_ctx_rel_engine = first_relational_engine
        .as_deref()
        .unwrap_or(DatabaseEngineKind::PostgreSql.as_str())
        .to_owned();
    let default_any_sql_engine = first_rel_or_analytics_engine
        .as_deref()
        .unwrap_or(default_ctx_rel_engine.as_str())
        .to_owned();
    let mut leftover_queries: Vec<&ExtractedNode> = Vec::new();
    let mut leftover_paths: Vec<&str> = queries_by_file.keys().copied().collect();
    leftover_paths.sort_unstable();
    for p in leftover_paths {
        if let Some(mut qs) = queries_by_file.remove(p) {
            leftover_queries.append(&mut qs);
        }
    }
    if !leftover_queries.is_empty() {
        materialize_inline_queries(
            &leftover_queries,
            &proj_dirs,
            &default_ctx_rel_engine,
            &default_any_sql_engine,
            &proj_rel_engine,
            &mut existing_ids,
            &mut seen_edges,
            &mut new_nodes,
            edges,
            &mut table_schema_engine,
            &mut proj_table_qualified,
        );
    }

    nodes.append(&mut new_nodes);
    finalize_canonical_database_props(nodes, &provider_by_db_id);

    // Pass 3: Reconcile duplicate unqualified `ws:tbl:<table>` with project-qualified tables
    reconcile_canonical_tables(
        nodes,
        edges,
        &proj_dirs,
        &proj_rel_engine,
        &table_schema_engine,
        &proj_table_qualified,
    );

    // Strip temporary Layer 3/4 DB signal properties
    strip_temp_db_signal_props(nodes);
}

#[allow(clippy::too_many_arguments)]
fn run_resource_analyzer_for_file(
    f: &FileDbInput,
    pm: &ProjectDbMeta,
    proj_consts: &FxHashMap<(String, String), String>,
    first_relational_engine: &mut Option<String>,
    first_rel_or_analytics_engine: &mut Option<String>,
    proj_rel_engine: &mut FxHashMap<String, String>,
    schema_alias_registry: &mut FxHashMap<String, (String, String)>,
    provider_by_db_id: &mut FxHashMap<String, &'static str>,
    existing_ids: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    let matched = match_file_db_imports(&f.imports);
    let mut parsers = matched;
    let mut synthesized = false;
    if parsers.is_empty() && should_synthesize_db_wrapper(f, pm, proj_consts) {
        let eng = infer_relational_engine_from_imports(&f.imports);
        parsers.push((eng, "relational", false, false, eng));
        synthesized = true;
    }

    for (parser_eng, parser_type, is_orm, is_generic_sql, parser_provider) in parsers {
        let mut db_type = parser_type;
        let detected = if is_generic_sql {
            detect_file_db_driver(&f.imports).or(pm.driver)
        } else if is_orm {
            pm.driver.or_else(|| detect_file_db_driver(&f.imports))
        } else {
            None
        };
        let mut target_engine: Option<&str> = if let Some((de, dt)) = detected {
            db_type = dt;
            Some(de)
        } else if !parser_eng.is_empty() && !parser_eng.eq_ignore_ascii_case("SQL") {
            Some(parser_eng)
        } else {
            None
        };

        let mut declared_schemas: Vec<String> = Vec::new();
        if db_type == "relational" || db_type == "document" {
            collect_resolved_file_schemas(f, &pm.name, proj_consts, &mut declared_schemas);
        }
        if declared_schemas.is_empty() {
            let p_low = pm.name.to_ascii_lowercase();
            for cand in f.sql_schemas.iter().chain(pm.sql_schemas.iter()) {
                let resolved_cand = if synthesized {
                    proj_consts
                        .get(&(p_low.clone(), cand.to_ascii_lowercase()))
                        .map(String::as_str)
                        .filter(|v| is_valid_schema_name(v))
                        .unwrap_or(cand.as_str())
                } else {
                    cand.as_str()
                };
                if is_valid_schema_name(resolved_cand)
                    && !declared_schemas
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(resolved_cand))
                {
                    declared_schemas.push(resolved_cand.to_owned());
                }
            }
        }

        let mut has_canonical_cfg = false;
        if declared_schemas.is_empty() {
            for (cfg_eng, cfg_sch) in &pm.cfg_dbs {
                if (target_engine.is_none()
                    || target_engine.is_some_and(|te| te.eq_ignore_ascii_case(cfg_eng)))
                    && is_valid_schema_name(cfg_sch)
                {
                    if target_engine.is_none() {
                        target_engine = ids::canonical_db_engine_name(cfg_eng);
                    }
                    declared_schemas.push(cfg_sch.clone());
                    has_canonical_cfg = true;
                    break;
                }
            }
        }

        let is_rel = db_type == "relational";
        if let Some(te) = target_engine
            && te.eq_ignore_ascii_case("SQLite")
            && (declared_schemas.is_empty()
                || declared_schemas[0].eq_ignore_ascii_case("dbo")
                || declared_schemas[0].eq_ignore_ascii_case("default"))
        {
            declared_schemas.clear();
            declared_schemas.push("main".to_owned());
        }

        if is_rel
            && declared_schemas.is_empty()
            && !has_canonical_cfg
            && !pm.is_library
            && (synthesized || f.has_entity)
        {
            let dom = clean_project_name_to_domain(&pm.name);
            if is_valid_schema_name(&dom) {
                declared_schemas.push(dom);
            } else {
                declared_schemas.push(default_schema_for_engine(
                    target_engine.unwrap_or("PostgreSQL"),
                    db_type,
                ));
            }
        }

        if is_rel
            && !is_orm
            && !synthesized
            && declared_schemas.is_empty()
            && !has_canonical_cfg
            && !pm.is_library
            && let Some(te) = target_engine
            && (f.has_sql_lit || pm.has_sql_lit)
        {
            declared_schemas.push(default_schema_for_engine(te, db_type));
        }

        let Some(te) = target_engine else {
            continue;
        };
        if is_rel && declared_schemas.is_empty() && !has_canonical_cfg {
            continue;
        }

        if (is_rel || db_type == "analytics") && first_rel_or_analytics_engine.is_none() {
            *first_rel_or_analytics_engine = Some(te.to_owned());
        }
        if is_rel {
            if first_relational_engine.is_none() {
                *first_relational_engine = Some(te.to_owned());
            }
            proj_rel_engine
                .entry(f.proj_id.clone())
                .or_insert_with(|| te.to_owned());
        }

        if declared_schemas.is_empty() {
            let db_id = format!("ws:db:{}:{}", db_type, te.to_ascii_lowercase());
            provider_by_db_id
                .entry(db_id.clone())
                .or_insert(parser_provider);
            if existing_ids.insert(db_id.clone()) {
                new_nodes.push(
                    ExtractedNode::new(&db_id, NodeKind::Database, te)
                        .with_path(&f.path)
                        .with_prop(PROP_ENGINE, te)
                        .with_prop(PROP_DB_TYPE, db_type),
                );
            }
            if !f.path.is_empty() {
                let fid = ids::file_id(&f.path);
                if seen_edges.insert((db_id.clone(), fid.clone(), RelationshipKind::DeclaredIn)) {
                    edges.push(ExtractedEdge::new(&db_id, &fid, RelationshipKind::DeclaredIn));
                }
            }
            if seen_edges.insert((f.proj_id.clone(), db_id.clone(), RelationshipKind::UsesDb)) {
                let ev = format!("{db_id}|DECLARED_IN|ws:f:{}", f.path);
                let ev_json = serde_json::to_string(&[ev]).unwrap_or_default();
                edges.push(
                    ExtractedEdge::new(&f.proj_id, &db_id, RelationshipKind::UsesDb)
                        .with_prop("category", VAL_ROLE_DATABASE)
                        .with_prop("dependency_type", VAL_ROLE_DATABASE)
                        .with_prop(PROP_IS_CANONICAL, "true")
                        .with_prop("is_semantic", "true")
                        .with_prop("evidence_ids", ev_json)
                        .with_prop("evidence_count", "1")
                        .with_prop("file_path", f.path.as_str())
                        .with_prop(PROP_PROVIDER, parser_provider.to_ascii_lowercase())
                        .with_prop("via", parser_provider),
                );
            }
        } else {
            for sch in &declared_schemas {
                let sch_key = sch.to_ascii_lowercase();
                let is_default_sch = is_default_schema_token(&sch_key);
                let (eff_eng, eff_dt): (String, String) =
                    if let Some((reg_eng, reg_dt)) = schema_alias_registry.get(&sch_key) {
                        (reg_eng.clone(), reg_dt.clone())
                    } else {
                        if !is_default_sch {
                            schema_alias_registry
                                .insert(sch_key, (te.to_owned(), db_type.to_owned()));
                        }
                        (te.to_owned(), db_type.to_owned())
                    };
                let db_id = ids::database_id_typed(&eff_dt, &eff_eng, sch);
                provider_by_db_id.entry(db_id).or_insert(parser_provider);
                emit_schema_database(
                    &f.proj_id,
                    &f.path,
                    &eff_eng,
                    &eff_dt,
                    sch,
                    false,
                    existing_ids,
                    seen_edges,
                    new_nodes,
                    edges,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn materialize_inline_queries(
    nodes: &[&ExtractedNode],
    proj_dirs: &[(String, String)],
    default_ctx_rel_engine: &str,
    default_any_sql_engine: &str,
    proj_rel_engine: &FxHashMap<String, String>,
    existing_ids: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
    table_schema_engine: &mut FxHashMap<(String, String), String>,
    proj_table_qualified: &mut FxHashMap<(String, String), String>,
) {
    for &n in nodes {
        if n.kind != NodeKind::Query {
            continue;
        }
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
        if fp.is_empty()
            || fp.to_ascii_lowercase().ends_with(EXT_SQL)
            || ce_parsers_shared::is_test_file_path(fp)
        {
            continue;
        }
        let Some(pid) = find_proj_for_file(proj_dirs, fp) else {
            continue;
        };
        let is_standalone = n
            .prop("is_standalone_sql")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let sql_list: Vec<&str> = if let Some(arr) = n.prop("raw_sql_list").and_then(|v| v.as_array())
        {
            arr.iter().filter_map(|x| x.as_str()).collect()
        } else if let Some(s) = n.prop("raw_sql").and_then(|v| v.as_str()) {
            vec![s]
        } else {
            continue;
        };

        let _ = is_standalone;
        let ctx_rel_fallback = if default_ctx_rel_engine == "default" {
            "default"
        } else {
            proj_rel_engine
                .get(pid)
                .map(String::as_str)
                .unwrap_or(default_any_sql_engine)
        };
        let query_sink_eng = n
            .prop(PROP_ENGINE)
            .and_then(|v| v.as_str())
            .and_then(concrete_non_orm_query_engine);
        for raw_sql in sql_list {
            let ctx_fallback = query_sink_eng.unwrap_or(ctx_rel_fallback);
            let base_engine = detect_nested_sql_engine(raw_sql, fp, ctx_fallback);

            for op in ce_parsers_shared::extract_sql_table_ops_nested(raw_sql) {
                let tbl_trimmed = op.table_name.trim();
                if tbl_trimmed.is_empty()
                    || tbl_trimmed.contains('$')
                    || tbl_trimmed.contains('{')
                    || is_unresolved_sql_var(tbl_trimmed, raw_sql)
                {
                    continue;
                }
                if let Some(ref db_p) = op.database
                    && !db_p.to_ascii_lowercase().contains("project")
                    && is_unresolved_sql_var(db_p, raw_sql)
                {
                    continue;
                }
                if let Some(ref s) = op.schema
                    && (crate::projects::is_default_sql_schema_placeholder(s)
                        || is_placeholder_dataset_ident(s)
                        || !is_plausible_sql_schema_token(s)
                        || is_unresolved_sql_var(s, raw_sql))
                {
                    continue;
                }

                // 3-part `catalog.dataset.table` -> emit `ws:db:<catalog>:<ds>:ds:<ds>`
                if let Some(ref db_cat) = op.database
                    && !db_cat.is_empty()
                    && ids::canonical_db_engine_name(db_cat).is_none()
                    && let Some(ref schema) = op.schema
                {
                    let norm_cat = if db_cat.to_ascii_lowercase().contains("project") {
                        "google_cloud_project"
                    } else {
                        db_cat.as_str()
                    };
                    let ds_id = format!(
                        "ws:db:{}:{}:ds:{}",
                        norm_cat.to_ascii_lowercase(),
                        schema.to_ascii_lowercase(),
                        schema.to_ascii_lowercase()
                    );
                    if existing_ids.insert(ds_id.clone()) {
                        new_nodes.push(
                            ExtractedNode::new(&ds_id, NodeKind::DataSet, schema)
                                .with_path(fp)
                                .with_file_path(fp)
                                .with_prop(PROP_SCHEMA, schema.as_str()),
                        );
                    }
                    let fq_tid = format!("{ds_id}:tbl:{}", tbl_trimmed.to_ascii_lowercase());
                    if existing_ids.insert(fq_tid.clone()) {
                        new_nodes.push(
                            ExtractedNode::new(&fq_tid, NodeKind::Table, tbl_trimmed)
                                .with_path(fp)
                                .with_file_path(fp)
                                .with_prop(PROP_SCHEMA, schema.as_str()),
                        );
                    }
                    if seen_edges.insert((ds_id.clone(), fq_tid.clone(), RelationshipKind::Contains))
                    {
                        edges.push(ExtractedEdge::new(&ds_id, &fq_tid, RelationshipKind::Contains));
                    }
                    proj_table_qualified
                        .entry((pid.to_owned(), tbl_trimmed.to_ascii_lowercase()))
                        .or_insert_with(|| fq_tid.clone());
                    let rel = if op.is_write {
                        RelationshipKind::WritesTo
                    } else {
                        RelationshipKind::ReadsFrom
                    };
                    if seen_edges.insert((n.id.clone(), fq_tid.clone(), rel)) {
                        edges.push(ExtractedEdge::new(&n.id, &fq_tid, rel));
                    }
                    if !schema.eq_ignore_ascii_case("information_schema") {
                        let fallback_rel = proj_rel_engine
                            .get(pid)
                            .map(String::as_str)
                            .unwrap_or(if default_ctx_rel_engine == "default" {
                                DatabaseEngineKind::PostgreSql.as_str()
                            } else {
                                default_ctx_rel_engine
                            });
                        emit_schema_database(
                            pid,
                            fp,
                            fallback_rel,
                            "relational",
                            schema,
                            false,
                            existing_ids,
                            seen_edges,
                            new_nodes,
                            edges,
                        );
                    }
                    continue;
                }

                let target_engine = if op
                    .schema
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case("pg_catalog"))
                {
                    "PostgreSQL"
                } else if let Some(ref db_cat) = op.database
                    && let Some(canon) = ids::canonical_db_engine_name(db_cat)
                {
                    canon
                } else {
                    base_engine
                };
                let db_type = ids::infer_db_type(target_engine);
                let is_implicit = op.schema.is_none();
                let schema_cow = match op.schema.as_deref() {
                    Some(s) => s.to_owned(),
                    None => default_sql_schema_for_engine(target_engine).to_owned(),
                };
                if schema_cow.eq_ignore_ascii_case("information_schema") {
                    continue;
                }
                if !is_implicit && !target_engine.eq_ignore_ascii_case("default") {
                    emit_schema_database(
                        pid,
                        fp,
                        target_engine,
                        db_type,
                        &schema_cow,
                        false,
                        existing_ids,
                        seen_edges,
                        new_nodes,
                        edges,
                    );
                } else if target_engine.eq_ignore_ascii_case("ClickHouse") {
                    emit_schema_database(
                        pid,
                        fp,
                        target_engine,
                        db_type,
                        &schema_cow,
                        true,
                        existing_ids,
                        seen_edges,
                        new_nodes,
                        edges,
                    );
                }

                let eng_low = target_engine.to_ascii_lowercase().replace(' ', "");
                let sch_low = schema_cow.to_ascii_lowercase();
                let tbl_low = tbl_trimmed.to_ascii_lowercase();
                let fq_tid = format!("ws:db:{eng_low}:{sch_low}:ds:{sch_low}:tbl:{tbl_low}");
                if existing_ids.insert(fq_tid.clone()) {
                    new_nodes.push(
                        ExtractedNode::new(&fq_tid, NodeKind::Table, tbl_trimmed)
                            .with_path(fp)
                            .with_file_path(fp)
                            .with_prop("engine", target_engine)
                            .with_prop("schema", schema_cow.as_str()),
                    );
                }
                table_schema_engine
                    .entry((sch_low, tbl_low.clone()))
                    .or_insert_with(|| eng_low);
                proj_table_qualified
                    .entry((pid.to_owned(), tbl_low))
                    .or_insert_with(|| fq_tid.clone());
                let rel = if op.is_write {
                    RelationshipKind::WritesTo
                } else {
                    RelationshipKind::ReadsFrom
                };
                if seen_edges.insert((n.id.clone(), fq_tid.clone(), rel)) {
                    edges.push(ExtractedEdge::new(&n.id, &fq_tid, rel));
                }
            }
        }
    }
}

fn reconcile_canonical_tables(
    nodes: &mut Vec<ExtractedNode>,
    edges: &mut [ExtractedEdge],
    proj_dirs: &[(String, String)],
    proj_rel_engine: &FxHashMap<String, String>,
    table_schema_engine: &FxHashMap<(String, String), String>,
    proj_table_qualified: &FxHashMap<(String, String), String>,
) {
    let mut existing_tables: FxHashSet<String> = nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Table)
        .map(|n| n.id.clone())
        .collect();
    let mut remap: FxHashMap<String, String> = FxHashMap::default();

    for n in nodes.iter() {
        if n.kind != NodeKind::Table {
            continue;
        }
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or_default();
        let pid_opt = find_proj_for_file(proj_dirs, fp);
        if let Some(tbl) = n.id.strip_prefix("ws:tbl:") {
            if let Some(pid) = pid_opt
                && let Some(qual_id) =
                    proj_table_qualified.get(&(pid.to_owned(), tbl.to_ascii_lowercase()))
                && qual_id != &n.id
            {
                remap.insert(n.id.clone(), qual_id.clone());
            }
        } else if let Some(rest) = n.id.strip_prefix("ws:db:default:") {
            let parts: Vec<&str> = rest.split(':').collect();
            if parts.len() >= 5 && parts[1] == "ds" && parts[3] == "tbl" {
                let sch = parts[0];
                let tbl = parts[4];
                let target_eng = table_schema_engine
                    .get(&(sch.to_owned(), tbl.to_owned()))
                    .map(String::as_str)
                    .or_else(|| {
                        pid_opt
                            .and_then(|pid| proj_rel_engine.get(pid))
                            .map(String::as_str)
                    });
                if let Some(eng) = target_eng
                    && !eng.eq_ignore_ascii_case("default")
                {
                    let eng_low = eng.to_ascii_lowercase().replace(' ', "");
                    let new_id = format!("ws:db:{eng_low}:{rest}");
                    if new_id != n.id {
                        remap.insert(n.id.clone(), new_id);
                    }
                }
            }
        }
    }

    if remap.is_empty() {
        return;
    }

    nodes.retain_mut(|n| {
        if n.kind == NodeKind::Table
            && let Some(new_id) = remap.get(&n.id)
        {
            if existing_tables.contains(new_id) {
                return false;
            }
            existing_tables.insert(new_id.clone());
            n.id = new_id.clone();
        }
        true
    });

    for e in edges.iter_mut() {
        if let Some(nid) = remap.get(&e.from_id) {
            e.from_id = nid.clone();
        }
        if let Some(nid) = remap.get(&e.to_id) {
            e.to_id = nid.clone();
        }
    }
}

fn strip_temp_db_signal_props(nodes: &mut [ExtractedNode]) {
    const TEMP_KEYS: &[&str] = &[
        "db_imports",
        "db_proj_driver",
        "db_has_entity",
        "db_has_sql_call",
        "db_has_sql_lit",
        "db_declared_schemas",
        "db_sql_schemas",
        "raw_sql_list",
        "is_standalone_sql",
    ];
    for n in nodes.iter_mut() {
        if matches!(n.kind, NodeKind::File | NodeKind::Query) {
            n.properties.retain(|(k, _)| !TEMP_KEYS.contains(&k.as_str()));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_schema_database(
    pid: &str,
    fp: &str,
    eng: &str,
    db_type: &str,
    schema: &str,
    is_implicit: bool,
    existing_ids: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    edges: &mut Vec<ExtractedEdge>,
) {
    let db_id = ids::database_id_typed(db_type, eng, schema);
    if existing_ids.insert(db_id.clone()) {
        let db_name = format!("{eng}.{schema}");
        let mut node = ExtractedNode::new(&db_id, NodeKind::Database, &db_name)
            .with_path(fp)
            .with_prop(PROP_ENGINE, eng)
            .with_prop(PROP_DB_TYPE, db_type)
            .with_prop(PROP_SCHEMA, schema);
        if is_implicit {
            node = node.with_prop(PROP_IS_IMPLICIT_SCHEMA, true);
        }
        new_nodes.push(node);
    }
    if !fp.is_empty() {
        let fid = ids::file_id(fp);
        if seen_edges.insert((db_id.clone(), fid.clone(), RelationshipKind::DeclaredIn)) {
            edges.push(ExtractedEdge::new(&db_id, &fid, RelationshipKind::DeclaredIn));
        }
    }
    if seen_edges.insert((pid.to_owned(), db_id.clone(), RelationshipKind::UsesDb)) {
        let ev = format!("{db_id}|DECLARED_IN|ws:f:{fp}");
        let ev_json = serde_json::to_string(&[ev]).unwrap_or_default();
        edges.push(
            ExtractedEdge::new(pid, &db_id, RelationshipKind::UsesDb)
                .with_prop("category", VAL_ROLE_DATABASE)
                .with_prop("dependency_type", VAL_ROLE_DATABASE)
                .with_prop(PROP_IS_CANONICAL, "true")
                .with_prop("is_semantic", "true")
                .with_prop("evidence_ids", ev_json)
                .with_prop("evidence_count", "1"),
        );
    }
}

fn default_sql_schema_for_engine(eng: &str) -> &'static str {
    if eng.eq_ignore_ascii_case("SQL Server") {
        "dbo"
    } else if eng.eq_ignore_ascii_case("SQLite") {
        "main"
    } else if eng.eq_ignore_ascii_case("BigQuery") {
        "default"
    } else {
        "public"
    }
}

fn finalize_canonical_database_props(
    nodes: &mut [ExtractedNode],
    provider_by_db_id: &FxHashMap<String, &'static str>,
) {
    for n in nodes.iter_mut() {
        if n.kind != NodeKind::Database {
            continue;
        }
        n.file_path = None;
        n.properties.retain(|(k, _)| k != "file_path");
        let eng = n
            .prop(PROP_ENGINE)
            .and_then(|v| v.as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                n.name
                    .split_once('.')
                    .map_or_else(|| n.name.clone(), |(e, _)| e.to_owned())
            });
        let dt = n
            .prop(PROP_DB_TYPE)
            .and_then(|v| v.as_str())
            .unwrap_or("relational")
            .to_owned();
        let disp = if n.name.contains('.') {
            if n.name.eq_ignore_ascii_case("SQLite.main") {
                "SQLite".to_owned()
            } else {
                n.name.clone()
            }
        } else if !eng.is_empty() && !eng.eq_ignore_ascii_case(&n.name) {
            format!("{} ({eng}) [{dt}]", n.name)
        } else {
            format!("{} [{dt}]", n.name)
        };
        if n.prop(PROP_DISPLAY_NAME).is_none() {
            n.set_prop(PROP_DISPLAY_NAME, disp);
        }
        if n.prop(PROP_TECHNOLOGY).is_none() && !eng.is_empty() {
            n.set_prop(PROP_TECHNOLOGY, eng);
        }
        if n.prop(PROP_ROLE).is_none() {
            n.set_prop(PROP_ROLE, VAL_ROLE_DATABASE);
        }
        if n.prop(PROP_PROVIDER).is_none()
            && let Some(&prov) = provider_by_db_id.get(&n.id)
        {
            n.set_prop(PROP_PROVIDER, prov);
        }
        let is_imp = n
            .prop(PROP_IS_IMPLICIT_SCHEMA)
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !is_imp && n.prop(PROP_IS_EXPLICIT_SCHEMA).is_none() {
            n.set_prop(PROP_IS_EXPLICIT_SCHEMA, true);
        }
        n.set_prop(PROP_IS_CANONICAL, true);
        n.set_prop(PROP_IS_SEMANTIC_ENTITY, true);
        n.set_prop(PROP_LAYER, VAL_LAYER_FOUNDATION);
        n.set_prop(PROP_LAYER_ID, VAL_LAYER_FOUNDATION);
        n.set_prop(PROP_LAYER_NAME, VAL_LAYER_FOUNDATION_NAME);
        n.set_prop(PROP_LAYER_COLOR, VAL_LAYER_FOUNDATION_COLOR);
        n.set_prop(PROP_LAYER_ICON, VAL_LAYER_FOUNDATION_ICON);
    }
}

fn is_unresolved_sql_var(part: &str, raw_sql: &str) -> bool {
    let clean = part.trim().trim_matches(['`', '"', '\'', '[', ']']);
    if clean.is_empty() || matches!(clean.to_ascii_lowercase().as_str(), "this" | "self") {
        return true;
    }
    raw_sql.contains(&format!("{{{clean}}}"))
        || raw_sql.contains(&format!("${{{clean}"))
        || raw_sql.contains(&format!(".{clean}}}"))
}

fn should_synthesize_db_wrapper(
    f: &FileDbInput,
    pm: &ProjectDbMeta,
    proj_consts: &FxHashMap<(String, String), String>,
) -> bool {
    let has_db_imp = f.imports.iter().any(|i| {
        let low = i.to_ascii_lowercase();
        low.contains("postgres")
            || low.contains("lib/pq")
            || low.contains("database/sql")
            || low.contains("sqlx")
    });
    if !has_db_imp && !f.has_sql_call && !f.has_sql_lit {
        return false;
    }
    if f.has_sql_call
        || (f.has_sql_lit && !f.sql_schemas.is_empty())
        || (has_db_imp && (f.has_sql_lit || pm.has_sql_lit))
    {
        return true;
    }
    let mut decl = Vec::new();
    collect_resolved_file_schemas(f, &pm.name, proj_consts, &mut decl);
    !decl.is_empty()
}

fn collect_resolved_file_schemas(
    f: &FileDbInput,
    proj_name: &str,
    proj_consts: &FxHashMap<(String, String), String>,
    out: &mut Vec<String>,
) {
    let p_low = proj_name.to_ascii_lowercase();
    for raw in &f.declared_schemas {
        let clean = raw.trim().trim_matches(['\'', '"', '`']);
        let mut resolved_opt: Option<&str> = proj_consts
            .get(&(p_low.clone(), clean.to_ascii_lowercase()))
            .map(String::as_str)
            .filter(|v| is_valid_schema_name(v));
        if resolved_opt.is_none() && clean.contains('.') {
            let leaf = clean.rsplit('.').next().unwrap_or("");
            resolved_opt = proj_consts
                .get(&(p_low.clone(), leaf.to_ascii_lowercase()))
                .map(String::as_str)
                .filter(|v| is_valid_schema_name(v));
        }
        let final_s = resolved_opt.unwrap_or(clean);
        if is_valid_schema_name(final_s)
            && !out.iter().any(|x| x.eq_ignore_ascii_case(final_s))
        {
            out.push(final_s.to_owned());
        }
    }
}

fn collect_project_db_meta(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
) -> FxHashMap<String, ProjectDbMeta> {
    let mut map: FxHashMap<String, ProjectDbMeta> = FxHashMap::default();
    let mut wl_to_proj: FxHashMap<String, String> = FxHashMap::default();
    let mut pkg_names: FxHashMap<&str, &str> = FxHashMap::default();
    let mut cfg_dbs: FxHashMap<&str, (&str, &str)> = FxHashMap::default();

    for n in nodes {
        if n.kind == NodeKind::Project {
            let role_str = n.prop(PROP_ROLE).and_then(|v| v.as_str()).unwrap_or_default();
            let is_lib = role_str.eq_ignore_ascii_case("Library")
                || n.prop("is_library").and_then(|v| v.as_bool()) == Some(true);
            let is_test = role_str.eq_ignore_ascii_case("Test")
                || n.prop("is_test").and_then(|v| v.as_bool()) == Some(true);
            let dir = n
                .path
                .as_deref()
                .unwrap_or_default()
                .trim_end_matches('/')
                .to_owned();
            map.insert(
                n.id.clone(),
                ProjectDbMeta {
                    name: n.name.clone(),
                    dir,
                    is_library: is_lib,
                    is_test,
                    ..Default::default()
                },
            );
        } else if n.kind == NodeKind::Package {
            pkg_names.insert(n.id.as_str(), n.name.as_str());
        } else if n.kind == NodeKind::Database
            && n.prop("from_config").and_then(|v| v.as_bool()) == Some(true)
            && n.prop("is_fallback_schema").and_then(|v| v.as_bool()) != Some(true)
            && let (Some(eng), Some(sch)) = (
                n.prop(PROP_ENGINE).and_then(|v| v.as_str()),
                n.prop(PROP_SCHEMA).and_then(|v| v.as_str()),
            )
        {
            cfg_dbs.insert(n.id.as_str(), (eng, sch));
        }
    }

    for e in edges {
        if e.kind == RelationshipKind::ImplementedBy && e.to_id.starts_with(PREFIX_WS_PROJ) {
            wl_to_proj.insert(e.from_id.clone(), e.to_id.clone());
            if (e.from_id.starts_with("ws:lib:") || e.from_id.starts_with("ws:slib:"))
                && let Some(pm) = map.get_mut(&e.to_id)
            {
                pm.is_library = true;
            }
            if e.from_id.starts_with("ws:test:")
                && let Some(pm) = map.get_mut(&e.to_id)
            {
                pm.is_test = true;
            }
        }
    }

    // 1. Layer 2 manifest package driver detection (`DetectDriverForProjectInLayer2`) runs BEFORE Layer 3 file signals.
    let mut proj_deps: FxHashMap<String, Vec<String>> = FxHashMap::default();
    for e in edges {
        if e.kind == RelationshipKind::DependsOn
            && e.from_id.starts_with(PREFIX_WS_PROJ)
            && e.to_id.starts_with(PREFIX_WS_PKG)
            && let Some(pm) = map.get_mut(&e.from_id)
        {
            let pname = pkg_names
                .get(e.to_id.as_str())
                .copied()
                .unwrap_or_else(|| e.to_id.rsplit(':').next().unwrap_or(""));
            if pm.driver.is_none()
                && let Some((cand_eng, cand_dt)) = classify_manifest_pkg_driver(pname)
            {
                pm.driver = Some((cand_eng, cand_dt));
            }
        } else if e.kind == RelationshipKind::DependsOn
            && e.from_id.starts_with(PREFIX_WS_PROJ)
            && e.to_id.starts_with(PREFIX_WS_PROJ)
        {
            proj_deps
                .entry(e.from_id.clone())
                .or_default()
                .push(e.to_id.clone());
        } else if e.kind == RelationshipKind::UsesDb
            && let Some(&(eng, sch)) = cfg_dbs.get(e.to_id.as_str())
        {
            let pid_opt = if e.from_id.starts_with(PREFIX_WS_PROJ) {
                Some(e.from_id.as_str())
            } else {
                wl_to_proj.get(&e.from_id).map(String::as_str)
            };
            if let Some(pid) = pid_opt
                && let Some(pm) = map.get_mut(pid)
                && !pm.cfg_dbs.iter().any(|(x, s)| x == eng && s == sch)
            {
                pm.cfg_dbs.push((eng.to_owned(), sch.to_owned()));
            }
        }
    }

    // 2. Transitive local project dependency driver inheritance (`Layer2BoundariesAnalyzer.Lifecycle.cs:362-381`).
    let proj_keys: Vec<String> = map.keys().cloned().collect();
    for pk in &proj_keys {
        if map.get(pk).is_some_and(|pm| pm.driver.is_none()) {
            let mut visited = FxHashSet::default();
            visited.insert(pk.clone());
            let mut stack: Vec<String> = proj_deps.get(pk).cloned().unwrap_or_default();
            stack.reverse();
            let mut inherited = None;
            while let Some(tid) = stack.pop() {
                if !visited.insert(tid.clone()) {
                    continue;
                }
                if let Some(drv) = map.get(&tid).and_then(|tpm| tpm.driver) {
                    inherited = Some(drv);
                    break;
                }
                if let Some(next) = proj_deps.get(&tid) {
                    for n in next.iter().rev() {
                        stack.push(n.clone());
                    }
                }
            }
            if let Some(drv) = inherited
                && let Some(pm) = map.get_mut(pk)
            {
                pm.driver = Some(drv);
            }
        }
    }

    // 3. Layer 3 `*config*.ts` / `*datasource*.ts` file driver hints (`TypeScriptFileParser.EnrichFileSignals`:
    //    only runs when `projSignals.DbDriverEngine` was not already set by Layer 2!).
    let proj_dirs = build_sorted_proj_dirs(&map);
    for n in nodes {
        if n.kind == NodeKind::File
            && let Some(drv) = n
                .prop("db_proj_driver")
                .or_else(|| n.prop("db_driver_engine"))
                .and_then(|v| v.as_str())
        {
            let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
            if let Some(pid) = find_proj_for_file(&proj_dirs, fp)
                && let Some(pm) = map.get_mut(pid)
                && pm.driver.is_none()
                && let Some(canon) = ids::canonical_db_engine_name(drv)
            {
                pm.driver = Some((canon, "relational"));
            }
        }
    }

    for pm in map.values_mut() {
        if pm.driver.is_none() {
            for (eng, _) in &pm.cfg_dbs {
                if ids::infer_db_type(eng) == "relational"
                    && let Some(canon) = ids::canonical_db_engine_name(eng)
                {
                    pm.driver = Some((canon, "relational"));
                    break;
                }
            }
        }
    }

    map
}

fn build_sorted_proj_dirs(projects: &FxHashMap<String, ProjectDbMeta>) -> Vec<(String, String)> {
    let mut dirs: Vec<(String, String)> = projects
        .iter()
        .filter(|(_, pm)| !pm.dir.is_empty() && !pm.dir.starts_with("../"))
        .map(|(pid, pm)| (pm.dir.clone(), pid.clone()))
        .collect();
    dirs.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
    dirs
}

fn find_proj_for_file<'a>(proj_dirs: &'a [(String, String)], fp: &str) -> Option<&'a str> {
    if fp.is_empty() {
        return None;
    }
    for (dir, pid) in proj_dirs {
        if fp == dir.as_str()
            || (fp.len() > dir.len()
                && fp.as_bytes().get(dir.len()) == Some(&b'/')
                && fp.starts_with(dir.as_str()))
        {
            return Some(pid.as_str());
        }
    }
    None
}

fn collect_project_constants(
    nodes: &[ExtractedNode],
    proj_dirs: &[(String, String)],
) -> FxHashMap<(String, String), String> {
    let mut proj_names: FxHashMap<&str, String> = FxHashMap::default();
    for n in nodes {
        if n.kind == NodeKind::Project {
            proj_names.insert(n.id.as_str(), n.name.to_ascii_lowercase());
        }
    }
    let mut out: FxHashMap<(String, String), String> = FxHashMap::default();
    for n in nodes {
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
        let Some(pid) = find_proj_for_file(proj_dirs, fp) else {
            continue;
        };
        let Some(pname) = proj_names.get(pid) else {
            continue;
        };
        if n.kind == NodeKind::Member && !n.name.is_empty() {
            if let Some(val) = n
                .prop("value")
                .or_else(|| n.prop("initializer"))
                .and_then(|v| v.as_str())
            {
                let clean = val.trim().trim_matches(['\'', '"', '`']);
                if !clean.is_empty() && !clean.starts_with('$') {
                    out.entry((pname.clone(), n.name.to_ascii_lowercase()))
                        .or_insert_with(|| clean.to_owned());
                    if let Some(sym) = n.prop("symbol").and_then(|v| v.as_str())
                        && sym.contains('.')
                    {
                        out.entry((pname.clone(), sym.to_ascii_lowercase()))
                            .or_insert_with(|| clean.to_owned());
                    }
                }
            }
        } else if n.kind == NodeKind::File {
            if let Some(arr) = n.prop("const_list").and_then(|v| v.as_array()) {
                for item in arr {
                    let Some(tuple) = item.as_array() else {
                        continue;
                    };
                    let (Some(k), Some(sv)) = (
                        tuple.first().and_then(|v| v.as_str()),
                        tuple.get(2).and_then(|v| v.as_str()),
                    ) else {
                        continue;
                    };
                    let clean = sv.trim().trim_matches(['\'', '"', '`']);
                    if !clean.is_empty() && !clean.starts_with('$') {
                        out.entry((pname.clone(), k.to_ascii_lowercase()))
                            .or_insert_with(|| clean.to_owned());
                        let leaf = k.rsplit('.').next().unwrap_or(k);
                        out.entry((pname.clone(), leaf.to_ascii_lowercase()))
                            .or_insert_with(|| clean.to_owned());
                    }
                }
            }
            if let Some(obj) = n.prop("const_kv").and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    if let Some(sv) = v.as_str() {
                        let clean = sv.trim().trim_matches(['\'', '"', '`']);
                        if !clean.is_empty() && !clean.starts_with('$') {
                            out.entry((pname.clone(), k.to_ascii_lowercase()))
                                .or_insert_with(|| clean.to_owned());
                            let leaf = k.rsplit('.').next().unwrap_or(k);
                            out.entry((pname.clone(), leaf.to_ascii_lowercase()))
                                .or_insert_with(|| clean.to_owned());
                        }
                    }
                }
            }
        }
    }
    out
}

fn collect_project_syntax_order(nodes: &[ExtractedNode]) -> FxHashMap<String, usize> {
    let mut order: FxHashMap<String, usize> = FxHashMap::default();
    let mut idx = 0usize;
    for n in nodes {
        if n.kind == NodeKind::ProjectSyntax
            && let Some(stem) = n.id.strip_suffix("syntax")
        {
            let pid = if stem.ends_with(':') {
                stem.to_owned()
            } else {
                format!("{stem}:")
            };
            order.entry(pid).or_insert_with(|| {
                let cur = idx;
                idx += 1;
                cur
            });
        }
    }
    order
}

fn collect_first_child_schema_by_file(nodes: &[ExtractedNode]) -> FxHashMap<&str, String> {
    let mut out: FxHashMap<&str, String> = FxHashMap::default();
    for n in nodes {
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
        if fp.is_empty() || out.contains_key(fp) {
            continue;
        }
        if n.kind == NodeKind::Table {
            if let Some(s) = n.prop("schema").and_then(|v| v.as_str())
                && is_valid_schema_name(s)
                && !matches!(
                    s.to_ascii_lowercase().as_str(),
                    "public" | "dbo" | "default" | "main"
                )
            {
                out.insert(fp, s.to_owned());
            }
        } else if n.kind == NodeKind::Query
            && !fp.to_ascii_lowercase().ends_with(EXT_SQL)
            && let Some(raw_sql) = n.prop("raw_sql").and_then(|v| v.as_str())
            && detect_nested_sql_engine(raw_sql, fp, "") != "BigQuery"
        {
            for op in extract_sql_table_ops(raw_sql) {
                if let Some(ref s) = op.schema
                    && is_valid_schema_name(s)
                    && !crate::projects::is_default_sql_schema_placeholder(s)
                    && !is_placeholder_dataset_ident(s)
                    && is_plausible_sql_schema_token(s)
                {
                    out.insert(fp, s.clone());
                    break;
                }
            }
        }
    }
    out
}

fn collect_file_db_inputs(
    nodes: &[ExtractedNode],
    proj_dirs: &[(String, String)],
    projects: &mut FxHashMap<String, ProjectDbMeta>,
) -> Vec<FileDbInput> {
    let child_schema_by_file = collect_first_child_schema_by_file(nodes);
    let mut out = Vec::new();
    for n in nodes {
        if n.kind != NodeKind::File {
            continue;
        }
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
        if fp.is_empty() || ce_parsers_shared::is_test_file_path(fp) {
            continue;
        }
        let Some(pid) = find_proj_for_file(proj_dirs, fp) else {
            continue;
        };
        let imports = read_str_array_prop(n, "db_imports");
        let has_entity = n.prop("db_has_entity").and_then(|v| v.as_bool()) == Some(true);
        let has_sql_call = n.prop("db_has_sql_call").and_then(|v| v.as_bool()) == Some(true);
        let has_sql_lit = n.prop("db_has_sql_lit").and_then(|v| v.as_bool()) == Some(true);
        let mut declared_schemas = read_str_array_prop(n, "db_declared_schemas");
        if let Some(cs) = child_schema_by_file.get(fp)
            && !declared_schemas.iter().any(|e| e.eq_ignore_ascii_case(cs))
        {
            declared_schemas.insert(0, cs.clone());
        }
        let sql_schemas = read_str_array_prop(n, "db_sql_schemas");
        if (has_sql_call || has_sql_lit)
            && let Some(pm) = projects.get_mut(pid)
        {
            pm.has_sql_lit = true;
            for sch in &sql_schemas {
                if pm.sql_schemas.len() < 10
                    && !pm.sql_schemas.iter().any(|e| e.eq_ignore_ascii_case(sch))
                {
                    pm.sql_schemas.push(sch.clone());
                }
            }
        }
        if imports.is_empty()
            && !has_entity
            && !has_sql_call
            && !has_sql_lit
            && declared_schemas.is_empty()
            && sql_schemas.is_empty()
        {
            continue;
        }
        out.push(FileDbInput {
            path: fp.to_owned(),
            proj_id: pid.to_owned(),
            imports,
            has_entity,
            has_sql_call,
            has_sql_lit,
            declared_schemas,
            sql_schemas,
        });
    }
    out
}

fn read_str_array_prop(n: &ExtractedNode, key: &str) -> Vec<String> {
    n.prop(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn is_valid_schema_name(schema: &str) -> bool {
    let clean = schema.trim().trim_matches(['\'', '"', '`', ' ', ';']);
    if clean.len() < 2 || clean.len() > 64 {
        return false;
    }
    if matches!(
        clean.to_ascii_lowercase().as_str(),
        "default" | "dbo" | "public" | "main" | "order" | "user" | "group"
    ) {
        return true;
    }
    let low = clean.to_ascii_lowercase();
    if SCHEMA_STOP_WORDS.contains(&low.as_str()) {
        return false;
    }
    if low.ends_with("schema") && low != "public" {
        return false;
    }
    let first = clean.as_bytes()[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    clean
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_placeholder_dataset_ident(schema: &str) -> bool {
    let low = schema.to_ascii_lowercase();
    PLACEHOLDER_DATASET_IDENTS.contains(&low.as_str())
}

fn is_plausible_sql_schema_token(schema: &str) -> bool {
    let s = schema.trim();
    s.len() >= 2
        && s.len() <= 64
        && !s.contains('$')
        && !s.contains('{')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && s.bytes().any(|b| b.is_ascii_alphabetic())
}
