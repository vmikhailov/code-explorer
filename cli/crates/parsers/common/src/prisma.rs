//! Pure UAST Prisma schema parser (`.prisma`).
//!
//! Lowers `datasource`, `generator`, `model`, `view`, and `enum` blocks (with `@@map`,
//! field types, and `@relation` annotations) into canonical `UastArena` nodes.

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId, line_span, subslice_offset};
use ce_uast::{
    LiteralSyntaxKind, MemberSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice,
    SyntaxModifiers, TextSpan, TypeRefKind, TypeSyntaxKind, UastArena,
};

pub const ID: ParserId = ParserId("prisma");

/// Pure-Rust UAST Prisma schema parser (`.prisma`).
#[derive(Debug, Default, Clone, Copy)]
pub struct PrismaParser;

impl FileParser for PrismaParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["prisma"]
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::CONTRACT_SPEC
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let mut arena = UastArena::with_capacity((ctx.source.len() / 24).max(32));
        let (body, _) = ce_parser_sdk::strip_utf8_bom(ctx.source);
        let lines: Vec<&str> = body.split_inclusive('\n').collect();
        let mut children = Vec::new();
        let mut i = 0;

        while i < lines.len() {
            let trimmed = strip_line_comment(lines[i]).trim();
            if trimmed.is_empty() {
                i += 1;
                continue;
            }

            let mut tokens = trimmed.split_whitespace();
            let Some(kw) = tokens.next() else {
                i += 1;
                continue;
            };
            let Some(name_raw) = tokens.next() else {
                i += 1;
                continue;
            };
            let name = name_raw.trim_end_matches('{').trim();

            if matches!(kw, "datasource" | "generator" | "model" | "view" | "enum")
                && !name.is_empty()
            {
                let start_line = i as u32;
                let start_byte = subslice_offset(ctx.source, lines[i]);
                let mut depth = brace_delta(trimmed);
                let mut body_lines: Vec<(u32, &str)> = Vec::new();
                while depth > 0 && i + 1 < lines.len() {
                    i += 1;
                    let b = strip_line_comment(lines[i]).trim();
                    depth += brace_delta(b);
                    if !b.is_empty() && b != "}" {
                        body_lines.push((i as u32, b));
                    }
                }
                let end_line = i as u32;
                let end_byte = subslice_offset(ctx.source, lines[i]) + lines[i].len();
                let block_span = TextSpan {
                    start_byte: start_byte as u32,
                    end_byte: end_byte as u32,
                    start_line,
                    start_col: 0,
                    end_line,
                    end_col: 0,
                };
                let name_slice = slice_in(ctx.source, name);

                let tid = match kw {
                    "datasource" => {
                        lower_datasource(&mut arena, ctx.source, block_span, name_slice, &body_lines)
                    }
                    "generator" => lower_generator(&mut arena, block_span, name_slice),
                    "model" | "view" => lower_model_or_view(
                        &mut arena,
                        ctx.source,
                        block_span,
                        name_slice,
                        kw,
                        &body_lines,
                    ),
                    "enum" => lower_enum(&mut arena, ctx.source, block_span, name_slice, &body_lines),
                    _ => unreachable!(),
                };
                children.push(tid);
            }

            i += 1;
        }

        let range = arena.push_children(&children);
        let doc_span = TextSpan {
            start_byte: 0,
            end_byte: ctx.source.len() as u32,
            start_line: 0,
            start_col: 0,
            end_line: lines.len().saturating_sub(1) as u32,
            end_col: 0,
        };
        let doc = arena.alloc(doc_span, NodePayload::Document { children: range });
        arena.set_parents(range, doc);
        arena.root = Some(doc);
        Ok((arena, doc))
    }
}

fn lower_datasource(
    arena: &mut UastArena,
    src: &str,
    span: TextSpan,
    name_slice: SourceSlice,
    body_lines: &[(u32, &str)],
) -> NodeId {
    let mut provider_slice = None;
    let mut kv_ids = Vec::new();
    for &(lno, b) in body_lines {
        if let Some((k, v)) = b.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            let k_slice = slice_in(src, key);
            let v_unquoted = val.trim_matches('"');
            let v_slice = slice_in(src, v_unquoted);
            let lspan = line_span(k_slice.start as usize, v_slice.start as usize + v_slice.len as usize, lno);
            let lit = arena.alloc(
                lspan,
                NodePayload::LiteralExpression {
                    kind: LiteralSyntaxKind::String,
                    value: v_slice,
                },
            );
            let kv = arena.alloc(
                lspan,
                NodePayload::KeyValueExpression {
                    key: k_slice,
                    value: Some(lit),
                },
            );
            arena.set_parent(lit, kv);
            kv_ids.push(kv);
            if key == "provider" && !v_unquoted.is_empty() {
                provider_slice = Some(v_slice);
            }
        }
    }

    let ann_args = if let Some(ps) = provider_slice {
        let lit = arena.alloc(
            span,
            NodePayload::LiteralExpression {
                kind: LiteralSyntaxKind::String,
                value: ps,
            },
        );
        arena.push_children(&[lit])
    } else {
        NodeRange::EMPTY
    };
    let tag = arena.intern_str("prisma:datasource");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: ann_args,
        },
    );
    arena.set_parents(ann_args, ann);
    let annotations = arena.push_children(&[ann]);
    let members = arena.push_children(&kv_ids);

    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::ObjectSingleton,
            name: name_slice,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types: NodeRange::EMPTY,
            members,
        },
    );
    arena.set_parents(annotations, tid);
    arena.set_parents(members, tid);
    tid
}

fn lower_generator(arena: &mut UastArena, span: TextSpan, name_slice: SourceSlice) -> NodeId {
    let tag = arena.intern_str("prisma:generator");
    let ann = arena.alloc(
        span,
        NodePayload::Annotation {
            name: tag,
            arguments: NodeRange::EMPTY,
        },
    );
    let annotations = arena.push_children(&[ann]);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::ObjectSingleton,
            name: name_slice,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types: NodeRange::EMPTY,
            members: NodeRange::EMPTY,
        },
    );
    arena.set_parents(annotations, tid);
    tid
}

fn lower_model_or_view(
    arena: &mut UastArena,
    src: &str,
    span: TextSpan,
    name_slice: SourceSlice,
    kw: &str,
    body_lines: &[(u32, &str)],
) -> NodeId {
    let mut ann_ids = Vec::new();
    let kind_tag = arena.intern_str(if kw == "view" {
        "prisma:view"
    } else {
        "prisma:model"
    });
    ann_ids.push(arena.alloc(
        span,
        NodePayload::Annotation {
            name: kind_tag,
            arguments: NodeRange::EMPTY,
        },
    ));

    let mut member_ids = Vec::new();
    for &(lno, b) in body_lines {
        if let Some(rest) = b.strip_prefix("@@map") {
            if let Some(inner) = extract_quoted(rest) {
                let islice = slice_in(src, inner);
                let lspan = line_span(islice.start as usize, islice.start as usize + islice.len as usize, lno);
                let lit = arena.alloc(
                    lspan,
                    NodePayload::LiteralExpression {
                        kind: LiteralSyntaxKind::String,
                        value: islice,
                    },
                );
                let args = arena.push_children(&[lit]);
                let map_tag = arena.intern_str("prisma:map");
                let ann = arena.alloc(
                    lspan,
                    NodePayload::Annotation {
                        name: map_tag,
                        arguments: args,
                    },
                );
                arena.set_parents(args, ann);
                ann_ids.push(ann);
            }
            continue;
        }
        if b.starts_with("@@") {
            continue;
        }

        let mut fparts = b.split_whitespace();
        let Some(fname) = fparts.next() else {
            continue;
        };
        let Some(ftype_raw) = fparts.next() else {
            continue;
        };
        let ftype = ftype_raw.trim_end_matches(['?', '[', ']']);
        if fname.is_empty() || ftype.is_empty() {
            continue;
        }
        let fn_slice = slice_in(src, fname);
        let ft_slice = slice_in(src, ftype);
        let fspan = line_span(fn_slice.start as usize, subslice_offset(src, b) + b.len(), lno);

        let tr = arena.alloc(
            line_span(ft_slice.start as usize, ft_slice.start as usize + ft_slice.len as usize, lno),
            NodePayload::TypeReference {
                kind: TypeRefKind::Named,
                name: ft_slice,
                type_args: NodeRange::EMPTY,
            },
        );

        let field_anns = if b.contains("@relation") {
            let rel_tag = arena.intern_str("prisma:relation");
            let ann = arena.alloc(
                fspan,
                NodePayload::Annotation {
                    name: rel_tag,
                    arguments: NodeRange::EMPTY,
                },
            );
            arena.push_children(&[ann])
        } else {
            NodeRange::EMPTY
        };

        let mid = arena.alloc(
            fspan,
            NodePayload::MemberDeclaration {
                kind: MemberSyntaxKind::Field,
                name: fn_slice,
                modifiers: SyntaxModifiers::PUBLIC,
                type_ref: Some(tr),
                initializer: None,
                annotations: field_anns,
            },
        );
        arena.set_parent(tr, mid);
        arena.set_parents(field_anns, mid);
        member_ids.push(mid);
    }

    let annotations = arena.push_children(&ann_ids);
    let members = arena.push_children(&member_ids);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Class,
            name: name_slice,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations,
            base_types: NodeRange::EMPTY,
            members,
        },
    );
    arena.set_parents(annotations, tid);
    arena.set_parents(members, tid);
    tid
}

fn lower_enum(
    arena: &mut UastArena,
    src: &str,
    span: TextSpan,
    name_slice: SourceSlice,
    body_lines: &[(u32, &str)],
) -> NodeId {
    let mut member_ids = Vec::new();
    for &(lno, b) in body_lines {
        if b.starts_with("@@") {
            continue;
        }
        let Some(val) = b.split_whitespace().next() else {
            continue;
        };
        if !val.is_empty() {
            let vslice = slice_in(src, val);
            let lspan = line_span(vslice.start as usize, vslice.start as usize + vslice.len as usize, lno);
            member_ids.push(arena.alloc(
                lspan,
                NodePayload::MemberDeclaration {
                    kind: MemberSyntaxKind::EnumMember,
                    name: vslice,
                    modifiers: SyntaxModifiers::PUBLIC,
                    type_ref: None,
                    initializer: None,
                    annotations: NodeRange::EMPTY,
                },
            ));
        }
    }
    let members = arena.push_children(&member_ids);
    let tid = arena.alloc(
        span,
        NodePayload::TypeDeclaration {
            kind: TypeSyntaxKind::Enum,
            name: name_slice,
            modifiers: SyntaxModifiers::PUBLIC,
            annotations: NodeRange::EMPTY,
            base_types: NodeRange::EMPTY,
            members,
        },
    );
    arena.set_parents(members, tid);
    tid
}

#[inline]
fn slice_in(src: &str, sub: &str) -> SourceSlice {
    let off = subslice_offset(src, sub);
    SourceSlice::new(off, off + sub.len())
}

fn strip_line_comment(s: &str) -> &str {
    s.split("//").next().unwrap_or(s)
}

fn brace_delta(s: &str) -> i32 {
    let mut d = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for b in s.bytes() {
        if esc {
            esc = false;
            continue;
        }
        if in_str {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => d += 1,
            b'}' => d -= 1,
            _ => {}
        }
    }
    d
}

fn extract_quoted(s: &str) -> Option<&str> {
    let start = s.find('"')?;
    let end = s[start + 1..].find('"')?;
    let inner = &s[start + 1..start + 1 + end];
    (!inner.is_empty()).then_some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prisma_datasource_models_and_json_default_braces() {
        let src = r#"
datasource db {
  provider = "postgresql"
  url      = env("DATABASE_URL")
}

model User {
  id       String @id
  metadata Json   @default("{}")
  posts    Post[] @relation("UserPosts")
  @@map("users")
}

model Post {
  id     String @id
  author User   @relation("UserPosts", fields: [authorId], references: [id])
  authorId String
}
"#;
        let ctx = ParseContext::new("prisma/schema.prisma", src);
        let (arena, root) = PrismaParser.parse_to_uast(&ctx).expect("parse prisma");
        let mut type_names = Vec::new();
        arena.walk_preorder_pruning(root, |id| {
            if let Some(n) = arena.get(id)
                && let NodePayload::TypeDeclaration { name, .. } = &n.payload
            {
                type_names.push(arena.slice_trimmed(*name, src).to_owned());
            }
            true
        });
        assert_eq!(type_names, vec!["db", "User", "Post"]);
    }
}
