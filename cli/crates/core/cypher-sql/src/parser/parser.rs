use std::borrow::Cow;

use crate::ast::*;
use crate::error::{CypherError, Result};

use super::lexer::Lexer;
use super::token::{Token, TokenType};

/// Parses OpenCypher tokens into a zero-copy AST borrowing from the input string.
pub struct Parser<'a> {
    lexer: Lexer<'a>,
    current: Token<'a>,
    peek: Token<'a>,
}

impl<'a> Parser<'a> {
    pub fn new(input: &'a str) -> Self {
        let mut lexer = Lexer::new(input);
        let current = lexer.next_token();
        let peek = lexer.next_token();
        Self {
            lexer,
            current,
            peek,
        }
    }

    #[inline]
    fn next_token(&mut self) {
        self.current = std::mem::replace(&mut self.peek, self.lexer.next_token());
    }

    #[inline]
    fn take_current_value(&mut self) -> Cow<'a, str> {
        let val = std::mem::replace(&mut self.current.value, Cow::Borrowed(""));
        self.next_token();
        val
    }

    fn error(&self, msg: impl std::fmt::Display) -> CypherError {
        CypherError::Parse(format!(
            "parse error at {}:{} (token {}): {}",
            self.current.line, self.current.column, self.current.ty, msg
        ))
    }

    #[inline]
    fn is_name_token(&self) -> bool {
        matches!(
            self.current.ty,
            TokenType::Ident
                | TokenType::Match
                | TokenType::Optional
                | TokenType::Where
                | TokenType::With
                | TokenType::Return
                | TokenType::Order
                | TokenType::Group
                | TokenType::By
                | TokenType::Skip
                | TokenType::Limit
                | TokenType::Distinct
                | TokenType::As
                | TokenType::And
                | TokenType::Or
                | TokenType::Not
                | TokenType::In
                | TokenType::Is
                | TokenType::Null
                | TokenType::True
                | TokenType::False
                | TokenType::Case
                | TokenType::When
                | TokenType::Then
                | TokenType::Else
                | TokenType::End
                | TokenType::Exists
                | TokenType::Starts
                | TokenType::Ends
                | TokenType::Contains
                | TokenType::Asc
                | TokenType::Desc
                | TokenType::Unwind
                | TokenType::Call
                | TokenType::Union
                | TokenType::All
                | TokenType::Reduce
                | TokenType::Xor
        )
    }

    #[inline]
    fn parse_name(&mut self) -> Result<Cow<'a, str>> {
        if self.is_name_token() || self.current.ty == TokenType::String {
            Ok(self.take_current_value())
        } else {
            Err(self.error(format!("expected name or identifier, got {}", self.current.ty)))
        }
    }

    #[inline]
    fn expect(&mut self, expected: TokenType) -> Result<()> {
        if self.current.ty != expected {
            return Err(self.error(format!("expected {}, got {}", expected, self.current.ty)));
        }
        self.next_token();
        Ok(())
    }

    /// Parses the entire Cypher query, including compound UNION / UNION ALL statements.
    pub fn parse(&mut self) -> Result<Query<'a>> {
        let mut first = self.parse_single_query()?;

        while self.current.ty == TokenType::Union {
            self.next_token(); // skip UNION
            let mut is_all = false;
            if self.current.ty == TokenType::All {
                is_all = true;
                self.next_token();
            }
            let next_q = self.parse_single_query()?;
            first.unions.push(UnionClause {
                is_all,
                query: Box::new(next_q),
            });
        }

        if self.current.ty != TokenType::Eof {
            if self.current.ty == TokenType::Error {
                return Err(self.error(&self.current.value));
            }
            return Err(self.error(format!(
                "unexpected trailing token {} ({:?})",
                self.current.ty, self.current.value
            )));
        }

        Ok(first)
    }

    fn parse_single_query(&mut self) -> Result<Query<'a>> {
        let mut q = Query::default();

        while matches!(
            self.current.ty,
            TokenType::Match
                | TokenType::Optional
                | TokenType::With
                | TokenType::Unwind
                | TokenType::Call
        ) {
            match self.current.ty {
                TokenType::Match | TokenType::Optional => {
                    let idx = q.matches.len();
                    q.matches.push(self.parse_match()?);
                    q.clause_order.push(ClauseRef::Match(idx));
                }
                TokenType::With => {
                    let idx = q.with_clauses.len();
                    q.with_clauses.push(self.parse_with()?);
                    q.clause_order.push(ClauseRef::With(idx));
                }
                TokenType::Unwind => {
                    let idx = q.unwinds.len();
                    q.unwinds.push(self.parse_unwind()?);
                    q.clause_order.push(ClauseRef::Unwind(idx));
                }
                TokenType::Call => {
                    let idx = q.calls.len();
                    q.calls.push(self.parse_call()?);
                    q.clause_order.push(ClauseRef::Call(idx));
                }
                _ => unreachable!(),
            }
        }

        if self.current.ty == TokenType::Where {
            self.next_token();
            q.r#where = Some(self.parse_expression()?);
        }

        if self.current.ty != TokenType::Return {
            return Err(self.error(format!("expected RETURN clause, got {}", self.current.ty)));
        }
        q.return_clause = self.parse_return()?;

        if self.current.ty == TokenType::Group {
            self.next_token();
            self.expect(TokenType::By)?;
            loop {
                let _ = self.parse_expression()?;
                if self.current.ty == TokenType::Comma {
                    self.next_token();
                } else {
                    break;
                }
            }
        }

        if self.current.ty == TokenType::Order {
            q.order_by = self.parse_order_by_items()?;
        }

        while matches!(self.current.ty, TokenType::Skip | TokenType::Limit) {
            if self.current.ty == TokenType::Skip {
                self.next_token();
                q.skip = Some(self.parse_expression()?);
            } else {
                self.next_token();
                q.limit = Some(self.parse_expression()?);
            }
        }

        Ok(q)
    }

    fn parse_order_by_items(&mut self) -> Result<Vec<OrderByItem<'a>>> {
        self.next_token(); // skip ORDER
        self.expect(TokenType::By)?;
        let mut items = Vec::new();
        loop {
            let expression = self.parse_expression()?;
            let mut is_desc = false;
            if self.current.ty == TokenType::Desc {
                is_desc = true;
                self.next_token();
            } else if self.current.ty == TokenType::Asc {
                self.next_token();
            }
            items.push(OrderByItem {
                expression,
                is_desc,
            });
            if self.current.ty == TokenType::Comma {
                self.next_token();
            } else {
                break;
            }
        }
        Ok(items)
    }

    fn parse_unwind(&mut self) -> Result<UnwindClause<'a>> {
        self.next_token(); // skip UNWIND
        let expression = self.parse_expression()?;
        self.expect(TokenType::As)?;
        let alias = self.parse_name()?;
        Ok(UnwindClause { expression, alias })
    }

    fn parse_call(&mut self) -> Result<CallClause<'a>> {
        self.next_token(); // skip CALL
        self.expect(TokenType::LBrace)?;
        let subquery = self.parse_single_query()?;
        self.expect(TokenType::RBrace)?;
        Ok(CallClause {
            subquery: Box::new(subquery),
        })
    }

    fn parse_match(&mut self) -> Result<MatchClause<'a>> {
        let mut is_optional = false;
        if self.current.ty == TokenType::Optional {
            is_optional = true;
            self.next_token();
        }
        self.expect(TokenType::Match)?;

        let mut paths = Vec::with_capacity(1);
        loop {
            paths.push(self.parse_path_pattern()?);
            if self.current.ty == TokenType::Comma {
                self.next_token();
            } else {
                break;
            }
        }

        let r#where = if self.current.ty == TokenType::Where {
            self.next_token();
            Some(self.parse_expression()?)
        } else {
            None
        };

        Ok(MatchClause {
            is_optional,
            paths,
            r#where,
        })
    }

    fn parse_with(&mut self) -> Result<WithClause<'a>> {
        self.next_token(); // skip WITH
        let mut is_distinct = false;
        if self.current.ty == TokenType::Distinct {
            is_distinct = true;
            self.next_token();
        }

        let mut items = Vec::new();
        loop {
            items.push(self.parse_projection_item()?);
            if self.current.ty == TokenType::Comma {
                self.next_token();
            } else {
                break;
            }
        }

        let where_before = if self.current.ty == TokenType::Where {
            self.next_token();
            Some(self.parse_expression()?)
        } else {
            None
        };

        let order_by = if self.current.ty == TokenType::Order {
            self.parse_order_by_items()?
        } else {
            Vec::new()
        };

        let mut skip = None;
        let mut limit = None;
        while matches!(self.current.ty, TokenType::Skip | TokenType::Limit) {
            if self.current.ty == TokenType::Skip {
                self.next_token();
                skip = Some(self.parse_expression()?);
            } else {
                self.next_token();
                limit = Some(self.parse_expression()?);
            }
        }

        let where_after = if self.current.ty == TokenType::Where {
            self.next_token();
            Some(self.parse_expression()?)
        } else {
            None
        };

        let r#where = where_after.or(where_before);

        Ok(WithClause {
            is_distinct,
            items,
            r#where,
            order_by,
            skip,
            limit,
        })
    }

    fn parse_return(&mut self) -> Result<ReturnClause<'a>> {
        self.next_token(); // skip RETURN
        let mut is_distinct = false;
        if self.current.ty == TokenType::Distinct {
            is_distinct = true;
            self.next_token();
        }

        let mut items = Vec::with_capacity(4);
        loop {
            items.push(self.parse_projection_item()?);
            if self.current.ty == TokenType::Comma {
                self.next_token();
            } else {
                break;
            }
        }

        Ok(ReturnClause { is_distinct, items })
    }

    fn parse_projection_item(&mut self) -> Result<ProjectionItem<'a>> {
        let expression = self.parse_expression()?;
        let alias = if self.current.ty == TokenType::As {
            self.next_token();
            self.parse_name()?
        } else {
            Cow::Borrowed("")
        };
        Ok(ProjectionItem { expression, alias })
    }

    fn parse_path_pattern(&mut self) -> Result<PathPattern<'a>> {
        let mut path_variable = Cow::Borrowed("");
        if self.is_name_token() && self.peek.ty == TokenType::Equal {
            path_variable = self.parse_name()?;
            self.next_token(); // skip '='
        }

        if self.is_name_token()
            && (self.current.value.eq_ignore_ascii_case("shortestPath")
                || self.current.value.eq_ignore_ascii_case("allShortestPaths"))
            && self.peek.ty == TokenType::LParen
        {
            let is_all = self.current.value.eq_ignore_ascii_case("allShortestPaths");
            self.next_token();
            self.expect(TokenType::LParen)?;
            let mut inner = self.parse_path_pattern()?;
            self.expect(TokenType::RParen)?;
            inner.path_variable = path_variable;
            inner.is_shortest_path = true;
            inner.is_all_shortest_paths = is_all;
            return Ok(inner);
        }

        let head = self.parse_node_pattern()?;
        let mut chain = Vec::new();
        while matches!(self.current.ty, TokenType::Dash | TokenType::ArrowL) {
            chain.push(self.parse_path_element()?);
        }

        Ok(PathPattern {
            head,
            chain,
            path_variable,
            is_shortest_path: false,
            is_all_shortest_paths: false,
        })
    }

    fn parse_node_pattern(&mut self) -> Result<NodePattern<'a>> {
        self.expect(TokenType::LParen)?;

        let variable = if self.is_name_token() {
            self.parse_name()?
        } else {
            Cow::Borrowed("")
        };

        let mut labels = Vec::new();
        while self.current.ty == TokenType::Colon {
            self.next_token();
            labels.push(self.parse_name()?);
        }

        let properties = if self.current.ty == TokenType::LBrace {
            self.parse_map_literal_entries()?
        } else {
            Vec::new()
        };

        self.expect(TokenType::RParen)?;
        Ok(NodePattern {
            variable,
            labels,
            properties,
        })
    }

    fn parse_path_element(&mut self) -> Result<PathElement<'a>> {
        let mut rel = RelationshipPattern {
            variable: Cow::Borrowed(""),
            types: Vec::new(),
            direction: Direction::Undirected,
            min_hops: None,
            max_hops: None,
            properties: Vec::new(),
        };

        if self.current.ty == TokenType::ArrowL {
            rel.direction = Direction::Incoming;
            self.next_token();
            if self.current.ty == TokenType::Dash {
                self.next_token();
            } else {
                self.expect(TokenType::LBracket)?;
                self.parse_relationship_details(&mut rel)?;
                self.expect(TokenType::RBracket)?;
                self.expect(TokenType::Dash)?;
            }
        } else if self.current.ty == TokenType::Dash {
            let dash_line = self.current.line;
            let dash_col = self.current.column;
            self.next_token();
            if self.current.ty == TokenType::LBracket {
                self.next_token();
                self.parse_relationship_details(&mut rel)?;
                self.expect(TokenType::RBracket)?;
                if self.current.ty == TokenType::ArrowR {
                    rel.direction = Direction::Outgoing;
                    self.next_token();
                } else if self.current.ty == TokenType::Dash {
                    rel.direction = Direction::Undirected;
                    self.next_token();
                } else {
                    return Err(self.error(format!(
                        "expected '->' or '-' after relationship, got {}",
                        self.current.ty
                    )));
                }
            } else if self.current.ty == TokenType::ArrowR {
                rel.direction = Direction::Outgoing;
                self.next_token();
            } else if self.current.ty == TokenType::Dash
                && self.current.line == dash_line
                && self.current.column == dash_col.saturating_add(1)
            {
                rel.direction = Direction::Undirected;
                self.next_token();
            } else {
                return Err(self.error(format!(
                    "expected '[' or '->' after '-', got {}",
                    self.current.ty
                )));
            }
        }

        let target = self.parse_node_pattern()?;
        Ok(PathElement {
            relationship: rel,
            target,
        })
    }

    fn parse_relationship_details(&mut self, rel: &mut RelationshipPattern<'a>) -> Result<()> {
        if self.is_name_token()
            && !matches!(
                self.current.ty,
                TokenType::Colon | TokenType::Asterisk | TokenType::LBrace
            )
        {
            rel.variable = self.parse_name()?;
        }

        if self.current.ty == TokenType::Colon {
            self.next_token();
            loop {
                rel.types.push(self.parse_name()?);
                if self.current.ty == TokenType::Pipe {
                    self.next_token();
                    if self.current.ty == TokenType::Colon {
                        self.next_token();
                    }
                } else {
                    break;
                }
            }
        }

        if self.current.ty == TokenType::Asterisk {
            self.next_token();
            let mut min: i64 = 1;
            let mut max: i64 = 10;
            let mut has_min = false;
            let mut has_dots = false;
            let mut has_max = false;

            if self.current.ty == TokenType::Number {
                let n: i64 = self.current.value.parse().map_err(|e| {
                    self.error(format!(
                        "invalid number {:?} for hops: {}",
                        self.current.value, e
                    ))
                })?;
                if n < 0 {
                    return Err(self.error(format!("hops cannot be negative: {}", n)));
                }
                min = n;
                max = n;
                has_min = true;
                self.next_token();
            }

            if self.current.ty == TokenType::DotDot {
                has_dots = true;
                self.next_token();
                if self.current.ty == TokenType::Number {
                    let n: i64 = self.current.value.parse().map_err(|e| {
                        self.error(format!(
                            "invalid number {:?} for max hops: {}",
                            self.current.value, e
                        ))
                    })?;
                    if n < 0 {
                        return Err(self.error(format!("max hops cannot be negative: {}", n)));
                    }
                    max = n;
                    has_max = true;
                    self.next_token();
                } else {
                    max = 10;
                }
            } else if !has_min {
                min = 1;
                max = 10;
            }

            if has_dots && has_max && max < min {
                return Err(self.error(format!(
                    "max hops ({}) cannot be less than min hops ({})",
                    max, min
                )));
            }

            rel.min_hops = Some(min);
            rel.max_hops = Some(max);
        }

        if self.current.ty == TokenType::LBrace {
            rel.properties = self.parse_map_literal_entries()?;
        }

        Ok(())
    }

    fn parse_map_literal_entries(&mut self) -> Result<Vec<(Cow<'a, str>, Expr<'a>)>> {
        self.expect(TokenType::LBrace)?;
        let mut entries = Vec::new();
        if self.current.ty == TokenType::RBrace {
            self.next_token();
            return Ok(entries);
        }

        loop {
            let key = self.parse_name()?;
            self.expect(TokenType::Colon)?;
            let val = self.parse_expression()?;
            entries.push((key, val));
            if self.current.ty == TokenType::Comma {
                self.next_token();
            } else {
                break;
            }
        }

        self.expect(TokenType::RBrace)?;
        Ok(entries)
    }

    // Expression parsing with Precedence Climbing

    fn parse_expression(&mut self) -> Result<Expr<'a>> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> Result<Expr<'a>> {
        let mut left = self.parse_xor()?;
        while self.current.ty == TokenType::Or {
            self.next_token();
            let right = self.parse_xor()?;
            left = Expr::Binary {
                left: Box::new(left),
                op: BinaryOp::Or,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_xor(&mut self) -> Result<Expr<'a>> {
        let mut left = self.parse_and()?;
        while self.current.ty == TokenType::Xor {
            self.next_token();
            let right = self.parse_and()?;
            left = Expr::Binary {
                left: Box::new(left),
                op: BinaryOp::Xor,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr<'a>> {
        let mut left = self.parse_not()?;
        while self.current.ty == TokenType::And {
            self.next_token();
            let right = self.parse_not()?;
            left = Expr::Binary {
                left: Box::new(left),
                op: BinaryOp::And,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> Result<Expr<'a>> {
        if self.current.ty == TokenType::Not {
            self.next_token();
            let operand = self.parse_not()?;
            return Ok(Expr::Unary {
                op: UnaryOp::Not,
                operand: Box::new(operand),
            });
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Result<Expr<'a>> {
        let mut left = self.parse_additive()?;
        loop {
            match self.current.ty {
                TokenType::Equal => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::Eq,
                        right: Box::new(right),
                    };
                }
                TokenType::RegexMatch => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::RegexMatch,
                        right: Box::new(right),
                    };
                }
                TokenType::NotEqual => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::Neq,
                        right: Box::new(right),
                    };
                }
                TokenType::Lt => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::Lt,
                        right: Box::new(right),
                    };
                }
                TokenType::Lte => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::Lte,
                        right: Box::new(right),
                    };
                }
                TokenType::Gt => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::Gt,
                        right: Box::new(right),
                    };
                }
                TokenType::Gte => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::Gte,
                        right: Box::new(right),
                    };
                }
                TokenType::In => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::In,
                        right: Box::new(right),
                    };
                }
                TokenType::Starts => {
                    self.next_token();
                    self.expect(TokenType::With)?;
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::StartsWith,
                        right: Box::new(right),
                    };
                }
                TokenType::Ends => {
                    self.next_token();
                    self.expect(TokenType::With)?;
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::EndsWith,
                        right: Box::new(right),
                    };
                }
                TokenType::Contains => {
                    self.next_token();
                    let right = self.parse_additive()?;
                    left = Expr::Binary {
                        left: Box::new(left),
                        op: BinaryOp::Contains,
                        right: Box::new(right),
                    };
                }
                TokenType::Is => {
                    self.next_token();
                    let null_lit = Expr::Literal(LiteralExpr {
                        kind: LiteralKind::Null,
                        raw: Cow::Borrowed("NULL"),
                        str_val: Cow::Borrowed(""),
                        num_val: 0.0,
                        is_integer: false,
                        bool_val: false,
                    });
                    if self.current.ty == TokenType::Not {
                        self.next_token();
                        self.expect(TokenType::Null)?;
                        left = Expr::Binary {
                            left: Box::new(left),
                            op: BinaryOp::IsNot,
                            right: Box::new(null_lit),
                        };
                    } else if self.current.ty == TokenType::Null {
                        self.next_token();
                        left = Expr::Binary {
                            left: Box::new(left),
                            op: BinaryOp::Is,
                            right: Box::new(null_lit),
                        };
                    } else {
                        return Err(self.error("expected NULL or NOT NULL after IS"));
                    }
                }
                _ => return Ok(left),
            }
        }
    }

    fn parse_additive(&mut self) -> Result<Expr<'a>> {
        let mut left = self.parse_multiplicative()?;
        while matches!(self.current.ty, TokenType::Plus | TokenType::Dash) {
            let op = if self.current.ty == TokenType::Dash {
                BinaryOp::Sub
            } else {
                BinaryOp::Add
            };
            self.next_token();
            let right = self.parse_multiplicative()?;
            left = Expr::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr<'a>> {
        let mut left = self.parse_power()?;
        while matches!(
            self.current.ty,
            TokenType::Asterisk | TokenType::Slash | TokenType::Percent
        ) {
            let op = match self.current.ty {
                TokenType::Slash => BinaryOp::Div,
                TokenType::Percent => BinaryOp::Mod,
                _ => BinaryOp::Mul,
            };
            self.next_token();
            let right = self.parse_power()?;
            left = Expr::Binary {
                left: Box::new(left),
                op,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_power(&mut self) -> Result<Expr<'a>> {
        let mut left = self.parse_unary()?;
        while self.current.ty == TokenType::Caret {
            self.next_token();
            let right = self.parse_unary()?;
            left = Expr::Binary {
                left: Box::new(left),
                op: BinaryOp::Power,
                right: Box::new(right),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> Result<Expr<'a>> {
        if self.current.ty == TokenType::Dash {
            self.next_token();
            let operand = self.parse_unary()?;
            return Ok(Expr::Unary {
                op: UnaryOp::Minus,
                operand: Box::new(operand),
            });
        }
        if self.current.ty == TokenType::Plus {
            self.next_token();
            let operand = self.parse_unary()?;
            return Ok(Expr::Unary {
                op: UnaryOp::Plus,
                operand: Box::new(operand),
            });
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Result<Expr<'a>> {
        let mut expr = self.parse_primary()?;

        loop {
            if self.current.ty == TokenType::Dot {
                self.next_token();
                let prop = self.parse_name()?;

                expr = match expr {
                    Expr::Identifier(name) => Expr::PropertyAccess {
                        variable: name,
                        property: prop,
                    },
                    Expr::PropertyAccess { variable, property } => Expr::PropertyAccess {
                        variable: Cow::Owned(format!("{}.{}", variable, property)),
                        property: prop,
                    },
                    other => Expr::FunctionCall {
                        name: Cow::Borrowed("item_at"),
                        is_distinct: false,
                        args: vec![
                            other,
                            Expr::Literal(LiteralExpr {
                                kind: LiteralKind::String,
                                raw: Cow::Borrowed(""),
                                str_val: prop,
                                num_val: 0.0,
                                is_integer: false,
                                bool_val: false,
                            }),
                        ],
                    },
                };
            } else if self.current.ty == TokenType::LBracket {
                self.next_token();
                let mut from_expr = None;
                let mut is_slice = false;
                if self.current.ty != TokenType::DotDot {
                    from_expr = Some(self.parse_expression()?);
                }
                let mut to_expr = None;
                if self.current.ty == TokenType::DotDot {
                    is_slice = true;
                    self.next_token();
                    if self.current.ty != TokenType::RBracket {
                        to_expr = Some(self.parse_expression()?);
                    }
                }
                self.expect(TokenType::RBracket)?;
                if is_slice {
                    expr = Expr::ListSlice {
                        list: Box::new(expr),
                        from: from_expr.map(Box::new),
                        to: to_expr.map(Box::new),
                    };
                } else {
                    expr = Expr::FunctionCall {
                        name: Cow::Borrowed("item_at"),
                        is_distinct: false,
                        args: vec![
                            expr,
                            from_expr.ok_or_else(|| self.error("expected index expression"))?,
                        ],
                    };
                }
            } else if self.current.ty == TokenType::Colon {
                self.next_token();
                let label = self.parse_name()?;
                expr = match expr {
                    Expr::HasLabel { node, label: prev } => {
                        let base = node.clone();
                        Expr::Binary {
                            left: Box::new(Expr::HasLabel { node, label: prev }),
                            op: BinaryOp::And,
                            right: Box::new(Expr::HasLabel { node: base, label }),
                        }
                    }
                    Expr::Binary {
                        left,
                        op: BinaryOp::And,
                        right,
                    } => {
                        let base = match left.as_ref() {
                            Expr::HasLabel { node, .. } => node.clone(),
                            _ => left.clone(),
                        };
                        Expr::Binary {
                            left: Box::new(Expr::Binary {
                                left,
                                op: BinaryOp::And,
                                right,
                            }),
                            op: BinaryOp::And,
                            right: Box::new(Expr::HasLabel { node: base, label }),
                        }
                    }
                    other => Expr::HasLabel {
                        node: Box::new(other),
                        label,
                    },
                };
            } else if self.current.ty == TokenType::LBrace {
                self.next_token();
                let mut elements = Vec::new();
                while self.current.ty != TokenType::RBrace {
                    if self.current.ty == TokenType::Dot {
                        self.next_token();
                        if self.current.ty == TokenType::Asterisk {
                            self.next_token();
                            elements.push(MapProjectionElement {
                                property_name: Cow::Borrowed(""),
                                value: None,
                                is_all_props: true,
                            });
                        } else {
                            let prop = self.parse_name()?;
                            elements.push(MapProjectionElement {
                                property_name: prop,
                                value: None,
                                is_all_props: false,
                            });
                        }
                    } else {
                        let prop = self.parse_name()?;
                        self.expect(TokenType::Colon)?;
                        let val = self.parse_expression()?;
                        elements.push(MapProjectionElement {
                            property_name: prop,
                            value: Some(val),
                            is_all_props: false,
                        });
                    }
                    if self.current.ty == TokenType::Comma {
                        self.next_token();
                    } else {
                        break;
                    }
                }
                self.expect(TokenType::RBrace)?;
                expr = Expr::MapProjection {
                    base: Box::new(expr),
                    elements,
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    fn parse_primary(&mut self) -> Result<Expr<'a>> {
        match self.current.ty {
            TokenType::Asterisk => {
                self.next_token();
                Ok(Expr::Wildcard)
            }
            TokenType::LParen => self.parse_paren_or_pattern(),
            TokenType::LBracket => self.parse_bracket_expression(),
            TokenType::LBrace => {
                let entries = self.parse_map_literal_entries()?;
                Ok(Expr::Map(entries))
            }
            TokenType::String => {
                let val = self.take_current_value();
                Ok(Expr::Literal(LiteralExpr {
                    kind: LiteralKind::String,
                    raw: Cow::Borrowed(""),
                    str_val: val,
                    num_val: 0.0,
                    is_integer: false,
                    bool_val: false,
                }))
            }
            TokenType::Number => {
                let raw_str = self.current.value.as_ref();
                let (is_integer, num_val) = if raw_str.starts_with("0x") || raw_str.starts_with("0X")
                {
                    let v = i64::from_str_radix(&raw_str[2..], 16).unwrap_or(0);
                    (true, v as f64)
                } else {
                    let is_int = !raw_str.contains('.')
                        && !raw_str.contains('e')
                        && !raw_str.contains('E');
                    let v = raw_str.parse::<f64>().unwrap_or(0.0);
                    (is_int, v)
                };
                let raw = self.take_current_value();
                Ok(Expr::Literal(LiteralExpr {
                    kind: LiteralKind::Number,
                    raw,
                    str_val: Cow::Borrowed(""),
                    num_val,
                    is_integer,
                    bool_val: false,
                }))
            }
            TokenType::True => {
                self.next_token();
                Ok(Expr::Literal(LiteralExpr {
                    kind: LiteralKind::Bool,
                    raw: Cow::Borrowed(""),
                    str_val: Cow::Borrowed(""),
                    num_val: 0.0,
                    is_integer: false,
                    bool_val: true,
                }))
            }
            TokenType::False => {
                self.next_token();
                Ok(Expr::Literal(LiteralExpr {
                    kind: LiteralKind::Bool,
                    raw: Cow::Borrowed(""),
                    str_val: Cow::Borrowed(""),
                    num_val: 0.0,
                    is_integer: false,
                    bool_val: false,
                }))
            }
            TokenType::Null => {
                self.next_token();
                Ok(Expr::Literal(LiteralExpr {
                    kind: LiteralKind::Null,
                    raw: Cow::Borrowed(""),
                    str_val: Cow::Borrowed(""),
                    num_val: 0.0,
                    is_integer: false,
                    bool_val: false,
                }))
            }
            TokenType::Parameter => {
                let name = self.take_current_value();
                Ok(Expr::Parameter(name))
            }
            TokenType::Case => self.parse_case(),
            TokenType::Exists => {
                if self.peek.ty == TokenType::LBrace {
                    return self.parse_subquery_expression(true);
                }
                self.next_token();
                self.expect(TokenType::LParen)?;
                let inner = self.parse_expression()?;
                self.expect(TokenType::RParen)?;
                Ok(Expr::FunctionCall {
                    name: Cow::Borrowed("exists"),
                    is_distinct: false,
                    args: vec![inner],
                })
            }
            TokenType::Ident
            | TokenType::Reduce
            | TokenType::All
            | TokenType::In
            | TokenType::Optional
            | TokenType::Order
            | TokenType::Group
            | TokenType::By
            | TokenType::Skip
            | TokenType::Limit
            | TokenType::As
            | TokenType::Asc
            | TokenType::Desc
            | TokenType::Starts
            | TokenType::Ends
            | TokenType::Contains
            | TokenType::Unwind
            | TokenType::Call
            | TokenType::Union
            | TokenType::Match
            | TokenType::With
            | TokenType::Where
            | TokenType::Return
            | TokenType::Distinct
            | TokenType::When
            | TokenType::Then
            | TokenType::Else
            | TokenType::End => {
                if self.current.value.eq_ignore_ascii_case("count")
                    && self.peek.ty == TokenType::LBrace
                {
                    return self.parse_subquery_expression(false);
                }

                if self.peek.ty == TokenType::LParen
                    && (self.current.value.eq_ignore_ascii_case("any")
                        || self.current.value.eq_ignore_ascii_case("all")
                        || self.current.value.eq_ignore_ascii_case("none")
                        || self.current.value.eq_ignore_ascii_case("single"))
                {
                    let quant: Cow<'a, str> = if self.current.value.eq_ignore_ascii_case("any") {
                        Cow::Borrowed("any")
                    } else if self.current.value.eq_ignore_ascii_case("all") {
                        Cow::Borrowed("all")
                    } else if self.current.value.eq_ignore_ascii_case("none") {
                        Cow::Borrowed("none")
                    } else {
                        Cow::Borrowed("single")
                    };
                    self.next_token();
                    self.next_token();
                    let var_name = self.parse_name()?;
                    self.expect(TokenType::In)?;
                    let list = self.parse_expression()?;
                    self.expect(TokenType::Where)?;
                    let predicate = self.parse_expression()?;
                    self.expect(TokenType::RParen)?;
                    return Ok(Expr::ListPredicate {
                        quantifier: quant,
                        variable: var_name,
                        list: Box::new(list),
                        predicate: Box::new(predicate),
                    });
                }

                if self.peek.ty == TokenType::LParen
                    && self.current.value.eq_ignore_ascii_case("reduce")
                {
                    self.next_token();
                    self.next_token();
                    let accumulator = self.parse_name()?;
                    self.expect(TokenType::Equal)?;
                    let initial = self.parse_expression()?;
                    self.expect(TokenType::Comma)?;
                    let variable = self.parse_name()?;
                    self.expect(TokenType::In)?;
                    let list = self.parse_expression()?;
                    self.expect(TokenType::Pipe)?;
                    let expression = self.parse_expression()?;
                    self.expect(TokenType::RParen)?;
                    return Ok(Expr::Reduce {
                        accumulator,
                        initial: Box::new(initial),
                        variable,
                        list: Box::new(list),
                        expression: Box::new(expression),
                    });
                }

                let ident = self.take_current_value();

                if self.current.ty == TokenType::LParen {
                    self.next_token();
                    let mut is_distinct = false;
                    if self.current.ty == TokenType::Distinct {
                        is_distinct = true;
                        self.next_token();
                    }
                    let mut args = Vec::new();
                    if self.current.ty != TokenType::RParen {
                        loop {
                            args.push(self.parse_expression()?);
                            if self.current.ty == TokenType::Comma {
                                self.next_token();
                            } else {
                                break;
                            }
                        }
                    }
                    self.expect(TokenType::RParen)?;
                    return Ok(Expr::FunctionCall {
                        name: ident,
                        is_distinct,
                        args,
                    });
                }

                Ok(Expr::Identifier(ident))
            }
            _ => Err(self.error(format!(
                "unexpected token in primary expression: {} ({:?})",
                self.current.ty, self.current.value
            ))),
        }
    }

    fn save_state(&self) -> (Lexer<'a>, Token<'a>, Token<'a>) {
        (self.lexer.clone(), self.current.clone(), self.peek.clone())
    }

    fn restore_state(&mut self, saved: (Lexer<'a>, Token<'a>, Token<'a>)) {
        self.lexer = saved.0;
        self.current = saved.1;
        self.peek = saved.2;
    }

    fn parse_paren_or_pattern(&mut self) -> Result<Expr<'a>> {
        if matches!(
            self.peek.ty,
            TokenType::Colon | TokenType::RParen | TokenType::Ident | TokenType::LBrace
        ) {
            let saved = self.save_state();
            if let Ok(path) = self.parse_path_pattern()
                && (!path.chain.is_empty()
                    || (!path.head.labels.is_empty()
                        && (path.head.variable.is_empty() || !path.head.properties.is_empty())))
                {
                    return Ok(Expr::Pattern(Box::new(path)));
                }
            self.restore_state(saved);
        }

        self.next_token();
        let inner = self.parse_expression()?;
        self.expect(TokenType::RParen)?;
        Ok(inner)
    }

    fn parse_bracket_expression(&mut self) -> Result<Expr<'a>> {
        self.next_token();

        if self.current.ty == TokenType::RBracket {
            self.next_token();
            return Ok(Expr::List(Vec::new()));
        }

        if self.is_name_token() && self.peek.ty == TokenType::In {
            let variable = self.take_current_value();
            self.next_token(); // skip IN
            let list = self.parse_expression()?;
            let filter = if self.current.ty == TokenType::Where {
                self.next_token();
                Some(Box::new(self.parse_expression()?))
            } else {
                None
            };
            let projection = if self.current.ty == TokenType::Pipe {
                self.next_token();
                Some(Box::new(self.parse_expression()?))
            } else {
                None
            };
            self.expect(TokenType::RBracket)?;
            return Ok(Expr::ListComprehension {
                variable,
                list: Box::new(list),
                filter,
                projection,
            });
        }

        if self.current.ty == TokenType::LParen {
            let saved = self.save_state();
            if let Ok(path) = self.parse_path_pattern()
                && !path.chain.is_empty() {
                    let filter = if self.current.ty == TokenType::Where {
                        self.next_token();
                        Some(Box::new(self.parse_expression()?))
                    } else {
                        None
                    };
                    if self.current.ty == TokenType::Pipe {
                        self.next_token();
                        let projection = self.parse_expression()?;
                        self.expect(TokenType::RBracket)?;
                        return Ok(Expr::PatternComprehension {
                            path: Box::new(path),
                            filter,
                            projection: Box::new(projection),
                        });
                    }
                }
            self.restore_state(saved);
        }

        let mut items = Vec::new();
        loop {
            items.push(self.parse_expression()?);
            if self.current.ty == TokenType::Comma {
                self.next_token();
            } else {
                break;
            }
        }
        self.expect(TokenType::RBracket)?;
        Ok(Expr::List(items))
    }

    fn parse_case(&mut self) -> Result<Expr<'a>> {
        self.next_token();
        let test = if self.current.ty != TokenType::When {
            Some(Box::new(self.parse_expression()?))
        } else {
            None
        };

        let mut when_branches = Vec::new();
        while self.current.ty == TokenType::When {
            self.next_token();
            let when = self.parse_expression()?;
            self.expect(TokenType::Then)?;
            let then = self.parse_expression()?;
            when_branches.push(CaseWhen { when, then });
        }

        let else_expr = if self.current.ty == TokenType::Else {
            self.next_token();
            Some(Box::new(self.parse_expression()?))
        } else {
            None
        };

        self.expect(TokenType::End)?;
        Ok(Expr::Case {
            test,
            when_branches,
            else_expr,
        })
    }

    fn parse_subquery_expression(&mut self, is_exists: bool) -> Result<Expr<'a>> {
        self.next_token();
        self.expect(TokenType::LBrace)?;

        let mut matches = Vec::new();
        let mut where_expr = None;

        if matches!(
            self.current.ty,
            TokenType::Match
                | TokenType::Optional
                | TokenType::With
                | TokenType::Unwind
                | TokenType::Call
        ) {
            let saved = self.save_state();
            if let Ok(q) = self.parse_single_query()
                && self.current.ty == TokenType::RBrace {
                    self.next_token();
                    let m = q.matches.clone();
                    let w = q.r#where.clone().map(Box::new);
                    let fq = Some(Box::new(q));
                    return if is_exists {
                        Ok(Expr::ExistsSubquery {
                            matches: m,
                            r#where: w,
                            full_query: fq,
                        })
                    } else {
                        Ok(Expr::CountSubquery {
                            matches: m,
                            r#where: w,
                            full_query: fq,
                        })
                    };
                }
            self.restore_state(saved);

            while matches!(self.current.ty, TokenType::Match | TokenType::Optional) {
                matches.push(self.parse_match()?);
            }
            if self.current.ty == TokenType::Where {
                self.next_token();
                where_expr = Some(Box::new(self.parse_expression()?));
            }
            self.expect(TokenType::RBrace)?;
        } else {
            let mut paths = Vec::new();
            loop {
                paths.push(self.parse_path_pattern()?);
                if self.current.ty == TokenType::Comma {
                    self.next_token();
                } else {
                    break;
                }
            }
            if self.current.ty == TokenType::Where {
                self.next_token();
                where_expr = Some(Box::new(self.parse_expression()?));
            }
            self.expect(TokenType::RBrace)?;
            matches.push(MatchClause {
                is_optional: false,
                paths,
                r#where: None,
            });
        }

        if is_exists {
            Ok(Expr::ExistsSubquery {
                matches,
                r#where: where_expr,
                full_query: None,
            })
        } else {
            Ok(Expr::CountSubquery {
                matches,
                r#where: where_expr,
                full_query: None,
            })
        }
    }
}
