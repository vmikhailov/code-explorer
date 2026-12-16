//! Pure UAST HCL2 / Terraform / OpenTofu / Terragrunt parser (`.tf`, `.hcl`, `.tofu`, `.tfvars`).
//!
//! Uses a private recursive-descent HCL2 parser (`terraform/{hcl_lexer, hcl_ast, hcl_parser}`)
//! and lowers all HCL blocks (`resource`, `data`, `module`, `provider`, `variable`, `output`,
//! `locals`, `dependency`, `include`, `terraform`) and semantic references into canonical
//! `UastArena` nodes, dropping the private `HclFile` immediately before returning.

mod hcl_ast;
mod hcl_lexer;
mod hcl_parser;

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, MemberSyntaxKind, NodeId, NodePayload, NodeRange, ProjectRefKind,
    ProjectRoleHint, SourceSlice, SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

use crate::uast_util::{LineIndex, make_kv_str, make_tag_ann};
use hcl_ast::{HclBlock, HclExpr, HclLiteralKind, HclReference};

pub const ID: ParserId = ParserId("terraform");
pub const PROJECT_ID: ParserId = ParserId("infra.terraform");

pub const TERRAFORM_PREFERRED_PARSERS: &[ParserId] = &[ID];

/// Stateless Layer 2 manifest parser for Terraform / OpenTofu / Terragrunt directories
/// (`*.tf`, `*.tofu`, `terragrunt.hcl`). Files are also parsed in Layer 3 as HCL source.
#[derive(Debug, Default, Clone, Copy)]
pub struct TerraformProjectParser;

impl ProjectParser for TerraformProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        PROJECT_ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "terraform"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.tf", "*.tofu", "terragrunt.hcl"]
    }

    fn manifest_is_also_source(&self, _file_name: &str) -> bool {
        true
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[".terraform", ".terragrunt-cache", "terraform.tfstate.d"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        TERRAFORM_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let li = LineIndex::new(ctx.source);
        let doc_span = li.full_span();
        let mut arena = UastArena::with_capacity(32);

        let mut deps = Vec::new();
        let mut proj_refs = Vec::new();
        let mut props = Vec::new();
        let mut is_test = ctx.file_path.to_ascii_lowercase().ends_with(".tftest.hcl");

        if !TerraformParser.should_skip_file(ctx.file_path) {
            let hcl = hcl_parser::parse_hcl(ctx.source);
            for block in &hcl.blocks {
                match block.header.as_str() {
                    "terraform" => {
                        if let Some(rv) = block
                            .find_attribute("required_version")
                            .and_then(|a| extract_hcl_string(&a.value))
                        {
                            let k = arena.intern_str("required_version");
                            let v = arena.intern_str(rv);
                            props.push(arena.alloc(
                                li.span_for_line(block.start_line),
                                NodePayload::BuildProperty { key: k, value: v },
                            ));
                        }
                        for nb in &block.nested_blocks {
                            if nb.header == "required_providers" {
                                for attr in &nb.attributes {
                                    let (prov_src, prov_ver) = match &attr.value {
                                        HclExpr::ObjectExpr { entries, .. } => {
                                            let s = entries
                                                .iter()
                                                .find(|e| e.name == "source")
                                                .and_then(|e| extract_hcl_string(&e.value))
                                                .unwrap_or(attr.name.as_str());
                                            let v = entries
                                                .iter()
                                                .find(|e| e.name == "version")
                                                .and_then(|e| extract_hcl_string(&e.value));
                                            (s, v)
                                        }
                                        _ => (attr.name.as_str(), extract_hcl_string(&attr.value)),
                                    };
                                    let pkg_name = format!("provider:{prov_src}");
                                    let name_s = arena.intern_str(&pkg_name);
                                    let ver_s = match prov_ver {
                                        Some(v) => arena.intern_str(v),
                                        None => SourceSlice::EMPTY,
                                    };
                                    deps.push(arena.alloc(
                                        li.span_for_line(attr.line),
                                        NodePayload::PackageDependency {
                                            name: name_s,
                                            version: ver_s,
                                            scope: DependencyScope::Runtime,
                                            is_workspace_inherited: false,
                                        },
                                    ));
                                }
                            }
                        }
                    }
                    "module" => {
                        if let Some(src_val) = block
                            .find_attribute("source")
                            .and_then(|a| extract_hcl_string(&a.value))
                        {
                            let span = li.span_for_line(block.start_line);
                            if src_val.starts_with("./") || src_val.starts_with("../") {
                                let target_s = arena.intern_str(src_val);
                                proj_refs.push(arena.alloc(
                                    span,
                                    NodePayload::ProjectReference {
                                        target_path: target_s,
                                        alias: SourceSlice::EMPTY,
                                        kind: ProjectRefKind::ProjectRef,
                                    },
                                ));
                            } else {
                                let name_s = arena.intern_str(src_val);
                                let ver_s = block
                                    .find_attribute("version")
                                    .and_then(|a| extract_hcl_string(&a.value))
                                    .map(|v| arena.intern_str(v))
                                    .unwrap_or(SourceSlice::EMPTY);
                                deps.push(arena.alloc(
                                    span,
                                    NodePayload::PackageDependency {
                                        name: name_s,
                                        version: ver_s,
                                        scope: DependencyScope::Runtime,
                                        is_workspace_inherited: false,
                                    },
                                ));
                            }
                        }
                    }
                    "dependency" => {
                        if let Some(cp) = block
                            .find_attribute("config_path")
                            .and_then(|a| extract_hcl_string(&a.value))
                        {
                            let target_s = arena.intern_str(cp);
                            proj_refs.push(arena.alloc(
                                li.span_for_line(block.start_line),
                                NodePayload::ProjectReference {
                                    target_path: target_s,
                                    alias: SourceSlice::EMPTY,
                                    kind: ProjectRefKind::ProjectRef,
                                },
                            ));
                        }
                    }
                    "test" | "mock_provider" | "run" => {
                        is_test = true;
                    }
                    _ => {}
                }
            }
        }

        let proj_name = tf_parent_dir_name(ctx.file_path);
        let name_s = arena.intern_str(&proj_name);
        let eco_s = arena.intern_str("terraform");
        let ptype_s = arena.intern_str(if ctx.file_name().eq_ignore_ascii_case("terragrunt.hcl") {
            "terragrunt"
        } else if ctx.file_path.ends_with(".tofu") {
            "opentofu"
        } else {
            "terraform"
        });
        let dep_range = arena.push_children(&deps);
        let ref_range = arena.push_children(&proj_refs);
        let prop_range = arena.push_children(&props);

        let role_hint = if is_test {
            ProjectRoleHint::TestSuite
        } else {
            ProjectRoleHint::Infrastructure
        };
        let proj = arena.alloc(
            TextSpan {
                start_byte: doc_span.start_byte,
                end_byte: doc_span.end_byte,
                start_line: doc_span.start_line,
                start_col: doc_span.start_col,
                end_line: doc_span.end_line,
                end_col: doc_span.end_col,
            },
            NodePayload::ProjectDeclaration {
                name: name_s,
                package_name: name_s,
                ecosystem: eco_s,
                project_type: ptype_s,
                role_hint,
                is_test,
                dependencies: dep_range,
                project_refs: ref_range,
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        );
        let children = arena.push_children(&[proj]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn extract_hcl_string(expr: &HclExpr) -> Option<&str> {
    match expr {
        HclExpr::Literal {
            kind: HclLiteralKind::String,
            value,
            ..
        } if !value.is_empty() => Some(value.as_str()),
        _ => None,
    }
}

fn tf_parent_dir_name(file_path: &str) -> String {
    let trimmed = file_path.trim_matches(['/', '\\']);
    let mut parts = trimmed.rsplit(['/', '\\']);
    let _fname = parts.next();
    parts
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("terraform-root")
        .to_owned()
}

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

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    #[inline]
    fn is_callable_language(&self) -> bool {
        false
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
            let is_tfvars = ctx.file_path.to_ascii_lowercase().ends_with(".tfvars");
            for attr in &hcl.attributes {
                if !attr.name.is_empty() {
                    if !is_tfvars && attr.name == "inputs" {
                        let mut entries = Vec::new();
                        attr.value.collect_object_entries(&mut entries);
                        if !entries.is_empty() {
                            let mut covered_targets: Vec<String> = Vec::new();
                            for entry in entries {
                                let espan = li.span_for_line(entry.line);
                                let ename = format!("inputs.{}", entry.name);
                                let mut anns = vec![make_tag_ann(
                                    &mut arena,
                                    espan,
                                    "tf:attr",
                                    &[&ename],
                                )];
                                if let Some(summary) = entry.value.format_value_summary() {
                                    anns.push(make_tag_ann(&mut arena, espan, "tf:val", &[&summary]));
                                }
                                let entry_refs = entry.value.collect_references(&entry.name);
                                push_ref_anns(&mut arena, espan, &entry_refs, &mut anns);
                                covered_targets
                                    .extend(entry_refs.iter().map(HclReference::canonical_target));
                                let annotations = arena.push_children(&anns);
                                let name_slice = arena.intern_str(&ename);
                                let mid = arena.alloc(
                                    espan,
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
                            let extra_refs: Vec<HclReference> = attr
                                .value
                                .collect_references(&attr.name)
                                .into_iter()
                                .filter(|r| !covered_targets.contains(&r.canonical_target()))
                                .collect();
                            if !extra_refs.is_empty() {
                                let span = li.span_for_line(attr.line);
                                let mut anns = vec![make_tag_ann(
                                    &mut arena,
                                    span,
                                    "tf:attr",
                                    &[&attr.name],
                                )];
                                push_ref_anns(&mut arena, span, &extra_refs, &mut anns);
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
                            continue;
                        }
                    }
                    let span = li.span_for_line(attr.line);
                    let member_name = if is_tfvars {
                        format!("tfvars.{}", attr.name)
                    } else {
                        attr.name.clone()
                    };
                    let mut anns = vec![make_tag_ann(
                        &mut arena,
                        span,
                        "tf:attr",
                        &[&member_name],
                    )];
                    if let Some(summary) = attr.value.format_value_summary() {
                        anns.push(make_tag_ann(&mut arena, span, "tf:val", &[&summary]));
                    }
                    push_ref_anns(&mut arena, span, &attr.value.collect_references(&attr.name), &mut anns);
                    let annotations = arena.push_children(&anns);
                    let name_slice = arena.intern_str(&member_name);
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
            let name_slice = arena.intern_str(&format!("var.{var_name}"));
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
            let name_slice = arena.intern_str(&format!("output.{out_name}"));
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
                let lname = arena.intern_str(&format!("local.{}", attr.name));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn tf_role_and_test(path: &str, src: &str) -> (ProjectRoleHint, bool) {
        let (arena, _) = TerraformProjectParser
            .parse_manifest_to_uast(&ParseContext::new(path, src))
            .expect("terraform manifest");
        arena
            .nodes
            .iter()
            .find_map(|n| match &n.payload {
                NodePayload::ProjectDeclaration {
                    role_hint, is_test, ..
                } => Some((*role_hint, *is_test)),
                _ => None,
            })
            .expect("ProjectDeclaration")
    }

    #[test]
    fn terraform_is_test_uses_hcl_blocks_not_path_segments() {
        let infra_src = "resource \"aws_s3_bucket\" \"b\" { bucket = \"x\" }\n";
        assert_eq!(
            tf_role_and_test("tests/infra/main.tf", infra_src),
            (ProjectRoleHint::Infrastructure, false)
        );
        let test_src = "mock_provider \"aws\" {}\nrun \"smoke\" { command = plan }\n";
        assert_eq!(
            tf_role_and_test("infra/smoke.tftest.hcl", test_src),
            (ProjectRoleHint::TestSuite, true)
        );
    }
}
