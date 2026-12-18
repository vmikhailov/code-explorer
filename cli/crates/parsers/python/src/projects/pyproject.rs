//! Pure UAST Python project manifest parser (`pyproject.toml`, `requirements*.txt`, `setup.py`,
//! `setup.cfg`, `Pipfile`) — zero `std::fs`.

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("python.pyproject");

pub const PYTHON_PREFERRED_PARSERS: &[ParserId] = &[
    files::python::ID,
    files::jinja::ID,
    ce_parser_common::toml::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::json::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::markdown::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct PyprojectParser;

impl ProjectParser for PyprojectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "python"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &[
            "pyproject.toml",
            "requirements*.txt",
            "setup.py",
            "setup.cfg",
            "Pipfile",
        ]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "pyproject.toml"
            || low == "setup.cfg"
            || low == "pytest.ini"
            || low == "tox.ini"
            || low == "mypy.ini"
            || low == "alembic.ini"
            || low == "pipfile"
            || (low.starts_with("requirements") && low.ends_with(".txt"))
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &[
            "__pycache__",
            ".venv",
            "venv",
            ".mypy_cache",
            ".pytest_cache",
            ".ruff_cache",
            ".tox",
            "dist",
            "build",
            "*.egg-info",
        ]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        PYTHON_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let fname = ctx.file_name().to_ascii_lowercase();
        if fname == "pyproject.toml" {
            parse_pyproject_toml(ctx)
        } else if fname == "pipfile" {
            parse_pipfile(ctx)
        } else if fname == "setup.cfg" {
            parse_setup_cfg(ctx)
        } else if fname == "setup.py" {
            parse_setup_py(ctx)
        } else {
            parse_requirements_txt(ctx)
        }
    }
}

fn parse_pyproject_toml(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let doc_span = doc_span_for(source);

    let val: toml::Value = source
        .parse::<toml::Value>()
        .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()));

    let pkg_name = val
        .get("project")
        .and_then(|p| p.get("name"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("tool")
                .and_then(|t| t.get("poetry"))
                .and_then(|p| p.get("name"))
                .and_then(|v| v.as_str())
        })
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let pkg_ver = val
        .get("project")
        .and_then(|p| p.get("version"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            val.get("tool")
                .and_then(|t| t.get("poetry"))
                .and_then(|p| p.get("version"))
                .and_then(|v| v.as_str())
        })
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut deps = Vec::new();
    let mut props = Vec::new();

    if let Some(ver) = pkg_ver {
        push_prop(&mut arena, doc_span, &mut props, "version", ver);
    }
    if let Some(req_py) = val
        .get("project")
        .and_then(|p| p.get("requires-python"))
        .and_then(|v| v.as_str())
    {
        push_prop(&mut arena, doc_span, &mut props, "requires-python", req_py.trim());
    }
    if let Some(backend) = val
        .get("build-system")
        .and_then(|b| b.get("build-backend"))
        .and_then(|v| v.as_str())
    {
        push_prop(&mut arena, doc_span, &mut props, "build-backend", backend.trim());
    }
    let mut has_cli_scripts = false;
    if let Some(scripts) = val
        .get("project")
        .and_then(|p| p.get("scripts"))
        .and_then(|s| s.as_table())
    {
        for (sname, target) in scripts {
            if let Some(t) = target.as_str() {
                has_cli_scripts = true;
                push_prop(&mut arena, doc_span, &mut props, &format!("script:{sname}"), t.trim());
            }
        }
    }
    if val
        .get("tool")
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.get("scripts"))
        .and_then(|s| s.as_table())
        .is_some_and(|t| !t.is_empty())
    {
        has_cli_scripts = true;
    }

    // PEP 621 `[project.dependencies]`
    if let Some(arr) = val
        .get("project")
        .and_then(|p| p.get("dependencies"))
        .and_then(|d| d.as_array())
    {
        push_pep508_array(&mut arena, doc_span, arr, DependencyScope::Runtime, &mut deps);
    }
    // PEP 621 `[project.optional-dependencies]`
    if let Some(opt) = val
        .get("project")
        .and_then(|p| p.get("optional-dependencies"))
        .and_then(|t| t.as_table())
    {
        for (group, group_val) in opt {
            let scope = classify_python_dep_group(group, DependencyScope::Optional);
            if let Some(arr) = group_val.as_array() {
                push_pep508_array(&mut arena, doc_span, arr, scope, &mut deps);
            }
        }
    }
    // PEP 735 `[dependency-groups]`
    if let Some(groups) = val.get("dependency-groups").and_then(|t| t.as_table()) {
        for (group, group_val) in groups {
            let scope = classify_python_dep_group(group, DependencyScope::Dev);
            if let Some(arr) = group_val.as_array() {
                push_pep508_array(&mut arena, doc_span, arr, scope, &mut deps);
            }
        }
    }
    // Poetry `[tool.poetry.dependencies]` and `[tool.poetry.group.dev.dependencies]`
    if let Some(poetry) = val.get("tool").and_then(|t| t.get("poetry")) {
        if let Some(pdeps) = poetry.get("dependencies").and_then(|t| t.as_table()) {
            push_toml_dep_table(&mut arena, doc_span, pdeps, DependencyScope::Runtime, &mut deps);
        }
        if let Some(dev_deps) = poetry.get("dev-dependencies").and_then(|t| t.as_table()) {
            push_toml_dep_table(&mut arena, doc_span, dev_deps, DependencyScope::Dev, &mut deps);
        }
        if let Some(groups) = poetry.get("group").and_then(|t| t.as_table()) {
            for (gname, gval) in groups {
                if let Some(gdeps) = gval.get("dependencies").and_then(|t| t.as_table()) {
                    let scope = classify_python_dep_group(gname, DependencyScope::Dev);
                    push_toml_dep_table(&mut arena, doc_span, gdeps, scope, &mut deps);
                }
            }
        }
    }

    let proj_name = pkg_name.unwrap_or_else(|| dir_name_or_default(ctx.file_path, "python-project"));
    let (role_hint, is_test) = classify_python_role(&arena, &deps, has_cli_scripts, source);

    finalize_python_project(
        arena,
        doc_span,
        proj_name,
        pkg_name.unwrap_or(proj_name),
        role_hint,
        is_test,
        deps,
        props,
    )
}

fn parse_pipfile(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let doc_span = doc_span_for(source);
    let val: toml::Value = source
        .parse::<toml::Value>()
        .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()));

    let mut deps = Vec::new();
    let props = Vec::new();
    if let Some(pkgs) = val.get("packages").and_then(|t| t.as_table()) {
        push_toml_dep_table(&mut arena, doc_span, pkgs, DependencyScope::Runtime, &mut deps);
    }
    if let Some(dev_pkgs) = val.get("dev-packages").and_then(|t| t.as_table()) {
        push_toml_dep_table(&mut arena, doc_span, dev_pkgs, DependencyScope::Dev, &mut deps);
    }

    let proj_name = dir_name_or_default(ctx.file_path, "python-project");
    let (role_hint, is_test) = classify_python_role(&arena, &deps, false, source);
    finalize_python_project(
        arena, doc_span, proj_name, proj_name, role_hint, is_test, deps, props,
    )
}

fn parse_requirements_txt(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 32).max(32));
    let doc_span = doc_span_for(source);
    let scope = classify_requirements_scope(ctx.file_path, ctx.file_name());

    let mut deps = Vec::new();
    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let stripped = raw_line.split('#').next().unwrap_or("").trim();
        if !stripped.is_empty()
            && !stripped.starts_with('-')
            && !stripped.starts_with('.')
            && !stripped.starts_with('/')
        {
            let sp = line_span(line_start, line_start + raw_line.len(), line_idx as u32);
            if let Some((pkg, ver)) = split_pep508_spec(stripped) {
                push_dep(&mut arena, sp, pkg, ver, scope, &mut deps);
            }
        }
        line_start += raw_line.len();
    }

    let proj_name = dir_name_or_default(ctx.file_path, "python-project");
    let (role_hint, is_test) = classify_python_role(&arena, &deps, false, source);
    finalize_python_project(
        arena,
        doc_span,
        proj_name,
        proj_name,
        role_hint,
        is_test,
        deps,
        Vec::new(),
    )
}

fn parse_setup_cfg(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let doc_span = doc_span_for(source);

    let mut section = "";
    let mut in_install_requires = false;
    let mut pkg_name: Option<&str> = None;
    let mut deps = Vec::new();
    let mut props = Vec::new();

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let sp = line_span(line_start, line_start + raw_line.len(), line_idx as u32);
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            line_start += raw_line.len();
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim();
            in_install_requires = false;
        } else if raw_line.starts_with([' ', '\t']) && in_install_requires {
            if let Some((pkg, ver)) = split_pep508_spec(trimmed) {
                push_dep(&mut arena, sp, pkg, ver, DependencyScope::Runtime, &mut deps);
            }
        } else if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            in_install_requires = section == "options" && key == "install_requires";
            if section == "metadata" && key == "name" && !val.is_empty() {
                pkg_name = Some(val);
            } else if section == "metadata" && key == "version" && !val.is_empty() {
                push_prop(&mut arena, sp, &mut props, "version", val);
            } else if in_install_requires
                && !val.is_empty()
                && let Some((pkg, ver)) = split_pep508_spec(val)
            {
                push_dep(&mut arena, sp, pkg, ver, DependencyScope::Runtime, &mut deps);
            }
        }
        line_start += raw_line.len();
    }

    let proj_name = pkg_name.unwrap_or_else(|| dir_name_or_default(ctx.file_path, "python-project"));
    let has_cli_scripts = source.to_ascii_lowercase().contains("console_scripts");
    let (role_hint, is_test) = classify_python_role(&arena, &deps, has_cli_scripts, source);
    finalize_python_project(
        arena,
        doc_span,
        proj_name,
        pkg_name.unwrap_or(proj_name),
        role_hint,
        is_test,
        deps,
        props,
    )
}

fn parse_setup_py(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let doc_span = doc_span_for(source);

    let mut pkg_name: Option<String> = None;
    let mut deps = Vec::new();
    let mut props = Vec::new();
    let mut in_install_requires = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let sp = line_span(line_start, line_start + raw_line.len(), line_idx as u32);

        if pkg_name.is_none()
            && let Some(rest) = trimmed.strip_prefix("name")
            && let Some(after_eq) = rest.trim_start().strip_prefix('=')
            && let Some(q) = extract_first_quoted(after_eq)
        {
            pkg_name = Some(q.to_owned());
        }
        if let Some(rest) = trimmed.strip_prefix("version")
            && let Some(after_eq) = rest.trim_start().strip_prefix('=')
            && let Some(q) = extract_first_quoted(after_eq)
        {
            push_prop(&mut arena, sp, &mut props, "version", q);
        }
        if trimmed.contains("install_requires") && trimmed.contains('[') {
            in_install_requires = true;
            for q in extract_all_quoted(trimmed) {
                if let Some((pkg, ver)) = split_pep508_spec(q) {
                    push_dep(&mut arena, sp, pkg, ver, DependencyScope::Runtime, &mut deps);
                }
            }
            if trimmed.contains(']') {
                in_install_requires = false;
            }
        } else if in_install_requires {
            for q in extract_all_quoted(trimmed) {
                if let Some((pkg, ver)) = split_pep508_spec(q) {
                    push_dep(&mut arena, sp, pkg, ver, DependencyScope::Runtime, &mut deps);
                }
            }
            if trimmed.contains(']') {
                in_install_requires = false;
            }
        }

        line_start += raw_line.len();
    }

    let fallback = dir_name_or_default(ctx.file_path, "python-project");
    let proj_name = pkg_name.as_deref().unwrap_or(fallback);
    let has_cli_scripts = source.to_ascii_lowercase().contains("console_scripts");
    let (role_hint, is_test) = classify_python_role(&arena, &deps, has_cli_scripts, source);
    finalize_python_project(
        arena, doc_span, proj_name, proj_name, role_hint, is_test, deps, props,
    )
}

#[allow(clippy::too_many_arguments)]
fn finalize_python_project(
    mut arena: UastArena,
    doc_span: TextSpan,
    name: &str,
    package_name: &str,
    role_hint: ProjectRoleHint,
    is_test: bool,
    deps: Vec<NodeId>,
    props: Vec<NodeId>,
) -> ParseResult<(UastArena, NodeId)> {
    let eco = arena.intern_str("python");
    let name_slice = arena.intern_str(name);
    let pkg_slice = arena.intern_str(package_name);
    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);
    let proj = arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: pkg_slice,
            ecosystem: eco,
            project_type: eco,
            role_hint,
            is_test,
            dependencies: dep_range,
            project_refs: NodeRange::EMPTY,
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

fn push_pep508_array(
    arena: &mut UastArena,
    span: TextSpan,
    arr: &[toml::Value],
    scope: DependencyScope,
    out: &mut Vec<NodeId>,
) {
    for item in arr {
        if let Some(spec) = item.as_str()
            && let Some((pkg, ver)) = split_pep508_spec(spec)
        {
            push_dep(arena, span, pkg, ver, scope, out);
        }
    }
}

fn push_toml_dep_table(
    arena: &mut UastArena,
    span: TextSpan,
    table: &toml::map::Map<String, toml::Value>,
    scope: DependencyScope,
    out: &mut Vec<NodeId>,
) {
    for (k, v) in table {
        if k.eq_ignore_ascii_case("python") {
            continue;
        }
        let ver = v
            .as_str()
            .or_else(|| v.get("version").and_then(|x| x.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "*");
        push_dep(arena, span, k, ver, scope, out);
    }
}

fn push_dep(
    arena: &mut UastArena,
    span: TextSpan,
    pkg: &str,
    ver: Option<&str>,
    scope: DependencyScope,
    out: &mut Vec<NodeId>,
) {
    let n = arena.intern_str(pkg);
    let v = ver.map(|s| arena.intern_str(s)).unwrap_or(SourceSlice::EMPTY);
    out.push(arena.alloc(
        span,
        NodePayload::PackageDependency {
            name: n,
            version: v,
            scope,
            is_workspace_inherited: false,
        },
    ));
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

fn split_pep508_spec(spec: &str) -> Option<(&str, Option<&str>)> {
    let no_marker = spec.split(';').next().unwrap_or(spec).trim();
    let split_idx = no_marker
        .find(['=', '>', '<', '~', '!', '[', ' ', '@'])
        .unwrap_or(no_marker.len());
    let pkg = no_marker[..split_idx].trim();
    if pkg.is_empty() {
        return None;
    }
    let rest = no_marker[split_idx..].trim();
    let ver_part = if let Some(after_bracket) = rest.strip_prefix('[') {
        after_bracket
            .split_once(']')
            .map(|(_, v)| v.trim())
            .unwrap_or("")
    } else {
        rest
    };
    let ver = (!ver_part.is_empty()).then_some(ver_part);
    Some((pkg, ver))
}

fn classify_python_dep_group(group: &str, default_scope: DependencyScope) -> DependencyScope {
    let low = group.to_ascii_lowercase();
    let mut has_dev = false;
    for tok in low.split(|c: char| !c.is_ascii_alphanumeric()) {
        match tok {
            "test" | "tests" | "testing" | "pytest" | "unittest" | "e2e" => {
                return DependencyScope::Test;
            }
            "dev" | "develop" | "development" | "lint" | "typing" => {
                has_dev = true;
            }
            _ => {}
        }
    }
    if has_dev {
        DependencyScope::Dev
    } else {
        default_scope
    }
}

fn classify_requirements_scope(file_path: &str, file_name: &str) -> DependencyScope {
    if files::python::PythonParser.is_test_file(file_path) {
        return DependencyScope::Test;
    }
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(s, _)| s)
        .to_ascii_lowercase();
    classify_python_dep_group(&stem, DependencyScope::Runtime)
}

fn classify_python_role(
    arena: &UastArena,
    deps: &[NodeId],
    has_cli_scripts: bool,
    source: &str,
) -> (ProjectRoleHint, bool) {
    let mut has_service_dep = false;
    let mut has_cli_dep = has_cli_scripts;
    for &dep_id in deps {
        if let Some(node) = arena.get(dep_id)
            && let NodePayload::PackageDependency { name, scope, .. } = &node.payload
            && *scope == DependencyScope::Runtime
        {
            let pkg = arena
                .slice_trimmed(*name, source)
                .to_ascii_lowercase()
                .replace('_', "-");
            if matches!(
                pkg.as_str(),
                "fastapi"
                    | "flask"
                    | "django"
                    | "uvicorn"
                    | "gunicorn"
                    | "tornado"
                    | "sanic"
                    | "litestar"
                    | "grpcio"
                    | "celery"
                    | "dramatiq"
            ) {
                has_service_dep = true;
                break;
            }
            if matches!(pkg.as_str(), "typer" | "click") {
                has_cli_dep = true;
            }
        }
    }
    if has_service_dep {
        (ProjectRoleHint::Service, false)
    } else if has_cli_dep {
        (ProjectRoleHint::Cli, false)
    } else {
        (ProjectRoleHint::Library, false)
    }
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    for q in ['"', '\''] {
        if let Some(start) = s.find(q) {
            let rest = &s[start + 1..];
            if let Some(end) = rest.find(q) {
                let inner = rest[..end].trim();
                if !inner.is_empty() {
                    return Some(inner);
                }
            }
        }
    }
    None
}

fn extract_all_quoted(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            let start = i + 1;
            i = start;
            while i < bytes.len() && bytes[i] != q {
                i += 1;
            }
            if i < bytes.len() && i > start {
                out.push(&s[start..i]);
            }
        }
        i += 1;
    }
    out
}

fn dir_name_or_default<'a>(file_path: &'a str, fallback: &'a str) -> &'a str {
    if let Some((parent, _)) = file_path.rsplit_once(['/', '\\'])
        && let Some(base) = parent.rsplit(['/', '\\']).next()
        && !base.is_empty()
    {
        return base;
    }
    fallback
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_dependency_groups_and_requirements_use_structured_tokens() {
        let toml_src = r#"
[project]
name = "billing"
dependencies = ["fastapi>=0.110"]

[project.optional-dependencies]
latest = ["pydantic>=2.0"]
test = ["pytest>=8.0"]

[dependency-groups]
dev = ["ruff"]
unit-tests = ["hypothesis"]
"#;
        let (arena, _) = PyprojectParser
            .parse_manifest_to_uast(&ParseContext::new("pyproject.toml", toml_src))
            .expect("pyproject");
        let deps: Vec<(String, DependencyScope)> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::PackageDependency { name, scope, .. } => {
                    Some((arena.slice_trimmed(*name, toml_src).to_owned(), *scope))
                }
                _ => None,
            })
            .collect();
        assert!(deps.contains(&("fastapi".into(), DependencyScope::Runtime)));
        assert!(deps.contains(&("pydantic".into(), DependencyScope::Optional)));
        assert!(deps.contains(&("pytest".into(), DependencyScope::Test)));
        assert!(deps.contains(&("ruff".into(), DependencyScope::Dev)));
        assert!(deps.contains(&("hypothesis".into(), DependencyScope::Test)));

        let req_src = "pytest==8.1.0\n";
        let (ra, _) = PyprojectParser
            .parse_manifest_to_uast(&ParseContext::new("requirements-test.txt", req_src))
            .expect("requirements-test");
        let rscope = ra.nodes.iter().find_map(|n| match &n.payload {
            NodePayload::PackageDependency { scope, .. } => Some(*scope),
            _ => None,
        });
        assert_eq!(rscope, Some(DependencyScope::Test));
    }
}
