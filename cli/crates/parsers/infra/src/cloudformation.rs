//! Pure UAST parser for AWS CloudFormation & AWS SAM templates (YAML / JSON).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{NodeId, NodePayload, NodeRange, SyntaxModifiers, TypeSyntaxKind, UastArena};
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_kv_str, make_tag_ann};

pub const ID: ParserId = ParserId("cloudformation");

/// Pure-Rust UAST AWS CloudFormation / SAM parser.
#[derive(Debug, Default, Clone, Copy)]
pub struct CloudFormationParser;

impl FileParser for CloudFormationParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["template"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    #[inline]
    fn path_matcher_extensions(&self) -> &'static [&'static str] {
        &["template", "yaml", "yml", "json"]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_cfn_path(rel_path)
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let li = LineIndex::new(ctx.source);
        let mut arena = UastArena::with_capacity(64);
        let mut doc_children = Vec::new();

        if (ctx.source.contains("AWSTemplateFormatVersion")
            || ctx.source.contains("AWS::Serverless"))
            && let Ok(doc) = serde_yaml::from_str::<Value>(ctx.source)
            && let Some(resources) = doc.get("Resources").and_then(Value::as_mapping)
        {
            for (logical_key, res_val) in resources {
                let Some(logical_id) = logical_key.as_str() else {
                    continue;
                };
                let Some(res_type) = res_val.get("Type").and_then(Value::as_str) else {
                    continue;
                };
                if !res_type.contains("::") {
                    continue;
                }

                let (mut name_slice, span) = li.find_slice(ctx.source, logical_id, 0);
                if name_slice.is_empty() {
                    name_slice = arena.intern_str(logical_id);
                }

                let mut anns = vec![make_tag_ann(&mut arena, span, "cfn:resource", &[res_type])];
                let mut members = Vec::new();

                if let Some(props) = res_val.get("Properties") {
                    for prop_key in [
                        "TableName",
                        "DBName",
                        "DBClusterIdentifier",
                        "QueueName",
                        "TopicName",
                        "Name",
                        "Runtime",
                    ] {
                        if let Some(v) = props.get(prop_key).and_then(Value::as_str) {
                            members.push(make_kv_str(&mut arena, span, prop_key, v));
                        }
                    }

                    if res_type == "AWS::Serverless::Function"
                        && let Some(events) =
                            props.get("Events").and_then(Value::as_mapping)
                    {
                        for (_, ev) in events {
                            let ev_type = ev.get("Type").and_then(Value::as_str).unwrap_or("");
                            if matches!(ev_type, "Api" | "HttpApi")
                                && let Some(ev_props) = ev.get("Properties")
                                && let Some(path) = ev_props.get("Path").and_then(Value::as_str)
                            {
                                let verb = ev_props
                                    .get("Method")
                                    .and_then(Value::as_str)
                                    .unwrap_or("ANY")
                                    .to_ascii_uppercase();
                                anns.push(make_tag_ann(
                                    &mut arena,
                                    span,
                                    "cfn:sam_event",
                                    &[&verb, path],
                                ));
                            }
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
        Ok((arena, root))
    }
}

fn is_cfn_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    if fname.ends_with(".template") {
        return true;
    }
    if fname.ends_with(".yaml") || fname.ends_with(".yml") {
        return fname == "template.yaml"
            || fname == "template.yml"
            || fname.contains("cloudformation")
            || lower.contains("/cloudformation/")
            || lower.contains("/cfn/");
    }
    if fname.ends_with(".json") {
        return fname == "template.json"
            || fname.contains("cloudformation")
            || lower.contains("/cloudformation/")
            || lower.contains("/cfn/");
    }
    false
}
