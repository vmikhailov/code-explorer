//! Pure UAST dbt project manifest parser (`dbt_project.yml`, `packages.yml`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` + `PackageDependency`.

use ce_parser_sdk::{ParseContext, ParseResult, ParserId, ProjectParser, line_span};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, TextSpan, UastArena,
};

pub const PROJECT_ID: ParserId = ParserId("infra.dbt");

pub const DBT_PREFERRED_PARSERS: &[ParserId] = &[
    ParserId("sql"),
    ParserId("yaml"),
    ParserId("json"),
];

/// Stateless Layer 2 manifest parser for dbt SQL analytics projects (`dbt_project.yml`).
#[derive(Debug, Default, Clone, Copy)]
pub struct DbtProjectParser;

impl ProjectParser for DbtProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        PROJECT_ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "sql"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["dbt_project.yml"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "dbt_project.yml" || low == "profiles.yml" || low == "packages.yml"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["target", "dbt_packages", "dbt_modules", "logs"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        DBT_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let src = ctx.source;
        let mut arena = UastArena::with_capacity(32);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: src.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: src.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };

        let mut name_val: Option<String> = None;
        let mut ver_val: Option<(String, u32)> = None;
        for (idx, raw) in src.lines().enumerate() {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            // Only inspect top-level keys (no leading indentation).
            if raw.starts_with(' ') || raw.starts_with('\t') {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("name:") {
                let v = clean_yaml_scalar(rest);
                if !v.is_empty() {
                    name_val = Some(v.to_owned());
                }
            } else if let Some(rest) = trimmed.strip_prefix("version:") {
                let v = clean_yaml_scalar(rest);
                if !v.is_empty() {
                    ver_val = Some((v.to_owned(), idx as u32));
                }
            }
        }

        let proj_name = name_val.unwrap_or_else(|| parent_dir_or_default(ctx.file_path, "dbt-project"));
        let mut props = Vec::new();
        if let Some((ver, line_0)) = ver_val {
            let k = arena.intern_str("version");
            let v = arena.intern_str(&ver);
            props.push(arena.alloc(
                line_span(0, 0, line_0),
                NodePayload::BuildProperty { key: k, value: v },
            ));
        }

        let name_slice = arena.intern_str(&proj_name);
        let eco_slice = arena.intern_str("sql");
        let ptype_slice = arena.intern_str("dbt");
        let prop_range = arena.push_children(&props);
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: name_slice,
                ecosystem: eco_slice,
                project_type: ptype_slice,
                role_hint: ProjectRoleHint::Library,
                is_test: false,
                dependencies: NodeRange::EMPTY,
                project_refs: NodeRange::EMPTY,
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        );
        let children = arena.push_children(&[proj]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        let _ = DependencyScope::Runtime;
        Ok((arena, doc))
    }
}

fn clean_yaml_scalar(raw: &str) -> &str {
    let no_comment = raw.split('#').next().unwrap_or(raw).trim();
    no_comment.trim_matches(['\'', '"']).trim()
}

fn parent_dir_or_default(file_path: &str, fallback: &str) -> String {
    let trimmed = file_path.trim_matches(['/', '\\']);
    let mut parts = trimmed.rsplit(['/', '\\']);
    let _fname = parts.next();
    parts
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_owned()
}
