use super::*;

/// Dedicated parser for GraphQL SDL schemas and executable operation documents (`.graphql`, `.gql`).
#[derive(Debug, Default, Clone, Copy)]
pub struct GraphQLParser;

impl GraphQLParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl LanguageParser for GraphQLParser {
    fn name(&self) -> &'static str {
        "graphql"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["graphql", "gql"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        let file_id = ctx.file_id();
        pf.add_node(extract_file_node(ctx, self.name()));

        if ctx.source.trim().is_empty() || is_test_file_path(ctx.file_path) {
            return Ok(pf);
        }

        let project_name = ctx.project_name.unwrap_or("default");
        let tokens = tokenize_graphql(ctx.source);
        parse_graphql_tokens(&tokens, ctx.file_path, project_name, &file_id, &mut pf);

        Ok(pf)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GqlTok<'a> {
    Name(&'a str),
    LBrace,
    RBrace,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Colon,
    At,
    Bang,
    Eq,
    Pipe,
    Amp,
    Spread,
}

#[derive(Debug, Clone)]
struct GqlToken<'a> {
    kind: GqlTok<'a>,
    line: u32,
}

fn tokenize_graphql(source: &str) -> Vec<GqlToken<'_>> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line: u32 = 1;
    let mut out = Vec::with_capacity(len / 8);

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' | b',' => i += 1,
            b'\n' => {
                line += 1;
                i += 1;
            }
            // Line comment
            b'#' => {
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            // String or block string (`"""..."""` or `"..."`)
            b'"' => {
                if i + 2 < len && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
                    i += 3;
                    while i < len {
                        if bytes[i] == b'\n' {
                            line += 1;
                        }
                        if i + 2 < len
                            && bytes[i] == b'"'
                            && bytes[i + 1] == b'"'
                            && bytes[i + 2] == b'"'
                        {
                            i += 3;
                            break;
                        }
                        i += 1;
                    }
                } else {
                    i += 1;
                    while i < len {
                        if bytes[i] == b'\\' && i + 1 < len {
                            i += 2;
                            continue;
                        }
                        if bytes[i] == b'"' {
                            i += 1;
                            break;
                        }
                        if bytes[i] == b'\n' {
                            line += 1;
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                }
            }
            b'{' => {
                out.push(GqlToken { kind: GqlTok::LBrace, line });
                i += 1;
            }
            b'}' => {
                out.push(GqlToken { kind: GqlTok::RBrace, line });
                i += 1;
            }
            b'(' => {
                out.push(GqlToken { kind: GqlTok::LParen, line });
                i += 1;
            }
            b')' => {
                out.push(GqlToken { kind: GqlTok::RParen, line });
                i += 1;
            }
            b'[' => {
                out.push(GqlToken { kind: GqlTok::LBracket, line });
                i += 1;
            }
            b']' => {
                out.push(GqlToken { kind: GqlTok::RBracket, line });
                i += 1;
            }
            b':' => {
                out.push(GqlToken { kind: GqlTok::Colon, line });
                i += 1;
            }
            b'@' => {
                out.push(GqlToken { kind: GqlTok::At, line });
                i += 1;
            }
            b'!' => {
                out.push(GqlToken { kind: GqlTok::Bang, line });
                i += 1;
            }
            b'=' => {
                out.push(GqlToken { kind: GqlTok::Eq, line });
                i += 1;
            }
            b'|' => {
                out.push(GqlToken { kind: GqlTok::Pipe, line });
                i += 1;
            }
            b'&' => {
                out.push(GqlToken { kind: GqlTok::Amp, line });
                i += 1;
            }
            b'.' if i + 2 < len && bytes[i + 1] == b'.' && bytes[i + 2] == b'.' => {
                out.push(GqlToken { kind: GqlTok::Spread, line });
                i += 3;
            }
            _ if b.is_ascii_alphabetic() || b == b'_' => {
                let start = i;
                i += 1;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if let Some(name) = source.get(start..i) {
                    out.push(GqlToken {
                        kind: GqlTok::Name(name),
                        line,
                    });
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn parse_graphql_tokens(
    tokens: &[GqlToken<'_>],
    file_path: &str,
    project_name: &str,
    file_id: &str,
    pf: &mut ParsedFile,
) {
    let mut i = 0usize;
    let len = tokens.len();
    let mut seen_types: FxHashSet<String> = FxHashSet::default();
    let mut op_index: FxHashMap<&str, usize> = FxHashMap::default();

    while i < len {
        let tok = &tokens[i];
        let GqlTok::Name(mut kw) = tok.kind else {
            i += 1;
            continue;
        };
        let start_line = tok.line;

        // Handle `extend type Query { ... }`
        if kw == "extend" && i + 1 < len
            && let GqlTok::Name(next_kw) = tokens[i + 1].kind {
                kw = next_kw;
                i += 1;
            }

        match kw {
            "type" | "input" | "interface" | "enum" => {
                let type_kind = kw;
                i += 1;
                let Some(GqlTok::Name(type_name)) = tokens.get(i).map(|t| &t.kind) else {
                    continue;
                };
                let type_name = *type_name;
                i += 1;

                // Optional `implements A & B`
                let mut implements_list: Vec<&str> = Vec::new();
                if matches!(tokens.get(i).map(|t| &t.kind), Some(GqlTok::Name("implements"))) {
                    i += 1;
                    while i < len {
                        match tokens[i].kind {
                            GqlTok::Amp => i += 1,
                            GqlTok::Name(iface) => {
                                implements_list.push(iface);
                                i += 1;
                            }
                            _ => break,
                        }
                    }
                }

                // Skip directives before `{`
                while i < len && !matches!(tokens[i].kind, GqlTok::LBrace) {
                    if matches!(tokens[i].kind, GqlTok::LParen) {
                        i = skip_balanced(tokens, i, GqlTok::LParen, GqlTok::RParen);
                    } else if matches!(
                        tokens[i].kind,
                        GqlTok::Name(
                            "type"
                                | "input"
                                | "interface"
                                | "enum"
                                | "union"
                                | "scalar"
                                | "query"
                                | "mutation"
                                | "subscription"
                                | "extend"
                        )
                    ) {
                        break;
                    } else {
                        i += 1;
                    }
                }

                let (end_line, body_range) = if i < len && tokens[i].kind == GqlTok::LBrace {
                    let body_start = i + 1;
                    let after_brace = skip_balanced(tokens, i, GqlTok::LBrace, GqlTok::RBrace);
                    let end = tokens
                        .get(after_brace.saturating_sub(1))
                        .map(|t| t.line)
                        .unwrap_or(start_line);
                    i = after_brace;
                    (end, Some((body_start, after_brace.saturating_sub(1))))
                } else {
                    (start_line, None)
                };

                let tid = ids::type_id(file_path, type_name);
                if seen_types.insert(tid.clone()) {
                    pf.add_node(
                        ExtractedNode::new(&tid, NodeKind::Type, type_name)
                            .with_path(file_path)
                            .with_file_path(file_path)
                            .with_language("graphql")
                            .with_line_range(start_line, end_line)
                            .with_prop("type_kind", json!(type_kind)),
                    );
                    pf.add_edge(ExtractedEdge::new(file_id, &tid, RelationshipKind::Contains));
                    pf.add_edge(ExtractedEdge::new(
                        file_id,
                        &tid,
                        RelationshipKind::DeclaresType,
                    ));
                }

                for iface in implements_list {
                    pf.add_unresolved(
                        UnresolvedRef::new(&tid, iface, RelationshipKind::Implements)
                            .with_line(start_line),
                    );
                }

                if let Some((b_start, b_end)) = body_range {
                    let is_root_op = type_kind == "type"
                        && matches!(type_name, "Query" | "Mutation" | "Subscription");
                    if type_kind == "enum" {
                        extract_graphql_enum_values(
                            &tokens[b_start..b_end],
                            file_path,
                            type_name,
                            &tid,
                            pf,
                        );
                    } else {
                        extract_graphql_type_fields(
                            &tokens[b_start..b_end],
                            file_path,
                            project_name,
                            file_id,
                            type_name,
                            &tid,
                            is_root_op,
                            pf,
                        );
                    }
                }
            }

            "union" | "scalar" => {
                let type_kind = kw;
                i += 1;
                if let Some(GqlTok::Name(type_name)) = tokens.get(i).map(|t| &t.kind) {
                    let tid = ids::type_id(file_path, type_name);
                    if seen_types.insert(tid.clone()) {
                        pf.add_node(
                            ExtractedNode::new(&tid, NodeKind::Type, *type_name)
                                .with_path(file_path)
                                .with_file_path(file_path)
                                .with_language("graphql")
                                .with_line_range(start_line, start_line)
                                .with_prop("type_kind", json!(type_kind)),
                        );
                        pf.add_edge(ExtractedEdge::new(
                            file_id,
                            &tid,
                            RelationshipKind::DeclaresType,
                        ));
                    }
                    i += 1;
                }
            }

            // Executable operations: `query GetUser { user { id } }`
            "query" | "mutation" | "subscription" => {
                let op_type = match kw {
                    "mutation" => "Mutation",
                    "subscription" => "Subscription",
                    _ => "Query",
                };
                i += 1;
                let op_name = if let Some(GqlTok::Name(n)) = tokens.get(i).map(|t| &t.kind) {
                    i += 1;
                    (*n).to_owned()
                } else {
                    let count = op_index.entry(op_type).or_insert(0);
                    *count += 1;
                    format!("Anonymous{op_type}_{start_line}")
                };

                // Skip variable definitions `($id: ID!)` and directives until `{`
                while i < len && !matches!(tokens[i].kind, GqlTok::LBrace) {
                    if matches!(tokens[i].kind, GqlTok::LParen) {
                        i = skip_balanced(tokens, i, GqlTok::LParen, GqlTok::RParen);
                    } else {
                        i += 1;
                    }
                }
                if i < len && tokens[i].kind == GqlTok::LBrace {
                    let body_start = i + 1;
                    let after_brace = skip_balanced(tokens, i, GqlTok::LBrace, GqlTok::RBrace);
                    let end_line = tokens
                        .get(after_brace.saturating_sub(1))
                        .map(|t| t.line)
                        .unwrap_or(start_line);
                    let root_fields =
                        extract_graphql_selection_root_fields(&tokens[body_start..after_brace.saturating_sub(1)]);
                    i = after_brace;

                    if !root_fields.is_empty() {
                        let fn_id = ids::function_id_with_line(file_path, &op_name, start_line);
                        pf.add_node(
                            ExtractedNode::new(&fn_id, NodeKind::Function, &op_name)
                                .with_path(file_path)
                                .with_file_path(file_path)
                                .with_language("graphql")
                                .with_line_range(start_line, end_line)
                                .with_prop("operation_type", json!(op_type))
                                .with_prop("graphql_operation", json!(op_name))
                                .with_prop("graphql_fields", json!(root_fields.join(","))),
                        );
                        pf.add_edge(ExtractedEdge::new(
                            file_id,
                            &fn_id,
                            RelationshipKind::Contains,
                        ));
                        for rf in root_fields {
                            let url = format!("/{rf}");
                            emit_external_service_call(
                                pf,
                                file_path,
                                &fn_id,
                                rf,
                                &op_type.to_ascii_uppercase(),
                                &url,
                                start_line,
                            );
                        }
                    }
                }
            }

            _ => {
                i += 1;
            }
        }
    }
}

fn skip_balanced(tokens: &[GqlToken<'_>], open_idx: usize, open: GqlTok<'_>, close: GqlTok<'_>) -> usize {
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < tokens.len() {
        if tokens[i].kind == open {
            depth += 1;
        } else if tokens[i].kind == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    tokens.len()
}

fn extract_graphql_enum_values(
    body: &[GqlToken<'_>],
    file_path: &str,
    type_name: &str,
    type_id: &str,
    pf: &mut ParsedFile,
) {
    let mut i = 0usize;
    while i < body.len() {
        match body[i].kind {
            GqlTok::At => {
                i += 1;
                if i < body.len() && matches!(body[i].kind, GqlTok::Name(_)) {
                    i += 1;
                }
                if i < body.len() && body[i].kind == GqlTok::LParen {
                    i = skip_balanced(body, i, GqlTok::LParen, GqlTok::RParen);
                }
            }
            GqlTok::Name(val_name) => {
                let line = body[i].line;
                let mid = ids::member_id(file_path, &format!("{type_name}.{val_name}"));
                pf.add_node(
                    ExtractedNode::new(&mid, NodeKind::Member, val_name)
                        .with_path(file_path)
                        .with_file_path(file_path)
                        .with_language("graphql")
                        .with_prop("line", json!(line))
                        .with_prop("start_line", json!(line)),
                );
                pf.add_edge(ExtractedEdge::new(
                    type_id,
                    &mid,
                    RelationshipKind::HasMember,
                ));
                i += 1;
            }
            _ => i += 1,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn extract_graphql_type_fields(
    body: &[GqlToken<'_>],
    file_path: &str,
    project_name: &str,
    file_id: &str,
    type_name: &str,
    type_id: &str,
    is_root_op: bool,
    pf: &mut ParsedFile,
) {
    let mut i = 0usize;
    let len = body.len();

    while i < len {
        // Skip field directives
        if body[i].kind == GqlTok::At {
            i += 1;
            if i < len && matches!(body[i].kind, GqlTok::Name(_)) {
                i += 1;
            }
            if i < len && body[i].kind == GqlTok::LParen {
                i = skip_balanced(body, i, GqlTok::LParen, GqlTok::RParen);
            }
            continue;
        }

        let GqlTok::Name(field_name) = body[i].kind else {
            i += 1;
            continue;
        };
        let line = body[i].line;
        i += 1;

        // Skip optional argument list `(id: ID!)`
        if i < len && body[i].kind == GqlTok::LParen {
            i = skip_balanced(body, i, GqlTok::LParen, GqlTok::RParen);
        }

        // Expect `:` followed by return type
        if i >= len || body[i].kind != GqlTok::Colon {
            continue;
        }
        i += 1;

        let mut ret_type = String::new();
        while i < len {
            match body[i].kind {
                GqlTok::LBracket => {
                    ret_type.push('[');
                    i += 1;
                }
                GqlTok::RBracket => {
                    ret_type.push(']');
                    i += 1;
                }
                GqlTok::Bang => {
                    ret_type.push('!');
                    i += 1;
                }
                GqlTok::Name(tn) if ret_type.is_empty() || ret_type.ends_with('[') => {
                    ret_type.push_str(tn);
                    i += 1;
                }
                _ => break,
            }
        }

        // Skip optional default value `= ...`
        if i < len && body[i].kind == GqlTok::Eq {
            i += 1;
            while i < len
                && !matches!(body[i].kind, GqlTok::At)
                && !(matches!(body[i].kind, GqlTok::Name(_))
                    && matches!(
                        body.get(i + 1).map(|t| &t.kind),
                        Some(GqlTok::Colon | GqlTok::LParen)
                    ))
            {
                if body[i].kind == GqlTok::LBrace {
                    i = skip_balanced(body, i, GqlTok::LBrace, GqlTok::RBrace);
                } else if body[i].kind == GqlTok::LBracket {
                    i = skip_balanced(body, i, GqlTok::LBracket, GqlTok::RBracket);
                } else {
                    i += 1;
                }
            }
        }

        // Emit Member node on the Type
        let mid = ids::member_id(file_path, &format!("{type_name}.{field_name}"));
        let mut mnode = ExtractedNode::new(&mid, NodeKind::Member, field_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_language("graphql")
            .with_prop("line", json!(line))
            .with_prop("start_line", json!(line));
        if !ret_type.is_empty() {
            mnode = mnode.with_prop("return_type", json!(ret_type));
        }
        pf.add_node(mnode);
        pf.add_edge(ExtractedEdge::new(
            type_id,
            &mid,
            RelationshipKind::HasMember,
        ));

        // Emit Endpoint node for root Query / Mutation / Subscription fields
        if is_root_op {
            let op_upper = type_name.to_ascii_uppercase();
            let route = format!("/{field_name}");
            let ep_id = ids::endpoint_id(project_name, &op_upper, &route);
            let mut ep = ExtractedNode::new(&ep_id, NodeKind::Endpoint, format!("{op_upper} {route}"))
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("http_method", json!(op_upper))
                .with_prop("protocol", json!("GraphQL"))
                .with_prop("route", json!(route))
                .with_prop("graphql_field", json!(field_name))
                .with_prop("is_graphql_sdl", json!(true))
                .with_prop("line", json!(line))
                .with_prop("start_line", json!(line));
            if !ret_type.is_empty() {
                ep = ep.with_prop("return_type", json!(ret_type));
            }
            pf.add_node(ep);
            pf.add_edge(ExtractedEdge::new(file_id, &ep_id, RelationshipKind::Exposes));
            pf.add_edge(ExtractedEdge::new(&ep_id, &mid, RelationshipKind::Triggers));
        }
    }
}

fn extract_graphql_selection_root_fields<'a>(body: &[GqlToken<'a>]) -> Vec<&'a str> {
    let mut fields = Vec::new();
    let mut i = 0usize;
    let len = body.len();

    while i < len {
        match body[i].kind {
            GqlTok::Spread => {
                // Skip fragment spread `...Frag` or inline fragment `... on Type { ... }`
                i += 1;
                if i < len && matches!(body[i].kind, GqlTok::Name("on")) {
                    i += 2;
                } else if i < len && matches!(body[i].kind, GqlTok::Name(_)) {
                    i += 1;
                }
                if i < len && body[i].kind == GqlTok::LBrace {
                    i = skip_balanced(body, i, GqlTok::LBrace, GqlTok::RBrace);
                }
            }
            GqlTok::At => {
                i += 1;
                if i < len && matches!(body[i].kind, GqlTok::Name(_)) {
                    i += 1;
                }
                if i < len && body[i].kind == GqlTok::LParen {
                    i = skip_balanced(body, i, GqlTok::LParen, GqlTok::RParen);
                }
            }
            GqlTok::Name(first_name) => {
                i += 1;
                // Handle alias `alias: realField`
                let field_name = if i < len && body[i].kind == GqlTok::Colon {
                    i += 1;
                    if let Some(GqlTok::Name(real)) = body.get(i).map(|t| &t.kind) {
                        i += 1;
                        *real
                    } else {
                        first_name
                    }
                } else {
                    first_name
                };

                if !field_name.starts_with("__") && !fields.contains(&field_name) {
                    fields.push(field_name);
                }

                // Skip arguments `(id: $id)`
                if i < len && body[i].kind == GqlTok::LParen {
                    i = skip_balanced(body, i, GqlTok::LParen, GqlTok::RParen);
                }
                // Skip directives on field
                while i < len && body[i].kind == GqlTok::At {
                    i += 1;
                    if i < len && matches!(body[i].kind, GqlTok::Name(_)) {
                        i += 1;
                    }
                    if i < len && body[i].kind == GqlTok::LParen {
                        i = skip_balanced(body, i, GqlTok::LParen, GqlTok::RParen);
                    }
                }
                // Skip nested selection set `{ ... }`
                if i < len && body[i].kind == GqlTok::LBrace {
                    i = skip_balanced(body, i, GqlTok::LBrace, GqlTok::RBrace);
                }
            }
            _ => i += 1,
        }
    }
    fields
}

// ============================================================================
// Unit Tests
// ============================================================================

