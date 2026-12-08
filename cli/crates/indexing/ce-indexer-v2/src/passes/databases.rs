//! Stage 5.6f: `Query` deduplication, `DbSchema` materialization, and `Project -> Database` links.

use ce_ontology::{DbSchemaProps, EdgeData, GraphNode, NodeData, NodeKind, RelationshipKind};
use rustc_hash::FxHashMap;

use crate::graph::NodeIdx;
use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct DatabasesPass;

impl GraphPass for DatabasesPass {
    fn name(&self) -> &'static str {
        "5.6f_databases"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();

        // 1. Deduplicate identical `Query` nodes by `sql_hash` using tombstone merge.
        let queries = ctx.graph.collect_kind(NodeKind::Query);
        let mut canonical_by_hash: FxHashMap<String, NodeIdx> = FxHashMap::default();
        for qidx in queries {
            let hash = match ctx.graph.data(qidx) {
                NodeData::Query(qp) if !qp.sql_hash.is_empty() => qp.sql_hash.clone(),
                _ => continue,
            };
            if let Some(&canonical) = canonical_by_hash.get(&hash) {
                if ctx.graph.merge_and_tombstone(qidx, canonical) {
                    stats.nodes_pruned += 1;
                }
            } else {
                canonical_by_hash.insert(hash, qidx);
            }
        }

        // 2. Materialize `DbSchema` nodes for schema-qualified `Table`s.
        let tables = ctx.graph.collect_kind(NodeKind::Table);
        for tidx in tables {
            let schema_opt = match ctx.graph.data(tidx) {
                NodeData::Table(tp) => tp.schema.clone().filter(|s| !s.is_empty()),
                _ => None,
            };
            if let Some(schema_name) = schema_opt {
                let (sidx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                    ids::db_schema_id(&schema_name),
                    schema_name.clone(),
                    NodeData::DbSchema(DbSchemaProps {
                        schema_name,
                        database_name: None,
                    }),
                ));
                if inserted {
                    stats.nodes_added += 1;
                }
                if ctx
                    .graph
                    .add_edge(sidx, tidx, RelationshipKind::Contains, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        // 3. Link owning projects to any `Database` configured or queried by their files.
        let dbs = ctx.graph.collect_kind(NodeKind::Database);
        for db_idx in dbs {
            let mut projects: Vec<NodeIdx> = Vec::new();
            if let Some(p) = ctx.graph.owner_project(db_idx) {
                projects.push(p);
            }
            for e in ctx.graph.in_edges(db_idx) {
                if let Some(p) = ctx.graph.owner_project(e.from) {
                    projects.push(p);
                }
            }
            for p in projects {
                if ctx
                    .graph
                    .add_edge(p, db_idx, RelationshipKind::UsesDb, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        stats
    }
}
