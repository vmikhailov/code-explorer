//! Pure UAST Delphi / Object Pascal parser (`.pas`, `.dpr`, `.dpk`, `.pp`, `.lpr`) — zero `std::fs`.
//!
//! Extracts:
//! - `unit` / `program` / `library` -> `NamespaceDeclaration`
//! - `uses UnitA, UnitB;` -> `ImportDeclaration`
//! - `type TOrder = class(TBase, IOrder)` / `interface` / `record` -> `TypeDeclaration` + `BaseTypeClause`
//! - `procedure` / `function` / `constructor` / `destructor` (including `TClass.Method`) -> `FunctionDeclaration`
//! - Method/function calls and embedded SQL string literals (`SELECT ... FROM ...`)

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, NodeId, NodePayload,
    NodeRange, SourceSlice, SqlOperationKind, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("delphi");

#[derive(Debug, Default, Clone, Copy)]
pub struct DelphiParser;

impl FileParser for DelphiParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["pas", "dpr", "dpk", "pp", "lpr"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        4
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_delphi(ctx.source))
    }
}

fn parse_delphi(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut in_uses = false;
    let mut in_implementation = false;
    type ActiveDelphiFn = (String, String, TextSpan, Vec<NodeId>, i32);
    let mut active_fn: Option<ActiveDelphiFn> = None;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();
        let code = strip_pascal_comments(raw_line).trim().to_owned();
        if code.is_empty() {
            continue;
        }
        let low = code.to_ascii_lowercase();

        // `unit MyUnit;` / `program MyApp;` / `library MyLib;`
        for kw in ["unit ", "program ", "library "] {
            if let Some(rest) = low.strip_prefix(kw) {
                let name = code[kw.len()..kw.len() + rest.len()]
                    .split([';', ' ', '\t'])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !name.is_empty() {
                    let ns = arena.intern_str(name);
                    doc_children.push(arena.alloc(
                        span,
                        NodePayload::NamespaceDeclaration {
                            name: ns,
                            modifiers: SyntaxModifiers::PUBLIC,
                            is_file_scoped: true,
                            children: NodeRange::EMPTY,
                        },
                    ));
                }
                break;
            }
        }

        if low == "implementation" {
            in_implementation = true;
            in_uses = false;
            continue;
        }

        // `uses SysUtils, Classes, OrdersUnit in 'OrdersUnit.pas';`
        if low == "uses" || low.starts_with("uses ") {
            in_uses = true;
            let rest = if code.len() > 4 { &code[4..] } else { "" };
            extract_uses_list(rest, span, &mut arena, &mut doc_children);
            if rest.contains(';') {
                in_uses = false;
            }
            continue;
        }
        if in_uses {
            extract_uses_list(&code, span, &mut arena, &mut doc_children);
            if code.contains(';') {
                in_uses = false;
            }
            continue;
        }

        // `TCustomer = class(TBaseEntity, ICustomer)` / `interface` / `record`
        if !in_implementation
            && let Some((tname, kind, bases)) = parse_delphi_type(&code)
        {
            let mut base_ids = Vec::new();
            for b in bases {
                let bs = arena.intern_str(b);
                let tref = arena.alloc(
                    span,
                    NodePayload::TypeReference {
                        kind: TypeRefKind::Named,
                        name: bs,
                        type_args: NodeRange::EMPTY,
                    },
                );
                let btc = arena.alloc(
                    span,
                    NodePayload::BaseTypeClause {
                        type_ref: tref,
                        is_interface: false,
                    },
                );
                arena.set_parent(tref, btc);
                base_ids.push(btc);
            }
            let ns = arena.intern_str(tname);
            let base_range = arena.push_children(&base_ids);
            let tid = arena.alloc(
                span,
                NodePayload::TypeDeclaration {
                    kind,
                    name: ns,
                    modifiers: SyntaxModifiers::PUBLIC,
                    annotations: NodeRange::EMPTY,
                    base_types: base_range,
                    members: NodeRange::EMPTY,
                },
            );
            arena.set_parents(base_range, tid);
            doc_children.push(tid);
            continue;
        }

        // `procedure TOrderService.SaveOrder(...)` / `function ComputeTotal(...): Double;`
        if let Some((recv, fname)) = parse_delphi_routine(&code, &low) {
            if in_implementation {
                if let Some((old_r, old_f, old_s, old_stmts, _)) = active_fn.take() {
                    emit_delphi_fn(&mut arena, &old_r, &old_f, old_s, old_stmts, &mut doc_children);
                }
                active_fn = Some((recv.to_owned(), fname.to_owned(), span, Vec::new(), 0));
            }
            continue;
        }

        // Inside implementation routine body
        if let Some((ref recv, ref fname, ref mut fspan, ref mut stmts, ref mut depth)) = active_fn
        {
            fspan.end_byte = span.end_byte;
            fspan.end_line = span.end_line;
            collect_delphi_body_signals(&code, span, &mut arena, stmts);

            if has_word_ci(&low, "begin") || has_word_ci(&low, "try") || has_word_ci(&low, "case") {
                *depth += 1;
            }
            if low == "end;" || low.starts_with("end;") || low == "end." {
                *depth -= 1;
                if *depth <= 0 {
                    let r = recv.clone();
                    let f = fname.clone();
                    let s = *fspan;
                    let st = std::mem::take(stmts);
                    active_fn = None;
                    emit_delphi_fn(&mut arena, &r, &f, s, st, &mut doc_children);
                }
            }
        } else {
            collect_delphi_body_signals(&code, span, &mut arena, &mut doc_children);
        }
    }

    if let Some((r, f, s, stmts, _)) = active_fn {
        emit_delphi_fn(&mut arena, &r, &f, s, stmts, &mut doc_children);
    }

    let children = arena.push_children(&doc_children);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

fn emit_delphi_fn(
    arena: &mut UastArena,
    recv: &str,
    name: &str,
    span: TextSpan,
    stmts: Vec<NodeId>,
    out: &mut Vec<NodeId>,
) {
    let ns = arena.intern_str(name);
    let rs = if recv.is_empty() {
        SourceSlice::EMPTY
    } else {
        arena.intern_str(recv)
    };
    let body_id = if stmts.is_empty() {
        None
    } else {
        let range = arena.push_children(&stmts);
        let blk = arena.alloc(
            span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment: false,
            },
        );
        arena.set_parents(range, blk);
        Some(blk)
    };
    let fid = arena.alloc(
        span,
        NodePayload::FunctionDeclaration {
            kind: if recv.is_empty() {
                FunctionSyntaxKind::Function
            } else {
                FunctionSyntaxKind::Method
            },
            name: ns,
            receiver_type: rs,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: body_id,
        },
    );
    if let Some(b) = body_id {
        arena.set_parent(b, fid);
    }
    out.push(fid);
}

fn strip_pascal_comments(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_str = false;
    while i < bytes.len() {
        if in_str {
            if bytes[i] == b'\'' {
                in_str = false;
            }
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if bytes[i] == b'\'' {
            in_str = true;
            out.push('\'');
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            break;
        }
        if bytes[i] == b'{' {
            while i < bytes.len() && bytes[i] != b'}' {
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            continue;
        }
        if let Some(ch) = line[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn extract_uses_list(
    raw: &str,
    span: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    let before_semi = raw.split(';').next().unwrap_or(raw);
    for item in before_semi.split(',') {
        let unit = item.split_whitespace().next().unwrap_or("").trim();
        if !unit.is_empty() && !unit.eq_ignore_ascii_case("uses") {
            let s = arena.intern_str(unit);
            out.push(arena.alloc(
                span,
                NodePayload::ImportDeclaration {
                    source: s,
                    alias: SourceSlice::EMPTY,
                    modifiers: SyntaxModifiers::NONE,
                    is_reexport: false,
                    is_wildcard: false,
                    specifiers: NodeRange::EMPTY,
                },
            ));
        }
    }
}

fn parse_delphi_type(code: &str) -> Option<(&str, TypeSyntaxKind, Vec<&str>)> {
    let (lhs, rhs) = code.split_once('=')?;
    let tname = lhs.trim();
    if tname.is_empty()
        || tname.contains(' ')
        || !tname.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return None;
    }
    let rhs_t = rhs.trim();
    let rhs_low = rhs_t.to_ascii_lowercase();
    let kind = if rhs_low.starts_with("class") && !rhs_low.starts_with("class of") {
        TypeSyntaxKind::Class
    } else if rhs_low.starts_with("interface") {
        TypeSyntaxKind::Interface
    } else if rhs_low.starts_with("record") || rhs_low.starts_with("packed record") {
        TypeSyntaxKind::Struct
    } else {
        return None;
    };
    let mut bases = Vec::new();
    if let Some(open) = rhs_t.find('(')
        && let Some(close) = rhs_t[open + 1..].find(')')
    {
        for b in rhs_t[open + 1..open + 1 + close].split(',') {
            let bt = b.trim();
            if !bt.is_empty() {
                bases.push(bt);
            }
        }
    }
    Some((tname, kind, bases))
}

fn parse_delphi_routine<'a>(code: &'a str, low: &str) -> Option<(&'a str, &'a str)> {
    let rest = if let Some(r) = low.strip_prefix("class procedure ") {
        &code[16..16 + r.len()]
    } else if let Some(r) = low.strip_prefix("class function ") {
        &code[15..15 + r.len()]
    } else if let Some(r) = low.strip_prefix("procedure ") {
        &code[10..10 + r.len()]
    } else if let Some(r) = low.strip_prefix("function ") {
        &code[9..9 + r.len()]
    } else if let Some(r) = low.strip_prefix("constructor ") {
        &code[12..12 + r.len()]
    } else {
        let r = low.strip_prefix("destructor ")?;
        &code[11..11 + r.len()]
    };
    let head = rest.split(['(', ':', ';', ' ']).next().unwrap_or("").trim();
    if head.is_empty() {
        return None;
    }
    match head.rsplit_once('.') {
        Some((r, m)) => Some((r, m)),
        None => Some(("", head)),
    }
}

fn has_word_ci(low: &str, kw: &str) -> bool {
    low.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|w| w == kw)
}

fn collect_delphi_body_signals(
    code: &str,
    span: TextSpan,
    arena: &mut UastArena,
    out: &mut Vec<NodeId>,
) {
    // 1. Embedded SQL string literals (`'SELECT ... FROM ...'`, `'INSERT INTO ...'`)
    let mut rest = code;
    while let Some(open) = rest.find('\'') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('\'') else {
            break;
        };
        let lit = after[..close].trim();
        let up = lit.to_ascii_uppercase();
        if (up.starts_with("SELECT ") && up.contains(" FROM "))
            || up.starts_with("INSERT INTO ")
            || up.starts_with("UPDATE ")
            || up.starts_with("DELETE FROM ")
        {
            let op = if up.starts_with("SELECT") {
                SqlOperationKind::Select
            } else if up.starts_with("INSERT") {
                SqlOperationKind::Insert
            } else if up.starts_with("UPDATE") {
                SqlOperationKind::Update
            } else {
                SqlOperationKind::Delete
            };
            let s = arena.intern_str(lit);
            out.push(arena.alloc(
                span,
                NodePayload::SqlStatement {
                    operation: op,
                    raw_sql: s,
                },
            ));
        }
        rest = &after[close + 1..];
    }

    // 2. Routine / method calls
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            i += 1;
            while i < bytes.len() && bytes[i] != b'\'' {
                i += 1;
            }
            i = (i + 1).min(bytes.len());
            continue;
        }
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.'))
            {
                i += 1;
            }
            let ident = &code[start..i];
            if i < bytes.len() && bytes[i] == b'(' {
                let (recv, meth) = match ident.rsplit_once('.') {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                let mut arg_ids = Vec::new();
                if let Some(after) = code[i + 1..].find('\'')
                    && let Some(close) = code[i + 2 + after..].find('\'')
                {
                    let val = &code[i + 2 + after..i + 2 + after + close];
                    if !val.is_empty() {
                        let vs = arena.intern_str(val);
                        let lit = arena.alloc(
                            span,
                            NodePayload::LiteralExpression {
                                kind: LiteralSyntaxKind::String,
                                value: vs,
                            },
                        );
                        let arg = arena.alloc(
                            span,
                            NodePayload::Argument {
                                name: SourceSlice::EMPTY,
                                expression: Some(lit),
                            },
                        );
                        arena.set_parent(lit, arg);
                        arg_ids.push(arg);
                    }
                }
                let args = arena.push_children(&arg_ids);
                let r_s = if recv.is_empty() {
                    SourceSlice::EMPTY
                } else {
                    arena.intern_str(recv)
                };
                let m_s = arena.intern_str(meth);
                let call = arena.alloc(
                    span,
                    NodePayload::CallExpression {
                        kind: if recv.is_empty() {
                            CallSyntaxKind::Function
                        } else {
                            CallSyntaxKind::Method
                        },
                        semantics: CallValueSemantics::None,
                        callee: None,
                        receiver: r_s,
                        method: m_s,
                        arguments: args,
                    },
                );
                arena.set_parents(args, call);
                out.push(call);
            }
            continue;
        }
        i += 1;
    }
}
