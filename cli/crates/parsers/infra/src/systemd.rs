//! Pure UAST systemd unit parser (`.service`, `.timer`, `.socket`).
//!
//! Lowers `[Unit]`, `[Service]`, `[Timer]`, `[Socket]`, and `[Install]` directives into
//! canonical `TypeDeclaration` (`systemd:unit`), `FunctionDeclaration` (`systemd:exec`),
//! `MemberDeclaration` (`systemd:prop`), and `ImportDeclaration` (`systemd:dep`) nodes.

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    line_span, subslice_offset,
};
use ce_uast::{
    FunctionSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TextSpan, TypeSyntaxKind, UastArena,
};

use crate::uast_util::make_tag_ann;

pub const ID: ParserId = ParserId("systemd");

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemdParser;

impl FileParser for SystemdParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["service", "timer", "socket"]
    }

    #[inline]
    fn extraction_policy(&self, _ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        ExtractionPolicy::INFRA_DECLARATIVE
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let source = ctx.source;
        let mut arena = UastArena::with_capacity((source.len() / 24).max(24));
        let unit_kind = ctx
            .file_path
            .rsplit('.')
            .next()
            .unwrap_or("service")
            .to_ascii_lowercase();
        let unit_name = ctx.file_stem();

        let mut description = String::new();
        let mut members = Vec::new();
        let mut unit_anns = Vec::new();
        let mut top_imports = Vec::new();
        let mut current_section = "";

        let mut line_start = 0usize;
        let mut line_idx = 0u32;

        for raw_line in source.split_inclusive('\n') {
            process_systemd_line(
                source,
                raw_line,
                line_start,
                line_idx,
                &mut current_section,
                &mut description,
                &mut arena,
                &mut members,
                &mut unit_anns,
                &mut top_imports,
            );
            line_start += raw_line.len();
            line_idx += 1;
        }
        if line_start < source.len() {
            process_systemd_line(
                source,
                &source[line_start..],
                line_start,
                line_idx,
                &mut current_section,
                &mut description,
                &mut arena,
                &mut members,
                &mut unit_anns,
                &mut top_imports,
            );
        }

        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: line_idx.saturating_sub(1),
            end_col: 0,
        };
        unit_anns.insert(
            0,
            make_tag_ann(&mut arena, doc_span, "systemd:unit", &[&unit_kind, &description]),
        );

        let name_slice = arena.intern_str(unit_name);
        let ann_range = arena.push_children(&unit_anns);
        let mem_range = arena.push_children(&members);
        let unit_node = arena.alloc(
            doc_span,
            NodePayload::TypeDeclaration {
                kind: TypeSyntaxKind::Class,
                name: name_slice,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations: ann_range,
                base_types: NodeRange::EMPTY,
                members: mem_range,
            },
        );

        let mut top_kids = top_imports;
        top_kids.push(unit_node);
        let children = arena.push_children(&top_kids);
        let root = arena.alloc(doc_span, NodePayload::Document { children });
        arena.set_parents(children, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

#[allow(clippy::too_many_arguments)]
fn process_systemd_line<'a>(
    source: &'a str,
    raw_line: &'a str,
    line_start: usize,
    line_0based: u32,
    current_section: &mut &'a str,
    description: &mut String,
    arena: &mut UastArena,
    members: &mut Vec<NodeId>,
    unit_anns: &mut Vec<NodeId>,
    top_imports: &mut Vec<NodeId>,
) {
    let no_bom = raw_line.strip_prefix('\u{feff}').unwrap_or(raw_line);
    let trimmed = no_bom.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
        return;
    }
    let bom_len = raw_line.len() - no_bom.len();
    let abs_trim = line_start + bom_len + (no_bom.len() - no_bom.trim_start().len());
    let sp = line_span(abs_trim, abs_trim + trimmed.len(), line_0based);

    if trimmed.starts_with('[') && trimmed.ends_with(']') {
        *current_section = &trimmed[1..trimmed.len() - 1];
        return;
    }

    let Some((raw_k, raw_v)) = trimmed.split_once('=') else {
        return;
    };
    let key = raw_k.trim();
    let val = raw_v.trim();
    if key.is_empty() || val.is_empty() {
        return;
    }

    match key {
        "Description" if description.is_empty() => {
            *description = val.to_owned();
        }
        "ExecStart" | "ExecStartPre" | "ExecStartPost" | "ExecReload" | "ExecStop" => {
            let ann = make_tag_ann(arena, sp, "systemd:exec", &[key, val]);
            let anns = arena.push_children(&[ann]);
            let k_off = subslice_offset(source, key);
            members.push(arena.alloc(
                sp,
                NodePayload::FunctionDeclaration {
                    kind: FunctionSyntaxKind::Method,
                    name: SourceSlice::new(k_off, k_off + key.len()),
                    receiver_type: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: anns,
                    parameters: NodeRange::EMPTY,
                    return_type: None,
                    body: None,
                },
            ));
        }
        "Requires" | "Wants" | "After" | "Before" | "BindsTo" | "PartOf" | "Unit" => {
            for dep in val.split_whitespace() {
                let d_off = subslice_offset(source, dep);
                top_imports.push(arena.alloc(
                    sp,
                    NodePayload::ImportDeclaration {
                        source: SourceSlice::new(d_off, d_off + dep.len()),
                        alias: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::NONE,
                        is_reexport: false,
                        is_wildcard: false,
                        specifiers: NodeRange::EMPTY,
                    },
                ));
                unit_anns.push(make_tag_ann(arena, sp, "systemd:dep", &[key, dep]));
            }
        }
        "Environment"
        | "EnvironmentFile"
        | "WorkingDirectory"
        | "User"
        | "Group"
        | "ListenStream"
        | "ListenDatagram"
        | "OnCalendar"
        | "OnBootSec"
        | "OnUnitActiveSec"
        | "Restart" => {
            let ann = make_tag_ann(arena, sp, "systemd:prop", &[key, val]);
            let anns = arena.push_children(&[ann]);
            let k_off = subslice_offset(source, key);
            members.push(arena.alloc(
                sp,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::Property,
                    name: SourceSlice::new(k_off, k_off + key.len()),
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    annotations: anns,
                    initializer: None,
                },
            ));
        }
        _ => {
            let _ = *current_section;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_systemd_service_exec_deps_and_props() {
        let src = r#"
[Unit]
Description=Nomad client daemon
Requires=network-online.target consul.service
After=network-online.target

[Service]
User=nomad
WorkingDirectory=/var/lib/nomad
ExecStart=/usr/bin/nomad agent -config=/etc/nomad.d
Restart=on-failure
"#;
        let ctx = ParseContext::new("infra/systemd/nomad.service", src);
        let (arena, root) = SystemdParser.parse_to_uast(&ctx).expect("parse systemd");
        let mut units = Vec::new();
        let mut execs = Vec::new();
        let mut deps = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(node) = arena.get(id) {
                match &node.payload {
                    NodePayload::TypeDeclaration { name, .. } => {
                        units.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::FunctionDeclaration { name, .. } => {
                        execs.push(arena.slice_trimmed(*name, src).to_owned());
                    }
                    NodePayload::ImportDeclaration { source, .. } => {
                        deps.push(arena.slice_trimmed(*source, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(units, vec!["nomad"]);
        assert_eq!(execs, vec!["ExecStart"]);
        assert!(deps.contains(&"consul.service".to_owned()));
        assert!(deps.contains(&"network-online.target".to_owned()));
    }
}
