//! Pure UAST HCL2 / Terraform / OpenTofu / Terragrunt parser (`.tf`, `.hcl`, `.tofu`, `.tfvars`).
//!
//! Uses a private recursive-descent HCL2 parser (`terraform/{hcl_lexer, hcl_ast, hcl_parser}`)
//! and lowers all HCL blocks (`resource`, `data`, `module`, `provider`, `variable`, `output`,
//! `locals`, `dependency`, `include`, `terraform`) and semantic references into canonical
//! `UastArena` nodes, dropping the private `HclFile` immediately before returning.

mod hcl_ast;
mod hcl_lexer;
mod hcl_parser;

use rustc_hash::FxHashMap;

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
/// (`*.tf`, `*.tofu`, `terragrunt.hcl`, `root.hcl`). Files are also parsed in Layer 3 as HCL source.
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
        &["*.tf", "*.tofu", "terragrunt.hcl", "root.hcl"]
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

        let fname = ctx.file_name();
        let is_root_hcl = fname.eq_ignore_ascii_case("root.hcl");
        let is_terragrunt_hcl = fname.eq_ignore_ascii_case("terragrunt.hcl");

        if is_root_hcl {
            push_build_prop(&mut arena, &mut props, doc_span, "hierarchy_role", "root");
        } else if is_terragrunt_hcl {
            push_build_prop(
                &mut arena,
                &mut props,
                doc_span,
                "hierarchy_role",
                "aggregatable",
            );
        }

        if !TerraformParser.should_skip_file(ctx.file_path) {
            let hcl = hcl_parser::parse_hcl(ctx.source);
            let locals = collect_manifest_locals(&hcl);
            let mut parent_refs_seen: Vec<String> = Vec::new();
            let mut has_root_tf_config = false;

            for block in &hcl.blocks {
                match block.header.as_str() {
                    "terraform" => {
                        has_root_tf_config = true;
                        let bspan = li.span_for_line(block.start_line);
                        if let Some(rv) = block
                            .find_attribute("required_version")
                            .and_then(|a| extract_hcl_string(&a.value))
                        {
                            push_build_prop(&mut arena, &mut props, bspan, "required_version", rv);
                        }
                        if let Some(src_attr) = block.find_attribute("source") {
                            let sspan = li.span_for_line(src_attr.line);
                            let mut parent_files = Vec::new();
                            collect_find_in_parent_folders(&src_attr.value, &mut parent_files);
                            for pf in parent_files {
                                if !parent_refs_seen.contains(&pf) {
                                    parent_refs_seen.push(pf.clone());
                                    push_build_prop(
                                        &mut arena,
                                        &mut props,
                                        sspan,
                                        "parent_manifest_ref",
                                        &pf,
                                    );
                                }
                            }
                            if let Some(src_val) = resolve_hcl_path_expr(&src_attr.value, &locals) {
                                push_module_source_dep(
                                    &src_val,
                                    None,
                                    sspan,
                                    &mut arena,
                                    &mut deps,
                                    &mut proj_refs,
                                );
                            }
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
                        if let Some(src_attr) = block.find_attribute("source")
                            && let Some(src_val) = resolve_hcl_path_expr(&src_attr.value, &locals)
                        {
                            let span = li.span_for_line(block.start_line);
                            let explicit_ver = block
                                .find_attribute("version")
                                .and_then(|a| extract_hcl_string(&a.value));
                            push_module_source_dep(
                                &src_val,
                                explicit_ver,
                                span,
                                &mut arena,
                                &mut deps,
                                &mut proj_refs,
                            );
                        }
                    }
                    "dependency" => {
                        if let Some(cp_attr) = block.find_attribute("config_path")
                            && let Some(cp) = resolve_hcl_path_expr(&cp_attr.value, &locals)
                        {
                            push_local_project_ref(
                                &cp,
                                li.span_for_line(cp_attr.line),
                                &mut arena,
                                &mut proj_refs,
                            );
                        }
                    }
                    "dependencies" => {
                        if let Some(paths_attr) = block.find_attribute("paths")
                            && let HclExpr::Tuple { elements, .. } = &paths_attr.value
                        {
                            for elem in elements {
                                if let Some(cp) = resolve_hcl_path_expr(elem, &locals) {
                                    push_local_project_ref(
                                        &cp,
                                        li.span_for_line(elem.line()),
                                        &mut arena,
                                        &mut proj_refs,
                                    );
                                }
                            }
                        }
                    }
                    "include" => {
                        if let Some(path_attr) = block.find_attribute("path") {
                            let ispan = li.span_for_line(path_attr.line);
                            let mut parent_files = Vec::new();
                            collect_find_in_parent_folders(&path_attr.value, &mut parent_files);
                            for pf in parent_files {
                                if !parent_refs_seen.contains(&pf) {
                                    parent_refs_seen.push(pf.clone());
                                    push_build_prop(
                                        &mut arena,
                                        &mut props,
                                        ispan,
                                        "parent_manifest_ref",
                                        &pf,
                                    );
                                }
                            }
                            if let Some(inc_path) = resolve_hcl_path_expr(&path_attr.value, &locals)
                            {
                                push_local_project_ref(
                                    &inc_path,
                                    ispan,
                                    &mut arena,
                                    &mut proj_refs,
                                );
                            }
                        }
                    }
                    "provider" | "backend" => {
                        has_root_tf_config = true;
                    }
                    "test" | "mock_provider" | "run" => {
                        is_test = true;
                    }
                    _ => {}
                }
            }

            if has_root_tf_config {
                push_build_prop(&mut arena, &mut props, doc_span, "has_root_tf_config", "true");
            }

            // Extract `read_terragrunt_config(...)` cross-config path references from all blocks/attrs.
            let mut rtc_paths = Vec::new();
            collect_read_terragrunt_config_paths(&hcl, &locals, &mut rtc_paths);
            for (rtc_path, line) in rtc_paths {
                push_local_project_ref(
                    &rtc_path,
                    li.span_for_line(line),
                    &mut arena,
                    &mut proj_refs,
                );
            }
        }

        let proj_name = tf_parent_dir_name(ctx.file_path);
        let name_s = arena.intern_str(&proj_name);
        let eco_s = arena.intern_str("terraform");
        let ptype_s = arena.intern_str(if is_terragrunt_hcl || is_root_hcl {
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

fn push_build_prop(
    arena: &mut UastArena,
    props: &mut Vec<NodeId>,
    span: TextSpan,
    key: &str,
    value: &str,
) {
    let k = arena.intern_str(key);
    let v = arena.intern_str(value);
    props.push(arena.alloc(span, NodePayload::BuildProperty { key: k, value: v }));
}

fn collect_manifest_locals(hcl: &hcl_ast::HclFile) -> FxHashMap<String, String> {
    let mut locals = FxHashMap::default();
    for block in &hcl.blocks {
        if block.header == "locals" {
            for attr in &block.attributes {
                if !attr.name.is_empty()
                    && let Some(val) = attr.value.try_get_string_literal()
                {
                    locals.insert(attr.name.clone(), val.to_owned());
                }
            }
        }
    }
    // Second pass for simple interpolated locals referencing earlier literal locals.
    let snapshot = locals.clone();
    for block in &hcl.blocks {
        if block.header == "locals" {
            for attr in &block.attributes {
                if !attr.name.is_empty()
                    && !locals.contains_key(&attr.name)
                    && let Some(val) = resolve_hcl_path_expr(&attr.value, &snapshot)
                {
                    locals.insert(attr.name.clone(), val);
                }
            }
        }
    }
    locals
}

fn collect_find_in_parent_folders(expr: &HclExpr, out: &mut Vec<String>) {
    match expr {
        HclExpr::Call {
            function_name,
            arguments,
            ..
        } => {
            if function_name == "find_in_parent_folders" {
                let target = arguments
                    .first()
                    .and_then(|a| a.try_get_string_literal())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("terragrunt.hcl");
                out.push(target.to_owned());
            }
            for arg in arguments {
                collect_find_in_parent_folders(arg, out);
            }
        }
        HclExpr::Template { interpolations, .. } => {
            for interp in interpolations {
                collect_find_in_parent_folders(interp, out);
            }
        }
        HclExpr::Tuple { elements, .. } => {
            for el in elements {
                collect_find_in_parent_folders(el, out);
            }
        }
        HclExpr::ObjectExpr { entries, .. } => {
            for entry in entries {
                collect_find_in_parent_folders(&entry.value, out);
            }
        }
        HclExpr::Complex {
            sub_expressions, ..
        } => {
            for sub in sub_expressions {
                collect_find_in_parent_folders(sub, out);
            }
        }
        _ => {}
    }
}

fn resolve_hcl_path_expr(expr: &HclExpr, locals: &FxHashMap<String, String>) -> Option<String> {
    match expr {
        HclExpr::Literal {
            kind: HclLiteralKind::String | HclLiteralKind::Heredoc,
            value,
            ..
        } if !value.is_empty() => Some(expand_terragrunt_template(value, locals)),
        HclExpr::Traversal { parts, .. } if parts.len() == 2 && parts[0] == "local" => {
            locals.get(&parts[1]).cloned()
        }
        HclExpr::Template { raw_value, .. } if !raw_value.is_empty() => {
            let expanded = expand_terragrunt_template(raw_value, locals);
            let before_query = expanded.split('?').next().unwrap_or(&expanded);
            if before_query.contains("${") || before_query.contains("%{") {
                None
            } else {
                Some(expanded)
            }
        }
        _ => None,
    }
}

fn expand_terragrunt_template(raw: &str, locals: &FxHashMap<String, String>) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = find_matching_brace(after) else {
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = after[..end].trim();
        if let Some(local_key) = inner.strip_prefix("local.")
            && let Some(val) = locals.get(local_key.trim())
        {
            out.push_str(val);
        } else if inner == "get_terragrunt_dir()" || inner == "get_original_terragrunt_dir()" {
            out.push('.');
        } else if inner == "get_repo_root()" {
            out.push_str("$(RepoRoot)");
        } else if inner.starts_with("get_parent_terragrunt_dir(")
            || (inner.starts_with("dirname(") && inner.contains("find_in_parent_folders("))
        {
            out.push_str("$(ParentRoot)");
        } else {
            out.push_str(&rest[start..start + 2 + end + 1]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

fn find_matching_brace(s: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_quote = false;
    let mut prev_escape = false;
    for (i, ch) in s.char_indices() {
        if in_quote {
            if prev_escape {
                prev_escape = false;
            } else if ch == '\\' {
                prev_escape = true;
            } else if ch == '"' {
                in_quote = false;
            }
            continue;
        }
        match ch {
            '"' => in_quote = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_local_or_macro_path(path: &str) -> bool {
    path.starts_with("./")
        || path.starts_with("../")
        || path.starts_with("$(ParentRoot)")
        || path.starts_with("$(RepoRoot)")
}

fn normalize_local_tf_path(raw: &str) -> String {
    let without_query = raw.split('?').next().unwrap_or(raw).trim();
    let slash = without_query.replace('\\', "/");
    // Normalize Terraform double-slash module subdirectory delimiter (`../mod//sub` -> `../mod/sub`).
    let mut out = slash.replace("//", "/");
    while out.contains("//") {
        out = out.replace("//", "/");
    }
    out
}

fn push_local_project_ref(
    raw_path: &str,
    span: TextSpan,
    arena: &mut UastArena,
    proj_refs: &mut Vec<NodeId>,
) {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || !is_local_or_macro_path(trimmed) {
        return;
    }
    let clean = normalize_local_tf_path(trimmed);
    if clean.is_empty() {
        return;
    }
    let target_s = arena.intern_str(&clean);
    proj_refs.push(arena.alloc(
        span,
        NodePayload::ProjectReference {
            target_path: target_s,
            alias: SourceSlice::EMPTY,
            kind: ProjectRefKind::ProjectRef,
        },
    ));
}

struct ParsedGitSource {
    target_path: String,
    repo_name: String,
}

fn parse_git_module_source(base: &str) -> Option<ParsedGitSource> {
    let trimmed = base.trim();
    let after_git = trimmed.strip_prefix("git::").unwrap_or(trimmed);
    let is_git_like = trimmed.starts_with("git::")
        || after_git.starts_with("https://")
        || after_git.starts_with("http://")
        || after_git.starts_with("ssh://")
        || after_git.starts_with("git@")
        || after_git.starts_with("github.com/")
        || after_git.starts_with("gitlab.com/")
        || after_git.starts_with("bitbucket.org/");
    if !is_git_like {
        return None;
    }

    // Split repo URL from Terraform `//subdir` module path (ignoring scheme `://`).
    let scheme_end = after_git.find("://").map(|i| i + 3).unwrap_or(0);
    let (repo_url, subdir_opt) = match after_git[scheme_end..].find("//") {
        Some(rel_pos) => {
            let split_at = scheme_end + rel_pos;
            let sub = after_git[split_at + 2..].trim_matches('/');
            (&after_git[..split_at], (!sub.is_empty()).then_some(sub))
        }
        None => (after_git, None),
    };

    let normalized = repo_url.trim_end_matches('/').replace(':', "/");
    let raw_repo = normalized.rsplit('/').next()?.trim();
    let repo_name = raw_repo.strip_suffix(".git").unwrap_or(raw_repo).trim();
    if repo_name.is_empty() || repo_name.contains("${") {
        return None;
    }

    let target_path = match subdir_opt {
        Some(sub) => format!("/{repo_name}/{sub}"),
        None => format!("/{repo_name}"),
    };
    Some(ParsedGitSource {
        target_path,
        repo_name: repo_name.to_owned(),
    })
}

fn extract_query_version(query: &str) -> Option<&str> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=')
            && (k.eq_ignore_ascii_case("ref") || k.eq_ignore_ascii_case("version"))
            && !v.trim().is_empty()
            && !v.contains("${")
        {
            return Some(v.trim());
        }
    }
    None
}

fn push_module_source_dep(
    raw_source: &str,
    explicit_version: Option<&str>,
    span: TextSpan,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    proj_refs: &mut Vec<NodeId>,
) {
    let trimmed = raw_source.trim();
    if trimmed.is_empty() {
        return;
    }
    let (base, query_opt) = match trimmed.split_once('?') {
        Some((b, q)) => (b.trim(), Some(q)),
        None => (trimmed, None),
    };
    if base.is_empty() || base.contains("${") {
        return;
    }

    if is_local_or_macro_path(base) {
        push_local_project_ref(base, span, arena, proj_refs);
        return;
    }

    if let Some(git) = parse_git_module_source(base) {
        let target_s = arena.intern_str(&git.target_path);
        let alias_s = arena.intern_str(&git.repo_name);
        proj_refs.push(arena.alloc(
            span,
            NodePayload::ProjectReference {
                target_path: target_s,
                alias: alias_s,
                kind: ProjectRefKind::ProjectRef,
            },
        ));
        return;
    }

    // Terraform Registry (`tfr:///namespace/name/provider` or `namespace/name/provider`).
    let clean_name = base
        .strip_prefix("tfr:///")
        .or_else(|| base.strip_prefix("tfr://registry.terraform.io/"))
        .or_else(|| base.strip_prefix("tfr://"))
        .unwrap_or(base)
        .trim_matches('/');
    if clean_name.is_empty() {
        return;
    }
    let ver = explicit_version.or_else(|| query_opt.and_then(extract_query_version));
    let name_s = arena.intern_str(clean_name);
    let ver_s = match ver {
        Some(v) => arena.intern_str(v),
        None => SourceSlice::EMPTY,
    };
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

fn collect_read_terragrunt_config_paths(
    hcl: &hcl_ast::HclFile,
    locals: &FxHashMap<String, String>,
    out: &mut Vec<(String, u32)>,
) {
    fn visit_expr(
        expr: &HclExpr,
        locals: &FxHashMap<String, String>,
        out: &mut Vec<(String, u32)>,
    ) {
        match expr {
            HclExpr::Call {
                function_name,
                arguments,
                line,
            } => {
                if function_name == "read_terragrunt_config"
                    && let Some(first) = arguments.first()
                    && let Some(path) = resolve_hcl_path_expr(first, locals)
                    && is_local_or_macro_path(&path)
                {
                    out.push((path, *line));
                }
                for arg in arguments {
                    visit_expr(arg, locals, out);
                }
            }
            HclExpr::Tuple { elements, .. } => {
                for el in elements {
                    visit_expr(el, locals, out);
                }
            }
            HclExpr::ObjectExpr { entries, .. } => {
                for entry in entries {
                    visit_expr(&entry.value, locals, out);
                }
            }
            HclExpr::Template { interpolations, .. } => {
                for interp in interpolations {
                    visit_expr(interp, locals, out);
                }
            }
            HclExpr::Complex {
                sub_expressions, ..
            } => {
                for sub in sub_expressions {
                    visit_expr(sub, locals, out);
                }
            }
            _ => {}
        }
    }

    fn visit_block(
        block: &HclBlock,
        locals: &FxHashMap<String, String>,
        out: &mut Vec<(String, u32)>,
    ) {
        for attr in &block.attributes {
            visit_expr(&attr.value, locals, out);
        }
        for nb in &block.nested_blocks {
            visit_block(nb, locals, out);
        }
    }

    for block in &hcl.blocks {
        visit_block(block, locals, out);
    }
    for attr in &hcl.attributes {
        visit_expr(&attr.value, locals, out);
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
    let Some(parent) = parts.next().filter(|s| !s.is_empty()) else {
        return "terraform-root".to_owned();
    };
    if parent.eq_ignore_ascii_case("terragrunt")
        && let Some(grandparent) = parts.next().filter(|s| !s.is_empty())
    {
        return format!("{grandparent}/{parent}");
    }
    parent.to_owned()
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
            if let Some(src_attr) = block.find_attribute("source") {
                let sspan = li.span_for_line(src_attr.line);
                let mut anns = vec![make_tag_ann(arena, sspan, "tf:attr", &["terraform.source"])];
                if let Some(summary) = src_attr.value.format_value_summary() {
                    anns.push(make_tag_ann(arena, sspan, "tf:val", &[&summary]));
                }
                push_ref_anns(
                    arena,
                    sspan,
                    &src_attr.value.collect_references("source"),
                    &mut anns,
                );
                let annotations = arena.push_children(&anns);
                let name_slice = arena.intern_str("terraform.source");
                let mid = arena.alloc(
                    sspan,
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

    #[test]
    fn terragrunt_manifest_recognizes_root_hcl_and_extracts_all_block_dependencies() {
        assert!(TerraformProjectParser.manifest_patterns().contains(&"root.hcl"));
        assert!(
            TerraformProjectParser
                .manifest_patterns()
                .contains(&"terragrunt.hcl")
        );

        let root_src = "locals {\n  region = \"eu-west-1\"\n}\n";
        let (root_arena, _) = TerraformProjectParser
            .parse_manifest_to_uast(&ParseContext::new(
                "worka-booking-api/terragrunt/root.hcl",
                root_src,
            ))
            .expect("parse root.hcl");
        let mut root_name = String::new();
        let mut root_ptype = String::new();
        let mut root_props = Vec::new();
        for n in &root_arena.nodes {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, project_type, ..
                } => {
                    root_name = root_arena.slice_trimmed(*name, root_src).to_owned();
                    root_ptype = root_arena.slice_trimmed(*project_type, root_src).to_owned();
                }
                NodePayload::BuildProperty { key, value } => {
                    root_props.push((
                        root_arena.slice_trimmed(*key, root_src).to_owned(),
                        root_arena.slice_trimmed(*value, root_src).to_owned(),
                    ));
                }
                _ => {}
            }
        }
        assert_eq!(root_name, "worka-booking-api/terragrunt");
        assert_eq!(root_ptype, "terragrunt");
        assert!(root_props.contains(&("hierarchy_role".to_owned(), "root".to_owned())));

        let leaf_src = r#"
include "root" {
  path = find_in_parent_folders("root.hcl")
}

include "shared" {
  path = "../../../../shared/common.hcl"
}

locals {
  mod_src    = "git::https://github.com/iwg/worka-terraform-modules.git//modules/alb?ref=v1.2.0"
  env_common = read_terragrunt_config("../../../_envcommon/alb.hcl")
}

terraform {
  source = local.mod_src
}

dependency "vpc" {
  config_path = "../vpc"
}

dependencies {
  paths = ["../iam", "../../../../shared-infra/kms"]
}
"#;
        let (leaf_arena, _) = TerraformProjectParser
            .parse_manifest_to_uast(&ParseContext::new(
                "worka-booking-api/terragrunt/eu-west-1/dev/alb/terragrunt.hcl",
                leaf_src,
            ))
            .expect("parse leaf terragrunt.hcl");
        let mut refs = Vec::new();
        let mut props = Vec::new();
        for n in &leaf_arena.nodes {
            match &n.payload {
                NodePayload::ProjectReference { target_path, .. } => {
                    refs.push(leaf_arena.slice_trimmed(*target_path, leaf_src).to_owned());
                }
                NodePayload::BuildProperty { key, value } => {
                    props.push((
                        leaf_arena.slice_trimmed(*key, leaf_src).to_owned(),
                        leaf_arena.slice_trimmed(*value, leaf_src).to_owned(),
                    ));
                }
                _ => {}
            }
        }
        assert!(props.contains(&("hierarchy_role".to_owned(), "aggregatable".to_owned())));
        assert!(props.contains(&("parent_manifest_ref".to_owned(), "root.hcl".to_owned())));
        assert!(
            refs.iter()
                .any(|r| r == "/worka-terraform-modules/modules/alb"),
            "missing git module ref: {refs:?}"
        );
        assert!(refs.iter().any(|r| r == "../vpc"), "missing dependency ref: {refs:?}");
        assert!(refs.iter().any(|r| r == "../iam"), "missing dependencies.paths ref: {refs:?}");
        assert!(
            refs.iter().any(|r| r == "../../../../shared-infra/kms"),
            "missing cross-tree dependencies.paths ref: {refs:?}"
        );
        assert!(
            refs.iter().any(|r| r == "../../../../shared/common.hcl"),
            "missing direct include.path ref: {refs:?}"
        );
        assert!(
            refs.iter().any(|r| r == "../../../_envcommon/alb.hcl"),
            "missing read_terragrunt_config ref: {refs:?}"
        );
    }
}
