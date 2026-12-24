//! Pure UAST Delphi Form definition parser (`.dfm`) — zero `std::fs`.
//!
//! Lowers text `.dfm` form/component hierarchies (while cleanly skipping binary `TPF0` DFMs):
//! - `object Name: TClassName` / `inherited Name: TClassName` / `inline Name: TClassName` ->
//!   `TypeDeclaration` (`Class`) + `BaseTypeClause` (`TClassName`) + `Annotation("dfm:component", ...)`
//! - `On* = HandlerName` event-handler bindings -> `MemberDeclaration` (`Event`,
//!   `Annotation("dfm:event_handler", [event_name, handler_name])`) + `CallExpression` (`handler_name`)
//! - Component properties (`Caption`, `DataSource`, etc.) -> `MemberDeclaration` (`Property`)
//! - Embedded `SQL.Strings = (...)` -> `SqlStatement`

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    is_test_file_path, line_span, strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SqlOperationKind, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("dfm");

#[derive(Debug, Default, Clone, Copy)]
pub struct DfmParser;

impl FileParser for DfmParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["dfm"]
    }

    #[inline]
    fn extraction_policy(&self, _ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn should_skip_content(&self, source: &str) -> bool {
        is_binary_dfm(source)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        if is_binary_dfm(ctx.source) {
            return Ok(empty_dfm_doc(ctx.source));
        }
        Ok(parse_dfm_to_uast(ctx.source))
    }
}

fn is_binary_dfm(source: &str) -> bool {
    source.as_bytes().starts_with(b"TPF0") || source.as_bytes().contains(&0)
}

fn empty_dfm_doc(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity(4);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(
        doc_span,
        NodePayload::Document {
            children: NodeRange::EMPTY,
        },
    );
    arena.root = Some(root);
    (arena, root)
}

#[derive(Debug)]
struct OpenComponent {
    kind_kw: String,
    name: String,
    class_name: String,
    span: TextSpan,
    members: Vec<NodeId>,
}

pub(crate) fn parse_dfm_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(24));
    let (body, base_off) = strip_utf8_bom(source);
    let mut top_kids = Vec::new();
    let mut stack: Vec<OpenComponent> = Vec::new();
    let mut in_sql_strings = false;
    let mut sql_buf = String::new();
    let mut sql_span = TextSpan::EMPTY;
    let mut in_paren_list = false;
    let mut cur_off = base_off;
    let mut line_num = 0u32;

    for raw_line in body.split_inclusive('\n') {
        let line_len = raw_line.len();
        let trimmed = raw_line.trim();
        let sp = line_span(cur_off, cur_off + line_len, line_num);

        if in_sql_strings {
            if let Some(fragment) = extract_dfm_quoted_fragment(trimmed) {
                if !sql_buf.is_empty() {
                    sql_buf.push(' ');
                }
                sql_buf.push_str(fragment);
            }
            if trimmed.ends_with(')') {
                in_sql_strings = false;
                if let Some(op) = classify_dfm_sql(&sql_buf) {
                    let s = arena.intern_str(sql_buf.trim());
                    let sql_node = arena.alloc(
                        sql_span,
                        NodePayload::SqlStatement {
                            operation: op,
                            raw_sql: s,
                        },
                    );
                    push_dfm_node(&mut stack, &mut top_kids, sql_node);
                }
                sql_buf.clear();
            }
            cur_off += line_len;
            line_num += 1;
            continue;
        }

        if in_paren_list {
            if trimmed.ends_with(')') {
                in_paren_list = false;
            }
            cur_off += line_len;
            line_num += 1;
            continue;
        }

        if trimmed.is_empty() {
            cur_off += line_len;
            line_num += 1;
            continue;
        }

        if trimmed.eq_ignore_ascii_case("end") {
            if let Some(comp) = stack.pop() {
                let ty = flush_dfm_component(&mut arena, comp);
                push_dfm_node(&mut stack, &mut top_kids, ty);
            }
            cur_off += line_len;
            line_num += 1;
            continue;
        }

        if let Some((kind_kw, comp_name, class_name)) = parse_dfm_object_header(trimmed) {
            stack.push(OpenComponent {
                kind_kw: kind_kw.to_owned(),
                name: comp_name.to_owned(),
                class_name: class_name.to_owned(),
                span: sp,
                members: Vec::new(),
            });
            cur_off += line_len;
            line_num += 1;
            continue;
        }

        // Property / event binding `Prop = Value`
        if let Some((raw_key, raw_val)) = trimmed.split_once('=') {
            let key = raw_key.trim();
            let val = raw_val.trim();

            if key.eq_ignore_ascii_case("SQL.Strings") && val.starts_with('(') {
                sql_buf.clear();
                sql_span = sp;
                if let Some(fragment) = extract_dfm_quoted_fragment(val) {
                    sql_buf.push_str(fragment);
                }
                if val.ends_with(')') && val.len() > 1 {
                    if let Some(op) = classify_dfm_sql(&sql_buf) {
                        let s = arena.intern_str(sql_buf.trim());
                        let sql_node = arena.alloc(
                            sp,
                            NodePayload::SqlStatement {
                                operation: op,
                                raw_sql: s,
                            },
                        );
                        push_dfm_node(&mut stack, &mut top_kids, sql_node);
                    }
                    sql_buf.clear();
                } else {
                    in_sql_strings = true;
                }
                cur_off += line_len;
                line_num += 1;
                continue;
            }

            if val.starts_with('(') && !val.ends_with(')') {
                in_paren_list = true;
            } else if val.starts_with('{') && !val.ends_with('}') {
                // Skip inline hex/binary blob properties (e.g. `Bitmap.Data = { ... }`)
                in_paren_list = false;
            }

            if is_dfm_event_key(key) && is_dfm_ident(val) {
                let ann = make_ann(&mut arena, sp, "dfm:event_handler", &[key, val]);
                let anns = arena.push_children(&[ann]);
                let ks = arena.intern_str(key);
                let mem = arena.alloc(
                    sp,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Event,
                        name: ks,
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: None,
                        initializer: None,
                        annotations: anns,
                    },
                );
                arena.set_parents(anns, mem);
                push_dfm_node(&mut stack, &mut top_kids, mem);

                let hs = arena.intern_str(val);
                let call = arena.alloc(
                    sp,
                    NodePayload::CallExpression {
                        kind: CallSyntaxKind::Function,
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: SourceSlice::EMPTY,
                        method: hs,
                        arguments: NodeRange::EMPTY,
                    },
                );
                push_dfm_node(&mut stack, &mut top_kids, call);
            } else if !key.is_empty() && !key.contains(' ') {
                let ks = arena.intern_str(key);
                let mem = arena.alloc(
                    sp,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Property,
                        name: ks,
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: None,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                );
                push_dfm_node(&mut stack, &mut top_kids, mem);
            }
        }

        cur_off += line_len;
        line_num += 1;
    }

    while let Some(comp) = stack.pop() {
        let ty = flush_dfm_component(&mut arena, comp);
        push_dfm_node(&mut stack, &mut top_kids, ty);
    }

    let children = arena.push_children(&top_kids);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: line_num.saturating_sub(1),
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

fn push_dfm_node(stack: &mut [OpenComponent], top_kids: &mut Vec<NodeId>, node: NodeId) {
    if let Some(c) = stack.last_mut() {
        c.members.push(node);
    } else {
        top_kids.push(node);
    }
}

fn flush_dfm_component(arena: &mut UastArena, comp: OpenComponent) -> NodeId {
    let ann = make_ann(
        arena,
        comp.span,
        "dfm:component",
        &[&comp.kind_kw, &comp.name, &comp.class_name],
    );
    let anns = arena.push_children(&[ann]);
    let mut base_ids = Vec::new();
    if !comp.class_name.is_empty() {
        let cs = arena.intern_str(&comp.class_name);
        let tr = arena.alloc(
            comp.span,
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: cs,
                type_args: NodeRange::EMPTY,
            },
        );
        let bt = arena.alloc(
            comp.span,
            NodePayload::BaseTypeClause {
                type_ref: tr,
                is_interface: false,
            },
        );
        arena.set_parent(tr, bt);
        base_ids.push(bt);
    }
    let bts = arena.push_children(&base_ids);
    let mems = arena.push_children(&comp.members);
    let ns = arena.intern_str(&comp.name);
    let ty = arena.alloc(
        comp.span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: ns,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: anns,
            base_types: bts,
            members: mems,
        },
    );
    arena.set_parents(anns, ty);
    arena.set_parents(bts, ty);
    arena.set_parents(mems, ty);
    ty
}

fn parse_dfm_object_header(trimmed: &str) -> Option<(&'static str, &str, &str)> {
    let (kw, rest) = if let Some(r) = trimmed.strip_prefix("object ") {
        ("object", r.trim())
    } else if let Some(r) = trimmed.strip_prefix("inherited ") {
        ("inherited", r.trim())
    } else if let Some(r) = trimmed.strip_prefix("inline ") {
        ("inline", r.trim())
    } else {
        return None;
    };
    let head = rest.split('[').next().unwrap_or(rest).trim();
    if let Some((name_part, class_part)) = head.split_once(':') {
        let name = name_part.trim();
        let cls = class_part.trim();
        if !name.is_empty() && !cls.is_empty() {
            return Some((kw, name, cls));
        }
    } else if is_dfm_ident(head) {
        return Some((kw, head, head));
    }
    None
}

fn is_dfm_event_key(key: &str) -> bool {
    let clean = key.rsplit('.').next().unwrap_or(key);
    clean.starts_with("On")
        && clean.as_bytes().get(2).is_some_and(u8::is_ascii_uppercase)
}

fn is_dfm_ident(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
        && s.bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
}

fn extract_dfm_quoted_fragment(line: &str) -> Option<&str> {
    let start = line.find('\'')?;
    let end = line.rfind('\'')?;
    if end > start {
        Some(&line[start + 1..end])
    } else {
        None
    }
}

fn classify_dfm_sql(sql: &str) -> Option<SqlOperationKind> {
    let up = sql.trim().to_ascii_uppercase();
    if up.starts_with("SELECT ") && up.contains(" FROM ") {
        Some(SqlOperationKind::Select)
    } else if up.starts_with("INSERT INTO ") {
        Some(SqlOperationKind::Insert)
    } else if up.starts_with("UPDATE ") {
        Some(SqlOperationKind::Update)
    } else if up.starts_with("DELETE FROM ") {
        Some(SqlOperationKind::Delete)
    } else {
        None
    }
}

fn make_ann(arena: &mut UastArena, sp: TextSpan, tag: &str, args: &[&str]) -> NodeId {
    let mut arg_ids = Vec::with_capacity(args.len());
    for &a in args {
        let s = arena.intern_str(a);
        arg_ids.push(arena.alloc(
            sp,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s,
            },
        ));
    }
    let range = arena.push_children(&arg_ids);
    let ts = arena.intern_str(tag);
    let ann = arena.alloc(
        sp,
        NodePayload::Annotation {
            name: ts,
            arguments: range,
        },
    );
    arena.set_parents(range, ann);
    ann
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dfm_object_hierarchy_event_handlers_and_sql() {
        let src = r#"
object MainForm: TMainForm
  Caption = 'HeidiSQL'
  OnCreate = FormCreate
  object btnSave: TButton
    Caption = 'Save'
    OnClick = btnSaveClick
  end
  inherited qryUsers: TFDQuery
    SQL.Strings = (
      'SELECT id, name FROM users'
    )
  end
end
"#;
        let (arena, _) = DfmParser
            .parse_to_uast(&ParseContext::new("source/main.dfm", src))
            .expect("parse dfm");

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(types.contains(&"MainForm"));
        assert!(types.contains(&"btnSave"));
        assert!(types.contains(&"qryUsers"));

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"FormCreate"));
        assert!(calls.contains(&"btnSaveClick"));

        let sqls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::SqlStatement { raw_sql, .. } => Some(arena.slice_str(*raw_sql, src)),
                _ => None,
            })
            .collect();
        assert_eq!(sqls, vec!["SELECT id, name FROM users"]);
    }

    #[test]
    fn skips_binary_tpf0_dfm_cleanly() {
        let bin = "TPF0\x09TMainForm";
        assert!(DfmParser.should_skip_content(bin));
        let (arena, _) = DfmParser
            .parse_to_uast(&ParseContext::new("legacy/old.dfm", bin))
            .expect("skip binary dfm");
        assert_eq!(arena.nodes.len(), 1);
    }
}
