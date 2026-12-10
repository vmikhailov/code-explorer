#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use cypher_sql::ast::*;
use cypher_sql::parser::lexer::Lexer;
use cypher_sql::parser::token::{Token, TokenType};
use cypher_sql::parser::Parser;

fn tokenize_all(input: &str) -> Vec<Token<'_>> {
    let mut lexer = Lexer::new(input);
    let mut out = Vec::new();
    loop {
        let tok = lexer.next_token();
        if tok.ty == TokenType::Eof {
            break;
        }
        out.push(tok);
    }
    out
}

// --- TokenizerTests.cs (4 tests) ---

#[test]
fn tokenizer_recognizes_keywords_case_insensitively() {
    let input =
        "match OPTIONAL match WhErE ReTuRn distinct AS order by asc desc skip limit and or not";
    let kinds: Vec<TokenType> = tokenize_all(input).into_iter().map(|t| t.ty).collect();

    assert_eq!(
        kinds,
        vec![
            TokenType::Match,
            TokenType::Optional,
            TokenType::Match,
            TokenType::Where,
            TokenType::Return,
            TokenType::Distinct,
            TokenType::As,
            TokenType::Order,
            TokenType::By,
            TokenType::Asc,
            TokenType::Desc,
            TokenType::Skip,
            TokenType::Limit,
            TokenType::And,
            TokenType::Or,
            TokenType::Not,
        ]
    );
}

#[test]
fn tokenizer_ignores_comments_single_line_and_block() {
    let input = r#"
        // This is a single line comment
        MATCH (n:File) /* This is a
        multi-line C-style comment */
        WHERE n.name = 'test' // end of line comment
        RETURN n
    "#;

    let tokens = tokenize_all(input);
    assert!(tokens.iter().any(|t| t.ty == TokenType::Match));
    assert!(tokens.iter().any(|t| t.ty == TokenType::Where));
    assert!(tokens.iter().any(|t| t.ty == TokenType::Return));
    assert!(!tokens.iter().any(|t| t.ty == TokenType::Error));
    assert!(tokens.iter().filter(|t| t.ty == TokenType::Ident).count() >= 3);
}

#[test]
fn tokenizer_recognizes_parameters_and_literals() {
    let input =
        r#"$workspaceId 'hello world' "escaped \"string\"" 42 3.14 true false null"#;
    let tokens = tokenize_all(input);

    assert_eq!(tokens[0].ty, TokenType::Parameter);
    assert_eq!(tokens[0].value, "workspaceId");

    assert_eq!(tokens[1].ty, TokenType::String);
    assert_eq!(tokens[1].value, "hello world");

    assert_eq!(tokens[2].ty, TokenType::String);
    assert_eq!(tokens[2].value, r#"escaped "string""#);

    assert_eq!(tokens[3].ty, TokenType::Number);
    assert_eq!(tokens[3].value, "42");

    assert_eq!(tokens[4].ty, TokenType::Number);
    assert_eq!(tokens[4].value, "3.14");

    assert_eq!(tokens[5].ty, TokenType::True);
    assert_eq!(tokens[6].ty, TokenType::False);
    assert_eq!(tokens[7].ty, TokenType::Null);
}

#[test]
fn tokenizer_recognizes_arrows_and_operators() {
    let input = "-> <- - .. * | : = != <> <= >= < > +";
    let kinds: Vec<TokenType> = tokenize_all(input).into_iter().map(|t| t.ty).collect();

    assert!(kinds.contains(&TokenType::ArrowR));
    assert!(kinds.contains(&TokenType::ArrowL));
    assert!(kinds.contains(&TokenType::Dash));
    assert!(kinds.contains(&TokenType::DotDot));
    assert!(kinds.contains(&TokenType::Asterisk));
    assert!(kinds.contains(&TokenType::Pipe));
    assert!(kinds.contains(&TokenType::Colon));
    assert!(kinds.contains(&TokenType::Equal));
    assert!(kinds.contains(&TokenType::NotEqual));
    assert!(kinds.contains(&TokenType::Lte));
    assert!(kinds.contains(&TokenType::Gte));
    assert!(kinds.contains(&TokenType::Lt));
    assert!(kinds.contains(&TokenType::Gt));
    assert!(kinds.contains(&TokenType::Plus));
}

// --- ParserTests.cs (8 + 10 TestCase = 18 tests) ---

#[test]
fn parse_simple_node_query() {
    let cypher = "MATCH (n:File) RETURN n.path AS filePath";
    let query = Parser::new(cypher).parse().expect("parse");

    assert_eq!(query.matches.len(), 1);
    let m = &query.matches[0];
    assert!(!m.is_optional);
    assert_eq!(m.paths.len(), 1);

    let head = &m.paths[0].head;
    assert_eq!(head.variable, "n");
    assert!(head.labels.iter().any(|l| l == "File"));

    assert_eq!(query.return_clause.items.len(), 1);
    let ret = &query.return_clause.items[0];
    assert_eq!(ret.alias, "filePath");
    match &ret.expression {
        Expr::PropertyAccess { variable, property } => {
            assert_eq!(variable, "n");
            assert_eq!(property, "path");
        }
        other => panic!("expected PropertyAccess, got {:?}", other),
    }
}

#[test]
fn parse_relationship_pattern_with_properties_and_multiple_types() {
    let cypher = "MATCH (f:File)-[:DEFINES|DECLARES]->(c:Type {kind: 'class'}) RETURN c.name";
    let query = Parser::new(cypher).parse().expect("parse");

    let path = &query.matches[0].paths[0];
    assert_eq!(path.head.variable, "f");
    assert_eq!(path.chain.len(), 1);

    let link = &path.chain[0];
    assert_eq!(link.relationship.types, vec!["DEFINES", "DECLARES"]);
    assert_eq!(link.relationship.direction, Direction::Outgoing);

    assert_eq!(link.target.variable, "c");
    assert!(link.target.labels.iter().any(|l| l == "Type"));
    let (_, val) = link
        .target
        .properties
        .iter()
        .find(|(k, _)| k == "kind")
        .expect("kind property");
    assert!(matches!(
        val,
        Expr::Literal(LiteralExpr {
            kind: LiteralKind::String,
            ..
        })
    ));
}

#[test]
fn parse_variable_length_relationship() {
    let cypher = "MATCH path = (src:Function {symbol: $startFunction})-[:CALLS*1..5]->(tgt:Function) RETURN nodes(path)";
    let query = Parser::new(cypher).parse().expect("parse");

    let path = &query.matches[0].paths[0];
    assert_eq!(path.path_variable, "path");
    assert_eq!(path.chain.len(), 1);

    let rel = &path.chain[0].relationship;
    assert!(rel.types.iter().any(|t| t == "CALLS"));
    assert_eq!(rel.min_hops, Some(1));
    assert_eq!(rel.max_hops, Some(5));
}

#[test]
fn parse_where_with_label_predicates_and_string_operators() {
    let cypher = r#"
        MATCH (n)
        WHERE (n:Function OR n:Type) AND n.name CONTAINS $name AND n.id STARTS WITH $prefix
        RETURN n.name AS name
    "#;
    let query = Parser::new(cypher).parse().expect("parse");

    let pred = query.matches[0].r#where.as_ref().expect("where predicate");
    assert!(matches!(pred, Expr::Binary { .. }));
}

#[test]
fn parse_case_expression_and_addition() {
    let cypher = r#"
        MATCH (w:Workspace)-[:CONTAINS]->(f:File)
        RETURN CASE WHEN f IS NOT NULL THEN w.path + '/' + f.path ELSE null END AS fullPath
        ORDER BY fullPath ASC
        LIMIT 50
    "#;
    let query = Parser::new(cypher).parse().expect("parse");

    assert_eq!(query.return_clause.items.len(), 1);
    assert!(matches!(
        query.return_clause.items[0].expression,
        Expr::Case { .. }
    ));
    assert_eq!(query.order_by.len(), 1);
    assert!(!query.order_by[0].is_desc);
    match query.limit.as_ref().expect("limit") {
        Expr::Literal(lit) => {
            assert_eq!(lit.kind, LiteralKind::Number);
            assert_eq!(lit.num_val as i64, 50);
        }
        other => panic!("expected numeric limit, got {:?}", other),
    }
}

#[test]
fn parse_not_precedence_binds_looser_than_contains() {
    let cypher = "MATCH (es:ExternalService) WHERE NOT es.file_path CONTAINS 'test' RETURN es";
    let query = Parser::new(cypher).parse().expect("parse");

    let pred = query.matches[0].r#where.as_ref().expect("where");
    match pred {
        Expr::Unary {
            op: UnaryOp::Not,
            operand,
        } => match operand.as_ref() {
            Expr::Binary {
                op: BinaryOp::Contains,
                ..
            } => {}
            other => panic!("expected Binary Contains inside NOT, got {:?}", other),
        },
        other => panic!("expected Unary Not, got {:?}", other),
    }
}

#[test]
fn parse_not_precedence_binds_looser_than_comparison() {
    let cypher = "MATCH (n) WHERE NOT n.id = 5 RETURN n";
    let query = Parser::new(cypher).parse().expect("parse");

    let pred = query.matches[0].r#where.as_ref().expect("where");
    match pred {
        Expr::Unary {
            op: UnaryOp::Not,
            operand,
        } => match operand.as_ref() {
            Expr::Binary {
                op: BinaryOp::Eq, ..
            } => {}
            other => panic!("expected Binary Eq inside NOT, got {:?}", other),
        },
        other => panic!("expected Unary Not, got {:?}", other),
    }
}

#[test]
fn parse_not_precedence_binds_tighter_than_and() {
    let cypher = "MATCH (n) WHERE NOT n.a = 1 AND n.b = 2 RETURN n";
    let query = Parser::new(cypher).parse().expect("parse");

    let pred = query.matches[0].r#where.as_ref().expect("where");
    match pred {
        Expr::Binary {
            left,
            op: BinaryOp::And,
            ..
        } => match left.as_ref() {
            Expr::Unary {
                op: UnaryOp::Not, ..
            } => {}
            other => panic!("expected Unary Not on left of AND, got {:?}", other),
        },
        other => panic!("expected Binary And, got {:?}", other),
    }
}

fn assert_keyword_as_name(keyword: &str) {
    let cypher = format!(
        "MATCH (n:{keyword} {{{keyword}: 1}}) WHERE n:{keyword} AND n.{keyword} = 1 RETURN n.{keyword} AS {keyword}"
    );
    let query = Parser::new(&cypher)
        .parse()
        .unwrap_or_else(|e| panic!("failed to parse keyword '{}': {}", keyword, e));

    let head = &query.matches[0].paths[0].head;
    assert!(head.labels.iter().any(|l| l == keyword));
    assert!(head.properties.iter().any(|(k, _)| k == keyword));

    let ret_item = &query.return_clause.items[0];
    assert_eq!(ret_item.alias, keyword);
    match &ret_item.expression {
        Expr::PropertyAccess { variable, property } => {
            assert_eq!(variable, "n");
            assert_eq!(property, keyword);
        }
        other => panic!("expected PropertyAccess, got {:?}", other),
    }
}

#[test]
fn parse_keyword_set_as_name() {
    assert_keyword_as_name("set");
}
#[test]
fn parse_keyword_create_as_name() {
    assert_keyword_as_name("create");
}
#[test]
fn parse_keyword_delete_as_name() {
    assert_keyword_as_name("delete");
}
#[test]
fn parse_keyword_merge_as_name() {
    assert_keyword_as_name("merge");
}
#[test]
fn parse_keyword_remove_as_name() {
    assert_keyword_as_name("remove");
}
#[test]
fn parse_keyword_drop_as_name() {
    assert_keyword_as_name("drop");
}
#[test]
fn parse_keyword_detach_as_name() {
    assert_keyword_as_name("detach");
}
#[test]
fn parse_keyword_alter_as_name() {
    assert_keyword_as_name("alter");
}
#[test]
fn parse_keyword_truncate_as_name() {
    assert_keyword_as_name("truncate");
}
#[test]
fn parse_keyword_optional_as_name() {
    assert_keyword_as_name("optional");
}
