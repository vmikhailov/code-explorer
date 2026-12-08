//! Pure-Rust parser for Prisma schema files (`.prisma`).
//!
//! Extracts `datasource` blocks (`Database`), `model` / `view` blocks (`Table`, honoring
//! `@@map("...")` physical table names) with field members (`Member`) and `@relation`
//! foreign-key references (`DependsOn`), and `enum` blocks (`Type`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, ExtractedEdge, ExtractedNode, LanguageParser, ParseContext,
    ParseResult, ParsedFile, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;

/// Pure-Rust Prisma schema parser (`.prisma`).
#[derive(Debug, Default, Clone, Copy)]
pub struct PrismaParser;

impl LanguageParser for PrismaParser {
    fn name(&self) -> &'static str {
        "prisma"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["prisma"]
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let mut seen_nodes: FxHashSet<String> = FxHashSet::default();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();

        let lines: Vec<&str> = ctx.source.lines().collect();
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

            if matches!(kw, "datasource" | "model" | "view" | "enum") && !name.is_empty() {
                let start_line = i as u32 + 1;
                let mut depth = brace_delta(trimmed);
                let mut body_lines: Vec<(u32, &str)> = Vec::new();
                while depth > 0 && i + 1 < lines.len() {
                    i += 1;
                    let b = strip_line_comment(lines[i]).trim();
                    depth += brace_delta(b);
                    if !b.is_empty() && b != "}" {
                        body_lines.push((i as u32 + 1, b));
                    }
                }
                let end_line = i as u32 + 1;

                match kw {
                    "datasource" => {
                        let mut provider = "database";
                        for &(_, b) in &body_lines {
                            if let Some(rest) = b.strip_prefix("provider")
                                && let Some((_, val)) = rest.split_once('=')
                            {
                                let p = val.trim().trim_matches('"');
                                if !p.is_empty() {
                                    provider = p;
                                }
                            }
                        }
                        let db_id = ids::database_id(provider, name);
                        if seen_nodes.insert(db_id.clone()) {
                            pf.add_node(
                                ExtractedNode::new(&db_id, NodeKind::Database, name)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("prisma")
                                    .with_line_range(start_line, end_line)
                                    .with_prop("engine", json!(provider)),
                            );
                        }
                        add_edge_once(
                            &mut pf,
                            &mut seen_edges,
                            &file_id,
                            &db_id,
                            RelationshipKind::Contains,
                        );
                    }
                    "model" | "view" => {
                        let mut mapped_name = name;
                        for &(_, b) in &body_lines {
                            if let Some(rest) = b.strip_prefix("@@map")
                                && let Some(inner) = extract_quoted(rest)
                            {
                                mapped_name = inner;
                            }
                        }
                        let tbl_id = ids::table_id(mapped_name);
                        if seen_nodes.insert(tbl_id.clone()) {
                            pf.add_node(
                                ExtractedNode::new(&tbl_id, NodeKind::Table, mapped_name)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("prisma")
                                    .with_symbol(name)
                                    .with_line_range(start_line, end_line)
                                    .with_prop("orm", json!("prisma"))
                                    .with_prop("model_name", json!(name)),
                            );
                        }
                        add_edge_once(
                            &mut pf,
                            &mut seen_edges,
                            &file_id,
                            &tbl_id,
                            RelationshipKind::Contains,
                        );

                        for &(fline, b) in &body_lines {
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
                            let mem_id = ids::member_id(ctx.file_path, &format!("{name}.{fname}"));
                            if seen_nodes.insert(mem_id.clone()) {
                                pf.add_node(
                                    ExtractedNode::new(&mem_id, NodeKind::Member, fname)
                                        .with_path(ctx.file_path)
                                        .with_file_path(ctx.file_path)
                                        .with_language("prisma")
                                        .with_line_range(fline, fline)
                                        .with_prop("type", json!(ftype)),
                                );
                            }
                            add_edge_once(
                                &mut pf,
                                &mut seen_edges,
                                &tbl_id,
                                &mem_id,
                                RelationshipKind::Contains,
                            );
                            if b.contains("@relation") && !is_prisma_scalar(ftype) {
                                pf.add_unresolved(
                                    UnresolvedRef::new(&tbl_id, ftype, RelationshipKind::DependsOn)
                                        .with_line(fline),
                                );
                            }
                        }
                    }
                    "enum" => {
                        let type_id = ids::type_id(ctx.file_path, name);
                        if seen_nodes.insert(type_id.clone()) {
                            pf.add_node(
                                ExtractedNode::new(&type_id, NodeKind::Type, name)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("prisma")
                                    .with_symbol(name)
                                    .with_line_range(start_line, end_line)
                                    .with_prop("type_kind", json!("enum")),
                            );
                        }
                        add_edge_once(
                            &mut pf,
                            &mut seen_edges,
                            &file_id,
                            &type_id,
                            RelationshipKind::Contains,
                        );
                    }
                    _ => {}
                }
            }

            i += 1;
        }

        Ok(pf)
    }
}

fn strip_line_comment(s: &str) -> &str {
    s.split("//").next().unwrap_or(s)
}

fn brace_delta(s: &str) -> i32 {
    let mut d = 0i32;
    for b in s.bytes() {
        if b == b'{' {
            d += 1;
        } else if b == b'}' {
            d -= 1;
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

fn is_prisma_scalar(t: &str) -> bool {
    matches!(
        t,
        "String" | "Boolean" | "Int" | "BigInt" | "Float" | "Decimal" | "DateTime" | "Json" | "Bytes"
    )
}

fn add_edge_once(
    pf: &mut ParsedFile,
    seen: &mut FxHashSet<(String, String, RelationshipKind)>,
    from: &str,
    to: &str,
    kind: RelationshipKind,
) {
    if seen.insert((from.to_owned(), to.to_owned(), kind)) {
        pf.add_edge(ExtractedEdge::new(from, to, kind));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prisma_datasource_models_relations_and_enums() {
        let src = r#"
datasource db {
  provider = "postgresql"
  url      = env("DATABASE_URL")
}

enum Role {
  USER
  ADMIN
}

model User {
  id    Int    @id @default(autoincrement())
  email String @unique
  role  Role   @default(USER)
  @@map("users")
}

model Order {
  id     Int  @id
  userId Int
  user   User @relation(fields: [userId], references: [id])
}
"#;
        let ctx = ParseContext::new("prisma/schema.prisma", src);
        let pf = PrismaParser.parse(&ctx).expect("Prisma parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Database && n.name == "db"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "users"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Table && n.name == "Order"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Type && n.name == "Role"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "User"));
    }
}
