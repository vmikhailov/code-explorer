//! JS/TS configuration semantics (`wrangler.toml`, `wrangler.jsonc`, `wrangler.json`) operating
//! purely over [`ce_uast::UastArena`] produced by `ce-parser-js` / `ce-parser-common`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{NodeId, NodePayload, UastArena};
use serde_json::json;

use crate::{ExtractedEdge, ExtractedNode, ParsedFile, ids};

/// Extracts Cloudflare Workers bindings (`d1_databases`, `kv_namespaces`, `r2_buckets`,
/// `durable_objects`, `queues`, `services`, `crons`, `vars`) from a Wrangler manifest or
/// TOML/JSON `UastArena`.
pub fn apply_js_config_uast(
    arena: &UastArena,
    root: NodeId,
    source: &str,
    file_path: &str,
    pf: &mut ParsedFile,
) {
    let file_id = ids::file_id(file_path);
    let fname = file_path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(file_path)
        .to_ascii_lowercase();

    if fname == "wrangler.toml" || fname == "wrangler.jsonc" || fname == "wrangler.json" {
        extract_wrangler_uast(arena, root, source, file_path, &file_id, pf);
    }
}

fn extract_wrangler_uast(
    arena: &UastArena,
    root: NodeId,
    source: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let mut worker_name = "worker";

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (line_no, _) = node.span.start_pos_1based();
        match &node.payload {
            NodePayload::ProjectDeclaration { name, .. } => {
                let n = arena.slice_trimmed(*name, source);
                if !n.is_empty() {
                    worker_name = n;
                }
            }
            NodePayload::BuildProperty { key, value } => {
                let k = arena.slice_trimmed(*key, source);
                let v = arena.slice_trimmed(*value, source);
                if v.is_empty() {
                    return true;
                }
                if let Some(binding) = k.strip_prefix("wrangler:d1:") {
                    let db_id = ids::database_id("D1", v);
                    pf.add_node(
                        ExtractedNode::new(&db_id, NodeKind::Database, v)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_prop("engine", "D1")
                            .with_prop("binding", binding),
                    );
                    pf.add_edge(ExtractedEdge::new(file_id, &db_id, RelationshipKind::UsesDb));
                } else if let Some(binding) = k.strip_prefix("wrangler:kv:") {
                    emit_cf_resource(pf, file_path, file_id, "kv_namespace", v, binding, line_no);
                } else if let Some(binding) = k.strip_prefix("wrangler:r2:") {
                    emit_cf_resource(pf, file_path, file_id, "r2_bucket", v, binding, line_no);
                } else if let Some(binding) = k.strip_prefix("wrangler:do:") {
                    emit_cf_resource(
                        pf,
                        file_path,
                        file_id,
                        "durable_object",
                        v,
                        binding,
                        line_no,
                    );
                } else if k.starts_with("wrangler:queue_producer:") {
                    let top_id = ids::topic_id("cloudflare-queues", v);
                    pf.add_node(
                        ExtractedNode::new(&top_id, NodeKind::Topic, v)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_prop("broker", "cloudflare-queues"),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        file_id,
                        &top_id,
                        RelationshipKind::Publishes,
                    ));
                } else if k == "wrangler:queue_consumer" {
                    let top_id = ids::topic_id("cloudflare-queues", v);
                    pf.add_node(
                        ExtractedNode::new(&top_id, NodeKind::Topic, v)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_prop("broker", "cloudflare-queues"),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        file_id,
                        &top_id,
                        RelationshipKind::Consumes,
                    ));
                } else if k == "wrangler:cron" {
                    let job_id = format!("ws:job:{worker_name}:cron:{v}");
                    pf.add_node(
                        ExtractedNode::new(&job_id, NodeKind::Job, v)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_prop("provider", json!("cloudflare-cron"))
                            .with_prop("schedule", json!(v)),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        &job_id,
                        file_id,
                        RelationshipKind::Triggers,
                    ));
                } else if k.starts_with("wrangler:service:") {
                    crate::emit_external_service_call(
                        pf,
                        file_path,
                        file_id,
                        v,
                        "cloudflare-service-binding",
                        v,
                        line_no,
                    );
                } else if k.starts_with("wrangler:var:")
                    && let Some(uri) = crate::uri::parse_uri(v)
                    && uri.is_remote_rpc_endpoint()
                {
                    let svc = match uri.port {
                        Some(p) => format!("{}:{p}", uri.host),
                        None => uri.host.to_owned(),
                    };
                    crate::emit_external_service_call(
                        pf, file_path, file_id, &svc, "HTTP", v, line_no,
                    );
                }
            }
            NodePayload::KeyValueExpression {
                value: Some(val_id),
                ..
            } => {
                if let Some(vn) = arena.get(*val_id)
                    && let NodePayload::LiteralExpression { value: lit, .. } = &vn.payload
                {
                    let v = arena.slice_trimmed(*lit, source).trim_matches(['"', '\'']);
                    if let Some(uri) = crate::uri::parse_uri(v)
                        && uri.is_remote_rpc_endpoint()
                    {
                        let svc = match uri.port {
                            Some(p) => format!("{}:{p}", uri.host),
                            None => uri.host.to_owned(),
                        };
                        crate::emit_external_service_call(
                            pf, file_path, file_id, &svc, "HTTP", v, line_no,
                        );
                    }
                }
            }
            _ => {}
        }
        true
    });
}

fn emit_cf_resource(
    pf: &mut ParsedFile,
    file_path: &str,
    file_id: &str,
    resource_type: &str,
    name: &str,
    binding: &str,
    line_no: u32,
) {
    let res_id = ids::symbol_id(file_path, NodeKind::CloudResource, name);
    pf.add_node(
        ExtractedNode::new(&res_id, NodeKind::CloudResource, name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_line_range(line_no, line_no)
            .with_prop("provider", "cloudflare")
            .with_prop("resource_type", resource_type)
            .with_prop("binding", binding),
    );
    pf.add_edge(ExtractedEdge::new(
        file_id,
        &res_id,
        RelationshipKind::DependsOn,
    ));
}
