//! Pure UAST Solidity smart contract parser (`.sol`) — zero `std::fs`.
//!
//! Extracts:
//! - `import "..."` / `import {A, B} from "..."` -> `ImportDeclaration`
//! - `contract` / `abstract contract` / `interface` / `library` `Name is Base1, Base2` -> `TypeDeclaration` + `BaseTypeClause`
//! - `struct` / `enum` -> `TypeDeclaration`, `event Name(...)` -> `MemberDeclaration(Event)`
//! - `function` / `modifier` / `constructor` -> `FunctionDeclaration` (with `sol:external` / `sol:payable` annotations)
//! - Internal, external, and `emit Event(...)` calls -> `CallExpression`

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, is_test_file_path, line_span};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind,
    NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan, TypeRefKind,
    TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("solidity");

#[derive(Debug, Default, Clone, Copy)]
pub struct SolidityParser;

impl FileParser for SolidityParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["sol"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
        let fname = lower.rsplit('/').next().unwrap_or(&lower);
        fname.ends_with(".t.sol") || fname.ends_with(".test.sol") || is_test_file_path(rel_path)
    }

    #[inline]
    fn runtime_family(&self) -> u8 {
        11
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_solidity(ctx.source))
    }
}

struct ActiveContract {
    name: String,
    kind: TypeSyntaxKind,
    span: TextSpan,
    bases: Vec<NodeId>,
    members: Vec<NodeId>,
    enter_depth: i32,
}

struct ActiveFn {
    name: String,
    span: TextSpan,
    anns: Vec<NodeId>,
    stmts: Vec<NodeId>,
    enter_depth: i32,
}

fn parse_solidity(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut doc_children = Vec::new();
    let mut active_contract: Option<ActiveContract> = None;
    let mut active_fn: Option<ActiveFn> = None;
    let mut pending_fn_sig: Option<(String, TextSpan)> = None;
    let mut brace_depth = 0i32;
    let mut in_block_comment = false;
    let mut byte_off = 0usize;

    for (idx, raw_line) in source.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let span = line_span(byte_off, byte_off + raw_line.len(), line0);
        byte_off += raw_line.len();
        let cleaned = strip_sol_comments(raw_line, &mut in_block_comment);
        let code = cleaned.trim();
        if code.is_empty() || code.starts_with("pragma ") {
            continue;
        }

        // `import "./Token.sol";` or `import {IERC20} from "@openzeppelin/contracts/token/ERC20/IERC20.sol";`
        if code.starts_with("import ") {
            if let Some(target) = first_quoted(code) {
                let s = arena.intern_str(target);
                doc_children.push(arena.alloc(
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
            continue;
        }

        let delta = brace_delta(code);

        // Contract / interface / library declaration
        if active_contract.is_none()
            && let Some((cname, ckind, bases)) = parse_sol_contract(code)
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
            let enter_depth = brace_depth;
            brace_depth += delta;
            active_contract = Some(ActiveContract {
                name: cname.to_owned(),
                kind: ckind,
                span,
                bases: base_ids,
                members: Vec::new(),
                enter_depth,
            });
            continue;
        }

        // Members directly inside contract
        if let Some(ref mut c) = active_contract
            && active_fn.is_none()
            && brace_depth == c.enter_depth + 1
        {
            if let Some(ev_name) = parse_after_kw(code, "event ") {
                let es = arena.intern_str(ev_name);
                c.members.push(arena.alloc(
                    span,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Event,
                        name: es,
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: None,
                        initializer: None,
                        annotations: NodeRange::EMPTY,
                    },
                ));
                brace_depth += delta;
                continue;
            }
            if let Some((sname, skind)) = parse_after_kw(code, "struct ")
                .map(|n| (n, TypeSyntaxKind::Struct))
                .or_else(|| parse_after_kw(code, "enum ").map(|n| (n, TypeSyntaxKind::Enum)))
            {
                let ss = arena.intern_str(sname);
                c.members.push(arena.alloc(
                    span,
                    NodePayload::TypeDeclaration {
                        kind: skind,
                        name: ss,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: NodeRange::EMPTY,
                        base_types: NodeRange::EMPTY,
                        members: NodeRange::EMPTY,
                    },
                ));
                brace_depth += delta;
                continue;
            }
            // Accumulate multi-line Solidity function headers (e.g. `function transfer(\n  address to\n) external returns (bool) {`)
            let full_fn_line: Option<(String, TextSpan)> =
                if let Some((mut buf, mut sig_span)) = pending_fn_sig.take() {
                    buf.push(' ');
                    buf.push_str(code);
                    sig_span.end_byte = span.end_byte;
                    sig_span.end_line = span.end_line;
                    if buf.contains('{') || buf.contains(';') {
                        Some((buf, sig_span))
                    } else {
                        pending_fn_sig = Some((buf, sig_span));
                        brace_depth += delta;
                        continue;
                    }
                } else if (code.starts_with("function ")
                    || code.starts_with("modifier ")
                    || code.starts_with("constructor(")
                    || code.starts_with("constructor "))
                    && !code.contains('{')
                    && !code.contains(';')
                {
                    pending_fn_sig = Some((code.to_owned(), span));
                    brace_depth += delta;
                    continue;
                } else {
                    None
                };

            let (fn_sig_text, fn_sig_span) = match full_fn_line {
                Some((ref s, sp)) => (s.as_str(), sp),
                None => (code, span),
            };

            if let Some((fname, is_external, is_payable)) = parse_sol_fn(fn_sig_text) {
                let mut anns = Vec::new();
                if is_external {
                    anns.push(make_tag_ann(
                        &mut arena,
                        fn_sig_span,
                        "sol:external",
                        &[&c.name],
                    ));
                }
                if is_payable {
                    anns.push(make_tag_ann(&mut arena, fn_sig_span, "sol:payable", &[]));
                }
                let enter_depth = brace_depth;
                brace_depth += delta;
                if !fn_sig_text.contains('{') || brace_depth <= enter_depth {
                    let f = ActiveFn {
                        name: fname.to_owned(),
                        span: fn_sig_span,
                        anns,
                        stmts: Vec::new(),
                        enter_depth,
                    };
                    c.members.push(finish_sol_fn(&mut arena, f));
                } else {
                    active_fn = Some(ActiveFn {
                        name: fname.to_owned(),
                        span: fn_sig_span,
                        anns,
                        stmts: Vec::new(),
                        enter_depth,
                    });
                }
                continue;
            }
        }

        let mut calls = Vec::new();
        collect_sol_calls(code, span, &mut arena, &mut calls);
        brace_depth += delta;

        if let Some(ref mut f) = active_fn {
            f.span.end_byte = span.end_byte;
            f.span.end_line = span.end_line;
            f.stmts.extend(calls);
            if brace_depth <= f.enter_depth {
                let finished = active_fn.take();
                if let Some(ff) = finished {
                    let fid = finish_sol_fn(&mut arena, ff);
                    if let Some(ref mut c) = active_contract {
                        c.members.push(fid);
                    } else {
                        doc_children.push(fid);
                    }
                }
            }
        } else if let Some(ref mut c) = active_contract {
            c.span.end_byte = span.end_byte;
            c.span.end_line = span.end_line;
            if brace_depth <= c.enter_depth {
                let finished = active_contract.take();
                if let Some(fc) = finished {
                    doc_children.push(finish_sol_contract(&mut arena, fc));
                }
            }
        }
    }

    if let Some(f) = active_fn.take() {
        let fid = finish_sol_fn(&mut arena, f);
        if let Some(ref mut c) = active_contract {
            c.members.push(fid);
        } else {
            doc_children.push(fid);
        }
    }
    if let Some(c) = active_contract.take() {
        doc_children.push(finish_sol_contract(&mut arena, c));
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

fn finish_sol_fn(arena: &mut UastArena, f: ActiveFn) -> NodeId {
    let ns = arena.intern_str(&f.name);
    let ann_range = arena.push_children(&f.anns);
    let body_id = if f.stmts.is_empty() {
        None
    } else {
        let range = arena.push_children(&f.stmts);
        let blk = arena.alloc(
            f.span,
            NodePayload::BlockStatement {
                statements: range,
                has_comment: false,
            },
        );
        arena.set_parents(range, blk);
        Some(blk)
    };
    let fid = arena.alloc(
        f.span,
        NodePayload::FunctionDeclaration {
            kind: FunctionSyntaxKind::Method,
            name: ns,
            receiver_type: SourceSlice::EMPTY,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: ann_range,
            parameters: NodeRange::EMPTY,
            return_type: None,
            body: body_id,
        },
    );
    arena.set_parents(ann_range, fid);
    if let Some(b) = body_id {
        arena.set_parent(b, fid);
    }
    fid
}

fn finish_sol_contract(arena: &mut UastArena, c: ActiveContract) -> NodeId {
    let ns = arena.intern_str(&c.name);
    let base_range = arena.push_children(&c.bases);
    let mem_range = arena.push_children(&c.members);
    let tid = arena.alloc(
        c.span,
        NodePayload::TypeDeclaration {
            kind: c.kind,
            name: ns,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: base_range,
            members: mem_range,
        },
    );
    arena.set_parents(base_range, tid);
    arena.set_parents(mem_range, tid);
    tid
}

fn make_tag_ann(arena: &mut UastArena, span: TextSpan, tag: &str, args: &[&str]) -> NodeId {
    let mut arg_ids = Vec::new();
    for &a in args {
        let s = arena.intern_str(a);
        arg_ids.push(arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: s,
            },
        ));
    }
    let range = arena.push_children(&arg_ids);
    let ts = arena.intern_str(tag);
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: ts,
            arguments: range,
        },
    );
    arena.set_parents(range, ann);
    ann
}

fn parse_sol_contract(code: &str) -> Option<(&str, TypeSyntaxKind, Vec<&str>)> {
    let rest_and_kind = if let Some(r) = code.strip_prefix("abstract contract ") {
        Some((r, TypeSyntaxKind::Class))
    } else if let Some(r) = code.strip_prefix("contract ") {
        Some((r, TypeSyntaxKind::Class))
    } else if let Some(r) = code.strip_prefix("interface ") {
        Some((r, TypeSyntaxKind::Interface))
    } else {
        code.strip_prefix("library ")
            .map(|r| (r, TypeSyntaxKind::Class))
    };
    let (rest, kind) = rest_and_kind?;
    let before_brace = rest.split('{').next().unwrap_or(rest).trim();
    let mut parts = before_brace.split_whitespace();
    let name = parts.next()?.trim();
    if name.is_empty() {
        return None;
    }
    let mut bases = Vec::new();
    if let Some((_, after_is)) = before_brace.split_once(" is ") {
        for b in after_is.split(',') {
            let bt = b.trim().split('(').next().unwrap_or("").trim();
            if !bt.is_empty() {
                bases.push(bt);
            }
        }
    }
    Some((name, kind, bases))
}

fn parse_after_kw<'a>(code: &'a str, kw: &str) -> Option<&'a str> {
    let rest = code.strip_prefix(kw)?;
    let name = rest.split(['(', '{', ' ', ';']).next()?.trim();
    (!name.is_empty()).then_some(name)
}

fn parse_sol_fn(code: &str) -> Option<(&str, bool, bool)> {
    let name = if let Some(rest) = code.strip_prefix("function ") {
        rest.split(['(', ' ']).next().unwrap_or("").trim()
    } else if let Some(rest) = code.strip_prefix("modifier ") {
        rest.split(['(', '{', ' ']).next().unwrap_or("").trim()
    } else if code.starts_with("constructor(") || code.starts_with("constructor ") {
        "constructor"
    } else if code.starts_with("receive(") {
        "receive"
    } else if code.starts_with("fallback(") {
        "fallback"
    } else {
        return None;
    };
    if name.is_empty() {
        return None;
    }
    let is_external = code.contains(" external") || code.contains(" public");
    let is_payable = code.contains(" payable");
    Some((name, is_external, is_payable))
}

fn collect_sol_calls(code: &str, span: TextSpan, arena: &mut UastArena, out: &mut Vec<NodeId>) {
    let bytes = code.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            while i < bytes.len() && bytes[i] != q {
                if bytes[i] == b'\\' {
                    i += 1;
                }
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
            if i < bytes.len()
                && bytes[i] == b'('
                && !matches!(
                    ident,
                    "if" | "for" | "while" | "require" | "assert" | "revert" | "return"
                        | "function" | "modifier" | "constructor" | "event" | "mapping"
                )
            {
                let (recv, meth) = match ident.rsplit_once('.') {
                    Some((r, m)) => (r, m),
                    None => ("", ident),
                };
                let r_s = if recv.is_empty() {
                    SourceSlice::EMPTY
                } else {
                    arena.intern_str(recv)
                };
                let m_s = arena.intern_str(meth);
                out.push(arena.alloc(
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
                        arguments: NodeRange::EMPTY,
                    },
                ));
            }
            continue;
        }
        i += 1;
    }
}

fn first_quoted(s: &str) -> Option<&str> {
    for (idx, ch) in s.char_indices() {
        if ch == '"' || ch == '\'' {
            let rest = &s[idx + 1..];
            let end = rest.find(ch)?;
            let v = rest[..end].trim();
            return (!v.is_empty()).then_some(v);
        }
    }
    None
}

fn strip_sol_comments(line: &str, in_block: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        if *in_block {
            if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                *in_block = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if let Some(q) = quote {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                out.push('\\');
                out.push(bytes[i + 1] as char);
                i += 2;
                continue;
            }
            if bytes[i] == q {
                quote = None;
            }
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            quote = Some(bytes[i]);
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if bytes[i] == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                break;
            }
            if bytes[i + 1] == b'*' {
                *in_block = true;
                i += 2;
                continue;
            }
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

fn brace_delta(code: &str) -> i32 {
    let mut d = 0i32;
    let mut quote: Option<u8> = None;
    for &b in code.as_bytes() {
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'{' => d += 1,
            b'}' => d -= 1,
            _ => {}
        }
    }
    d
}
