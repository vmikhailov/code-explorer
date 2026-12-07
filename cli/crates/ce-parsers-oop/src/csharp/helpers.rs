use super::*;

pub(super) struct CSharpModifiers {
    pub(super) visibility: &'static str,
    pub(super) is_async: bool,
    pub(super) is_static: bool,
    pub(super) is_abstract: bool,
    pub(super) is_sealed: bool,
    pub(super) is_partial: bool,
}

pub(super) fn collect_modifiers(node: Node<'_>, source: &str) -> CSharpModifiers {
    let mut has_public = false;
    let mut has_private = false;
    let mut has_protected = false;
    let mut has_internal = false;
    let mut is_async = false;
    let mut is_static = false;
    let mut is_abstract = false;
    let mut is_sealed = false;
    let mut is_partial = false;

    let k = kinds();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.modifier {
                match node_text_trimmed(c, source) {
                    "public" => has_public = true,
                    "private" => has_private = true,
                    "protected" => has_protected = true,
                    "internal" => has_internal = true,
                    "async" => is_async = true,
                    "static" => is_static = true,
                    "abstract" => is_abstract = true,
                    "sealed" => is_sealed = true,
                    "partial" => is_partial = true,
                    _ => {}
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    let visibility = if has_public {
        "public"
    } else if has_protected && has_internal {
        "protected internal"
    } else if has_private && has_protected {
        "private protected"
    } else if has_protected {
        "protected"
    } else if has_internal {
        "internal"
    } else if has_private {
        "private"
    } else {
        "internal"
    };

    CSharpModifiers {
        visibility,
        is_async,
        is_static,
        is_abstract,
        is_sealed,
        is_partial,
    }
}

pub(super) fn collect_attributes(node: Node<'_>, source: &str) -> Vec<String> {
    let k = kinds();
    let mut attrs = Vec::new();
    let mut cursor = node.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.kind_id() == k.attribute_list {
                let mut ac = c.walk();
                if ac.goto_first_child() {
                    loop {
                        let attr = ac.node();
                        if attr.kind_id() == k.attribute
                            && let Some(name) = child_by_field_text(attr, "name", source)
                        {
                            attrs.push(name.to_owned());
                        }
                        if !ac.goto_next_sibling() {
                            break;
                        }
                    }
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    attrs
}

pub(super) struct ParamInfo<'a> {
    pub(super) name: &'a str,
    pub(super) data_type: &'a str,
    pub(super) line: u32,
    pub(super) is_this: bool,
}

pub(super) fn extract_parameters<'a>(node: Node<'_>, source: &'a str) -> Vec<ParamInfo<'a>> {
    let k = kinds();
    let Some(param_list) = node
        .child_by_field_name("parameters")
        .or_else(|| first_child_of_kind_id(node, k.parameter_list))
    else {
        return Vec::new();
    };
    let mut params = Vec::new();
    let mut cursor = param_list.walk();
    if cursor.goto_first_child() {
        loop {
            let child = cursor.node();
            if child.kind_id() == k.parameter {
                let mut is_this = false;
                let mut last_ident = None;
                let mut pc = child.walk();
                if pc.goto_first_child() {
                    loop {
                        let c = pc.node();
                        if c.kind_id() == k.modifier && node_text_trimmed(c, source) == "this" {
                            is_this = true;
                        } else if c.kind_id() == k.identifier {
                            last_ident = Some(node_text_trimmed(c, source));
                        }
                        if !pc.goto_next_sibling() {
                            break;
                        }
                    }
                }
                let name = child_by_field_text(child, "name", source).or(last_ident);
                if let Some(name) = name
                    && !name.is_empty()
                {
                    let data_type = child_by_field_text(child, "type", source).unwrap_or("");
                    let (line, _) = start_position_1based(child);
                    params.push(ParamInfo {
                        name,
                        data_type,
                        line,
                        is_this,
                    });
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    params
}

pub(super) fn has_test_attribute(attrs: &[String]) -> bool {
    attrs.iter().any(|raw| {
        let simple = last_segment(raw);
        let simple = simple.strip_suffix("Attribute").unwrap_or(simple);
        matches!(
            simple,
            "Fact"
                | "Theory"
                | "SkippableFact"
                | "SkippableTheory"
                | "Test"
                | "TestMethod"
                | "TestClass"
                | "TestFixture"
                | "TestCase"
                | "DataTestMethod"
                | "InlineData"
        )
    })
}

#[derive(Clone, Copy)]
pub(super) enum LiteralKind {
    String,
    Number,
}

pub(super) fn find_argument_literal<'a>(arg: Node<'a>) -> Option<(Node<'a>, LiteralKind)> {
    let k = kinds();
    let mut cursor = arg.walk();
    if !cursor.goto_first_child() {
        return None;
    }
    loop {
        let c = cursor.node();
        let cid = c.kind_id();
        if cid == k.string_literal
            || cid == k.verbatim_string_literal
            || cid == k.raw_string_literal
            || cid == k.character_literal
        {
            return Some((c, LiteralKind::String));
        } else if cid == k.integer_literal || cid == k.real_literal {
            return Some((c, LiteralKind::Number));
        }
        if !cursor.goto_next_sibling() {
            break;
        }
    }
    None
}

pub(super) fn call_literal_id(rel_path: &str, line: u32, col: u32) -> String {
    let norm = ids::normalize_path_cow(rel_path);
    let mut s = String::with_capacity(16 + norm.len());
    s.push_str("ws:lit:");
    s.push_str(&norm);
    s.push(':');
    push_u32(&mut s, line);
    s.push(':');
    push_u32(&mut s, col);
    s
}

/// Port of `CallSemanticClassifier.Classify` so `SIG-M-I-001` filters non-business literals
/// (Formatting, Logging, Config, Exception, Reflection, QueryBuilder, Routing, Assertion, etc.).
pub(super) fn classify_call_literal_role(receiver: Option<&str>, callee: &str) -> &'static str {
    let recv_lower = receiver.map(|r| r.to_ascii_lowercase()).unwrap_or_default();

    // Exception constructors / throw helpers
    if callee.ends_with("Exception")
        || callee.starts_with("Throw")
        || callee.eq_ignore_ascii_case("throw")
    {
        return "Exception";
    }

    // Reflection
    if matches!(callee, "nameof" | "GetType" | "typeof") {
        return "Reflection";
    }

    // Configuration
    if recv_lower.contains("config")
        || recv_lower.contains("env")
        || recv_lower.contains("environment")
        || callee.eq_ignore_ascii_case("GetConnectionString")
        || callee.eq_ignore_ascii_case("GetSection")
        || callee.eq_ignore_ascii_case("GetRequiredSection")
        || callee.eq_ignore_ascii_case("GetEnvironmentVariable")
        || callee.eq_ignore_ascii_case("GetValue")
    {
        return "Config";
    }

    // Logging / Console / Diagnostics
    if recv_lower.contains("logger")
        || recv_lower.contains("console")
        || recv_lower == "log"
        || recv_lower == "debug"
        || recv_lower == "trace"
        || matches!(
            callee,
            "LogInformation"
                | "LogWarning"
                | "LogError"
                | "LogDebug"
                | "LogTrace"
                | "LogCritical"
                | "WriteLine"
                | "Write"
                | "Markup"
                | "MarkupLine"
        )
    {
        return "Logging";
    }

    // Formatting & String / Path / JSON / Regex manipulation
    if recv_lower.contains("stringbuilder")
        || recv_lower == "sb"
        || recv_lower == "path"
        || recv_lower == "string"
        || recv_lower == "json"
        || recv_lower == "regex"
        || matches!(
            callee,
            "Format"
                | "Join"
                | "Concat"
                | "Split"
                | "Replace"
                | "StartsWith"
                | "EndsWith"
                | "Contains"
                | "IndexOf"
                | "LastIndexOf"
                | "Trim"
                | "TrimStart"
                | "TrimEnd"
                | "ToString"
                | "PadLeft"
                | "PadRight"
                | "Substring"
                | "Combine"
                | "Match"
                | "Matches"
                | "IsMatch"
                | "Append"
                | "AppendLine"
                | "AppendFormat"
                | "AppendJoin"
                | "ToLower"
                | "ToUpper"
                | "ToLowerInvariant"
                | "ToUpperInvariant"
                | "Equals"
                | "Compare"
                | "CompareTo"
                | "ReferenceEquals"
                | "IsNullOrEmpty"
                | "IsNullOrWhiteSpace"
        )
    {
        return "Formatting";
    }

    // Routing
    if matches!(
        callee,
        "MapGet"
            | "MapPost"
            | "MapPut"
            | "MapDelete"
            | "MapPatch"
            | "MapMethods"
            | "MapGroup"
            | "MapHub"
            | "MapGrpcService"
            | "MapHealthChecks"
            | "MapControllers"
            | "MapFallback"
    ) {
        return "Routing";
    }

    // Assertions
    if recv_lower.starts_with("assert") || callee.starts_with("Assert") {
        return "Assertion";
    }

    // Query builders
    if recv_lower.contains("builder") || recv_lower.contains("querybuilder") || recv_lower == "qb" {
        return "QueryBuilder";
    }

    "Business"
}

pub(super) fn extract_base_types<'a>(base_list: Node<'_>, source: &'a str) -> Vec<&'a str> {
    let k = kinds();
    let mut bases = Vec::new();
    let mut cursor = base_list.walk();
    if cursor.goto_first_child() {
        loop {
            let c = cursor.node();
            if c.is_named() && c.kind_id() != k.comment {
                let text = node_text_trimmed(c, source);
                if !text.is_empty() {
                    // Strip primary constructor base(...) arguments if present
                    let before_paren = text.split('(').next().unwrap_or(text).trim();
                    if !before_paren.is_empty() {
                        bases.push(before_paren);
                    }
                }
            }
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }
    bases
}

#[inline]
pub(super) fn strip_generic_args(ty: &str) -> &str {
    ty.split('<').next().unwrap_or(ty).trim()
}

#[inline]
pub(super) fn last_segment(qualified: &str) -> &str {
    qualified.rsplit('.').next().unwrap_or(qualified)
}

#[inline]
pub(super) fn is_likely_interface_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 2 && bytes[0] == b'I' && bytes[1].is_ascii_uppercase()
}

