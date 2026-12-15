//! Pure UAST Conan C/C++ package manifest parser (`conanfile.txt`, `conanfile.py`) — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use super::cmake::CPP_PREFERRED_PARSERS;

pub const ID: ParserId = ParserId("cpp.conan");

#[derive(Debug, Default, Clone, Copy)]
pub struct ConanProjectParser;

impl ProjectParser for ConanProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "conan"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["conanfile.txt", "conanfile.py"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(
            file_name.to_ascii_lowercase().as_str(),
            "conanfile.txt" | "conanfile.py" | "conandata.yml"
        )
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["build", "out", ".conan"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        CPP_PREFERRED_PARSERS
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

        let is_py = ctx.file_name().eq_ignore_ascii_case("conanfile.py");
        let mut proj_name: Option<String> = None;
        let mut proj_ver: Option<String> = None;
        let mut deps = Vec::new();
        let mut seen = Vec::new();

        if is_py {
            let mut in_requires_tuple = false;
            for (idx, raw) in source.lines().enumerate() {
                let line = raw.split('#').next().unwrap_or("").trim();
                if line.is_empty() {
                    continue;
                }
                let span = line_span(0, 0, idx as u32);
                if proj_name.is_none()
                    && line.starts_with("name")
                    && line.contains('=')
                    && let Some(v) = first_quoted(line)
                {
                    proj_name = Some(v);
                } else if proj_ver.is_none()
                    && line.starts_with("version")
                    && line.contains('=')
                    && let Some(v) = first_quoted(line)
                {
                    proj_ver = Some(v);
                } else if let Some(pos) = line.find("self.requires(") {
                    if let Some(req) = first_quoted(&line[pos + 14..]) {
                        push_conan_dep(&req, DependencyScope::Runtime, span, &mut seen, &mut arena, &mut deps);
                    }
                } else if let Some(pos) = line.find("self.tool_requires(") {
                    if let Some(req) = first_quoted(&line[pos + 19..]) {
                        push_conan_dep(&req, DependencyScope::Build, span, &mut seen, &mut arena, &mut deps);
                    }
                } else if let Some(pos) = line.find("self.test_requires(") {
                    if let Some(req) = first_quoted(&line[pos + 19..]) {
                        push_conan_dep(&req, DependencyScope::Test, span, &mut seen, &mut arena, &mut deps);
                    }
                } else if line.starts_with("requires") && line.contains('=') {
                    let rhs = line.split_once('=').map(|(_, r)| r).unwrap_or("");
                    for q in all_quoted(rhs) {
                        push_conan_dep(&q, DependencyScope::Runtime, span, &mut seen, &mut arena, &mut deps);
                    }
                    if (rhs.contains('(') && !rhs.contains(')'))
                        || (rhs.contains('[') && !rhs.contains(']'))
                    {
                        in_requires_tuple = true;
                    }
                } else if in_requires_tuple {
                    for q in all_quoted(line) {
                        push_conan_dep(&q, DependencyScope::Runtime, span, &mut seen, &mut arena, &mut deps);
                    }
                    if line.contains(')') || line.contains(']') {
                        in_requires_tuple = false;
                    }
                }
            }
        } else {
            let mut scope: Option<DependencyScope> = None;
            for (idx, raw) in source.lines().enumerate() {
                let line = raw.split('#').next().unwrap_or("").trim();
                if line.is_empty() {
                    continue;
                }
                if line.starts_with('[') && line.ends_with(']') {
                    let sec = line[1..line.len() - 1].trim().to_ascii_lowercase();
                    scope = match sec.as_str() {
                        "requires" => Some(DependencyScope::Runtime),
                        "tool_requires" | "build_requires" => Some(DependencyScope::Build),
                        "test_requires" => Some(DependencyScope::Test),
                        _ => None,
                    };
                    continue;
                }
                if let Some(sc) = scope {
                    push_conan_dep(line, sc, line_span(0, 0, idx as u32), &mut seen, &mut arena, &mut deps);
                }
            }
        }

        let name = proj_name.unwrap_or_else(|| {
            let norm = ctx.file_path.replace('\\', "/");
            norm.rsplit_once('/')
                .and_then(|(d, _)| d.rsplit('/').next())
                .filter(|s| !s.is_empty() && *s != ".")
                .unwrap_or("conan-project")
                .to_owned()
        });
        let mut props = Vec::new();
        if let Some(ver) = proj_ver {
            let k = arena.intern_str("version");
            let v = arena.intern_str(&ver);
            props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
        }

        let name_s = arena.intern_str(&name);
        let eco_s = arena.intern_str("conan");
        let ptype_s = arena.intern_str("conan");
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

fn push_conan_dep(
    spec: &str,
    scope: DependencyScope,
    span: TextSpan,
    seen: &mut Vec<String>,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
) {
    // Format: `boost/1.84.0` or `fmt/10.2.1@user/channel`
    let before_at = spec.split('@').next().unwrap_or(spec).trim();
    let (pkg, ver) = match before_at.split_once('/') {
        Some((p, v)) => (p.trim(), v.trim()),
        None => (before_at, ""),
    };
    if pkg.is_empty() || seen.iter().any(|d| d == pkg) {
        return;
    }
    seen.push(pkg.to_owned());
    let ns = arena.intern_str(pkg);
    let vs = if ver.is_empty() {
        SourceSlice::EMPTY
    } else {
        arena.intern_str(ver)
    };
    deps.push(arena.alloc(
        span,
        NodePayload::PackageDependency {
            name: ns,
            version: vs,
            scope,
            is_workspace_inherited: false,
        },
    ));
}

fn first_quoted(s: &str) -> Option<String> {
    for (idx, ch) in s.char_indices() {
        if ch == '\'' || ch == '"' {
            let rest = &s[idx + 1..];
            let end = rest.find(ch)?;
            let val = rest[..end].trim();
            return (!val.is_empty()).then(|| val.to_owned());
        }
    }
    None
}

fn all_quoted(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\'' || bytes[i] == b'"' {
            let q = bytes[i];
            let start = i + 1;
            i = start;
            while i < bytes.len() && bytes[i] != q {
                i += 1;
            }
            if i < bytes.len() {
                let val = s[start..i].trim();
                if !val.is_empty() {
                    out.push(val.to_owned());
                }
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    out
}
