use std::borrow::Cow;

/// Edge traversal direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// `-[r]->`
    Outgoing,
    /// `<-[r]-`
    Incoming,
    /// `-[r]-`
    Undirected,
}

/// `(var:Label {prop: val})`
#[derive(Debug, Clone, PartialEq)]
pub struct NodePattern<'a> {
    pub variable: Cow<'a, str>,
    pub labels: Vec<Cow<'a, str>>,
    pub properties: Vec<(Cow<'a, str>, Expr<'a>)>,
}

/// `-[r:TYPE*1..3 {prop: val}]->`
#[derive(Debug, Clone, PartialEq)]
pub struct RelationshipPattern<'a> {
    pub variable: Cow<'a, str>,
    pub types: Vec<Cow<'a, str>>,
    pub direction: Direction,
    pub min_hops: Option<i64>,
    pub max_hops: Option<i64>,
    pub properties: Vec<(Cow<'a, str>, Expr<'a>)>,
}

/// A step in a path: relationship -> target node.
#[derive(Debug, Clone, PartialEq)]
pub struct PathElement<'a> {
    pub relationship: RelationshipPattern<'a>,
    pub target: NodePattern<'a>,
}

/// `(head)-[r]->(target)-...`
#[derive(Debug, Clone, PartialEq)]
pub struct PathPattern<'a> {
    pub head: NodePattern<'a>,
    pub chain: Vec<PathElement<'a>>,
    pub path_variable: Cow<'a, str>,
    pub is_shortest_path: bool,
    pub is_all_shortest_paths: bool,
}

/// `MATCH` or `OPTIONAL MATCH`
#[derive(Debug, Clone, PartialEq)]
pub struct MatchClause<'a> {
    pub is_optional: bool,
    pub paths: Vec<PathPattern<'a>>,
    pub r#where: Option<Expr<'a>>,
}

/// An item in `WITH` or `RETURN`: `expr [AS alias]`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionItem<'a> {
    pub expression: Expr<'a>,
    pub alias: Cow<'a, str>,
}

/// `WITH [DISTINCT] item1, item2 [WHERE ...] [ORDER BY ...] [SKIP ...] [LIMIT ...]`
#[derive(Debug, Clone, PartialEq)]
pub struct WithClause<'a> {
    pub is_distinct: bool,
    pub items: Vec<ProjectionItem<'a>>,
    pub r#where: Option<Expr<'a>>,
    pub order_by: Vec<OrderByItem<'a>>,
    pub skip: Option<Expr<'a>>,
    pub limit: Option<Expr<'a>>,
}

/// `UNWIND expr AS alias`
#[derive(Debug, Clone, PartialEq)]
pub struct UnwindClause<'a> {
    pub expression: Expr<'a>,
    pub alias: Cow<'a, str>,
}

/// `CALL { subquery }`
#[derive(Debug, Clone, PartialEq)]
pub struct CallClause<'a> {
    pub subquery: Box<Query<'a>>,
}

/// `UNION [ALL] query`
#[derive(Debug, Clone, PartialEq)]
pub struct UnionClause<'a> {
    pub is_all: bool,
    pub query: Box<Query<'a>>,
}

/// `RETURN [DISTINCT] item1, item2`
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReturnClause<'a> {
    pub is_distinct: bool,
    pub items: Vec<ProjectionItem<'a>>,
}

/// `expr [ASC|DESC]`
#[derive(Debug, Clone, PartialEq)]
pub struct OrderByItem<'a> {
    pub expression: Expr<'a>,
    pub is_desc: bool,
}

/// Source-order tag for clauses before `RETURN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClauseRef {
    Match(usize),
    With(usize),
    Unwind(usize),
    Call(usize),
}

/// A parsed OpenCypher query (zero-copy borrowed from source text).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Query<'a> {
    pub matches: Vec<MatchClause<'a>>,
    pub with_clauses: Vec<WithClause<'a>>,
    pub unwinds: Vec<UnwindClause<'a>>,
    pub calls: Vec<CallClause<'a>>,
    pub clause_order: Vec<ClauseRef>,
    pub r#where: Option<Expr<'a>>,
    pub return_clause: ReturnClause<'a>,
    pub order_by: Vec<OrderByItem<'a>>,
    pub skip: Option<Expr<'a>>,
    pub limit: Option<Expr<'a>>,
    pub unions: Vec<UnionClause<'a>>,
}

/// Literal data type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralKind {
    String,
    Number,
    Bool,
    Null,
}

/// Constant literal value.
#[derive(Debug, Clone, PartialEq)]
pub struct LiteralExpr<'a> {
    pub kind: LiteralKind,
    pub raw: Cow<'a, str>,
    pub str_val: Cow<'a, str>,
    pub num_val: f64,
    pub is_integer: bool,
    pub bool_val: bool,
}

/// Binary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Power,
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    And,
    Or,
    Xor,
    In,
    StartsWith,
    EndsWith,
    Contains,
    RegexMatch,
    Is,
    IsNot,
}

impl BinaryOp {
    pub fn as_str(self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::Mod => "%",
            BinaryOp::Power => "^",
            BinaryOp::Eq => "=",
            BinaryOp::Neq => "!=",
            BinaryOp::Lt => "<",
            BinaryOp::Lte => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Gte => ">=",
            BinaryOp::And => "AND",
            BinaryOp::Or => "OR",
            BinaryOp::Xor => "XOR",
            BinaryOp::In => "IN",
            BinaryOp::StartsWith => "STARTS WITH",
            BinaryOp::EndsWith => "ENDS WITH",
            BinaryOp::Contains => "CONTAINS",
            BinaryOp::RegexMatch => "=~",
            BinaryOp::Is => "IS",
            BinaryOp::IsNot => "IS NOT",
        }
    }
}

/// Unary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Minus,
    Plus,
}

/// `WHEN cond THEN result`
#[derive(Debug, Clone, PartialEq)]
pub struct CaseWhen<'a> {
    pub when: Expr<'a>,
    pub then: Expr<'a>,
}

/// `.property` or `key: expr` in a map projection.
#[derive(Debug, Clone, PartialEq)]
pub struct MapProjectionElement<'a> {
    pub property_name: Cow<'a, str>,
    pub value: Option<Expr<'a>>,
    pub is_all_props: bool,
}

/// AST expression node.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr<'a> {
    Identifier(Cow<'a, str>),
    PropertyAccess {
        variable: Cow<'a, str>,
        property: Cow<'a, str>,
    },
    Literal(LiteralExpr<'a>),
    Parameter(Cow<'a, str>),
    Binary {
        left: Box<Expr<'a>>,
        op: BinaryOp,
        right: Box<Expr<'a>>,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr<'a>>,
    },
    FunctionCall {
        name: Cow<'a, str>,
        is_distinct: bool,
        args: Vec<Expr<'a>>,
    },
    List(Vec<Expr<'a>>),
    Map(Vec<(Cow<'a, str>, Expr<'a>)>),
    Wildcard,
    Pattern(Box<PathPattern<'a>>),
    PatternComprehension {
        path: Box<PathPattern<'a>>,
        filter: Option<Box<Expr<'a>>>,
        projection: Box<Expr<'a>>,
    },
    ListPredicate {
        quantifier: Cow<'a, str>,
        variable: Cow<'a, str>,
        list: Box<Expr<'a>>,
        predicate: Box<Expr<'a>>,
    },
    ListComprehension {
        variable: Cow<'a, str>,
        list: Box<Expr<'a>>,
        filter: Option<Box<Expr<'a>>>,
        projection: Option<Box<Expr<'a>>>,
    },
    Case {
        test: Option<Box<Expr<'a>>>,
        when_branches: Vec<CaseWhen<'a>>,
        else_expr: Option<Box<Expr<'a>>>,
    },
    HasLabel {
        node: Box<Expr<'a>>,
        label: Cow<'a, str>,
    },
    MapProjection {
        base: Box<Expr<'a>>,
        elements: Vec<MapProjectionElement<'a>>,
    },
    Reduce {
        accumulator: Cow<'a, str>,
        initial: Box<Expr<'a>>,
        variable: Cow<'a, str>,
        list: Box<Expr<'a>>,
        expression: Box<Expr<'a>>,
    },
    ListSlice {
        list: Box<Expr<'a>>,
        from: Option<Box<Expr<'a>>>,
        to: Option<Box<Expr<'a>>>,
    },
    ExistsSubquery {
        matches: Vec<MatchClause<'a>>,
        r#where: Option<Box<Expr<'a>>>,
        full_query: Option<Box<Query<'a>>>,
    },
    CountSubquery {
        matches: Vec<MatchClause<'a>>,
        r#where: Option<Box<Expr<'a>>>,
        full_query: Option<Box<Query<'a>>>,
    },
}
