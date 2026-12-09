//! Pure UAST Cloudflare Workers / Pages manifest parser (`wrangler.toml`, `wrangler.jsonc`,
//! `wrangler.json`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    FileEntryKind, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};
use serde_json::Value;

use super::package_json::JS_PREFERRED_PARSERS;
use super::strip_jsonc;

pub const ID: ParserId = ParserId("js.wrangler");

#[derive(Debug, Default, Clone, Copy)]
pub struct WranglerParser;

impl ProjectParser for WranglerParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "js"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["wrangler.toml", "wrangler.jsonc", "wrangler.json"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "wrangler.toml" || low == "wrangler.jsonc" || low == "wrangler.json"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".wrangler", "node_modules", "dist"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        JS_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let val = parse_wrangler_value(ctx.file_path, source);
        let Some(root) = val.as_object() else {
            let doc = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(doc);
            return Ok((arena, doc));
        };

        let norm_fp = ctx.file_path.replace('\\', "/");
        let fallback_name = norm_fp
            .rsplit_once('/')
            .map(|(dir, _)| dir.rsplit('/').next().unwrap_or(dir))
            .filter(|s| !s.is_empty())
            .unwrap_or("worker");
        let worker_name = str_field(root, "name").unwrap_or(fallback_name);
        let is_pages = root.contains_key("pages_build_output_dir");
        let has_assets = root.contains_key("assets");
        let mut has_routes = root.contains_key("routes") || root.contains_key("route");

        let mut props = Vec::new();
        let mut proj_refs = Vec::new();
        let mut entries = Vec::new();

        push_prop(&mut arena, doc_span, &mut props, "cloud_provider", "cloudflare");
        push_prop(&mut arena, doc_span, &mut props, "cloudflare_worker_name", worker_name);

        if let Some(main) = str_field(root, "main") {
            push_prop(&mut arena, doc_span, &mut props, "main", main);
            let p = arena.intern_str(main);
            entries.push(arena.alloc(
                doc_span,
                NodePayload::FileEntry {
                    path: p,
                    kind: FileEntryKind::Source,
                },
            ));
        }
        if let Some(compat) = str_field(root, "compatibility_date") {
            push_prop(&mut arena, doc_span, &mut props, "compatibility_date", compat);
        }
        // Emit static output/asset directories declared by Wrangler (`site.bucket`, `assets.directory`,
        // `pages_build_output_dir`) as `FileEntryKind::Excluded` so Layer 2/3 skips built bundles.
        if let Some(bucket) = root
            .get("site")
            .and_then(Value::as_object)
            .and_then(|s| str_field(s, "bucket"))
        {
            let p = arena.intern_str(bucket);
            entries.push(arena.alloc(
                doc_span,
                NodePayload::FileEntry {
                    path: p,
                    kind: FileEntryKind::Excluded,
                },
            ));
        }
        if let Some(assets_dir) = root
            .get("assets")
            .and_then(Value::as_object)
            .and_then(|a| str_field(a, "directory"))
        {
            let p = arena.intern_str(assets_dir);
            entries.push(arena.alloc(
                doc_span,
                NodePayload::FileEntry {
                    path: p,
                    kind: FileEntryKind::Excluded,
                },
            ));
        }
        if let Some(pages_dir) = str_field(root, "pages_build_output_dir") {
            let p = arena.intern_str(pages_dir);
            entries.push(arena.alloc(
                doc_span,
                NodePayload::FileEntry {
                    path: p,
                    kind: FileEntryKind::Excluded,
                },
            ));
        }

        collect_wrangler_scope(root, &mut arena, doc_span, &mut props, &mut proj_refs);
        if let Some(envs) = root.get("env").and_then(|v| v.as_object()) {
            for env_val in envs.values() {
                if let Some(env_obj) = env_val.as_object() {
                    if env_obj.contains_key("routes") || env_obj.contains_key("route") {
                        has_routes = true;
                    }
                    collect_wrangler_scope(
                        env_obj,
                        &mut arena,
                        doc_span,
                        &mut props,
                        &mut proj_refs,
                    );
                }
            }
        }

        if has_routes {
            push_prop(&mut arena, doc_span, &mut props, "wrangler:has_routes", "true");
        }
        if has_assets {
            push_prop(&mut arena, doc_span, &mut props, "wrangler:has_assets", "true");
        }

        let role_hint = if is_pages {
            ProjectRoleHint::Frontend
        } else {
            ProjectRoleHint::Service
        };
        let ptype = if is_pages {
            "cloudflare-pages"
        } else {
            "cloudflare-worker"
        };

        let eco = arena.intern_str("js");
        let name_slice = arena.intern_str(worker_name);
        let ptype_slice = arena.intern_str(ptype);
        let prop_range = arena.push_children(&props);
        let ref_range = arena.push_children(&proj_refs);
        let entry_range = arena.push_children(&entries);

        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: name_slice,
                ecosystem: eco,
                project_type: ptype_slice,
                role_hint,
                is_test: false,
                dependencies: NodeRange::EMPTY,
                project_refs: ref_range,
                properties: prop_range,
                entries: entry_range,
            },
        );
        let children = arena.push_children(&[proj]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn parse_wrangler_value(file_path: &str, content: &str) -> Value {
    if file_path.to_ascii_lowercase().ends_with(".toml") {
        content
            .parse::<toml::Value>()
            .ok()
            .and_then(|tv| serde_json::to_value(tv).ok())
            .unwrap_or(Value::Null)
    } else {
        let cleaned = strip_jsonc(content);
        serde_json::from_str::<Value>(&cleaned).unwrap_or(Value::Null)
    }
}

fn str_field<'a>(map: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key)
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn push_prop(
    arena: &mut UastArena,
    span: TextSpan,
    props: &mut Vec<NodeId>,
    key: &str,
    val: &str,
) {
    let k = arena.intern_str(key);
    let v = arena.intern_str(val);
    props.push(arena.alloc(span, NodePayload::BuildProperty { key: k, value: v }));
}

fn collect_wrangler_scope(
    obj: &serde_json::Map<String, Value>,
    arena: &mut UastArena,
    span: TextSpan,
    props: &mut Vec<NodeId>,
    proj_refs: &mut Vec<NodeId>,
) {
    if let Some(crons) = obj
        .get("triggers")
        .and_then(|v| v.get("crons"))
        .and_then(|v| v.as_array())
    {
        for item in crons {
            if let Some(c) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                push_prop(arena, span, props, "wrangler:cron", c);
            }
        }
    }

    if let Some(services) = obj.get("services").and_then(|v| v.as_array()) {
        for item in services {
            if let Some(m) = item.as_object() {
                let binding = str_field(m, "binding").unwrap_or("");
                let service = str_field(m, "service").unwrap_or("");
                if !service.is_empty() {
                    let tp = arena.intern_str(service);
                    let al = if binding.is_empty() {
                        SourceSlice::EMPTY
                    } else {
                        arena.intern_str(binding)
                    };
                    proj_refs.push(arena.alloc(
                        span,
                        NodePayload::ProjectReference {
                            target_path: tp,
                            alias: al,
                            kind: ProjectRefKind::ProjectRef,
                        },
                    ));
                    push_prop(
                        arena,
                        span,
                        props,
                        &format!("wrangler:service:{binding}"),
                        service,
                    );
                }
            }
        }
    }

    if let Some(d1s) = obj.get("d1_databases").and_then(|v| v.as_array()) {
        for item in d1s {
            if let Some(m) = item.as_object() {
                let binding = str_field(m, "binding").unwrap_or("");
                let db = str_field(m, "database_name").unwrap_or(binding);
                if !db.is_empty() {
                    push_prop(arena, span, props, &format!("wrangler:d1:{binding}"), db);
                }
            }
        }
    }

    if let Some(kvs) = obj.get("kv_namespaces").and_then(|v| v.as_array()) {
        for item in kvs {
            if let Some(m) = item.as_object() {
                let binding = str_field(m, "binding").unwrap_or("");
                let title = str_field(m, "title").unwrap_or(binding);
                if !title.is_empty() {
                    push_prop(arena, span, props, &format!("wrangler:kv:{binding}"), title);
                }
            }
        }
    }

    if let Some(r2s) = obj.get("r2_buckets").and_then(|v| v.as_array()) {
        for item in r2s {
            if let Some(m) = item.as_object() {
                let binding = str_field(m, "binding").unwrap_or("");
                let bucket = str_field(m, "bucket_name").unwrap_or(binding);
                if !bucket.is_empty() {
                    push_prop(
                        arena,
                        span,
                        props,
                        &format!("wrangler:r2:{binding}"),
                        bucket,
                    );
                }
            }
        }
    }

    if let Some(dos) = obj
        .get("durable_objects")
        .and_then(|v| v.get("bindings"))
        .and_then(|v| v.as_array())
    {
        for item in dos {
            if let Some(m) = item.as_object() {
                let name = str_field(m, "name").unwrap_or("");
                let cls = str_field(m, "class_name").unwrap_or(name);
                if !cls.is_empty() {
                    push_prop(arena, span, props, &format!("wrangler:do:{name}"), cls);
                }
                if let Some(script) = str_field(m, "script_name") {
                    let tp = arena.intern_str(script);
                    let al = if name.is_empty() {
                        SourceSlice::EMPTY
                    } else {
                        arena.intern_str(name)
                    };
                    proj_refs.push(arena.alloc(
                        span,
                        NodePayload::ProjectReference {
                            target_path: tp,
                            alias: al,
                            kind: ProjectRefKind::ProjectRef,
                        },
                    ));
                }
            }
        }
    }

    if let Some(queues) = obj.get("queues").and_then(|v| v.as_object()) {
        if let Some(producers) = queues.get("producers").and_then(|v| v.as_array()) {
            for item in producers {
                if let Some(m) = item.as_object() {
                    let binding = str_field(m, "binding").unwrap_or("");
                    let q = str_field(m, "queue").unwrap_or(binding);
                    if !q.is_empty() {
                        push_prop(
                            arena,
                            span,
                            props,
                            &format!("wrangler:queue_producer:{binding}"),
                            q,
                        );
                    }
                }
            }
        }
        if let Some(consumers) = queues.get("consumers").and_then(|v| v.as_array()) {
            for item in consumers {
                if let Some(q) = item
                    .get("queue")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    push_prop(arena, span, props, "wrangler:queue_consumer", q);
                }
            }
        }
    }

    if let Some(vars) = obj.get("vars").and_then(|v| v.as_object()) {
        for (k, v) in vars {
            if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                push_prop(arena, span, props, &format!("wrangler:var:{k}"), s);
            }
        }
    }
}
