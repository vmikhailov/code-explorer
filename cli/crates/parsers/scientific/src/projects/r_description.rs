//! Pure UAST R package `DESCRIPTION` manifest parser — zero `std::fs`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("scientific.r");

pub const R_PREFERRED_PARSERS: &[ParserId] = &[
    files::r::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::json::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct RDescriptionParser;

impl ProjectParser for RDescriptionParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "r"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["DESCRIPTION"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        matches!(file_name, "DESCRIPTION" | "NAMESPACE" | "renv.lock")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["renv", ".Rproj.user", "packrat"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        R_PREFERRED_PARSERS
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

        let mut pkg_name: Option<String> = None;
        let mut version: Option<String> = None;
        let mut deps = Vec::new();
        let mut cur_field: Option<DependencyScope> = None;

        for line in source.lines() {
            if line.starts_with(' ') || line.starts_with('\t') {
                if let Some(scope) = cur_field {
                    push_r_dep_list(line, scope, doc_span, &mut arena, &mut deps);
                }
                continue;
            }
            cur_field = None;
            if let Some((k, v)) = line.split_once(':') {
                let kt = k.trim();
                let vt = v.trim();
                match kt {
                    "Package" if !vt.is_empty() => pkg_name = Some(vt.to_owned()),
                    "Version" if !vt.is_empty() => version = Some(vt.to_owned()),
                    "Imports" | "Depends" | "LinkingTo" => {
                        cur_field = Some(DependencyScope::Runtime);
                        push_r_dep_list(vt, DependencyScope::Runtime, doc_span, &mut arena, &mut deps);
                    }
                    "Suggests" => {
                        cur_field = Some(DependencyScope::Dev);
                        push_r_dep_list(vt, DependencyScope::Dev, doc_span, &mut arena, &mut deps);
                    }
                    _ => {}
                }
            }
        }

        // Guard against arbitrary non-R files named `DESCRIPTION`
        let Some(name) = pkg_name else {
            let root = arena.alloc(
                doc_span,
                NodePayload::Document {
                    children: NodeRange::EMPTY,
                },
            );
            arena.root = Some(root);
            return Ok((arena, root));
        };

        let mut props = Vec::new();
        if let Some(ver) = version {
            let k = arena.intern_str("version");
            let v = arena.intern_str(&ver);
            props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
        }

        let name_s = arena.intern_str(&name);
        let eco_s = arena.intern_str("r");
        let ptype_s = arena.intern_str("r_package");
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

fn push_r_dep_list(
    raw: &str,
    scope: DependencyScope,
    span: TextSpan,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
) {
    for item in raw.split(',') {
        let t = item.trim();
        if t.is_empty() {
            continue;
        }
        let (pkg, ver) = match t.split_once('(') {
            Some((p, v)) => (p.trim(), v.trim_end_matches(')').trim()),
            None => (t, ""),
        };
        if pkg.is_empty() || pkg.eq_ignore_ascii_case("R") {
            continue;
        }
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
}
