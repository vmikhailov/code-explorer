use std::borrow::Cow;
use std::fmt;

/// Lexical token type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenType {
    Eof,
    Error,
    Ident,
    String,
    Number,
    Parameter,

    // Keywords
    Match,
    Optional,
    Where,
    With,
    Return,
    Order,
    Group,
    By,
    Skip,
    Limit,
    Distinct,
    As,
    And,
    Or,
    Xor,
    Not,
    In,
    Is,
    Null,
    True,
    False,
    Case,
    When,
    Then,
    Else,
    End,
    Exists,
    Starts,
    Ends,
    Contains,
    Asc,
    Desc,
    Unwind,
    Call,
    Union,
    All,
    Reduce,

    // Punctuation & Operators
    LParen,   // (
    RParen,   // )
    LBracket, // [
    RBracket, // ]
    LBrace,   // {
    RBrace,   // }
    Colon,    // :
    Comma,    // ,
    Dot,      // .
    DotDot,   // ..
    Pipe,     // |
    ArrowR,   // ->
    ArrowL,   // <-
    Dash,     // -
    Equal,      // =
    RegexMatch, // =~
    NotEqual,   // <> or !=
    Lt,       // <
    Lte,      // <=
    Gt,       // >
    Gte,      // >=
    Plus,     // +
    Asterisk, // *
    Slash,    // /
    Percent,  // %
    Caret,    // ^
}

impl TokenType {
    #[inline]
    pub fn as_str(self) -> &'static str {
        match self {
            TokenType::Eof => "EOF",
            TokenType::Error => "Error",
            TokenType::Ident => "Identifier",
            TokenType::String => "String",
            TokenType::Number => "Number",
            TokenType::Parameter => "Parameter",
            TokenType::Match => "MATCH",
            TokenType::Optional => "OPTIONAL",
            TokenType::Where => "WHERE",
            TokenType::With => "WITH",
            TokenType::Return => "RETURN",
            TokenType::Order => "ORDER",
            TokenType::Group => "GROUP",
            TokenType::By => "BY",
            TokenType::Skip => "SKIP",
            TokenType::Limit => "LIMIT",
            TokenType::Distinct => "DISTINCT",
            TokenType::As => "AS",
            TokenType::And => "AND",
            TokenType::Or => "OR",
            TokenType::Xor => "XOR",
            TokenType::Not => "NOT",
            TokenType::In => "IN",
            TokenType::Is => "IS",
            TokenType::Null => "NULL",
            TokenType::True => "TRUE",
            TokenType::False => "FALSE",
            TokenType::Case => "CASE",
            TokenType::When => "WHEN",
            TokenType::Then => "THEN",
            TokenType::Else => "ELSE",
            TokenType::End => "END",
            TokenType::Exists => "EXISTS",
            TokenType::Starts => "STARTS",
            TokenType::Ends => "ENDS",
            TokenType::Contains => "CONTAINS",
            TokenType::Asc => "ASC",
            TokenType::Desc => "DESC",
            TokenType::Unwind => "UNWIND",
            TokenType::Call => "CALL",
            TokenType::Union => "UNION",
            TokenType::All => "ALL",
            TokenType::Reduce => "REDUCE",
            TokenType::LParen => "(",
            TokenType::RParen => ")",
            TokenType::LBracket => "[",
            TokenType::RBracket => "]",
            TokenType::LBrace => "{",
            TokenType::RBrace => "}",
            TokenType::Colon => ":",
            TokenType::Comma => ",",
            TokenType::Dot => ".",
            TokenType::DotDot => "..",
            TokenType::Pipe => "|",
            TokenType::ArrowR => "->",
            TokenType::ArrowL => "<-",
            TokenType::Dash => "-",
            TokenType::Equal => "=",
            TokenType::RegexMatch => "=~",
            TokenType::NotEqual => "!=",
            TokenType::Lt => "<",
            TokenType::Lte => "<=",
            TokenType::Gt => ">",
            TokenType::Gte => ">=",
            TokenType::Plus => "+",
            TokenType::Asterisk => "*",
            TokenType::Slash => "/",
            TokenType::Percent => "%",
            TokenType::Caret => "^",
        }
    }
}

impl fmt::Display for TokenType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A single token's metadata (zero-copy borrowed from input whenever possible).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token<'a> {
    pub ty: TokenType,
    pub value: Cow<'a, str>,
    pub line: usize,
    pub column: usize,
}

impl<'a> fmt::Display for Token<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}({:?}) at {}:{}",
            self.ty, self.value, self.line, self.column
        )
    }
}
