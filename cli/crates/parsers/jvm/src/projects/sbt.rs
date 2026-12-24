//! Pure UAST SBT project manifest parser (`*.sbt`: `build.sbt`, `project/plugins.sbt`,
//! `version.sbt`, etc.).
//!
//! Zero `std::fs`: parses `name := "..."`, `organization := "..."`, `scalaVersion := "..."`,
//! `libraryDependencies` / `addSbtPlugin` (`"org" %% "artifact" % "ver"`), and `file("...")`
//! subproject refs into `ProjectDeclaration` (for `build.sbt`) or `PropertySheetDeclaration`
//! (for auxiliary `*.sbt` files) + `PackageDependency` + `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint,
    PropertySheetKind, SourceSlice, TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("jvm.sbt");

pub const SBT_PREFERRED_PARSERS: &[ParserId] = &[
    files::scala::ID,
    files::java::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct SbtProjectParser;

impl ProjectParser for SbtProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "jvm"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.sbt"]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        !file_name.eq_ignore_ascii_case("build.sbt")
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "application.conf" || low == "reference.conf" || low == "logback.xml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["target", "project/target", ".bsp"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        SBT_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let is_aux_sbt = !ctx.file_name().eq_ignore_ascii_case("build.sbt");
        if is_aux_sbt {
            return parse_aux_sbt(ctx);
        }
        parse_build_sbt(ctx)
    }
}

struct SubprojectAcc {
    val_name: String,
    proj_name: Option<String>,
    rel_dir: String,
    deps: Vec<(String, Option<String>, DependencyScope, u32)>,
    depends_on_vals: Vec<(String, u32)>,
    props: Vec<(String, String, u32)>,
}

fn parse_aux_sbt(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut deps = Vec::new();
    let mut props = Vec::new();

    for (idx, raw_line) in source.lines().enumerate() {
        let line_0 = idx as u32;
        let trimmed = strip_line_comment(raw_line).trim();
        if trimmed.is_empty() {
            continue;
        }
        let body = trimmed.strip_prefix("ThisBuild /").map(str::trim).unwrap_or(trimmed);
        if body.starts_with("organization")
            && let Some((_, rhs)) = body.split_once(":=")
            && let Some(val) = extract_first_quoted(rhs)
        {
            let k = arena.intern_str("organization");
            let v = arena.intern_str(val);
            props.push(arena.alloc(line_span(0, 0, line_0), NodePayload::BuildProperty { key: k, value: v }));
        } else if body.starts_with("scalaVersion")
            && let Some((_, rhs)) = body.split_once(":=")
            && let Some(val) = extract_first_quoted(rhs)
        {
            let k = arena.intern_str("scalaVersion");
            let v = arena.intern_str(val);
            props.push(arena.alloc(line_span(0, 0, line_0), NodePayload::BuildProperty { key: k, value: v }));
        }
        if let Some((full, ver, scope)) = parse_sbt_dep_line(trimmed) {
            let name_slice = arena.intern_str(&full);
            let ver_slice = ver
                .map(|v| arena.intern_str(v))
                .unwrap_or(SourceSlice::EMPTY);
            deps.push(arena.alloc(
                line_span(0, 0, line_0),
                NodePayload::PackageDependency {
                    name: name_slice,
                    version: ver_slice,
                    scope,
                    is_workspace_inherited: false,
                },
            ));
        }
    }

    let doc_span = doc_span_for(source);
    let eco = arena.intern_str("jvm");
    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);
    let sheet = arena.alloc(
        doc_span,
        NodePayload::PropertySheetDeclaration {
            ecosystem: eco,
            kind: PropertySheetKind::BuildProps,
            extends: SourceSlice::EMPTY,
            dependencies: dep_range,
            properties: prop_range,
        },
    );
    arena.set_parents(dep_range, sheet);
    arena.set_parents(prop_range, sheet);
    let children = arena.push_children(&[sheet]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn parse_build_sbt(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let base_dir = manifest_parent_dir(ctx.file_path);
    let mut arena = UastArena::with_capacity((source.len() / 40).max(32));

    let mut root_deps: Vec<(String, Option<String>, DependencyScope, u32)> = Vec::new();
    let mut root_refs: Vec<(String, Option<String>, u32)> = Vec::new();
    let mut root_props: Vec<(String, String, u32)> = Vec::new();
    let mut root_name_val: Option<String> = None;
    let mut root_org_val: Option<String> = None;
    let mut root_scala_ver: Option<String> = None;

    let mut subprojects: Vec<SubprojectAcc> = Vec::new();
    let mut active_sub: Option<usize> = None;
    let mut paren_depth: i32 = 0;

    for (idx, raw_line) in source.lines().enumerate() {
        let line_0 = idx as u32;
        let trimmed = strip_line_comment(raw_line).trim();
        if trimmed.is_empty() {
            continue;
        }

        // If we returned to top-level depth and the line does not chain onto the previous
        // subproject expression (`.settings(...)`, `.dependsOn(...)`, `.aggregate(...)`),
        // close the active subproject scope.
        if active_sub.is_some() && paren_depth <= 0 && !trimmed.starts_with('.') {
            active_sub = None;
        }

        if let Some((val_name, explicit_name, raw_sub_dir)) = parse_sbt_subproject_header(trimmed) {
            let resolved_dir = resolve_sbt_rel_path(base_dir, raw_sub_dir);
            let is_root_dir = raw_sub_dir == "." || raw_sub_dir == "./" || resolved_dir == base_dir;
            if is_root_dir {
                if let Some(en) = explicit_name
                    && root_name_val.is_none()
                {
                    root_name_val = Some(en.to_owned());
                }
                active_sub = None;
            } else if !resolved_dir.is_empty() {
                if let Some(existing_idx) = subprojects
                    .iter()
                    .position(|s| s.rel_dir.eq_ignore_ascii_case(&resolved_dir))
                {
                    active_sub = Some(existing_idx);
                } else {
                    let vname = val_name
                        .or(explicit_name)
                        .unwrap_or_else(|| resolved_dir.rsplit('/').next().unwrap_or(&resolved_dir))
                        .to_owned();
                    subprojects.push(SubprojectAcc {
                        val_name: vname,
                        proj_name: explicit_name.map(str::to_owned),
                        rel_dir: resolved_dir,
                        deps: Vec::new(),
                        depends_on_vals: Vec::new(),
                        props: Vec::new(),
                    });
                    active_sub = Some(subprojects.len() - 1);
                }
            }
        } else if let Some(in_pos) = trimmed.find("file(")
            && active_sub.is_none()
            && let Some(sub_dir) = extract_first_quoted(&trimmed[in_pos + 5..])
            && sub_dir != "."
            && sub_dir != "./"
        {
            let resolved = resolve_sbt_rel_path(base_dir, sub_dir);
            if !resolved.is_empty() {
                root_refs.push((resolved, None, line_0));
            }
        }

        // Parse `.dependsOn(a, b)` on active subproject (or root).
        if let Some(dep_pos) = trimmed.find(".dependsOn(") {
            let after = &trimmed[dep_pos + ".dependsOn(".len()..];
            let args_part = after.split(')').next().unwrap_or(after);
            for raw_arg in args_part.split(',') {
                let target = raw_arg
                    .split('%')
                    .next()
                    .unwrap_or(raw_arg)
                    .trim();
                if !target.is_empty()
                    && target
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    && let Some(si) = active_sub
                {
                    subprojects[si]
                        .depends_on_vals
                        .push((target.to_owned(), line_0));
                }
            }
        }

        let body = trimmed
            .strip_prefix("ThisBuild /")
            .map(str::trim)
            .unwrap_or(trimmed);
        if body.starts_with("name")
            && let Some((_, rhs)) = body.split_once(":=")
            && let Some(val) = extract_first_quoted(rhs)
        {
            if let Some(si) = active_sub {
                subprojects[si].proj_name = Some(val.to_owned());
            } else {
                root_name_val = Some(val.to_owned());
            }
        } else if body.starts_with("organization")
            && let Some((_, rhs)) = body.split_once(":=")
            && let Some(val) = extract_first_quoted(rhs)
        {
            if let Some(si) = active_sub {
                subprojects[si]
                    .props
                    .push(("organization".to_owned(), val.to_owned(), line_0));
            } else {
                root_org_val = Some(val.to_owned());
                root_props.push(("organization".to_owned(), val.to_owned(), line_0));
            }
        } else if body.starts_with("scalaVersion")
            && let Some((_, rhs)) = body.split_once(":=")
            && let Some(val) = extract_first_quoted(rhs)
        {
            if let Some(si) = active_sub {
                subprojects[si]
                    .props
                    .push(("scalaVersion".to_owned(), val.to_owned(), line_0));
            } else {
                root_scala_ver = Some(val.to_owned());
                root_props.push(("scalaVersion".to_owned(), val.to_owned(), line_0));
            }
        }

        if let Some((full, ver, scope)) = parse_sbt_dep_line(trimmed) {
            let entry = (full, ver.map(str::to_owned), scope, line_0);
            if let Some(si) = active_sub {
                subprojects[si].deps.push(entry);
            } else {
                root_deps.push(entry);
            }
        }

        paren_depth += paren_delta_outside_quotes(trimmed);
        if paren_depth < 0 {
            paren_depth = 0;
        }
    }

    let doc_span = doc_span_for(source);
    let eco = arena.intern_str("jvm");
    let ptype = arena.intern_str("sbt");

    // Resolve `dependsOn(val_name)` -> target `project_dir` across declared subprojects.
    let val_to_dir: Vec<(String, String)> = subprojects
        .iter()
        .map(|s| (s.val_name.clone(), s.rel_dir.clone()))
        .collect();

    let mut top_nodes: Vec<NodeId> = Vec::with_capacity(1 + subprojects.len());

    // 1. Root ProjectDeclaration
    let root_name = root_name_val
        .as_deref()
        .unwrap_or_else(|| parent_dir_name(ctx.file_path));
    let root_pkg = match root_org_val.as_deref() {
        Some(o) => format!("{o}:{root_name}"),
        None => root_name.to_owned(),
    };
    let mut root_dep_ids = Vec::with_capacity(root_deps.len());
    for (full, ver, scope, line_0) in &root_deps {
        let name_slice = arena.intern_str(full);
        let ver_slice = ver
            .as_deref()
            .map(|v| arena.intern_str(v))
            .unwrap_or(SourceSlice::EMPTY);
        root_dep_ids.push(arena.alloc(
            line_span(0, 0, *line_0),
            NodePayload::PackageDependency {
                name: name_slice,
                version: ver_slice,
                scope: *scope,
                is_workspace_inherited: false,
            },
        ));
    }
    let mut root_ref_ids = Vec::with_capacity(root_refs.len());
    for (target, alias, line_0) in &root_refs {
        let ts = arena.intern_str(target);
        let al = alias
            .as_deref()
            .map(|a| arena.intern_str(a))
            .unwrap_or(SourceSlice::EMPTY);
        root_ref_ids.push(arena.alloc(
            line_span(0, 0, *line_0),
            NodePayload::ProjectReference {
                target_path: ts,
                alias: al,
                kind: ProjectRefKind::ProjectRef,
            },
        ));
    }
    let mut root_prop_ids = Vec::with_capacity(root_props.len());
    for (k, v, line_0) in &root_props {
        let ks = arena.intern_str(k);
        let vs = arena.intern_str(v);
        root_prop_ids.push(arena.alloc(
            line_span(0, 0, *line_0),
            NodePayload::BuildProperty { key: ks, value: vs },
        ));
    }
    let root_is_service = has_scala_service_dep(&root_deps) || (subprojects.is_empty() && source_has_scala_service_hint(source));
    let root_role = if root_is_service {
        ProjectRoleHint::Service
    } else {
        ProjectRoleHint::Library
    };
    let root_name_s = arena.intern_str(root_name);
    let root_pkg_s = arena.intern_str(&root_pkg);
    let rdep_range = arena.push_children(&root_dep_ids);
    let rref_range = arena.push_children(&root_ref_ids);
    let rprop_range = arena.push_children(&root_prop_ids);
    let root_proj = arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: root_name_s,
            package_name: root_pkg_s,
            ecosystem: eco,
            project_type: ptype,
            role_hint: root_role,
            is_test: false,
            dependencies: rdep_range,
            project_refs: rref_range,
            properties: rprop_range,
            entries: NodeRange::EMPTY,
        },
    );
    arena.set_parents(rdep_range, root_proj);
    arena.set_parents(rref_range, root_proj);
    arena.set_parents(rprop_range, root_proj);
    top_nodes.push(root_proj);

    // 2. Child subproject ProjectDeclarations with resolved relative paths
    for sub in subprojects {
        let sub_name = sub
            .proj_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(sub.val_name.as_str());
        let sub_org = sub
            .props
            .iter()
            .find(|(k, _, _)| k == "organization")
            .map(|(_, v, _)| v.as_str())
            .or(root_org_val.as_deref());
        let sub_pkg = match sub_org {
            Some(o) => format!("{o}:{sub_name}"),
            None => sub_name.to_owned(),
        };
        let mut s_dep_ids = Vec::with_capacity(sub.deps.len());
        for (full, ver, scope, line_0) in &sub.deps {
            let name_slice = arena.intern_str(full);
            let ver_slice = ver
                .as_deref()
                .map(|v| arena.intern_str(v))
                .unwrap_or(SourceSlice::EMPTY);
            s_dep_ids.push(arena.alloc(
                line_span(0, 0, *line_0),
                NodePayload::PackageDependency {
                    name: name_slice,
                    version: ver_slice,
                    scope: *scope,
                    is_workspace_inherited: false,
                },
            ));
        }
        let mut s_ref_ids = Vec::with_capacity(sub.depends_on_vals.len());
        for (val_ref, line_0) in &sub.depends_on_vals {
            let target = val_to_dir
                .iter()
                .find(|(vn, _)| vn == val_ref)
                .map(|(_, d)| d.as_str())
                .unwrap_or(val_ref.as_str());
            let ts = arena.intern_str(target);
            let al = arena.intern_str(val_ref);
            s_ref_ids.push(arena.alloc(
                line_span(0, 0, *line_0),
                NodePayload::ProjectReference {
                    target_path: ts,
                    alias: al,
                    kind: ProjectRefKind::ProjectRef,
                },
            ));
        }
        let mut s_prop_ids = Vec::with_capacity(sub.props.len() + 2);
        let dir_k = arena.intern_str("project_dir");
        let dir_v = arena.intern_str(&sub.rel_dir);
        s_prop_ids.push(arena.alloc(
            doc_span,
            NodePayload::BuildProperty {
                key: dir_k,
                value: dir_v,
            },
        ));
        if let Some(ref sv) = root_scala_ver
            && !sub.props.iter().any(|(k, _, _)| k == "scalaVersion")
        {
            let ks = arena.intern_str("scalaVersion");
            let vs = arena.intern_str(sv);
            s_prop_ids.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: ks, value: vs }));
        }
        for (k, v, line_0) in &sub.props {
            let ks = arena.intern_str(k);
            let vs = arena.intern_str(v);
            s_prop_ids.push(arena.alloc(
                line_span(0, 0, *line_0),
                NodePayload::BuildProperty { key: ks, value: vs },
            ));
        }
        let sub_role = if has_scala_service_dep(&sub.deps) {
            ProjectRoleHint::Service
        } else {
            ProjectRoleHint::Library
        };
        let sub_name_s = arena.intern_str(sub_name);
        let sub_pkg_s = arena.intern_str(&sub_pkg);
        let sdep_range = arena.push_children(&s_dep_ids);
        let sref_range = arena.push_children(&s_ref_ids);
        let sprop_range = arena.push_children(&s_prop_ids);
        let sub_proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: sub_name_s,
                package_name: sub_pkg_s,
                ecosystem: eco,
                project_type: ptype,
                role_hint: sub_role,
                is_test: false,
                dependencies: sdep_range,
                project_refs: sref_range,
                properties: sprop_range,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(sdep_range, sub_proj);
        arena.set_parents(sref_range, sub_proj);
        arena.set_parents(sprop_range, sub_proj);
        top_nodes.push(sub_proj);
    }

    let children = arena.push_children(&top_nodes);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn doc_span_for(source: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

fn strip_line_comment(line: &str) -> &str {
    let mut in_quote = false;
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if in_quote && i + 1 < bytes.len() => i += 2,
            b'"' => {
                in_quote = !in_quote;
                i += 1;
            }
            b'/' if !in_quote && bytes.get(i + 1) == Some(&b'/') => return &line[..i],
            _ => i += 1,
        }
    }
    line
}

fn paren_delta_outside_quotes(line: &str) -> i32 {
    let mut in_quote = false;
    let mut delta = 0i32;
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if in_quote && i + 1 < bytes.len() => i += 2,
            b'"' => {
                in_quote = !in_quote;
                i += 1;
            }
            b'(' | b'{' if !in_quote => {
                delta += 1;
                i += 1;
            }
            b')' | b'}' if !in_quote => {
                delta -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    delta
}

/// Parses `(lazy )?val <ident> = (project in file("..."))` / `project.in(file("..."))`
/// or `(lazy val <ident> = )?Project("...", file("..."))`.
fn parse_sbt_subproject_header(trimmed: &str) -> Option<(Option<&str>, Option<&str>, &str)> {
    let (val_name, rhs) = if let Some(rest) = trimmed
        .strip_prefix("lazy val ")
        .or_else(|| trimmed.strip_prefix("val "))
        && let Some((lhs, rhs)) = rest.split_once('=')
        && !rhs.trim_start().starts_with('=')
    {
        let vn = lhs.trim();
        let valid_vn = !vn.is_empty() && vn.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        (valid_vn.then_some(vn), rhs.trim())
    } else {
        (None, trimmed)
    };

    // Case 1: `(project in file("sub"))` or `project in file("sub")` or `project.in(file("sub"))`
    let rhs_unparen = rhs.trim_start_matches('(').trim();
    if (rhs_unparen.starts_with("project in ")
        || rhs_unparen.starts_with("project\tin ")
        || rhs_unparen.starts_with("project.in("))
        && let Some(file_pos) = rhs.find("file(")
        && let Some(sub_dir) = extract_first_quoted(&rhs[file_pos + 5..])
    {
        return Some((val_name, None, sub_dir));
    }

    // Case 2: `Project("name", file("sub"))` or `Project(id = "name", base = file("sub"))`
    if let Some(after_proj) = rhs.strip_prefix("Project(")
        && let Some(file_pos) = after_proj.find("file(")
        && let Some(sub_dir) = extract_first_quoted(&after_proj[file_pos + 5..])
    {
        let explicit_name = extract_first_quoted(&after_proj[..file_pos]);
        return Some((val_name, explicit_name, sub_dir));
    }

    None
}

fn parse_sbt_dep_line(trimmed: &str) -> Option<(String, Option<&str>, DependencyScope)> {
    if !(trimmed.contains("%%") || trimmed.contains(" % ")) {
        return None;
    }
    let parts: Vec<&str> = trimmed.split('"').collect();
    if parts.len() < 5 {
        return None;
    }
    let org = parts[1].trim();
    let art = parts[3].trim();
    if org.is_empty() || art.is_empty() || !org.contains('.') {
        return None;
    }
    let ver = parts.get(5).map(|v| v.trim()).filter(|v| !v.is_empty());
    let scope = if trimmed.contains("% Test") || trimmed.contains("% \"test\"") {
        DependencyScope::Test
    } else {
        DependencyScope::Runtime
    };
    Some((format!("{org}:{art}"), ver, scope))
}

fn has_scala_service_dep(deps: &[(String, Option<String>, DependencyScope, u32)]) -> bool {
    deps.iter().any(|(full, _, _, _)| {
        let low = full.to_ascii_lowercase();
        low.contains("akka-http")
            || low.contains("pekko-http")
            || low.contains("play-server")
            || low.contains("http4s")
            || low.contains("tapir")
    })
}

fn source_has_scala_service_hint(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    lower.contains("akka-http")
        || lower.contains("pekko-http")
        || lower.contains("play-server")
        || lower.contains("http4s")
        || lower.contains("tapir")
}

fn manifest_parent_dir(rel_path: &str) -> &str {
    let norm = rel_path.trim_matches(['/', '\\']);
    match norm.rsplit_once(['/', '\\']) {
        Some((dir, _)) => dir,
        None => "",
    }
}

fn resolve_sbt_rel_path(base_dir: &str, raw_sub: &str) -> String {
    let cleaned = raw_sub.trim().replace('\\', "/");
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in cleaned.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    let inner = rest[..end].trim();
    (!inner.is_empty()).then_some(inner)
}

fn parent_dir_name(file_path: &str) -> &str {
    let trimmed = file_path.trim_matches(['/', '\\']);
    let mut parts = trimmed.rsplit(['/', '\\']);
    let _fname = parts.next();
    parts.next().filter(|s| !s.is_empty()).unwrap_or("scala-project")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auxiliary_sbt_files_emit_property_sheet_with_plugin_deps() {
        assert!(!SbtProjectParser.is_aggregator_manifest("build.sbt"));
        assert!(SbtProjectParser.is_aggregator_manifest("plugins.sbt"));
        assert!(SbtProjectParser.is_aggregator_manifest("version.sbt"));

        let src = r#"
addSbtPlugin("org.typelevel" % "sbt-typelevel" % "0.7.4")
addSbtPlugin("org.scalameta" % "sbt-scalafmt" % "2.5.2")
"#;
        let ctx = ParseContext::new("project/plugins.sbt", src);
        let (arena, doc) = SbtProjectParser.parse_manifest_to_uast(&ctx).expect("parses");
        let NodePayload::Document { children } = arena.get(doc).expect("doc").payload else {
            panic!("expected Document");
        };
        let child = arena.children_of(children)[0];
        let NodePayload::PropertySheetDeclaration { dependencies, .. } =
            arena.get(child).expect("sheet").payload
        else {
            panic!("expected PropertySheetDeclaration");
        };
        assert_eq!(arena.children_of(dependencies).len(), 2);
    }

    #[test]
    fn build_sbt_parses_subprojects_with_resolved_relative_paths_and_depends_on() {
        let src = r#"
ThisBuild / organization := "com.acme"
ThisBuild / scalaVersion := "2.13.12"
name := "acme-root"

lazy val core = (project in file("./modules/core/"))
  .settings(
    name := "acme-core",
    libraryDependencies += "org.typelevel" %% "cats-core" % "2.10.0"
  )

lazy val api = Project("acme-api", file("services/api"))
  .dependsOn(core)
  .settings(
    libraryDependencies += "org.http4s" %% "http4s-dsl" % "0.23.25"
  )
"#;
        let ctx = ParseContext::new("scala-mono/build.sbt", src);
        let (arena, doc) = SbtProjectParser.parse_manifest_to_uast(&ctx).expect("parses");
        let NodePayload::Document { children } = arena.get(doc).expect("doc").payload else {
            panic!("expected Document");
        };
        let kids = arena.children_of(children);
        assert_eq!(kids.len(), 3, "expected root + 2 subprojects");

        let mut subs = Vec::new();
        for &kid in kids {
            if let NodePayload::ProjectDeclaration {
                name,
                role_hint,
                properties,
                project_refs,
                dependencies,
                ..
            } = arena.get(kid).expect("proj").payload
            {
                let pname = arena.slice_trimmed(name, src).to_owned();
                let mut proj_dir = None;
                for &pid in arena.children_of(properties) {
                    if let Some(pn) = arena.get(pid)
                        && let NodePayload::BuildProperty { key, value } = pn.payload
                        && arena.slice_trimmed(key, src) == "project_dir"
                    {
                        proj_dir = Some(arena.slice_trimmed(value, src).to_owned());
                    }
                }
                let refs: Vec<String> = arena
                    .children_of(project_refs)
                    .iter()
                    .filter_map(|&rid| match arena.get(rid)?.payload {
                        NodePayload::ProjectReference { target_path, .. } => {
                            Some(arena.slice_trimmed(target_path, src).to_owned())
                        }
                        _ => None,
                    })
                    .collect();
                subs.push((
                    pname,
                    proj_dir,
                    role_hint,
                    arena.children_of(dependencies).len(),
                    refs,
                ));
            }
        }
        assert_eq!(subs[0].0, "acme-root");
        assert_eq!(subs[0].1, None);

        assert_eq!(subs[1].0, "acme-core");
        assert_eq!(subs[1].1.as_deref(), Some("scala-mono/modules/core"));
        assert_eq!(subs[1].2, ProjectRoleHint::Library);
        assert_eq!(subs[1].3, 1);

        assert_eq!(subs[2].0, "acme-api");
        assert_eq!(subs[2].1.as_deref(), Some("scala-mono/services/api"));
        assert_eq!(subs[2].2, ProjectRoleHint::Service);
        assert_eq!(subs[2].3, 1);
        assert_eq!(subs[2].4, vec!["scala-mono/modules/core"]);
    }
}
