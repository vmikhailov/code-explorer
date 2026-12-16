use std::borrow::Cow;

use super::token::{Token, TokenType};

#[inline]
fn lookup_keyword(ident: &str) -> Option<TokenType> {
    let bytes = ident.as_bytes();
    if bytes.len() < 2 || bytes.len() > 8 {
        return None;
    }
    let mut upper = [0u8; 8];
    for (i, &b) in bytes.iter().enumerate() {
        upper[i] = b.to_ascii_uppercase();
    }
    match &upper[..bytes.len()] {
        b"MATCH" => Some(TokenType::Match),
        b"OPTIONAL" => Some(TokenType::Optional),
        b"WHERE" => Some(TokenType::Where),
        b"WITH" => Some(TokenType::With),
        b"RETURN" => Some(TokenType::Return),
        b"ORDER" => Some(TokenType::Order),
        b"GROUP" => Some(TokenType::Group),
        b"BY" => Some(TokenType::By),
        b"SKIP" | b"OFFSET" => Some(TokenType::Skip),
        b"LIMIT" => Some(TokenType::Limit),
        b"DISTINCT" => Some(TokenType::Distinct),
        b"AS" => Some(TokenType::As),
        b"AND" => Some(TokenType::And),
        b"OR" => Some(TokenType::Or),
        b"XOR" => Some(TokenType::Xor),
        b"NOT" => Some(TokenType::Not),
        b"IN" => Some(TokenType::In),
        b"IS" => Some(TokenType::Is),
        b"NULL" => Some(TokenType::Null),
        b"TRUE" => Some(TokenType::True),
        b"FALSE" => Some(TokenType::False),
        b"CASE" => Some(TokenType::Case),
        b"WHEN" => Some(TokenType::When),
        b"THEN" => Some(TokenType::Then),
        b"ELSE" => Some(TokenType::Else),
        b"END" => Some(TokenType::End),
        b"EXISTS" => Some(TokenType::Exists),
        b"STARTS" => Some(TokenType::Starts),
        b"ENDS" => Some(TokenType::Ends),
        b"CONTAINS" => Some(TokenType::Contains),
        b"ASC" => Some(TokenType::Asc),
        b"DESC" => Some(TokenType::Desc),
        b"UNWIND" => Some(TokenType::Unwind),
        b"CALL" => Some(TokenType::Call),
        b"UNION" => Some(TokenType::Union),
        b"ALL" => Some(TokenType::All),
        b"REDUCE" => Some(TokenType::Reduce),
        _ => None,
    }
}

/// Tokenizes OpenCypher source text with zero-copy slicing on the fast path.
#[derive(Clone)]
pub struct Lexer<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
    read: usize,
    ch: Option<char>,
    line: usize,
    column: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(input: &'a str) -> Self {
        let mut l = Self {
            input,
            bytes: input.as_bytes(),
            pos: 0,
            read: 0,
            ch: None,
            line: 1,
            column: 0,
        };
        l.read_char();
        l
    }

    #[inline]
    fn read_char(&mut self) {
        if self.read >= self.bytes.len() {
            self.ch = None;
            self.pos = self.read;
        } else {
            let b = self.bytes[self.read];
            if b < 0x80 {
                self.ch = Some(b as char);
                self.pos = self.read;
                self.read += 1;
            } else if let Some(ch) = self.input[self.read..].chars().next() {
                self.ch = Some(ch);
                self.pos = self.read;
                self.read += ch.len_utf8();
            } else {
                self.ch = None;
                self.pos = self.read;
            }
        }
        self.column += 1;
    }

    #[inline]
    fn peek_char(&self) -> Option<char> {
        if self.read >= self.bytes.len() {
            None
        } else {
            let b = self.bytes[self.read];
            if b < 0x80 {
                Some(b as char)
            } else {
                self.input[self.read..].chars().next()
            }
        }
    }

    pub fn next_token(&mut self) -> Token<'a> {
        self.skip_whitespace_and_comments();

        let line = self.line;
        let col = self.column;

        let Some(ch) = self.ch else {
            return Token {
                ty: TokenType::Eof,
                value: Cow::Borrowed(""),
                line,
                column: col,
            };
        };

        let tok = |ty: TokenType, val: &'a str| Token {
            ty,
            value: Cow::Borrowed(val),
            line,
            column: col,
        };

        match ch {
            '(' => {
                self.read_char();
                tok(TokenType::LParen, "(")
            }
            ')' => {
                self.read_char();
                tok(TokenType::RParen, ")")
            }
            '[' => {
                self.read_char();
                tok(TokenType::LBracket, "[")
            }
            ']' => {
                self.read_char();
                tok(TokenType::RBracket, "]")
            }
            '{' => {
                self.read_char();
                tok(TokenType::LBrace, "{")
            }
            '}' => {
                self.read_char();
                tok(TokenType::RBrace, "}")
            }
            ':' => {
                self.read_char();
                tok(TokenType::Colon, ":")
            }
            ',' => {
                self.read_char();
                tok(TokenType::Comma, ",")
            }
            '.' => {
                if self.peek_char() == Some('.') {
                    self.read_char();
                    self.read_char();
                    tok(TokenType::DotDot, "..")
                } else {
                    self.read_char();
                    tok(TokenType::Dot, ".")
                }
            }
            '|' => {
                self.read_char();
                tok(TokenType::Pipe, "|")
            }
            '+' => {
                self.read_char();
                tok(TokenType::Plus, "+")
            }
            '*' => {
                self.read_char();
                tok(TokenType::Asterisk, "*")
            }
            '/' => {
                self.read_char();
                tok(TokenType::Slash, "/")
            }
            '%' => {
                self.read_char();
                tok(TokenType::Percent, "%")
            }
            '^' => {
                self.read_char();
                tok(TokenType::Caret, "^")
            }
            '=' => {
                if self.peek_char() == Some('~') {
                    self.read_char();
                    self.read_char();
                    tok(TokenType::RegexMatch, "=~")
                } else {
                    self.read_char();
                    tok(TokenType::Equal, "=")
                }
            }
            '!' => {
                if self.peek_char() == Some('=') {
                    self.read_char();
                    self.read_char();
                    tok(TokenType::NotEqual, "!=")
                } else {
                    self.read_char();
                    tok(TokenType::Error, "!")
                }
            }
            '<' => match self.peek_char() {
                Some('>') => {
                    self.read_char();
                    self.read_char();
                    tok(TokenType::NotEqual, "<>")
                }
                Some('=') => {
                    self.read_char();
                    self.read_char();
                    tok(TokenType::Lte, "<=")
                }
                Some('-') => {
                    self.read_char();
                    self.read_char();
                    tok(TokenType::ArrowL, "<-")
                }
                _ => {
                    self.read_char();
                    tok(TokenType::Lt, "<")
                }
            },
            '>' => {
                if self.peek_char() == Some('=') {
                    self.read_char();
                    self.read_char();
                    tok(TokenType::Gte, ">=")
                } else {
                    self.read_char();
                    tok(TokenType::Gt, ">")
                }
            }
            '-' => {
                if self.peek_char() == Some('>') {
                    self.read_char();
                    self.read_char();
                    tok(TokenType::ArrowR, "->")
                } else {
                    self.read_char();
                    tok(TokenType::Dash, "-")
                }
            }
            '\'' | '"' => match self.read_string(ch) {
                Ok(s) => Token {
                    ty: TokenType::String,
                    value: s,
                    line,
                    column: col,
                },
                Err(e) => Token {
                    ty: TokenType::Error,
                    value: Cow::Borrowed(e),
                    line,
                    column: col,
                },
            },
            '`' => match self.read_escaped_ident() {
                Ok(ident) => Token {
                    ty: TokenType::Ident,
                    value: Cow::Borrowed(ident),
                    line,
                    column: col,
                },
                Err(e) => Token {
                    ty: TokenType::Error,
                    value: Cow::Borrowed(e),
                    line,
                    column: col,
                },
            },
            ';' => {
                self.read_char();
                tok(TokenType::Error, "unquoted semicolons are not permitted")
            }
            '$' | '@' => {
                self.read_char();
                let ident = self.read_identifier();
                tok(TokenType::Parameter, ident)
            }
            _ => {
                if ch.is_ascii_digit() {
                    let num = self.read_number();
                    tok(TokenType::Number, num)
                } else if is_ident_start(ch) {
                    let ident = self.read_identifier();
                    if let Some(kw) = lookup_keyword(ident) {
                        tok(kw, ident)
                    } else {
                        tok(TokenType::Ident, ident)
                    }
                } else {
                    self.read_char();
                    Token {
                        ty: TokenType::Error,
                        value: Cow::Owned(format!("unexpected character {:?}", ch)),
                        line,
                        column: col,
                    }
                }
            }
        }
    }

    #[inline]
    fn skip_whitespace_and_comments(&mut self) {
        loop {
            match self.ch {
                Some(' ' | '\t' | '\r') => self.read_char(),
                Some('\n') => {
                    self.line += 1;
                    self.column = 0;
                    self.read_char();
                }
                Some('/') if self.peek_char() == Some('/') => {
                    while let Some(c) = self.ch {
                        if c == '\n' {
                            break;
                        }
                        self.read_char();
                    }
                }
                Some('/') if self.peek_char() == Some('*') => {
                    self.read_char(); // skip '/'
                    self.read_char(); // skip '*'
                    while let Some(c) = self.ch {
                        if c == '*' && self.peek_char() == Some('/') {
                            self.read_char(); // skip '*'
                            self.read_char(); // skip '/'
                            break;
                        }
                        if c == '\n' {
                            self.line += 1;
                            self.column = 0;
                        }
                        self.read_char();
                    }
                }
                _ => break,
            }
        }
    }

    fn read_string(&mut self, quote: char) -> Result<Cow<'a, str>, &'static str> {
        self.read_char(); // skip open quote
        let start = self.pos;
        let mut owned: Option<String> = None;

        while let Some(c) = self.ch {
            if c == quote {
                let end = self.pos;
                self.read_char(); // skip closing quote
                return Ok(match owned {
                    Some(buf) => Cow::Owned(buf),
                    None => Cow::Borrowed(&self.input[start..end]),
                });
            }
            if c == '\\' {
                let buf = owned.get_or_insert_with(|| self.input[start..self.pos].to_string());
                self.read_char();
                match self.ch {
                    Some('n') => buf.push('\n'),
                    Some('r') => buf.push('\r'),
                    Some('t') => buf.push('\t'),
                    Some('\\') => buf.push('\\'),
                    Some('\'') => buf.push('\''),
                    Some('"') => buf.push('"'),
                    Some(other) => buf.push(other),
                    None => break,
                }
            } else if let Some(ref mut buf) = owned {
                buf.push(c);
            }
            self.read_char();
        }
        Err("unterminated string literal")
    }

    fn read_escaped_ident(&mut self) -> Result<&'a str, &'static str> {
        self.read_char(); // skip open `
        let start = self.pos;
        while let Some(c) = self.ch {
            if c == '`' {
                let end = self.pos;
                self.read_char(); // skip closing `
                return Ok(&self.input[start..end]);
            }
            self.read_char();
        }
        Err("unterminated escaped identifier")
    }

    #[inline]
    fn read_identifier(&mut self) -> &'a str {
        let start = self.pos;
        while let Some(c) = self.ch {
            if is_ident_part(c) {
                self.read_char();
            } else {
                break;
            }
        }
        &self.input[start..self.pos]
    }

    #[inline]
    fn read_number(&mut self) -> &'a str {
        let start = self.pos;
        if self.ch == Some('0')
            && matches!(self.peek_char(), Some('x' | 'X'))
            && self.input[self.read..]
                .chars()
                .nth(1)
                .is_some_and(|c| c.is_ascii_hexdigit())
        {
            self.read_char(); // '0'
            self.read_char(); // 'x'/'X'
            while let Some(c) = self.ch {
                if c.is_ascii_hexdigit() {
                    self.read_char();
                } else {
                    break;
                }
            }
            return &self.input[start..self.pos];
        }
        while let Some(c) = self.ch {
            if c.is_ascii_digit() {
                self.read_char();
            } else {
                break;
            }
        }
        if self.ch == Some('.') && self.peek_char().is_some_and(|c| c.is_ascii_digit()) {
            self.read_char();
            while let Some(c) = self.ch {
                if c.is_ascii_digit() {
                    self.read_char();
                } else {
                    break;
                }
            }
        }
        if matches!(self.ch, Some('e' | 'E')) {
            let tail = &self.input[self.read..];
            let has_exp_digit = match tail.as_bytes().first() {
                Some(b'+' | b'-') => tail.as_bytes().get(1).is_some_and(u8::is_ascii_digit),
                Some(b) => b.is_ascii_digit(),
                None => false,
            };
            if has_exp_digit {
                self.read_char(); // 'e'/'E'
                if matches!(self.ch, Some('+' | '-')) {
                    self.read_char();
                }
                while let Some(c) = self.ch {
                    if c.is_ascii_digit() {
                        self.read_char();
                    } else {
                        break;
                    }
                }
            }
        }
        &self.input[start..self.pos]
    }
}

#[inline]
fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || (!ch.is_ascii() && ch.is_alphabetic())
}

#[inline]
fn is_ident_part(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || ch == '_'
        || (!ch.is_ascii() && (ch.is_alphabetic() || ch.is_numeric()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_utf8_identifiers_and_strings_without_panicking() {
        let mut lexer = Lexer::new("MATCH (n:Node {name: 'café 🚀'}) WHERE n.title = 'naïve' RETURN n.café");
        let mut tokens = Vec::new();
        loop {
            let tok = lexer.next_token();
            let is_eof = tok.ty == TokenType::Eof;
            tokens.push(tok);
            if is_eof {
                break;
            }
        }
        assert!(tokens.iter().any(|t| t.ty == TokenType::String && t.value == "café 🚀"));
        assert!(tokens.iter().any(|t| t.ty == TokenType::String && t.value == "naïve"));
        assert!(tokens.iter().any(|t| t.ty == TokenType::Ident && t.value == "café"));
    }
}
