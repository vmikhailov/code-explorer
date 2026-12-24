//! Pure UAST ColdFusion manifest parser (`box.json`, `Application.cfc`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration`
//! + `PackageDependency` + `BuildProperty`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span,
};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRoleHint, SourceSlice, TextSpan,
    UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("coldfusion.box");

pub const COLDFUSION_PREFERRED_PARSERS: &[ParserId] = &[
    files::coldfusion::ID,
    ce_parser_common::json::ID,
    ce_parser_common::sql::ID,
    ce_parser_common::xml::ID,
    ce_parser_common::markdown::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct BoxJsonParser;

impl ProjectParser for BoxJsonParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "coldfusion"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["box.json", "Application.cfc", "Application.cfm"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "box.json"
            || low == "server.json"
            || low == "application.cfc"
            || low == "application.cfm"
    }

    fn manifest_is_also_source(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("Application.cfc")
            || file_name.eq_ignore_ascii_case("Application.cfm")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["modules", "coldbox", "testbox", ".git"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        COLDFUSION_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        if ctx.file_name().eq_ignore_ascii_case("Application.cfc") {
            return parse_application_cfc(ctx);
        }
        if ctx.file_name().eq_ignore_ascii_case("Application.cfm") {
            return parse_application_cfm(ctx);
        }
        parse_box_json(ctx)
    }
}

fn doc_span_for(source: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

fn parse_box_json(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity(32);
    let mut deps = Vec::new();
    let mut props = Vec::new();
    let doc_span = doc_span_for(source);

    let parsed: serde_json::Value =
        serde_json::from_str(source).unwrap_or(serde_json::Value::Null);
    let name_str = parsed
        .get("name")
        .or_else(|| parsed.get("slug"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("coldfusion-app");
    let pkg_str = parsed
        .get("slug")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(name_str);

    {
        let k = arena.intern_str("has_box_json");
        let v = arena.intern_str("true");
        props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
    }
    for prop_key in ["version", "type", "cfengine", "shortDescription"] {
        if let Some(val) = parsed.get(prop_key).and_then(|v| v.as_str())
            && !val.is_empty()
        {
            let k = arena.intern_str(prop_key);
            let v = arena.intern_str(val);
            props.push(arena.alloc(doc_span, NodePayload::BuildProperty { key: k, value: v }));
        }
    }

    let mut has_web = false;
    let mut has_runtime_testbox = false;
    for (field, scope) in [
        ("dependencies", DependencyScope::Runtime),
        ("devDependencies", DependencyScope::Dev),
    ] {
        if let Some(map) = parsed.get(field).and_then(|v| v.as_object()) {
            for (pkg, ver_val) in map {
                let low = pkg.to_ascii_lowercase();
                if matches!(low.as_str(), "coldbox" | "fw1" | "taffy" | "preside" | "cborm") {
                    has_web = true;
                }
                if scope == DependencyScope::Runtime && low == "testbox" {
                    has_runtime_testbox = true;
                }
                let p_slice = arena.intern_str(pkg);
                let v_slice = ver_val
                    .as_str()
                    .map(|s| arena.intern_str(s))
                    .unwrap_or(SourceSlice::EMPTY);
                deps.push(arena.alloc(
                    doc_span,
                    NodePayload::PackageDependency {
                        name: p_slice,
                        version: v_slice,
                        scope,
                        is_workspace_inherited: false,
                    },
                ));
            }
        }
    }

    let box_type = parsed
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_test = box_type == "testing" || (has_runtime_testbox && !has_web && box_type.is_empty());
    let role_hint = if is_test {
        ProjectRoleHint::TestSuite
    } else if has_web || box_type == "web" || box_type == "mvc" {
        ProjectRoleHint::Service
    } else if box_type == "commandbox-modules" || box_type == "cli" {
        ProjectRoleHint::Cli
    } else if box_type == "modules" || box_type == "library" {
        ProjectRoleHint::Library
    } else {
        ProjectRoleHint::Application
    };

    let name_slice = arena.intern_str(name_str);
    let pkg_slice = arena.intern_str(pkg_str);
    let eco = arena.intern_str("coldfusion");
    let ptype = arena.intern_str("commandbox");
    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);

    let proj = arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: pkg_slice,
            ecosystem: eco,
            project_type: ptype,
            role_hint,
            is_test,
            dependencies: dep_range,
            project_refs: NodeRange::EMPTY,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    let children = arena.push_children(&[proj]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn parse_application_cfc(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity(24);
    let mut props = Vec::new();
    let mut app_names: Vec<String> = Vec::new();

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let mut trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), idx as u32);
        line_start += raw_line.len();

        if trimmed.len() >= 6 && trimmed[..6].eq_ignore_ascii_case("<cfset")
            && trimmed.as_bytes().get(6).is_some_and(u8::is_ascii_whitespace)
        {
            trimmed = trimmed[6..].trim().trim_end_matches('>').trim_end_matches('/').trim();
        }

        let low = trimmed.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("this.") {
            let orig_rest = &trimmed[trimmed.len() - rest.len()..];
            if let Some((key_raw, val_raw)) = orig_rest.split_once('=') {
                if val_raw.trim_start().starts_with('=') {
                    continue;
                }
                let key = key_raw.trim();
                if key.is_empty()
                    || !key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
                {
                    continue;
                }
                if let Some(cleaned) = clean_cfml_assignment_value(val_raw) {
                    if key.eq_ignore_ascii_case("name") {
                        let name_clean = strip_app_version_suffix(
                            cleaned.trim_matches(['-', '_', '.', ' ']),
                        );
                        if !name_clean.is_empty()
                            && !app_names.iter().any(|n| n.eq_ignore_ascii_case(name_clean))
                        {
                            app_names.push(name_clean.to_owned());
                        }
                    }
                    let k = arena.intern_str(key);
                    let v = arena.intern_str(&cleaned);
                    props.push(arena.alloc(
                        sp,
                        NodePayload::BuildProperty { key: k, value: v },
                    ));
                }
            }
        }
    }

    let is_minimal_app = app_names.is_empty() && props.is_empty();
    let app_name_refs: Vec<&str> = app_names.iter().map(String::as_str).collect();
    let resolved_name = resolve_application_name(&app_name_refs, ctx.file_path);
    let is_test = cfc_extends_testbox(source);
    if is_minimal_app {
        let k = arena.intern_str("cf_minimal_app");
        let v = arena.intern_str("true");
        props.push(arena.alloc(
            doc_span_for(source),
            NodePayload::BuildProperty { key: k, value: v },
        ));
    }
    let role_hint = if is_test {
        ProjectRoleHint::TestSuite
    } else {
        ProjectRoleHint::Application
    };
    let name_slice = arena.intern_str(&resolved_name);
    let eco = arena.intern_str("coldfusion");
    let ptype = arena.intern_str("coldfusion");
    let doc_span = doc_span_for(source);
    let prop_range = arena.push_children(&props);

    let proj = arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: name_slice,
            ecosystem: eco,
            project_type: ptype,
            role_hint,
            is_test,
            dependencies: NodeRange::EMPTY,
            project_refs: NodeRange::EMPTY,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    let children = arena.push_children(&[proj]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

/// Resolves the canonical ColdFusion application name from collected `this.name` literals.
///
/// - Single `this.name` literal -> use it directly.
/// - Multiple conditional `this.name` literals (e.g. `NSAProd` / `NSATest` / `NSAEnt`) ->
///   extract their shared prefix when >= 3 chars (`NSA`), else prefer the parent folder name,
///   else fall back to the first declared name.
fn resolve_application_name(app_names: &[&str], manifest_path: &str) -> String {
    if app_names.len() == 1 {
        return app_names[0].to_owned();
    }
    if app_names.len() > 1 {
        let first = app_names[0];
        let mut prefix_bytes = first.len();
        for other in &app_names[1..] {
            let common = first
                .bytes()
                .zip(other.bytes())
                .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                .count();
            prefix_bytes = prefix_bytes.min(common);
        }
        // Keep UTF-8 boundary and trim trailing separators.
        while prefix_bytes > 0 && !first.is_char_boundary(prefix_bytes) {
            prefix_bytes -= 1;
        }
        let shared = first[..prefix_bytes].trim_end_matches(['_', '-', ' ', '.']);
        if shared.len() >= 3 {
            return shared.to_owned();
        }
    }
    if let Some(parent) = manifest_path
        .replace('\\', "/")
        .rsplit_once('/')
        .map(|(dir, _)| dir.rsplit('/').next().unwrap_or(""))
        .filter(|s| !s.is_empty() && *s != ".")
    {
        return parent.to_owned();
    }
    app_names
        .first()
        .copied()
        .unwrap_or("coldfusion-app")
        .to_owned()
}

fn strip_app_version_suffix(raw: &str) -> &str {
    if let Some((head, tail)) = raw.rsplit_once(' ') {
        let t = tail.trim();
        let ver = t.strip_prefix('v').or_else(|| t.strip_prefix('V')).unwrap_or("");
        if !ver.is_empty()
            && ver.bytes().any(|b| b.is_ascii_digit())
            && ver.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        {
            return head.trim();
        }
    }
    raw
}

fn parse_application_cfm(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity(16);
    let mut props = Vec::new();
    let mut app_name: Option<String> = None;

    let has_cfapp = find_cfapplication_tag(source).is_some();
    if let Some((tag_start, tag_end)) = find_cfapplication_tag(source) {
        let tag_body = &source[tag_start..tag_end];
        if let Some(val) = extract_tag_attr(tag_body, "name")
            && let Some(cleaned) = clean_cfml_assignment_value(val)
        {
            let clean = strip_app_version_suffix(cleaned.trim_matches(['-', '_', '.', ' ']));
            if !clean.is_empty() {
                app_name = Some(clean.to_owned());
            }
        }
        if let Some(ds) = extract_tag_attr(tag_body, "datasource")
            && let Some(ds_clean) = clean_cfml_assignment_value(ds)
        {
            let k = arena.intern_str("datasource");
            let v = arena.intern_str(&ds_clean);
            props.push(arena.alloc(
                doc_span_for(source),
                NodePayload::BuildProperty { key: k, value: v },
            ));
        }
    }
    if !has_cfapp {
        let k = arena.intern_str("cf_minimal_app");
        let v = arena.intern_str("true");
        props.push(arena.alloc(
            doc_span_for(source),
            NodePayload::BuildProperty { key: k, value: v },
        ));
    }

    let is_test = false;
    let role_hint = ProjectRoleHint::Application;
    let name_slice = arena.intern_str(app_name.as_deref().unwrap_or("coldfusion-app"));
    let eco = arena.intern_str("coldfusion");
    let ptype = arena.intern_str("coldfusion");
    let doc_span = doc_span_for(source);
    let prop_range = arena.push_children(&props);

    let proj = arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: name_slice,
            ecosystem: eco,
            project_type: ptype,
            role_hint,
            is_test,
            dependencies: NodeRange::EMPTY,
            project_refs: NodeRange::EMPTY,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    let children = arena.push_children(&[proj]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn strip_cfml_interpolations(raw: &str) -> String {
    if !raw.contains('#') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'#' {
                out.push('#');
                i += 2;
                continue;
            }
            if let Some(rel_end) = raw[i + 1..].find('#') {
                i += 1 + rel_end + 1;
                continue;
            }
            break;
        }
        if let Some(ch) = raw[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn split_cfml_concat_parts(raw: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = raw.as_bytes();
    let mut quote: Option<u8> = None;
    let mut hash_depth = false;
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'#' {
                    hash_depth = !hash_depth;
                } else if b == b'&' && !hash_depth {
                    parts.push(raw[start..i].trim());
                    start = i + 1;
                }
            }
        }
    }
    parts.push(raw[start..].trim());
    parts
}

fn clean_cfml_assignment_value(val_raw: &str) -> Option<String> {
    let trimmed = val_raw.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts = split_cfml_concat_parts(trimmed);
    if parts.len() > 1 {
        let mut combined = String::new();
        for seg in parts {
            let is_quoted = (seg.starts_with('"') && seg.ends_with('"') && seg.len() >= 2)
                || (seg.starts_with('\'') && seg.ends_with('\'') && seg.len() >= 2);
            if is_quoted {
                let inner = &seg[1..seg.len() - 1];
                combined.push_str(&strip_cfml_interpolations(inner));
            }
        }
        let cleaned = combined.trim().to_owned();
        return (!cleaned.is_empty()).then_some(cleaned);
    }

    let unquoted = if (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    let stripped = strip_cfml_interpolations(unquoted);
    let cleaned = stripped.trim().to_owned();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn cfc_extends_testbox(source: &str) -> bool {
    let low = source.to_ascii_lowercase();
    for line in low.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with("/*") || trimmed.starts_with("<!---") {
            continue;
        }
        if (trimmed.contains("component") || trimmed.contains("<cfcomponent"))
            && trimmed.contains("extends")
            && (trimmed.contains("testbox.")
                || trimmed.contains("coldbox.system.testing.")
                || trimmed.contains("mxunit.")
                || trimmed.contains("basespec")
                || trimmed.contains("basetestcase"))
        {
            return true;
        }
    }
    false
}

fn find_cfapplication_tag(source: &str) -> Option<(usize, usize)> {
    const TAG: &[u8] = b"<cfapplication";
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if i + 5 <= len && &bytes[i..i + 5] == b"<!---" {
            // Skip CFML comment (`<!--- ... --->`)
            i += 5;
            if let Some(end_rel) = source[i..].find("--->") {
                i += end_rel + 4;
                continue;
            }
            return None;
        }
        if i + TAG.len() <= len && bytes[i..i + TAG.len()].eq_ignore_ascii_case(TAG) {
            let after_tag = i + TAG.len();
            let delim_ok = after_tag < len
                && (bytes[after_tag].is_ascii_whitespace()
                    || bytes[after_tag] == b'>'
                    || bytes[after_tag] == b'/');
            if delim_ok {
                let mut j = after_tag;
                let mut quote: Option<u8> = None;
                while j < len {
                    let b = bytes[j];
                    match quote {
                        Some(q) if b == q => quote = None,
                        Some(_) => {}
                        None if b == b'"' || b == b'\'' => quote = Some(b),
                        None if b == b'>' => return Some((i, j)),
                        None => {}
                    }
                    j += 1;
                }
                return None;
            }
        }
        i += 1;
    }
    None
}

fn extract_tag_attr<'a>(raw: &'a str, attr: &str) -> Option<&'a str> {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let attr_bytes = attr.as_bytes();
    let mut i = 0usize;
    // Skip `<tagname`
    if bytes.first() == Some(&b'<') {
        i = 1;
        while i < len && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < len
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
        {
            i += 1;
        }
        let name_end = i;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                i += 1;
                let val_start = i;
                while i < len && bytes[i] != q {
                    i += 1;
                }
                let val_end = i;
                if i < len {
                    i += 1;
                }
                if name_end > name_start
                    && bytes[name_start..name_end].eq_ignore_ascii_case(attr_bytes)
                {
                    return Some(&raw[val_start..val_end]);
                }
                continue;
            }
        }
        if name_end == name_start {
            i += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_role(path: &str, src: &str) -> (ProjectRoleHint, bool) {
        let (arena, _) = BoxJsonParser
            .parse_manifest_to_uast(&ParseContext::new(path, src))
            .expect("box manifest");
        arena
            .nodes
            .iter()
            .find_map(|n| match &n.payload {
                NodePayload::ProjectDeclaration {
                    role_hint, is_test, ..
                } => Some((*role_hint, *is_test)),
                _ => None,
            })
            .expect("ProjectDeclaration")
    }

    #[test]
    fn coldfusion_is_test_uses_descriptors_and_cfc_inheritance() {
        assert_eq!(
            box_role("tests/Application.cfc", "component { this.name = 'App'; }"),
            (ProjectRoleHint::Application, false)
        );
        assert_eq!(
            box_role(
                "specs/Application.cfc",
                "component extends=\"testbox.system.BaseSpec\" { this.name = 'Suite'; }"
            ),
            (ProjectRoleHint::TestSuite, true)
        );
        assert_eq!(
            box_role(
                "box.json",
                r#"{"name":"suite","type":"testing","dependencies":{"testbox":"^5.0.0"}}"#
            ),
            (ProjectRoleHint::TestSuite, true)
        );
        assert_eq!(
            box_role(
                "box.json",
                r#"{"name":"api","type":"web","devDependencies":{"testbox":"^5.0.0"}}"#
            ),
            (ProjectRoleHint::Service, false)
        );
    }

    #[test]
    fn conditional_application_cfc_names_resolve_shared_prefix_not_last_branch() {
        let src = r#"
<cfcomponent>
  <cfscript>
    if (findNoCase('prod', machineName)) {
      this.name = "NSAProd v2.0";
    } else if (findNoCase('test', machineName)) {
      this.name = "NSATest v2.0";
    } else {
      this.name = "NSAEnt v2.0";
    }
    if (findNoCase('devprod', cgi.server_name)) {
      this.name = "NSATest v2.0";
    }
  </cfscript>
</cfcomponent>
"#;
        let (arena, _) = BoxJsonParser
            .parse_manifest_to_uast(&ParseContext::new("CF_apps_NSA/Application.cfc", src))
            .expect("parse Application.cfc");
        let proj_name = arena
            .nodes
            .iter()
            .find_map(|n| match &n.payload {
                NodePayload::ProjectDeclaration { name, .. } => {
                    Some(arena.slice_str(*name, src))
                }
                _ => None,
            })
            .expect("ProjectDeclaration");
        assert_eq!(proj_name, "NSA");
    }

    #[test]
    fn application_cfc_handles_cfml_interpolations_and_concat_cleanly() {
        let src = r##"
component {
    this.name = "MyWheelsApp-#server.lucee.version#";
    this.datasource = "#request.appDsn#";
    this.sessionManagement = true;
}
"##;
        let (arena, _) = BoxJsonParser
            .parse_manifest_to_uast(&ParseContext::new("my-app/Application.cfc", src))
            .expect("parse Application.cfc with interpolation");
        let mut proj_name = String::new();
        let mut ds_vals = Vec::new();
        arena.walk_preorder_pruning(arena.root.expect("root"), |id| {
            if let Some(n) = arena.get(id) {
                match &n.payload {
                    NodePayload::ProjectDeclaration { name, .. } => {
                        proj_name = arena.slice_trimmed(*name, src).to_owned();
                    }
                    NodePayload::BuildProperty { key, value }
                        if arena.slice_trimmed(*key, src) == "datasource" =>
                    {
                        ds_vals.push(arena.slice_trimmed(*value, src).to_owned());
                    }
                    _ => {}
                }
            }
            true
        });
        assert_eq!(proj_name, "MyWheelsApp");
        assert!(ds_vals.is_empty(), "pure interpolation datasource should be omitted: {ds_vals:?}");

        let pure_interp_src = r##"
component {
    this.name = "#server.lucee.version#";
}
"##;
        let (pa, _) = BoxJsonParser
            .parse_manifest_to_uast(&ParseContext::new("fallback-dir/Application.cfc", pure_interp_src))
            .expect("parse pure interpolation Application.cfc");
        let fallback_name = pa
            .nodes
            .iter()
            .find_map(|n| match &n.payload {
                NodePayload::ProjectDeclaration { name, .. } => {
                    Some(pa.slice_str(*name, pure_interp_src).to_owned())
                }
                _ => None,
            })
            .expect("ProjectDeclaration");
        assert_eq!(fallback_name, "fallback-dir");

        assert_eq!(
            box_role(
                "sub/Application.cfc",
                "component extends=\"coldbox.system.testing.BaseTestCase\" {}"
            ),
            (ProjectRoleHint::TestSuite, true)
        );
    }
}
