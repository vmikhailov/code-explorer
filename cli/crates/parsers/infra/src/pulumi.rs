//! Pure UAST Pulumi IaC manifest & YAML program parser (`Pulumi.yaml`, `Pulumi.yml`).
//!
//! Provides BOTH:
//! - [`PulumiProjectParser`] (Layer 2 `ProjectDeclaration` with runtime, main entrypoint, and packages)
//! - [`PulumiParser`] (Layer 3/4 UAST `pulumi:resource` nodes for Pulumi YAML declarative resources)

use ce_parser_sdk::{
    FileParser, ParseContext, ParseResult, ParserId, ProjectParser, line_span,
};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, SyntaxModifiers,
    TextSpan, TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_kv_str, make_tag_ann};

pub const ID: ParserId = ParserId("pulumi");
pub const PROJECT_ID: ParserId = ParserId("infra.pulumi");

pub const PULUMI_PREFERRED_PARSERS: &[ParserId] = &[
    ID,
    ParserId("yaml"),
    ParserId("json"),
];

/// Layer 2 project manifest parser for Pulumi projects (`Pulumi.yaml`, `Pulumi.yml`).
#[derive(Debug, Default, Clone, Copy)]
pub struct PulumiProjectParser;

impl ProjectParser for PulumiProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        PROJECT_ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "pulumi"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["Pulumi.yaml", "Pulumi.yml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "pulumi.yaml"
            || low == "pulumi.yml"
            || (low.starts_with("pulumi.") && (low.ends_with(".yaml") || low.ends_with(".yml")))
    }

    fn manifest_is_also_source(&self, _file_name: &str) -> bool {
        true
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".pulumi"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        PULUMI_PREFERRED_PARSERS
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

        let proj_name = doc
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("pulumi-project");

        let runtime = match doc.get("runtime") {
            Some(Value::String(s)) => s.as_str(),
            Some(Value::Mapping(m)) => m
                .get(Value::String("name".to_owned()))
                .and_then(Value::as_str)
                .unwrap_or("yaml"),
            _ => "yaml",
        };

        let mut props = Vec::new();
        let rk = arena.intern_str("runtime");
        let rv = arena.intern_str(runtime);
        props.push(arena.alloc(
            line_span(0, 0, 0),
            NodePayload::BuildProperty { key: rk, value: rv },
        ));
        if let Some(main) = doc.get("main").and_then(Value::as_str) {
            let mk = arena.intern_str("main");
            let mv = arena.intern_str(main);
            props.push(arena.alloc(
                line_span(0, 0, 0),
                NodePayload::BuildProperty { key: mk, value: mv },
            ));
        }

        let mut deps = Vec::new();
        if let Some(pkgs) = doc.get("packages").and_then(Value::as_mapping) {
            for (k, v) in pkgs {
                if let Some(pname) = k.as_str() {
                    let ns = arena.intern_str(pname);
                    let vs = v
                        .as_str()
                        .map(|s| arena.intern_str(s))
                        .unwrap_or(SourceSlice::EMPTY);
                    deps.push(arena.alloc(
                        doc_span,
                        NodePayload::PackageDependency {
                            name: ns,
                            version: vs,
                            scope: DependencyScope::Runtime,
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
        }
        if let Some(plugins) = doc
            .get("plugins")
            .and_then(|p| p.get("providers"))
            .and_then(Value::as_sequence)
        {
            for item in plugins {
                if let Some(pname) = item.get("name").and_then(Value::as_str) {
                    let ns = arena.intern_str(pname);
                    let vs = item
                        .get("version")
                        .and_then(Value::as_str)
                        .map(|s| arena.intern_str(s))
                        .unwrap_or(SourceSlice::EMPTY);
                    deps.push(arena.alloc(
                        doc_span,
                        NodePayload::PackageDependency {
                            name: ns,
                            version: vs,
                            scope: DependencyScope::Runtime,
                            is_workspace_inherited: false,
                        },
                    ));
                }
            }
        }

        let name_s = arena.intern_str(proj_name);
        let eco_s = arena.intern_str("pulumi");
        let ptype_s = arena.intern_str("pulumi");
        let dep_range = arena.push_children(&deps);
        let prop_range = arena.push_children(&props);
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint: ProjectRoleHint::Library,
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

/// Pure-Rust UAST file parser for Pulumi YAML programs (`Pulumi.yaml` / `Pulumi.yml`).
#[derive(Debug, Default, Clone, Copy)]
pub struct PulumiParser;

impl FileParser for PulumiParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn filenames(&self) -> &'static [&'static str] {
        &["Pulumi.yaml", "Pulumi.yml"]
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(build_pulumi_uast(ctx.source))
    }
}

fn build_pulumi_uast(source: &str) -> (UastArena, NodeId) {
    let li = LineIndex::new(source);
    let mut arena = UastArena::with_capacity(48);
    let mut doc_children = Vec::new();

    if let Ok(doc) = serde_yaml::from_str::<Value>(source)
        && let Some(resources) = doc.get("resources").and_then(Value::as_mapping)
    {
        for (rk, rv) in resources {
            let Some(logical_id) = rk.as_str() else {
                continue;
            };
            let res_type = rv.get("type").and_then(Value::as_str).unwrap_or("");
            if res_type.is_empty() {
                continue;
            }
            let provider = res_type.split(':').next().unwrap_or("pulumi");
            let (mut name_slice, span) = li.find_slice(source, logical_id, 0);
            if name_slice.is_empty() {
                name_slice = arena.intern_str(logical_id);
            }
            let anns = vec![make_tag_ann(
                &mut arena,
                span,
                "pulumi:resource",
                &[provider, res_type],
            )];
            let mut members = Vec::new();
            if let Some(props) = rv.get("properties").and_then(Value::as_mapping) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pulumi_yaml_emits_project_and_cloud_resources() {
        let yaml = r#"
name: payments-infra
runtime: yaml
resources:
  ordersBucket:
    type: aws:s3/bucket:Bucket
    properties:
      bucket: acme-orders-prod
  ordersQueue:
    type: aws:sqs/queue:Queue
    properties:
      name: orders-events
"#;
        let (pa, pr) = PulumiProjectParser
            .parse_manifest_to_uast(&ParseContext::new("infra/Pulumi.yaml", yaml))
            .expect("pulumi project");
        assert!(pa.get(pr).is_some());

        let (fa, fr) = PulumiParser
            .parse_to_uast(&ParseContext::new("infra/Pulumi.yaml", yaml))
            .expect("pulumi file");
        assert_eq!(fa.all_types.len(), 2);
        assert!(fa.get(fr).is_some());
    }
}
