//! Pure UAST Serverless Framework parser (`serverless.yml`, `serverless.yaml`, `serverless.*.yml`).
//!
//! Provides BOTH:
//! - [`ServerlessProjectParser`] (Layer 2 `ProjectDeclaration` with service name, cloud provider,
//!   runtime, and Serverless plugins)
//! - [`ServerlessParser`] (Layer 3/4 UAST annotations for functions, HTTP/API Gateway routes,
//!   SQS/SNS/Kafka/EventBridge/DynamoDB/Kinesis triggers, cron schedules, and embedded CFN resources)

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, ProjectParser, line_span,
};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, SyntaxModifiers,
    TextSpan, TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_kv_str, make_tag_ann, yaml_path};

pub const ID: ParserId = ParserId("serverless");
pub const PROJECT_ID: ParserId = ParserId("infra.serverless");

pub const SERVERLESS_PREFERRED_PARSERS: &[ParserId] = &[
    ID,
    ParserId("yaml"),
    ParserId("json"),
];

/// Layer 2 project manifest parser for Serverless Framework (`serverless.yml` / `serverless.yaml`).
#[derive(Debug, Default, Clone, Copy)]
pub struct ServerlessProjectParser;

impl ProjectParser for ServerlessProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        PROJECT_ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "serverless"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["serverless.yml", "serverless.yaml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        is_serverless_filename(&file_name.to_ascii_lowercase())
    }

    fn manifest_is_also_source(&self, _file_name: &str) -> bool {
        true
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".serverless", ".webpack", ".esbuild"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        SERVERLESS_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity(32);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let Ok(doc) = serde_yaml::from_str::<Value>(source) else {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        };

        let service_name = match doc.get("service") {
            Some(Value::String(s)) => s.as_str(),
            Some(Value::Mapping(m)) => m
                .get(Value::String("name".to_owned()))
                .and_then(Value::as_str)
                .unwrap_or("serverless-service"),
            _ => "serverless-service",
        };
        let provider = yaml_path(&doc, &["provider", "name"])
            .and_then(Value::as_str)
            .unwrap_or("aws");
        let runtime = yaml_path(&doc, &["provider", "runtime"])
            .and_then(Value::as_str)
            .unwrap_or("");

        let mut props = Vec::new();
        let pk = arena.intern_str("cloud_provider");
        let pv = arena.intern_str(provider);
        props.push(arena.alloc(
            line_span(0, 0, 0),
            NodePayload::BuildProperty { key: pk, value: pv },
        ));
        if !runtime.is_empty() {
            let rk = arena.intern_str("runtime");
            let rv = arena.intern_str(runtime);
            props.push(arena.alloc(
                line_span(0, 0, 0),
                NodePayload::BuildProperty { key: rk, value: rv },
            ));
        }

        let mut deps = Vec::new();
        let plugin_seq = doc.get("plugins").and_then(|p| {
            p.as_sequence()
                .or_else(|| p.get("modules").and_then(Value::as_sequence))
        });
        if let Some(plugins) = plugin_seq {
            for pl in plugins {
                if let Some(pname) = pl.as_str()
                    && !pname.is_empty()
                {
                    let ns = arena.intern_str(pname);
                    deps.push(arena.alloc(
                        doc_span,
                        NodePayload::PackageDependency {
                            name: ns,
                            version: SourceSlice::EMPTY,
                            scope: DependencyScope::Dev,
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
        }

        let name_s = arena.intern_str(service_name);
        let eco_s = arena.intern_str("serverless");
        let ptype_s = arena.intern_str("serverless");
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint: ProjectRoleHint::Service,
                is_test: false,
                dependencies: dep_range,
                project_refs: NodeRange::EMPTY,
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(dep_range, proj);
        arena.set_parents(prop_range, proj);

        let children = arena.push_children(&[proj]);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

/// Pure-Rust UAST file parser for Serverless Framework YAML configs.
#[derive(Debug, Default, Clone, Copy)]
pub struct ServerlessParser;

impl FileParser for ServerlessParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &["serverless.yml", "serverless.yaml"]
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    #[inline]
    fn path_matcher_extensions(&self) -> &'static [&'static str] {
        &["yml", "yaml"]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        is_serverless_filename(fname)
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(build_serverless_uast(ctx.source))
    }
}

fn is_serverless_filename(fname: &str) -> bool {
    matches!(fname, "serverless.yml" | "serverless.yaml")
        || (fname.starts_with("serverless.")
            && (fname.ends_with(".yml") || fname.ends_with(".yaml")))
}

fn build_serverless_uast(source: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(64);
    let mut doc_children = Vec::new();

    let Ok(doc) = serde_yaml::from_str::<Value>(source) else {
        let root = arena.alloc(
            li.full_span(),
            NodePayload::Document {
                children: NodeRange::EMPTY,
            },
        );
        arena.root = Some(root);
        return (arena, root);
    };

    let provider = yaml_path(&doc, &["provider", "name"])
        .and_then(Value::as_str)
        .unwrap_or("aws");

    // 1. Serverless functions + triggers (`http`, `httpApi`, `sqs`, `sns`, `kafka`, `eventBridge`, `schedule`)
    if let Some(funcs) = doc.get("functions").and_then(Value::as_mapping) {
        for (fk, fv) in funcs {
            let Some(fn_name) = fk.as_str() else {
                continue;
            };
            let handler = fv.get("handler").and_then(Value::as_str).unwrap_or("");
            let (mut name_slice, span) = li.find_slice(source, fn_name, 0);
            if name_slice.is_empty() {
                name_slice = arena.intern_str(fn_name);
            }
            let mut anns = vec![make_tag_ann(
                &mut arena,
                span,
                "sls:function",
                &[provider, handler],
            )];

            if let Some(events) = fv.get("events").and_then(Value::as_sequence) {
                for ev in events {
                    if let Some(http) = ev.get("http").or_else(|| ev.get("httpApi")) {
                        extract_sls_http(http, span, &mut arena, &mut anns);
                    }
                    if let Some(sqs) = ev.get("sqs") {
                        let target = sqs
                            .as_str()
                            .or_else(|| sqs.get("arn").and_then(Value::as_str))
                            .unwrap_or(fn_name);
                        anns.push(make_tag_ann(&mut arena, span, "sls:topic", &["sqs", target]));
                    }
                    if let Some(sns) = ev.get("sns") {
                        let target = sns
                            .as_str()
                            .or_else(|| sns.get("topicName").and_then(Value::as_str))
                            .or_else(|| sns.get("arn").and_then(Value::as_str))
                            .unwrap_or(fn_name);
                        anns.push(make_tag_ann(&mut arena, span, "sls:topic", &["sns", target]));
                    }
                    if let Some(kafka) = ev.get("kafka").or_else(|| ev.get("msk")) {
                        let target = kafka
                            .get("topic")
                            .and_then(Value::as_str)
                            .unwrap_or(fn_name);
                        anns.push(make_tag_ann(
                            &mut arena,
                            span,
                            "sls:topic",
                            &["kafka", target],
                        ));
                    }
                    if let Some(eb) = ev.get("eventBridge") {
                        let bus = eb
                            .get("eventBus")
                            .and_then(Value::as_str)
                            .unwrap_or("default");
                        anns.push(make_tag_ann(
                            &mut arena,
                            span,
                            "sls:topic",
                            &["eventbridge", bus],
                        ));
                    }
                    if let Some(sched) = ev.get("schedule") {
                        let rate = sched
                            .as_str()
                            .or_else(|| sched.get("rate").and_then(Value::as_str))
                            .unwrap_or("schedule");
                        anns.push(make_tag_ann(&mut arena, span, "sls:schedule", &[rate]));
                    }
                }
            }

            let annotations = arena.push_children(&anns);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members: NodeRange::EMPTY,
                },
            );
            arena.set_parents(annotations, tid);
            doc_children.push(tid);
        }
    }

    // 2. Embedded CloudFormation resources (`resources.Resources`)
    if let Some(cfn_resources) =
        yaml_path(&doc, &["resources", "Resources"]).and_then(Value::as_mapping)
    {
        for (rk, rv) in cfn_resources {
            let Some(logical_id) = rk.as_str() else {
                continue;
            };
            let res_type = rv.get("Type").and_then(Value::as_str).unwrap_or("");
            if res_type.is_empty() {
                continue;
            }
            let (mut name_slice, span) = li.find_slice(source, logical_id, 0);
            if name_slice.is_empty() {
                name_slice = arena.intern_str(logical_id);
            }
            let anns = vec![make_tag_ann(&mut arena, span, "cfn:resource", &[res_type])];
            let mut members = Vec::new();
            if let Some(props) = rv.get("Properties").and_then(Value::as_mapping) {
                for (pk, pv) in props {
                    if let (Some(k), Some(v)) = (pk.as_str(), pv.as_str()) {
                        members.push(make_kv_str(&mut arena, span, k, v));
                    }
                }
            }
            let annotations = arena.push_children(&anns);
            let mem_range = arena.push_children(&members);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::Struct,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members: mem_range,
                },
            );
            arena.set_parents(annotations, tid);
            arena.set_parents(mem_range, tid);
            doc_children.push(tid);
        }
    }

    let range = arena.push_children(&doc_children);
    let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
    arena.set_parents(range, root);
    arena.root = Some(root);
    (arena, root)
}

fn extract_sls_http(http: &Value, span: TextSpan, arena: &mut UastArena, anns: &mut Vec<NodeId>) {
    match http {
        Value::String(s) => {
            // Shorthand `"GET /orders/{id}"` or `"POST /orders"`
            let mut parts = s.split_whitespace();
            let first = parts.next().unwrap_or("");
            let second = parts.next();
            let (verb, path) = match second {
                Some(p) => (first.to_ascii_uppercase(), p),
                None => ("ANY".to_owned(), first),
            };
            if !path.is_empty() {
                anns.push(make_tag_ann(arena, span, "sls:http", &[&verb, path]));
            }
        }
        Value::Mapping(m) => {
            let path = m
                .get(Value::String("path".to_owned()))
                .and_then(Value::as_str)
                .unwrap_or("");
            let verb = m
                .get(Value::String("method".to_owned()))
                .and_then(Value::as_str)
                .unwrap_or("ANY")
                .to_ascii_uppercase();
            if !path.is_empty() {
                anns.push(make_tag_ann(arena, span, "sls:http", &[&verb, path]));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serverless_yml_emits_project_functions_http_topics_and_cfn_resources() {
        let yaml = r#"
service: orders-api
provider:
  name: aws
  runtime: nodejs20.x
plugins:
  - serverless-esbuild
functions:
  createOrder:
    handler: src/orders.create
    events:
      - httpApi: POST /v1/orders
  processQueue:
    handler: src/worker.handle
    events:
      - sqs: orders-queue
  nightlyReconcile:
    handler: src/cron.run
    events:
      - schedule: rate(1 day)
resources:
  Resources:
    OrdersTable:
      Type: AWS::DynamoDB::Table
      Properties:
        TableName: orders_sls
"#;
        let (pa, _) = ServerlessProjectParser
            .parse_manifest_to_uast(&ParseContext::new("serverless.yml", yaml))
            .expect("sls project");
        assert!(pa.root.is_some());

        let (fa, _) = ServerlessParser
            .parse_to_uast(&ParseContext::new("serverless.yml", yaml))
            .expect("sls file");
        assert_eq!(fa.all_types.len(), 4);
    }
}
