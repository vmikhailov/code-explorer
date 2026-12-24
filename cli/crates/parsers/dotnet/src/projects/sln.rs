//! Pure UAST `.NET` Solution aggregator manifest parser (`.sln`, `.slnx`).
//!
//! Zero `std::fs`: lowers `.sln` and `.slnx` entries into `WorkspaceDeclaration` +
//! `ProjectReference { kind: ProjectRefKind::SolutionMember }`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{NodeId, NodePayload, NodeRange, ProjectRefKind, SourceSlice, TextSpan, UastArena};

use super::csproj::DOTNET_PREFERRED_PARSERS;

pub const ID: ParserId = ParserId("dotnet.sln");

#[derive(Debug, Default, Clone, Copy)]
pub struct SlnParser;

impl ProjectParser for SlnParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "dotnet"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["*.sln", "*.slnx"]
    }

    fn is_aggregator_manifest(&self, _file_name: &str) -> bool {
        true
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        DOTNET_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let is_slnx = ctx.file_name().to_ascii_lowercase().ends_with(".slnx");
        let mut arena = UastArena::with_capacity((source.len() / 64).max(16));
        let mut members = Vec::new();

        let mut line_start = 0usize;
        for (line_idx, raw_line) in source.split_inclusive('\n').enumerate() {
            let raw_no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
            let trimmed = raw_no_bom.trim();
            let bom_len = raw_line.len() - raw_no_bom.len();
            let abs_start =
                line_start + bom_len + (raw_no_bom.len() - raw_no_bom.trim_start().len());
            let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

            if is_slnx {
                // `<Project Path="src/Api/Api.csproj" />`
                if trimmed.contains("<Project")
                    && let Some(path) = extract_xml_attr(trimmed, "Path")
                {
                    let off = subslice_offset(source, path);
                    members.push(arena.alloc(
                        sp,
                        NodePayload::ProjectReference {
                            target_path: SourceSlice::new(off, off + path.len()),
                            alias: SourceSlice::EMPTY,
                            kind: ProjectRefKind::SolutionMember,
                        },
                    ));
                }
            } else if trimmed.starts_with("Project(")
                && let Some((alias, path)) = parse_classic_sln_project_line(trimmed)
            {
                let low = path.to_ascii_lowercase();
                if low.ends_with(".csproj")
                    || low.ends_with(".fsproj")
                    || low.ends_with(".vbproj")
                    || low.ends_with(".sqlproj")
                    || low.ends_with(".dcproj")
                    || low.ends_with(".njsproj")
                {
                    let a_off = subslice_offset(source, alias);
                    let p_off = subslice_offset(source, path);
                    members.push(arena.alloc(
                        sp,
                        NodePayload::ProjectReference {
                            target_path: SourceSlice::new(p_off, p_off + path.len()),
                            alias: SourceSlice::new(a_off, a_off + alias.len()),
                            kind: ProjectRefKind::SolutionMember,
                        },
                    ));
                }
            }

            line_start += raw_line.len();
        }

        let ws_name = arena.intern_str(ctx.file_stem());
        let eco = arena.intern_str("dotnet");
        let member_range = arena.push_children(&members);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: source.lines().count().saturating_sub(1) as u32,
            end_col: 0,
        };
        let ws = arena.alloc(
            doc_span,
            NodePayload::WorkspaceDeclaration {
                name: ws_name,
                ecosystem: eco,
                members: member_range,
                dependencies: NodeRange::EMPTY,
                properties: NodeRange::EMPTY,
            },
        );
        let children = arena.push_children(&[ws]);
        let doc = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

/// Parses `Project("{GUID}") = "Name", "src\Api\Api.csproj", "{GUID2}"`.
fn parse_classic_sln_project_line(line: &str) -> Option<(&str, &str)> {
    let (_, rhs) = line.split_once('=')?;
    let mut parts = rhs.split(',');
    let name = parts.next()?.trim().trim_matches('"');
    let path = parts.next()?.trim().trim_matches('"');
    (!name.is_empty() && !path.is_empty()).then_some((name, path))
}

fn extract_xml_attr<'a>(line: &'a str, attr: &str) -> Option<&'a str> {
    let bytes = line.as_bytes();
    let attr_bytes = attr.as_bytes();
    let mut i = 0usize;
    while i + attr_bytes.len() <= bytes.len() {
        let boundary_ok = i == 0 || bytes[i - 1].is_ascii_whitespace();
        if boundary_ok && bytes[i..i + attr_bytes.len()].eq_ignore_ascii_case(attr_bytes) {
            let rest = &line[i + attr_bytes.len()..];
            if let Some(after_eq) = rest.trim_start().strip_prefix('=') {
                let after_eq = after_eq.trim_start();
                if let Some(quote) = after_eq.chars().next().filter(|&c| c == '"' || c == '\'') {
                    let inner = &after_eq[1..];
                    if let Some(end) = inner.find(quote) {
                        let val = inner[..end].trim();
                        if !val.is_empty() {
                            return Some(val);
                        }
                    }
                }
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slnx_parses_project_paths_with_case_insensitive_attr_and_boundary() {
        let slnx = r#"
<Solution>
  <Folder Name="/src/">
    <Project Path="src/Api/Api.csproj" />
    <Project Type="Classic C#" path="./src/Core/Core.fsproj" />
  </Folder>
</Solution>
"#;
        let (arena, doc) = SlnParser
            .parse_manifest_to_uast(&ParseContext::new("App.slnx", slnx))
            .expect("slnx parses");
        let mut paths = Vec::new();
        arena.walk_preorder_pruning(doc, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::ProjectReference { target_path, kind, .. } = &n.payload
            {
                assert_eq!(*kind, ProjectRefKind::SolutionMember);
                paths.push(arena.slice_trimmed(*target_path, slnx).to_owned());
            }
            true
        });
        assert_eq!(paths, vec!["src/Api/Api.csproj", "./src/Core/Core.fsproj"]);
    }
}
