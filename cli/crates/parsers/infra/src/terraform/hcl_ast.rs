//! HCL2 AST structures and semantic reference extraction (ports `HclAst.cs` + `HclReferenceCollector.cs`).

#![allow(dead_code)]

use rustc_hash::FxHashSet;

use super::hcl_lexer::{extract_heredoc_body, tokenize, unquote_string, Token, TokenKind};
use super::hcl_parser::parse_expression_slice;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HclRefKind {
    Var,
    Local,
    Module,
    Data,
    Resource,
    Dependency,
    Include,
    Each,
    SelfRef,
    Count,
    Path,
    Terraform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HclLiteralKind {
    String,
    Number,
    Bool,
    Null,
    Heredoc,
}

#[derive(Debug, Clone)]
pub struct HclFile {
    pub blocks: Vec<HclBlock>,
    pub attributes: Vec<HclAttribute>,
}

#[derive(Debug, Clone)]
pub struct HclBlock {
    pub header: String,
    pub labels: Vec<String>,
    pub attributes: Vec<HclAttribute>,
    pub nested_blocks: Vec<HclBlock>,
    pub start_line: u32,
    pub end_line: u32,
}

impl HclBlock {
    pub fn find_attribute(&self, name: &str) -> Option<&HclAttribute> {
        self.attributes.iter().find(|a| a.name == name)
    }

    pub fn collect_references(&self) -> Vec<HclReference> {
        let mut sink = Vec::new();
        collect_block_references(self, &mut sink);
        sink
    }
}

#[derive(Debug, Clone)]
pub struct HclAttribute {
    pub name: String,
    pub value: HclExpr,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub enum HclExpr {
    Literal {
        kind: HclLiteralKind,
        value: String,
        line: u32,
    },
    Traversal {
        parts: Vec<String>,
        line: u32,
    },
    Call {
        function_name: String,
        arguments: Vec<HclExpr>,
        line: u32,
    },
    Tuple {
        elements: Vec<HclExpr>,
        line: u32,
    },
    ObjectExpr {
        entries: Vec<HclAttribute>,
        line: u32,
    },
    Template {
        raw_value: String,
        interpolations: Vec<HclExpr>,
        extracted_references: Vec<HclReference>,
        line: u32,
    },
    Complex {
        sub_expressions: Vec<HclExpr>,
        extracted_references: Vec<HclReference>,
        line: u32,
    },
}

impl HclExpr {
    pub fn line(&self) -> u32 {
        match self {
            Self::Literal { line, .. }
            | Self::Traversal { line, .. }
            | Self::Call { line, .. }
            | Self::Tuple { line, .. }
            | Self::ObjectExpr { line, .. }
            | Self::Template { line, .. }
            | Self::Complex { line, .. } => *line,
        }
    }

    /// Returns the string value if this expression is a pure non-interpolated string/heredoc literal.
    pub fn try_get_string_literal(&self) -> Option<&str> {
        match self {
            Self::Literal {
                kind: HclLiteralKind::String | HclLiteralKind::Heredoc,
                value,
                ..
            } if !value.contains("${") && !value.contains("%{") => Some(value.as_str()),
            Self::Template {
                raw_value,
                interpolations,
                extracted_references,
                ..
            } if interpolations.is_empty()
                && extracted_references.is_empty()
                && !raw_value.contains("${")
                && !raw_value.contains("%{") =>
            {
                Some(raw_value.as_str())
            }
            _ => None,
        }
    }

    pub fn collect_references(&self, via: &str) -> Vec<HclReference> {
        let mut sink = Vec::new();
        collect_expr_references(self, via, &mut sink);
        sink
    }

    pub fn format_value_summary(&self) -> Option<String> {
        match self {
            Self::Literal { value, .. } => Some(value.clone()),
            Self::Template { raw_value, .. } => Some(raw_value.clone()),
            Self::Traversal { parts, .. } => Some(parts.join(".")),
            Self::Call {
                function_name,
                arguments,
                ..
            } => {
                if let Some(first) = arguments.first().and_then(Self::try_get_string_literal) {
                    Some(format!("{function_name}({first})"))
                } else {
                    Some(format!("{function_name}(...)"))
                }
            }
            _ => self.try_get_string_literal().map(ToOwned::to_owned),
        }
    }

    pub fn format_variable_type(&self) -> String {
        match self {
            Self::Traversal { parts, .. } => parts.join("."),
            Self::Call { function_name, .. } => function_name.clone(),
            Self::Literal { value, .. } => value.clone(),
            _ => "any".to_owned(),
        }
    }

    /// Collects object entries from an `ObjectExpr` or `merge(...)` call arguments.
    pub fn collect_object_entries<'a>(&'a self, out: &mut Vec<&'a HclAttribute>) {
        match self {
            Self::ObjectExpr { entries, .. } => {
                for entry in entries {
                    if !entry.name.is_empty() {
                        out.push(entry);
                    }
                }
            }
            Self::Call { arguments, .. } => {
                for arg in arguments {
                    arg.collect_object_entries(out);
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug, Clone)]
pub struct HclReference {
    pub kind: HclRefKind,
    pub target_scope: String,
    pub target_name: String,
    pub attribute: Option<String>,
    pub line: u32,
    pub via: String,
}

impl HclReference {
    pub fn canonical_target(&self) -> String {
        match self.kind {
            HclRefKind::Var => format!("var.{}", self.target_name),
            HclRefKind::Local => format!("local.{}", self.target_name),
            HclRefKind::Module => format!("module.{}", self.target_name),
            HclRefKind::Data => format!("data.{}.{}", self.target_scope, self.target_name),
            HclRefKind::Resource => format!("{}.{}", self.target_scope, self.target_name),
            HclRefKind::Dependency => format!("dependency.{}", self.target_name),
            HclRefKind::Include => {
                if self.target_name.is_empty() {
                    "include".to_owned()
                } else {
                    format!("include.{}", self.target_name)
                }
            }
            HclRefKind::Each => format!("each.{}", self.target_name),
            HclRefKind::SelfRef => format!("self.{}", self.target_name),
            HclRefKind::Count => format!("count.{}", self.target_name),
            HclRefKind::Path => format!("path.{}", self.target_name),
            HclRefKind::Terraform => format!("terraform.{}", self.target_name),
        }
    }

    pub fn full_expression(&self) -> String {
        let canonical = self.canonical_target();
        match &self.attribute {
            Some(attr) if !attr.is_empty() => format!("{canonical}.{attr}"),
            _ => canonical,
        }
    }

    pub fn is_meta_reference(&self) -> bool {
        matches!(
            self.kind,
            HclRefKind::Each
                | HclRefKind::SelfRef
                | HclRefKind::Count
                | HclRefKind::Path
                | HclRefKind::Terraform
        )
    }
}

pub const DEFAULT_VIA: &str = "attr";

pub fn parse_string_or_template(token: Token<'_>) -> HclExpr {
    let unquoted = unquote_string(token.lexeme).into_owned();
    let line = token.line;
    if !unquoted.contains("${") && !unquoted.contains("%{") {
        return HclExpr::Literal {
            kind: HclLiteralKind::String,
            value: unquoted,
            line,
        };
    }

    let (interpolations, bound_vars) = extract_interpolated_expressions(&unquoted, line);
    let mut refs = Vec::new();
    for expr in &interpolations {
        collect_expr_references(expr, DEFAULT_VIA, &mut refs);
    }
    if !bound_vars.is_empty() {
        refs.retain(|r| !(r.kind == HclRefKind::Resource && bound_vars.contains(&r.target_scope)));
    }
    HclExpr::Template {
        raw_value: unquoted,
        interpolations,
        extracted_references: refs,
        line,
    }
}

pub fn parse_heredoc_or_template(token: Token<'_>) -> HclExpr {
    let body = extract_heredoc_body(token.lexeme).to_owned();
    let line = token.line;
    if !body.contains("${") && !body.contains("%{") {
        return HclExpr::Literal {
            kind: HclLiteralKind::Heredoc,
            value: body,
            line,
        };
    }

    let (interpolations, bound_vars) = extract_interpolated_expressions(&body, line);
    let mut refs = Vec::new();
    for expr in &interpolations {
        collect_expr_references(expr, DEFAULT_VIA, &mut refs);
    }
    if !bound_vars.is_empty() {
        refs.retain(|r| !(r.kind == HclRefKind::Resource && bound_vars.contains(&r.target_scope)));
    }
    HclExpr::Template {
        raw_value: body,
        interpolations,
        extracted_references: refs,
        line,
    }
}

fn extract_interpolated_expressions(text: &str, base_line: u32) -> (Vec<HclExpr>, FxHashSet<String>) {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut results = Vec::new();
    let mut bound_vars = FxHashSet::default();
    let mut i = 0usize;

    while i + 1 < len {
        let is_interp = bytes[i] == b'$' && bytes[i + 1] == b'{';
        let is_directive = bytes[i] == b'%' && bytes[i + 1] == b'{';
        if is_interp || is_directive {
            // Skip escaped `$${` or `%%{`
            if i > 0 && bytes[i - 1] == bytes[i] {
                i += 2;
                continue;
            }

            let start = i + 2;
            let mut depth = 1u32;
            let mut cursor = start;
            while cursor < len && depth > 0 {
                let ch = bytes[cursor];
                if ch == b'"' {
                    cursor += 1;
                    while cursor < len && bytes[cursor] != b'"' {
                        if bytes[cursor] == b'\\' {
                            cursor += 1;
                        }
                        cursor += 1;
                    }
                } else if ch == b'{' {
                    depth += 1;
                } else if ch == b'}' {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                cursor += 1;
            }

            if cursor > start {
                let mut snippet = text[start..cursor].trim();
                if let Some(stripped) = snippet.strip_prefix('~') {
                    snippet = stripped.trim_start();
                }
                if let Some(stripped) = snippet.strip_suffix('~') {
                    snippet = stripped.trim_end();
                }

                let line_offset = bytes[..start].iter().filter(|&&b| b == b'\n').count() as u32;
                let tokens = tokenize(snippet);
                parse_all_expressions_in_snippet(
                    &tokens,
                    base_line + line_offset,
                    is_directive,
                    &mut results,
                    &mut bound_vars,
                );
            }

            i = (cursor + 1).min(len);
            continue;
        }
        i += 1;
    }

    (results, bound_vars)
}

fn parse_all_expressions_in_snippet(
    tokens: &[Token<'_>],
    base_line: u32,
    is_directive: bool,
    sink: &mut Vec<HclExpr>,
    bound_vars: &mut FxHashSet<String>,
) {
    let mut pos = 0usize;
    if is_directive && pos < tokens.len() && tokens[pos].kind == TokenKind::Identifier {
        let kw = tokens[pos].lexeme;
        if matches!(kw, "else" | "endif" | "endfor") {
            return;
        }
        if kw == "if" {
            pos += 1;
        } else if kw == "for" {
            pos += 1;
            while pos < tokens.len() {
                let tok = tokens[pos];
                pos += 1;
                if tok.kind == TokenKind::Identifier {
                    if tok.lexeme == "in" {
                        break;
                    }
                    bound_vars.insert(tok.lexeme.to_owned());
                }
            }
        }
    }

    while pos < tokens.len() {
        if let Some((expr, next_pos)) = parse_expression_slice(tokens, pos) {
            sink.push(adjust_expr_line(expr, base_line));
            pos = next_pos;
        } else {
            pos += 1;
        }
    }
}

fn adjust_expr_line(expr: HclExpr, base_line: u32) -> HclExpr {
    match expr {
        HclExpr::Traversal { parts, .. } => HclExpr::Traversal {
            parts,
            line: base_line,
        },
        HclExpr::Call {
            function_name,
            arguments,
            ..
        } => HclExpr::Call {
            function_name,
            arguments: arguments
                .into_iter()
                .map(|a| adjust_expr_line(a, base_line))
                .collect(),
            line: base_line,
        },
        HclExpr::Complex {
            sub_expressions,
            mut extracted_references,
            ..
        } => {
            for r in &mut extracted_references {
                r.line = base_line;
            }
            HclExpr::Complex {
                sub_expressions: sub_expressions
                    .into_iter()
                    .map(|s| adjust_expr_line(s, base_line))
                    .collect(),
                extracted_references,
                line: base_line,
            }
        }
        other => other,
    }
}

pub fn collect_block_references(block: &HclBlock, sink: &mut Vec<HclReference>) {
    for attr in &block.attributes {
        let via = if attr.name == "depends_on" {
            "depends_on"
        } else {
            attr.name.as_str()
        };
        collect_expr_references(&attr.value, via, sink);
    }
    for nested in &block.nested_blocks {
        collect_block_references(nested, sink);
    }
}

pub fn collect_expr_references(expr: &HclExpr, via: &str, sink: &mut Vec<HclReference>) {
    match expr {
        HclExpr::Literal { .. } => {}
        HclExpr::Traversal { parts, line } => {
            if let Some(classified) = try_classify_traversal(parts, *line, via) {
                sink.push(classified);
            }
        }
        HclExpr::Call { arguments, .. } => {
            for arg in arguments {
                collect_expr_references(arg, via, sink);
            }
        }
        HclExpr::Tuple { elements, .. } => {
            for el in elements {
                collect_expr_references(el, via, sink);
            }
        }
        HclExpr::ObjectExpr { entries, .. } => {
            for entry in entries {
                let entry_via = if via.is_empty() {
                    entry.name.as_str()
                } else {
                    via
                };
                collect_expr_references(&entry.value, entry_via, sink);
            }
        }
        HclExpr::Template {
            extracted_references,
            ..
        }
        | HclExpr::Complex {
            extracted_references,
            ..
        } => {
            for r in extracted_references {
                let mut cloned = r.clone();
                cloned.via = via.to_owned();
                sink.push(cloned);
            }
        }
    }
}

pub fn try_classify_traversal(parts: &[String], line: u32, via: &str) -> Option<HclReference> {
    if parts.len() < 2 {
        return None;
    }

    let head = parts[0].as_str();
    let tail_from = |idx: usize| -> Option<String> {
        if parts.len() > idx {
            Some(parts[idx..].join("."))
        } else {
            None
        }
    };

    match head {
        "var" => Some(HclReference {
            kind: HclRefKind::Var,
            target_scope: "var".to_owned(),
            target_name: parts[1].clone(),
            attribute: tail_from(2),
            line,
            via: via.to_owned(),
        }),
        "local" => Some(HclReference {
            kind: HclRefKind::Local,
            target_scope: "local".to_owned(),
            target_name: parts[1].clone(),
            attribute: tail_from(2),
            line,
            via: via.to_owned(),
        }),
        "module" => Some(HclReference {
            kind: HclRefKind::Module,
            target_scope: "module".to_owned(),
            target_name: parts[1].clone(),
            attribute: tail_from(2),
            line,
            via: via.to_owned(),
        }),
        "data" if parts.len() >= 3 => Some(HclReference {
            kind: HclRefKind::Data,
            target_scope: parts[1].clone(),
            target_name: parts[2].clone(),
            attribute: tail_from(3),
            line,
            via: via.to_owned(),
        }),
        "dependency" => Some(HclReference {
            kind: HclRefKind::Dependency,
            target_scope: "dependency".to_owned(),
            target_name: parts[1].clone(),
            attribute: tail_from(2),
            line,
            via: via.to_owned(),
        }),
        "include" => Some(HclReference {
            kind: HclRefKind::Include,
            target_scope: "include".to_owned(),
            target_name: parts[1].clone(),
            attribute: tail_from(2),
            line,
            via: via.to_owned(),
        }),
        "each" => Some(HclReference {
            kind: HclRefKind::Each,
            target_scope: "each".to_owned(),
            target_name: parts[1].clone(),
            attribute: None,
            line,
            via: via.to_owned(),
        }),
        "self" => Some(HclReference {
            kind: HclRefKind::SelfRef,
            target_scope: "self".to_owned(),
            target_name: parts[1].clone(),
            attribute: None,
            line,
            via: via.to_owned(),
        }),
        "count" => Some(HclReference {
            kind: HclRefKind::Count,
            target_scope: "count".to_owned(),
            target_name: parts[1].clone(),
            attribute: None,
            line,
            via: via.to_owned(),
        }),
        "path" => Some(HclReference {
            kind: HclRefKind::Path,
            target_scope: "path".to_owned(),
            target_name: parts[1].clone(),
            attribute: None,
            line,
            via: via.to_owned(),
        }),
        "terraform" => Some(HclReference {
            kind: HclRefKind::Terraform,
            target_scope: "terraform".to_owned(),
            target_name: parts[1].clone(),
            attribute: None,
            line,
            via: via.to_owned(),
        }),
        _ if looks_like_resource_type(head) => Some(HclReference {
            kind: HclRefKind::Resource,
            target_scope: head.to_owned(),
            target_name: parts[1].clone(),
            attribute: tail_from(2),
            line,
            via: via.to_owned(),
        }),
        _ => None,
    }
}

fn looks_like_resource_type(ident: &str) -> bool {
    if ident.is_empty()
        || matches!(
            ident,
            "true"
                | "false"
                | "null"
                | "for"
                | "in"
                | "if"
                | "string"
                | "number"
                | "bool"
                | "any"
                | "list"
                | "map"
                | "set"
                | "object"
                | "tuple"
                | "optional"
        )
    {
        return false;
    }
    ident.contains('_')
}
