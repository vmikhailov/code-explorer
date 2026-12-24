//! Pure UAST IBM JCL mainframe job parser (`.jcl`) — zero `std::fs`.
//!
//! Lowers:
//! - `//JOBNAME JOB ...` -> `TypeDeclaration` (`Annotation("jcl:job", [jobname])`)
//! - `//PROCNAME PROC ...` -> `FunctionDeclaration` (`Annotation("jcl:proc", [procname])`)
//! - `//STEP EXEC PGM=<prog>` / `//STEP EXEC [PROC=]<proc>` -> `FunctionDeclaration` +
//!   `CallExpression` + `ImportDeclaration` linking to COBOL/utility programs
//! - `//DDNAME DD DSN=<dataset>,DISP=...` -> `MemberDeclaration` (`Annotation("jcl:dd", [dsn, disp])`) +
//!   `ImportDeclaration` for non-dummy datasets
//! - `// JCLLIB ORDER=(...)` / `// INCLUDE MEMBER=...` -> `ImportDeclaration`

use ce_parser_sdk::{
    ExtractionContext, ExtractionPolicy, FileParser, ParseContext, ParseResult, ParserId,
    is_test_file_path, line_span, strip_utf8_bom,
};
use ce_uast::{
    CallSyntaxKind, CallValueSemantics, FunctionSyntaxKind, LiteralSyntaxKind, MemberSyntaxKind,
    NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers, TextSpan, TypeSyntaxKind,
    UastArena,
};

pub const ID: ParserId = ParserId("jcl");

#[derive(Debug, Default, Clone, Copy)]
pub struct JclParser;

impl FileParser for JclParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["jcl"]
    }

    #[inline]
    fn extraction_policy(&self, _ctx: &ExtractionContext<'_>) -> ExtractionPolicy {
        ExtractionPolicy::INFRA_DECLARATIVE
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        is_test_file_path(rel_path)
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        Ok(parse_jcl_to_uast(ctx.source))
    }
}

#[derive(Debug)]
struct JclJob {
    name: String,
    span: TextSpan,
    members: Vec<NodeId>,
}

#[derive(Debug)]
struct JclLogicalStmt {
    name: String,
    op: String,
    operands: String,
    span: TextSpan,
}

pub(crate) fn parse_jcl_to_uast(source: &str) -> (UastArena, NodeId) {
    let mut arena = UastArena::with_capacity((source.len() / 32).max(24));
    let (body, base_off) = strip_utf8_bom(source);
    let stmts = collect_jcl_statements(body, base_off);

    let mut top_kids = Vec::new();
    let mut current_job: Option<JclJob> = None;

    for stmt in stmts {
        let op_up = stmt.op.to_ascii_uppercase();
        match op_up.as_str() {
            "JOB" => {
                if let Some(job) = current_job.take() {
                    top_kids.push(flush_jcl_job(&mut arena, job));
                }
                let jname = if stmt.name.is_empty() {
                    "UNNAMED_JOB".to_owned()
                } else {
                    stmt.name
                };
                current_job = Some(JclJob {
                    name: jname,
                    span: stmt.span,
                    members: Vec::new(),
                });
            }
            "PROC" => {
                let pname = if stmt.name.is_empty() {
                    "UNNAMED_PROC"
                } else {
                    stmt.name.as_str()
                };
                let ns = arena.intern_str(pname);
                let ann = make_ann(&mut arena, stmt.span, "jcl:proc", &[pname]);
                let anns = arena.push_children(&[ann]);
                let fn_id = arena.alloc(
                    stmt.span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Function,
                        name: ns,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: anns,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: None,
                    },
                );
                arena.set_parents(anns, fn_id);
                push_job_or_top(&mut current_job, &mut top_kids, fn_id);
            }
            "EXEC" => {
                let step_name = if stmt.name.is_empty() {
                    "STEP"
                } else {
                    stmt.name.as_str()
                };
                let (exec_kind, target) = parse_exec_target(&stmt.operands);
                let mut calls = Vec::new();
                if !target.is_empty() {
                    let ms = arena.intern_str(target);
                    calls.push(arena.alloc(
                        stmt.span,
                        NodePayload::CallExpression {
                            kind: CallSyntaxKind::Function,
                            semantics: CallValueSemantics::None,
                            callee: None,
                            receiver: SourceSlice::EMPTY,
                            method: ms,
                            arguments: NodeRange::EMPTY,
                        },
                    ));
                    // Emit ImportDeclaration to link step target (COBOL program / PROC)
                    let is_src = arena.intern_str(target);
                    push_job_or_top(
                        &mut current_job,
                        &mut top_kids,
                        arena.alloc(
                            stmt.span,
                            NodePayload::ImportDeclaration {
                                source: is_src,
                                alias: SourceSlice::EMPTY,
                                modifiers: SyntaxModifiers::NONE,
                                is_reexport: false,
                                is_wildcard: false,
                                specifiers: NodeRange::EMPTY,
                            },
                        ),
                    );
                }
                let body_node = if calls.is_empty() {
                    None
                } else {
                    let stmts = arena.push_children(&calls);
                    let blk = arena.alloc(
                        stmt.span,
                        NodePayload::BlockStatement {
                            statements: stmts,
                            has_comment: false,
                        },
                    );
                    arena.set_parents(stmts, blk);
                    Some(blk)
                };
                let ann = make_ann(&mut arena, stmt.span, "jcl:exec", &[exec_kind, target]);
                let anns = arena.push_children(&[ann]);
                let ns = arena.intern_str(step_name);
                let fn_id = arena.alloc(
                    stmt.span,
                    NodePayload::FunctionDeclaration {
                        kind: FunctionSyntaxKind::Method,
                        name: ns,
                        receiver_type: SourceSlice::EMPTY,
                        modifiers: SyntaxModifiers::PUBLIC,
                        annotations: anns,
                        parameters: NodeRange::EMPTY,
                        return_type: None,
                        body: body_node,
                    },
                );
                arena.set_parents(anns, fn_id);
                if let Some(b) = body_node {
                    arena.set_parent(b, fn_id);
                }
                push_job_or_top(&mut current_job, &mut top_kids, fn_id);
            }
            "DD" => {
                let dd_name = if stmt.name.is_empty() {
                    "UNNAMED_DD"
                } else {
                    stmt.name.as_str()
                };
                let dsn = extract_jcl_param(&stmt.operands, "DSN")
                    .or_else(|| extract_jcl_param(&stmt.operands, "DSNAME"))
                    .unwrap_or("");
                let disp = extract_jcl_param(&stmt.operands, "DISP").unwrap_or("");
                let ann = make_ann(&mut arena, stmt.span, "jcl:dd", &[dsn, disp]);
                let anns = arena.push_children(&[ann]);
                let ns = arena.intern_str(dd_name);
                let mem = arena.alloc(
                    stmt.span,
                    NodePayload::MemberDeclaration {
                        kind: MemberSyntaxKind::Field,
                        name: ns,
                        modifiers: SyntaxModifiers::PUBLIC,
                        type_ref: None,
                        initializer: None,
                        annotations: anns,
                    },
                );
                arena.set_parents(anns, mem);
                push_job_or_top(&mut current_job, &mut top_kids, mem);

                if !dsn.is_empty()
                    && !dsn.eq_ignore_ascii_case("NULLFILE")
                    && !dsn.starts_with("&&")
                {
                    let ds = arena.intern_str(dsn);
                    push_job_or_top(
                        &mut current_job,
                        &mut top_kids,
                        arena.alloc(
                            stmt.span,
                            NodePayload::ImportDeclaration {
                                source: ds,
                                alias: SourceSlice::EMPTY,
                                modifiers: SyntaxModifiers::NONE,
                                is_reexport: false,
                                is_wildcard: false,
                                specifiers: NodeRange::EMPTY,
                            },
                        ),
                    );
                }
            }
            "JCLLIB" => {
                if let Some(order) = extract_jcl_param(&stmt.operands, "ORDER") {
                    for lib in order.trim_matches(['(', ')']).split(',') {
                        let clean = lib.trim();
                        if !clean.is_empty() {
                            let ls = arena.intern_str(clean);
                            push_job_or_top(
                                &mut current_job,
                                &mut top_kids,
                                arena.alloc(
                                    stmt.span,
                                    NodePayload::ImportDeclaration {
                                        source: ls,
                                        alias: SourceSlice::EMPTY,
                                        modifiers: SyntaxModifiers::NONE,
                                        is_reexport: false,
                                        is_wildcard: false,
                                        specifiers: NodeRange::EMPTY,
                                    },
                                ),
                            );
                        }
                    }
                }
            }
            "INCLUDE" => {
                if let Some(member) = extract_jcl_param(&stmt.operands, "MEMBER") {
                    let ms = arena.intern_str(member);
                    push_job_or_top(
                        &mut current_job,
                        &mut top_kids,
                        arena.alloc(
                            stmt.span,
                            NodePayload::ImportDeclaration {
                                source: ms,
                                alias: SourceSlice::EMPTY,
                                modifiers: SyntaxModifiers::NONE,
                                is_reexport: false,
                                is_wildcard: false,
                                specifiers: NodeRange::EMPTY,
                            },
                        ),
                    );
                }
            }
            _ => {}
        }
    }

    if let Some(job) = current_job.take() {
        top_kids.push(flush_jcl_job(&mut arena, job));
    }

    let line_count = body.lines().count().max(1) as u32;
    let children = arena.push_children(&top_kids);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: line_count.saturating_sub(1),
        end_col: 0,
    };
    let root = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, root);
    arena.root = Some(root);
    (arena, root)
}

fn push_job_or_top(job: &mut Option<JclJob>, top_kids: &mut Vec<NodeId>, node: NodeId) {
    if let Some(j) = job.as_mut() {
        j.members.push(node);
    } else {
        top_kids.push(node);
    }
}

fn flush_jcl_job(arena: &mut UastArena, job: JclJob) -> NodeId {
    let ann = make_ann(arena, job.span, "jcl:job", &[&job.name]);
    let anns = arena.push_children(&[ann]);
    let mems = arena.push_children(&job.members);
    let ns = arena.intern_str(&job.name);
    let ty = arena.alloc(
        job.span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: ns,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: anns,
            base_types: NodeRange::EMPTY,
            members: mems,
        },
    );
    arena.set_parents(anns, ty);
    arena.set_parents(mems, ty);
    ty
}

fn collect_jcl_statements(body: &str, base_off: usize) -> Vec<JclLogicalStmt> {
    let mut out = Vec::new();
    let mut cur_off = base_off;
    let mut in_sysin = false;
    let mut active: Option<JclLogicalStmt> = None;
    let mut expect_continuation = false;

    for (idx, raw) in body.split_inclusive('\n').enumerate() {
        let line0 = idx as u32;
        let line_len = raw.len();
        let trimmed_end = raw.trim_end_matches(['\r', '\n']);
        // Strip 80-column card sequence numbers (cols 73..=80 all ASCII digits)
        let card = if trimmed_end.len() >= 80
            && trimmed_end.is_char_boundary(72)
            && trimmed_end.as_bytes()[72..80].iter().all(u8::is_ascii_digit)
        {
            trimmed_end[..72].trim_end()
        } else {
            trimmed_end
        };

        if card.starts_with("/*") {
            in_sysin = false;
            cur_off += line_len;
            continue;
        }
        if !card.starts_with("//") {
            // Inline SYSIN data line
            cur_off += line_len;
            continue;
        }
        if in_sysin {
            in_sysin = false;
        }
        if card.starts_with("//*") || card.trim() == "//" {
            cur_off += line_len;
            continue;
        }

        let sp = line_span(cur_off, cur_off + line_len, line0);
        let after_slashes = &card[2..];

        // Continuation line: `//   more_operands` (starts with whitespace after `//`)
        if expect_continuation && after_slashes.starts_with([' ', '\t']) {
            let cont_part = strip_jcl_inline_comment(after_slashes.trim_start());
            if let Some(st) = active.as_mut() {
                st.operands.push_str(cont_part);
                st.span.end_byte = sp.end_byte;
                st.span.end_line = sp.end_line;
                expect_continuation = ends_with_unquoted_comma(cont_part);
                if !expect_continuation && let Some(finished) = active.take() {
                    out.push(finished);
                }
            }
            cur_off += line_len;
            continue;
        }

        if let Some(finished) = active.take() {
            out.push(finished);
        }

        let (name_part, rest) = if after_slashes.starts_with([' ', '\t']) {
            ("", after_slashes.trim_start())
        } else {
            let end_n = after_slashes
                .find([' ', '\t'])
                .unwrap_or(after_slashes.len());
            (&after_slashes[..end_n], after_slashes[end_n..].trim_start())
        };

        let op_end = rest.find([' ', '\t']).unwrap_or(rest.len());
        let op = &rest[..op_end];
        let operands_raw = rest[op_end..].trim_start();
        let operands = strip_jcl_inline_comment(operands_raw);

        if operands.trim() == "*" || operands.trim().eq_ignore_ascii_case("DATA") {
            in_sysin = true;
        }

        expect_continuation = ends_with_unquoted_comma(operands);
        let stmt = JclLogicalStmt {
            name: name_part.to_owned(),
            op: op.to_owned(),
            operands: operands.to_owned(),
            span: sp,
        };
        if expect_continuation {
            active = Some(stmt);
        } else {
            out.push(stmt);
        }
        cur_off += line_len;
    }

    if let Some(finished) = active.take() {
        out.push(finished);
    }
    out
}

fn strip_jcl_inline_comment(s: &str) -> &str {
    // In JCL operands, a space outside single quotes begins an inline comment
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut in_sq = false;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            in_sq = !in_sq;
        } else if !in_sq && (bytes[i] == b' ' || bytes[i] == b'\t') {
            return &s[..i];
        }
        i += 1;
    }
    s
}

fn ends_with_unquoted_comma(s: &str) -> bool {
    s.trim_end().ends_with(',')
}

fn parse_exec_target(operands: &str) -> (&'static str, &str) {
    if let Some(pgm) = extract_jcl_param(operands, "PGM") {
        return ("pgm", pgm);
    }
    if let Some(proc_name) = extract_jcl_param(operands, "PROC") {
        return ("proc", proc_name);
    }
    // Positional proc name: first token before `,` without `=`
    let first = operands.split(',').next().unwrap_or("").trim();
    if !first.is_empty() && !first.contains('=') {
        return ("proc", first);
    }
    ("exec", "")
}

fn extract_jcl_param<'a>(operands: &'a str, key: &str) -> Option<&'a str> {
    let bytes = operands.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let start = i;
        let mut paren = 0usize;
        let mut in_sq = false;
        while i < bytes.len() {
            if bytes[i] == b'\'' {
                in_sq = !in_sq;
            } else if !in_sq {
                if bytes[i] == b'(' {
                    paren += 1;
                } else if bytes[i] == b')' {
                    paren = paren.saturating_sub(1);
                } else if bytes[i] == b',' && paren == 0 {
                    break;
                }
            }
            i += 1;
        }
        let item = operands[start..i].trim();
        if let Some((k, v)) = item.split_once('=')
            && k.trim().eq_ignore_ascii_case(key)
        {
            return Some(v.trim().trim_matches('\''));
        }
        if i < bytes.len() && bytes[i] == b',' {
            i += 1;
        }
    }
    None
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
    fn parses_jcl_jobs_steps_programs_procs_and_dd_datasets() {
        let src = r#"//CBACT01C JOB 'ACCOUNT',CLASS=A,NOTIFY=&SYSUID
//* Run COBOL account batch program
//JCLLIB   JCLLIB ORDER=(AWS.M2.CARDDEMO.PROCLIB)
//STEP01   EXEC PGM=CBACT01C,
//         PARM='20261224'
//ACCTFILE DD DSN=AWS.M2.CARDDEMO.ACCTDATA.VSAM.KSDS,
//         DISP=SHR
//SYSOUT   DD SYSOUT=*
//STEP02   EXEC PROC=REPROPROC
"#;
        let (arena, _) = JclParser
            .parse_to_uast(&ParseContext::new("jcl/CBACT01C.jcl", src))
            .expect("parse jcl");

        let types: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::TypeDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert_eq!(types, vec!["CBACT01C"]);

        let fns: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::FunctionDeclaration { name, .. } => Some(arena.slice_str(*name, src)),
                _ => None,
            })
            .collect();
        assert!(fns.contains(&"STEP01"));
        assert!(fns.contains(&"STEP02"));

        let calls: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::CallExpression { method, .. } => Some(arena.slice_str(*method, src)),
                _ => None,
            })
            .collect();
        assert!(calls.contains(&"CBACT01C"));
        assert!(calls.contains(&"REPROPROC"));

        let imports: Vec<_> = arena
            .nodes
            .iter()
            .filter_map(|n| match &n.payload {
                NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_str(*source, src)),
                _ => None,
            })
            .collect();
        assert!(imports.contains(&"AWS.M2.CARDDEMO.PROCLIB"));
        assert!(imports.contains(&"CBACT01C"));
        assert!(imports.contains(&"AWS.M2.CARDDEMO.ACCTDATA.VSAM.KSDS"));
        assert!(imports.contains(&"REPROPROC"));
    }
}
