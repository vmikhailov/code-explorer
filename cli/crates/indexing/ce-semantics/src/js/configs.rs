//! JS/TS configuration semantics (`wrangler.toml`, `wrangler.jsonc`, `wrangler.json`,
//! `package.json`) operating purely over [`ce_uast::UastArena`] produced by
//! `ce-parser-js` / `ce-parser-common`.

use ce_ontology::{NodeKind, RelationshipKind};
use ce_uast::{CollectionSyntaxKind, NodeId, NodePayload, UastArena};
use rustc_hash::FxHashSet;
use serde_json::json;

use crate::{ExtractedEdge, ExtractedNode, ParsedFile, ids};

/// Extracts JS/TS manifest & platform config semantics (`wrangler.*` bindings/crons,
/// `package.json` `scripts`/`bin`/`main` `EntryPoint` nodes) purely over a [`UastArena`].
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
    } else if fname == "package.json" {
        extract_package_json_uast(arena, root, source, file_path, &file_id, pf);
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

const NPM_INSTALL_HOOKS: &[&str] = &[
    "preinstall",
    "install",
    "postinstall",
    "preuninstall",
    "postuninstall",
    "prepublish",
];

const NPM_BUILD_HOOKS: &[&str] = &["build", "prepare", "prepack", "compile"];

/// Pure-UAST `package.json` `EntryPoint` extractor supporting both:
/// - `ce_parser_common::json` (`Document -> CollectionExpression(Object) -> KeyValueExpression`)
/// - `ce_parser_js::projects::package_json` (`Document -> ProjectDeclaration -> BuildProperty`)
fn extract_package_json_uast(
    arena: &UastArena,
    root: NodeId,
    source: &str,
    file_path: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let mut pkg_name: Option<String> = None;
    let mut scripts: Vec<(String, String, u32)> = Vec::new();
    let mut bins: Vec<(Option<String>, String, u32)> = Vec::new();
    let mut main_entry: Option<(String, u32)> = None;

    // 1. Inspect manifest UAST (`ProjectDeclaration` + `BuildProperty`) if produced by `PackageJsonParser`.
    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let line_no = node.span.start_pos_1based().0.max(1);
        match &node.payload {
            NodePayload::ProjectDeclaration {
                name, package_name, ..
            } => {
                let p = arena.slice_trimmed(*package_name, source);
                let n = arena.slice_trimmed(*name, source);
                if !p.is_empty() {
                    pkg_name = Some(p.to_owned());
                } else if !n.is_empty() {
                    pkg_name = Some(n.to_owned());
                }
            }
            NodePayload::BuildProperty { key, value } => {
                let k = arena.slice_trimmed(*key, source);
                let v = arena.slice_trimmed(*value, source);
                if v.is_empty() {
                    return true;
                }
                if let Some(sname) = k.strip_prefix("script:") {
                    scripts.push((sname.to_owned(), v.to_owned(), line_no));
                } else if let Some(bname) = k.strip_prefix("bin:") {
                    bins.push((Some(bname.to_owned()), v.to_owned(), line_no));
                } else if k == "bin" {
                    bins.push((None, v.to_owned(), line_no));
                } else if k == "main" && main_entry.is_none() {
                    main_entry = Some((v.to_owned(), line_no));
                }
            }
            _ => {}
        }
        true
    });

    // 2. Inspect generic JSON UAST (`Document -> CollectionExpression(Object) -> KeyValueExpression`).
    if let Some(root_obj_id) = find_root_json_object(arena, root)
        && let Some(obj_node) = arena.get(root_obj_id)
        && let NodePayload::CollectionExpression { elements, .. } = &obj_node.payload
    {
        for &entry_id in arena.children_of(*elements) {
            let Some(entry) = arena.get(entry_id) else {
                continue;
            };
            let NodePayload::KeyValueExpression {
                key,
                value: Some(val_id),
            } = &entry.payload
            else {
                continue;
            };
            let k = arena.slice_trimmed(*key, source);
            let line_no = entry.span.start_pos_1based().0.max(1);
            match k {
                "name" => {
                    if pkg_name.is_none()
                        && let Some(s) = json_string_value(arena, *val_id, source)
                    {
                        pkg_name = Some(s.to_owned());
                    }
                }
                "main" => {
                    if main_entry.is_none()
                        && let Some(s) = json_string_value(arena, *val_id, source)
                    {
                        main_entry = Some((s.to_owned(), line_no));
                    }
                }
                "bin" => {
                    if let Some(s) = json_string_value(arena, *val_id, source) {
                        bins.push((None, s.to_owned(), line_no));
                    } else if let Some(vn) = arena.get(*val_id)
                        && let NodePayload::CollectionExpression {
                            kind: CollectionSyntaxKind::Object,
                            elements: bin_els,
                        } = &vn.payload
                    {
                        for &bid in arena.children_of(*bin_els) {
                            if let Some(bn) = arena.get(bid)
                                && let NodePayload::KeyValueExpression {
                                    key: bk,
                                    value: Some(bv),
                                } = &bn.payload
                                && let Some(target) = json_string_value(arena, *bv, source)
                            {
                                let bname = arena.slice_trimmed(*bk, source);
                                if !bname.is_empty() {
                                    let bline = bn.span.start_pos_1based().0.max(1);
                                    bins.push((Some(bname.to_owned()), target.to_owned(), bline));
                                }
                            }
                        }
                    }
                }
                "scripts" => {
                    if let Some(vn) = arena.get(*val_id)
                        && let NodePayload::CollectionExpression {
                            kind: CollectionSyntaxKind::Object,
                            elements: scr_els,
                        } = &vn.payload
                    {
                        for &sid in arena.children_of(*scr_els) {
                            if let Some(sn) = arena.get(sid)
                                && let NodePayload::KeyValueExpression {
                                    key: sk,
                                    value: Some(sv),
                                } = &sn.payload
                                && let Some(cmd) = json_string_value(arena, *sv, source)
                            {
                                let sname = arena.slice_trimmed(*sk, source);
                                if !sname.is_empty() {
                                    let sline = sn.span.start_pos_1based().0.max(1);
                                    scripts.push((sname.to_owned(), cmd.to_owned(), sline));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let proj_key = pkg_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(file_path);
    let short_pkg = proj_key.rsplit('/').next().unwrap_or(proj_key);

    let mut seen_ids: FxHashSet<String> = pf.nodes.iter().map(|n| n.id.clone()).collect();

    // Emit lifecycle & build script EntryPoints (matching ce1 TypeScriptProjectParser.Manifest.cs).
    for (sname, cmd, line_no) in scripts {
        let sname_low = sname.to_ascii_lowercase();
        let (entry_kind, hook_kind) = if NPM_INSTALL_HOOKS.contains(&sname_low.as_str()) {
            ("lifecycle-hook", "install")
        } else if NPM_BUILD_HOOKS.contains(&sname_low.as_str()) {
            ("build-hook", "build")
        } else {
            continue;
        };
        let ep_id = ids::entrypoint_id(proj_key, entry_kind, &sname);
        if seen_ids.insert(ep_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, &sname)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("json")
                    .with_line_range(line_no, line_no)
                    .with_prop("entrypoint_kind", entry_kind)
                    .with_prop("hook_kind", hook_kind)
                    .with_prop("command", cmd)
                    .with_prop("project_name", proj_key),
            );
            pf.add_edge(ExtractedEdge::new(
                file_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
        }
    }

    // Emit CLI binary EntryPoints from `bin`.
    for (opt_name, target, line_no) in bins {
        let bin_name = opt_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(short_pkg);
        let ep_id = ids::entrypoint_id(proj_key, "cli-bin", bin_name);
        if seen_ids.insert(ep_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, bin_name)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("json")
                    .with_line_range(line_no, line_no)
                    .with_prop("entrypoint_kind", "cli-bin")
                    .with_prop("target", target)
                    .with_prop("project_name", proj_key),
            );
            pf.add_edge(ExtractedEdge::new(
                file_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
        }
    }

    // Emit package export EntryPoint from `main`.
    if let Some((target, line_no)) = main_entry {
        let clean_target = target.trim().replace('\\', "/");
        let clean_trimmed = clean_target.trim_start_matches("./").trim_matches('/');
        if !clean_trimmed.is_empty() {
            let label = clean_trimmed
                .rsplit('/')
                .next()
                .unwrap_or(clean_trimmed);
            let ep_id = ids::entrypoint_id(proj_key, "package-export", label);
            if seen_ids.insert(ep_id.clone()) {
                pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, label)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("json")
                        .with_line_range(line_no, line_no)
                        .with_prop("entrypoint_kind", "package-export")
                        .with_prop("target", clean_trimmed)
                        .with_prop("project_name", proj_key),
                );
                pf.add_edge(ExtractedEdge::new(
                    file_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));
            }
        }
    }
}

fn find_root_json_object(arena: &UastArena, root: NodeId) -> Option<NodeId> {
    let doc = arena.get(root)?;
    match &doc.payload {
        NodePayload::Document { children } => arena.children_of(*children).iter().copied().find(|&cid| {
            matches!(
                arena.get(cid).map(|n| &n.payload),
                Some(NodePayload::CollectionExpression {
                    kind: CollectionSyntaxKind::Object,
                    ..
                })
            )
        }),
        NodePayload::CollectionExpression {
            kind: CollectionSyntaxKind::Object,
            ..
        } => Some(root),
        _ => None,
    }
}

fn json_string_value<'a>(arena: &'a UastArena, id: NodeId, source: &'a str) -> Option<&'a str> {
    let node = arena.get(id)?;
    if let NodePayload::LiteralExpression { value, .. } = &node.payload {
        let trimmed = arena.slice_trimmed(*value, source).trim_matches(['"', '\'']);
        if !trimmed.is_empty() {
            return Some(trimmed);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ce_uast::{LiteralSyntaxKind, TextSpan};

    fn make_str_lit(arena: &mut UastArena, s: &str) -> NodeId {
        let sl = arena.intern_str(s);
        arena.alloc(
            TextSpan::EMPTY,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: sl,
            },
        )
    }

    fn make_kv(arena: &mut UastArena, k: &str, v: NodeId) -> NodeId {
        let ks = arena.intern_str(k);
        arena.alloc(
            TextSpan::EMPTY,
            NodePayload::KeyValueExpression {
                key: ks,
                value: Some(v),
            },
        )
    }

    #[test]
    fn extracts_package_json_entrypoints_from_json_uast() {
        let mut arena = UastArena::with_capacity(32);

        let name_v = make_str_lit(&mut arena, "@acme/app");
        let name_kv = make_kv(&mut arena, "name", name_v);
        let main_v = make_str_lit(&mut arena, "./dist/index.js");
        let main_kv = make_kv(&mut arena, "main", main_v);

        let bin_cli_v = make_str_lit(&mut arena, "./bin/cli.js");
        let bin_cli = make_kv(&mut arena, "acme-cli", bin_cli_v);
        let bin_els = arena.push_children(&[bin_cli]);
        let bin_obj = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: bin_els,
            },
        );
        let bin_kv = make_kv(&mut arena, "bin", bin_obj);

        let s_build_v = make_str_lit(&mut arena, "tsc -p tsconfig.json");
        let s_build = make_kv(&mut arena, "build", s_build_v);
        let s_postinstall_v = make_str_lit(&mut arena, "node scripts/post.js");
        let s_postinstall = make_kv(&mut arena, "postinstall", s_postinstall_v);
        let s_test_v = make_str_lit(&mut arena, "vitest");
        let s_test = make_kv(&mut arena, "test", s_test_v);
        let scr_els = arena.push_children(&[s_build, s_postinstall, s_test]);
        let scr_obj = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: scr_els,
            },
        );
        let scr_kv = make_kv(&mut arena, "scripts", scr_obj);

        let root_els = arena.push_children(&[name_kv, main_kv, bin_kv, scr_kv]);
        let root_obj = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::CollectionExpression {
                kind: CollectionSyntaxKind::Object,
                elements: root_els,
            },
        );
        let doc_kids = arena.push_children(&[root_obj]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: doc_kids });

        let mut pf = ParsedFile::new("packages/app/package.json", "json");
        apply_js_config_uast(&arena, root, "", "packages/app/package.json", &mut pf);

        let eps: Vec<(&str, &str)> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::EntryPoint)
            .map(|n| {
                (
                    n.name.as_str(),
                    n.prop("entrypoint_kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or(""),
                )
            })
            .collect();

        assert!(eps.contains(&("build", "build-hook")), "eps={eps:?}");
        assert!(eps.contains(&("postinstall", "lifecycle-hook")), "eps={eps:?}");
        assert!(eps.contains(&("acme-cli", "cli-bin")), "eps={eps:?}");
        assert!(eps.contains(&("index.js", "package-export")), "eps={eps:?}");
        assert!(!eps.iter().any(|(name, _)| *name == "test"), "test script should not emit EntryPoint");
        assert_eq!(
            pf.edges
                .iter()
                .filter(|e| e.kind == RelationshipKind::HasEntrypoint)
                .count(),
            4
        );
    }

    #[test]
    fn extracts_package_json_entrypoints_from_manifest_uast() {
        let mut arena = UastArena::with_capacity(16);
        let p_main = {
            let k = arena.intern_str("main");
            let v = arena.intern_str("index.js");
            arena.alloc(TextSpan::EMPTY, NodePayload::BuildProperty { key: k, value: v })
        };
        let p_bin = {
            let k = arena.intern_str("bin");
            let v = arena.intern_str("./cli.js");
            arena.alloc(TextSpan::EMPTY, NodePayload::BuildProperty { key: k, value: v })
        };
        let p_prepare = {
            let k = arena.intern_str("script:prepare");
            let v = arena.intern_str("husky install");
            arena.alloc(TextSpan::EMPTY, NodePayload::BuildProperty { key: k, value: v })
        };
        let props = arena.push_children(&[p_main, p_bin, p_prepare]);
        let name = arena.intern_str("supertest");
        let eco = arena.intern_str("js");
        let ptype = arena.intern_str("javascript");
        let proj = arena.alloc(
            TextSpan::EMPTY,
            NodePayload::ProjectDeclaration {
                name,
                package_name: name,
                ecosystem: eco,
                project_type: ptype,
                role_hint: ce_uast::ProjectRoleHint::Library,
                is_test: false,
                dependencies: ce_uast::NodeRange::EMPTY,
                project_refs: ce_uast::NodeRange::EMPTY,
                properties: props,
                entries: ce_uast::NodeRange::EMPTY,
            },
        );
        let kids = arena.push_children(&[proj]);
        let root = arena.alloc(TextSpan::EMPTY, NodePayload::Document { children: kids });

        let mut pf = ParsedFile::new("package.json", "json");
        apply_js_config_uast(&arena, root, "", "package.json", &mut pf);

        let eps: Vec<(&str, &str)> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::EntryPoint)
            .map(|n| {
                (
                    n.name.as_str(),
                    n.prop("entrypoint_kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or(""),
                )
            })
            .collect();

        assert!(eps.contains(&("prepare", "build-hook")), "eps={eps:?}");
        assert!(eps.contains(&("supertest", "cli-bin")), "eps={eps:?}");
        assert!(eps.contains(&("index.js", "package-export")), "eps={eps:?}");
    }
}
