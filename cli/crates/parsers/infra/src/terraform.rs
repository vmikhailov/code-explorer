//! Pure UAST HCL2 / Terraform / OpenTofu / Terragrunt parser (`.tf`, `.hcl`, `.tofu`, `.tfvars`).
//!
//! Uses a private recursive-descent HCL2 parser (`terraform/{hcl_lexer, hcl_ast, hcl_parser}`)
//! and lowers all HCL blocks (`resource`, `data`, `module`, `provider`, `variable`, `output`,
//! `locals`, `dependency`, `include`, `terraform`) and semantic references into canonical
//! `UastArena` nodes, dropping the private `HclFile` immediately before returning.

mod hcl_ast;
mod hcl_lexer;
mod hcl_parser;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    MemberSyntaxKind, NodeId, NodePayload, NodeRange, SyntaxModifiers, TypeSyntaxKind, UastArena,
};

use crate::uast_util::{LineIndex, make_kv_str, make_tag_ann};
use hcl_ast::{HclBlock, HclReference};

pub const ID: ParserId = ParserId("terraform");

/// Pure UAST HCL2 / Terraform / OpenTofu / Terragrunt parser.
#[derive(Debug, Default, Clone, Copy)]
pub struct TerraformParser;

impl FileParser for TerraformParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["tf", "hcl", "tofu", "tfvars"]
    }

    fn should_skip_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.to_ascii_lowercase();
        lower.ends_with(".terraform.lock.hcl") || lower.ends_with(".tflint.hcl")
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let li = LineIndex::new(ctx.source);
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));
        let mut children = Vec::new();

        if !self.should_skip_file(ctx.file_path) {
            let hcl = hcl_parser::parse_hcl(ctx.source);
            for block in &hcl.blocks {
                lower_block(&mut arena, ctx.source, &li, block, &mut children);
            }
            for attr in &hcl.attributes {
                if !attr.name.is_empty() {
                    let span = li.span_for_line(attr.line);
                    let mut anns = vec![make_tag_ann(&mut arena, span, "tf:attr", &[])];
                    if let Some(summary) = attr.value.format_value_summary() {
                        anns.push(make_tag_ann(&mut arena, span, "tf:val", &[&summary]));
                    }
                    push_ref_anns(&mut arena, span, &attr.value.collect_references(&attr.name), &mut anns);
                    let annotations = arena.push_children(&anns);
                    let name_slice = arena.intern_str(&attr.name);
                    let mid = arena.alloc(
                        span,
                        NodePayload::MemberDeclaration {
                            kind: MemberSyntaxKind::Field,
                            name: name_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            type_ref: None,
                            initializer: None,
                            annotations,
                        },
                    );
                    arena.set_parents(annotations, mid);
                    children.push(mid);
                }
            }
            // `hcl` is dropped here before returning!
        }

        let range = arena.push_children(&children);
        let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
        arena.set_parents(range, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn lower_block(
    arena: &mut UastArena,
    src: &str,
    li: &LineIndex,
    block: &HclBlock,
    out: &mut Vec<NodeId>,
) {
    let span = li.span_for_lines(block.start_line, block.end_line);
    let refs = block.collect_references();

    match block.header.as_str() {
        "resource" | "data" if block.labels.len() >= 2 => {
            let res_type = block.labels[0].as_str();
            let res_name = block.labels[1].as_str();
            if res_type.is_empty() || res_name.is_empty() {
                return;
            }
            let tag = if block.header == "resource" {
                "tf:resource"
            } else {
                "tf:data"
            };
            let mut anns = vec![make_tag_ann(arena, span, tag, &[res_type, res_name])];
            push_ref_anns(arena, span, &refs, &mut anns);

            let mut members = Vec::new();
            for attr in &block.attributes {
                if let Some(val) = attr.value.try_get_string_literal() {
                    members.push(make_kv_str(arena, li.span_for_line(attr.line), &attr.name, val));
                }
            }
            // Extract nested `environment` block variables
            for nested in &block.nested_blocks {
                if nested.header != "environment" {
                    continue;
                }
                if let Some(vars_attr) = nested.find_attribute("variables") {
                    let mut entries = Vec::new();
                    vars_attr.value.collect_object_entries(&mut entries);
                    for entry in entries {
                        let espan = li.span_for_line(entry.line);
                        let summary = entry.value.format_value_summary().unwrap_or_default();
                        let mut eanns = vec![make_tag_ann(arena, espan, "tf:env_var", &[&entry.name, &summary])];
                        push_ref_anns(arena, espan, &entry.value.collect_references(&entry.name), &mut eanns);
                        let e_ann_range = arena.push_children(&eanns);
                        let ename = arena.intern_str(&entry.name);
                        let mid = arena.alloc(
                            espan,
                            NodePayload::MemberDeclaration {
                                kind: MemberSyntaxKind::Field,
                                name: ename,
                                modifiers: SyntaxModifiers::PUBLIC,
                                type_ref: None,
                                initializer: None,
                                annotations: e_ann_range,
                            },
                        );
                        arena.set_parents(e_ann_range, mid);
                        members.push(mid);
                    }
                } else {
                    for attr in &nested.attributes {
                        let espan = li.span_for_line(attr.line);
                        let summary = attr.value.format_value_summary().unwrap_or_default();
                        let mut eanns = vec![make_tag_ann(arena, espan, "tf:env_var", &[&attr.name, &summary])];
                        push_ref_anns(arena, espan, &attr.value.collect_references(&attr.name), &mut eanns);
                        let e_ann_range = arena.push_children(&eanns);
                        let ename = arena.intern_str(&attr.name);
                        let mid = arena.alloc(
                            espan,
                            NodePayload::MemberDeclaration {
                                kind: MemberSyntaxKind::Field,
                                name: ename,
                                modifiers: SyntaxModifiers::PUBLIC,
                                type_ref: None,
                                initializer: None,
                                annotations: e_ann_range,
                            },
                        );
                        arena.set_parents(e_ann_range, mid);
                        members.push(mid);
                    }
                }
            }

            let canonical = if block.header == "data" {
                format!("data.{res_type}.{res_name}")
            } else {
                format!("{res_type}.{res_name}")
            };
            let name_slice = arena.intern_str(&canonical);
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
            out.push(tid);
        }
        "module" if !block.labels.is_empty() => {
            let mod_name = block.labels[0].as_str();
            if mod_name.is_empty() {
                return;
            }
            let source_str = block
                .find_attribute("source")
                .and_then(|a| a.value.try_get_string_literal())
                .unwrap_or("");
            let version_str = block
                .find_attribute("version")
                .and_then(|a| a.value.try_get_string_literal())
                .unwrap_or("");
            let mut anns = vec![make_tag_ann(
                arena,
                span,
                "tf:module",
                &[mod_name, source_str, version_str],
            )];
            push_ref_anns(arena, span, &refs, &mut anns);
            let annotations = arena.push_children(&anns);
            let (mut name_slice, _) = li.find_slice(src, mod_name, span.start_byte as usize);
            if name_slice.is_empty() {
                name_slice = arena.intern_str(mod_name);
            }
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
            out.push(tid);
        }
        "provider" if !block.labels.is_empty() => {
            let provider_name = block.labels[0].as_str();
            if provider_name.is_empty() {
                return;
            }
            let region = block
                .find_attribute("region")
                .and_then(|a| a.value.try_get_string_literal())
                .unwrap_or("");
            let alias = block
                .find_attribute("alias")
                .and_then(|a| a.value.try_get_string_literal())
                .unwrap_or("");
            let mut anns = vec![make_tag_ann(
                arena,
                span,
                "tf:provider",
                &[provider_name, region, alias],
            )];
            push_ref_anns(arena, span, &refs, &mut anns);
            let annotations = arena.push_children(&anns);
            let name_slice = arena.intern_str(provider_name);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind: TypeSyntaxKind::ObjectSingleton,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations,
                    base_types: NodeRange::EMPTY,
                    members: NodeRange::EMPTY,
                },
            );
            arena.set_parents(annotations, tid);
            out.push(tid);
        }
        "variable" if !block.labels.is_empty() => {
            let var_name = block.labels[0].as_str();
            if var_name.is_empty() {
                return;
            }
            let type_text = block
                .find_attribute("type")
                .map(|a| a.value.format_variable_type())
                .unwrap_or_else(|| "any".to_owned());
            let default_summary = block
                .find_attribute("default")
                .and_then(|a| a.value.format_value_summary())
                .unwrap_or_default();
            let mut anns = vec![make_tag_ann(
                arena,
                span,
                "tf:variable",
                &[var_name, &type_text, &default_summary],
            )];
            push_ref_anns(arena, span, &refs, &mut anns);
            let annotations = arena.push_children(&anns);
            let (mut name_slice, _) = li.find_slice(src, var_name, span.start_byte as usize);
            if name_slice.is_empty() {
                name_slice = arena.intern_str(var_name);
            }
            let mid = arena.alloc(
                span,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Field,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    initializer: None,
                    annotations,
                },
            );
            arena.set_parents(annotations, mid);
            out.push(mid);
        }
        "output" if !block.labels.is_empty() => {
            let out_name = block.labels[0].as_str();
            if out_name.is_empty() {
                return;
            }
            let val_summary = block
                .find_attribute("value")
                .and_then(|a| a.value.format_value_summary())
                .unwrap_or_default();
            let mut anns = vec![make_tag_ann(
                arena,
                span,
                "tf:output",
                &[out_name, &val_summary],
            )];
            push_ref_anns(arena, span, &refs, &mut anns);
            let annotations = arena.push_children(&anns);
            let (mut name_slice, _) = li.find_slice(src, out_name, span.start_byte as usize);
            if name_slice.is_empty() {
                name_slice = arena.intern_str(out_name);
            }
            let mid = arena.alloc(
                span,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Property,
                    name: name_slice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    initializer: None,
                    annotations,
                },
            );
            arena.set_parents(annotations, mid);
            out.push(mid);
        }
        "locals" => {
            for attr in &block.attributes {
                if attr.name.is_empty() {
                    continue;
                }
                let lspan = li.span_for_line(attr.line);
                let summary = attr.value.format_value_summary().unwrap_or_default();
                let mut anns = vec![make_tag_ann(
                    arena,
                    lspan,
                    "tf:local",
                    &[&attr.name, &summary],
                )];
                push_ref_anns(
                    arena,
                    lspan,
                    &attr.value.collect_references(&attr.name),
                    &mut anns,
                );
                let annotations = arena.push_children(&anns);
                let lname = arena.intern_str(&attr.name);
                let mid = arena.alloc(
                    lspan,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name: lname,
                        modifiers: SyntaxModifiers::PRIVATE,
                        type_ref: None,
                        initializer: None,
                        annotations,
                    },
                );
                arena.set_parents(annotations, mid);
                out.push(mid);
            }
        }
        "dependency" if !block.labels.is_empty() => {
            let dep_name = block.labels[0].as_str();
            let config_path = block
                .find_attribute("config_path")
                .and_then(|a| a.value.try_get_string_literal())
                .unwrap_or("");
            let mut anns = vec![make_tag_ann(
                arena,
                span,
                "tf:dependency",
                &[dep_name, config_path],
            )];
            push_ref_anns(arena, span, &refs, &mut anns);
            let annotations = arena.push_children(&anns);
            let name_slice = arena.intern_str(&format!("dependency.{dep_name}"));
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
            out.push(tid);
        }
        "include" => {
            let inc_name = block.labels.first().map_or("root", String::as_str);
            let path_summary = block
                .find_attribute("path")
                .and_then(|a| a.value.format_value_summary())
                .unwrap_or_default();
            let mut anns = vec![make_tag_ann(
                arena,
                span,
                "tf:include",
                &[inc_name, &path_summary],
            )];
            push_ref_anns(arena, span, &refs, &mut anns);
            let annotations = arena.push_children(&anns);
            let name_slice = arena.intern_str(&format!("include.{inc_name}"));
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
            out.push(tid);
        }
        "terraform" => {
            for nested in &block.nested_blocks {
                if nested.header == "required_providers" {
                    for attr in &nested.attributes {
                        let mut entries = Vec::new();
                        attr.value.collect_object_entries(&mut entries);
                        let source = entries
                            .iter()
                            .find(|e| e.name == "source")
                            .and_then(|e| e.value.try_get_string_literal())
                            .unwrap_or(&attr.name);
                        let version = entries
                            .iter()
                            .find(|e| e.name == "version")
                            .and_then(|e| e.value.try_get_string_literal())
                            .unwrap_or("");
                        let pspan = li.span_for_line(attr.line);
                        let ann = make_tag_ann(
                            arena,
                            pspan,
                            "tf:required_provider",
                            &[&attr.name, source, version],
                        );
                        let annotations = arena.push_children(&[ann]);
                        let pname = arena.intern_str(source);
                        let mid = arena.alloc(
                            pspan,
                            NodePayload::MemberDeclaration {
                                kind: MemberSyntaxKind::Field,
                                name: pname,
                                modifiers: SyntaxModifiers::PUBLIC,
                                type_ref: None,
                                initializer: None,
                                annotations,
                            },
                        );
                        arena.set_parents(annotations, mid);
                        out.push(mid);
                    }
                }
            }
        }
        _ => {}
    }
}

fn push_ref_anns(
    arena: &mut UastArena,
    span: ce_uast::TextSpan,
    refs: &[HclReference],
    anns: &mut Vec<NodeId>,
) {
    for r in refs {
        if r.is_meta_reference() {
            continue;
        }
        let target = r.canonical_target();
        let line_str = r.line.to_string();
        anns.push(make_tag_ann(
            arena,
            span,
            "tf:ref",
            &[&target, &r.via, &line_str],
        ));
    }
}
