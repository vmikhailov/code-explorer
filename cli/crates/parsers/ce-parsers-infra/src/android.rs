use std::sync::LazyLock;

use ce_parsers_shared::{
    extract_file_node, ids, ExtractedEdge, ExtractedNode, LanguageParser, NodeKind, ParseContext,
    ParseResult, ParsedFile, RelationshipKind, UnresolvedRef,
};
use regex::Regex;
use rustc_hash::FxHashSet;
use serde_json::json;

static MANIFEST_PKG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<manifest\b[^>]*\bpackage\s*=\s*["']([^"']+)["']"#)
        .expect("valid manifest package regex")
});

static COMPONENT_OPEN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<(activity|activity-alias|service|receiver|provider)\b([^>]*?)(/?)>"#)
        .expect("valid android component open regex")
});

static ANDROID_NAME_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bandroid:name\s*=\s*["']([^"']+)["']"#)
        .expect("valid android:name attr regex")
});

static ANDROID_EXPORTED_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bandroid:exported\s*=\s*["'](true|false)["']"#)
        .expect("valid android:exported attr regex")
});

static ANDROID_AUTHORITIES_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bandroid:authorities\s*=\s*["']([^"']+)["']"#)
        .expect("valid android:authorities attr regex")
});

static INTENT_FILTER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<intent-filter\b[^>]*>(.*?)</intent-filter>"#)
        .expect("valid intent-filter regex")
});

static ACTION_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<action\b[^>]*\bandroid:name\s*=\s*["']([^"']+)["']"#)
        .expect("valid intent action regex")
});

static CATEGORY_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<category\b[^>]*\bandroid:name\s*=\s*["']([^"']+)["']"#)
        .expect("valid intent category regex")
});

static DATA_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<data\b([^>]*)/?>"#).expect("valid intent data tag regex")
});

static SCHEME_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bandroid:scheme\s*=\s*["']([^"']+)["']"#)
        .expect("valid android:scheme attr regex")
});

static HOST_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bandroid:host\s*=\s*["']([^"']+)["']"#)
        .expect("valid android:host attr regex")
});

static PATH_ATTR_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\bandroid:(?:path|pathPrefix|pathPattern)\s*=\s*["']([^"']+)["']"#)
        .expect("valid android:path attr regex")
});

static PERMISSION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?is)<(uses-permission|uses-permission-sdk-23|permission)\b[^>]*\bandroid:name\s*=\s*["']([^"']+)["']"#,
    )
    .expect("valid android permission regex")
});

/// Full Android manifest scanner (`AndroidManifest.xml`): extracts `activity`, `activity-alias`,
/// `service`, `receiver`, `provider` -> `EntryPoint` (with launcher/exported/authorities metadata),
/// `<intent-filter>` deep links & intent actions -> `Endpoint`, and `<uses-permission>` -> `Policy`.
pub struct AndroidParser;

impl LanguageParser for AndroidParser {
    fn name(&self) -> &'static str {
        "android"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    fn filenames(&self) -> &'static [&'static str] {
        &["AndroidManifest.xml"]
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let file_id = ctx.file_id();
        let src = ctx.source;

        let package_name = MANIFEST_PKG_RE
            .captures(src)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str());

        let proj_key = ctx.project_name.unwrap_or(ctx.file_path);
        let mut seen_components: FxHashSet<String> = FxHashSet::default();
        let mut seen_endpoints: FxHashSet<String> = FxHashSet::default();
        let mut seen_permissions: FxHashSet<String> = FxHashSet::default();

        // 1. Activities, services, receivers, providers -> `NodeKind::EntryPoint` + `<intent-filter>` -> `NodeKind::Endpoint`
        for cap in COMPONENT_OPEN_RE.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue; };
            let comp_kind = cap.get(1).map(|m| m.as_str()).unwrap_or("activity");
            let attrs = cap.get(2).map(|m| m.as_str()).unwrap_or("");
            let is_self_closing = cap.get(3).map(|m| !m.as_str().is_empty()).unwrap_or(false);

            let Some(raw_name) = ANDROID_NAME_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };

            let exported = ANDROID_EXPORTED_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().eq_ignore_ascii_case("true"));
            let authorities = ANDROID_AUTHORITIES_ATTR_RE
                .captures(attrs)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().trim());

            let fq_name = resolve_android_class_name(package_name, raw_name);
            let ep_id = ids::entrypoint_id(proj_key, comp_kind, &fq_name);
            let line = byte_offset_to_line(src, full.start());

            // Extract component body up to closing `</comp_kind>` when not self-closing.
            let body = if is_self_closing {
                ""
            } else {
                let close_tag = format!("</{comp_kind}>");
                let after = &src[full.end()..];
                after
                    .find(&close_tag)
                    .map(|idx| &after[..idx])
                    .unwrap_or("")
            };

            let mut is_launcher = false;
            let mut deep_links: Vec<(String, String)> = Vec::new();
            let mut intent_actions: Vec<String> = Vec::new();

            for filter_cap in INTENT_FILTER_RE.captures_iter(body) {
                let filter_body = filter_cap.get(1).map(|m| m.as_str()).unwrap_or("");
                let actions: Vec<&str> = ACTION_TAG_RE
                    .captures_iter(filter_body)
                    .filter_map(|c| c.get(1).map(|m| m.as_str().trim()))
                    .collect();
                let categories: Vec<&str> = CATEGORY_TAG_RE
                    .captures_iter(filter_body)
                    .filter_map(|c| c.get(1).map(|m| m.as_str().trim()))
                    .collect();

                let has_main = actions
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case("android.intent.action.MAIN"));
                let has_launcher = categories
                    .iter()
                    .any(|c| c.eq_ignore_ascii_case("android.intent.category.LAUNCHER"));
                if has_main && has_launcher {
                    is_launcher = true;
                }

                let has_view = actions
                    .iter()
                    .any(|a| a.eq_ignore_ascii_case("android.intent.action.VIEW"));
                if has_view {
                    for data_cap in DATA_TAG_RE.captures_iter(filter_body) {
                        let data_attrs = data_cap.get(1).map(|m| m.as_str()).unwrap_or("");
                        if let Some(scheme) = SCHEME_ATTR_RE
                            .captures(data_attrs)
                            .and_then(|c| c.get(1))
                            .map(|m| m.as_str().trim())
                            .filter(|s| !s.is_empty())
                        {
                            let host = HOST_ATTR_RE
                                .captures(data_attrs)
                                .and_then(|c| c.get(1))
                                .map(|m| m.as_str().trim())
                                .unwrap_or("*");
                            let path = PATH_ATTR_RE
                                .captures(data_attrs)
                                .and_then(|c| c.get(1))
                                .map(|m| m.as_str().trim())
                                .unwrap_or("");
                            let route = format!("{scheme}://{host}{path}");
                            deep_links.push((scheme.to_owned(), route));
                        }
                    }
                }

                for act in actions {
                    if !act.eq_ignore_ascii_case("android.intent.action.MAIN")
                        && !act.eq_ignore_ascii_case("android.intent.action.VIEW")
                    {
                        intent_actions.push(act.to_owned());
                    }
                }
            }

            if seen_components.insert(ep_id.clone()) {
                let mut node = ExtractedNode::new(&ep_id, NodeKind::EntryPoint, &fq_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("android")
                    .with_line_range(line, line)
                    .with_prop("android_component", json!(comp_kind))
                    .with_prop("is_launcher", json!(is_launcher));
                if let Some(exp) = exported {
                    node = node.with_prop("exported", json!(exp));
                }
                if let Some(auth) = authorities {
                    node = node.with_prop("authorities", json!(auth));
                }
                if !intent_actions.is_empty() {
                    node = node.with_prop("intent_actions", json!(intent_actions));
                }

                pf.add_node(node);
                pf.add_edge(ExtractedEdge::new(
                    &file_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));

                // Link to the implementing Kotlin/Java class via UnresolvedRef.
                let short_name = fq_name.rsplit('.').next().unwrap_or(&fq_name);
                pf.add_unresolved(
                    UnresolvedRef::new(&ep_id, short_name, RelationshipKind::Handles)
                        .with_qualifier(&fq_name)
                        .with_line(line),
                );
            }

            // Emit deep link `<intent-filter>` -> `NodeKind::Endpoint`
            for (scheme, route) in deep_links {
                let dl_id = ids::endpoint_id(proj_key, "VIEW", &route);
                if seen_endpoints.insert(dl_id.clone()) {
                    pf.add_node(
                        ExtractedNode::new(&dl_id, NodeKind::Endpoint, format!("VIEW {route}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("android")
                            .with_line_range(line, line)
                            .with_prop("http_method", json!("VIEW"))
                            .with_prop("route", json!(route))
                            .with_prop("protocol", json!("DeepLink"))
                            .with_prop("scheme", json!(scheme))
                            .with_prop("activity", json!(&fq_name)),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &dl_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }

            // Emit non-MAIN/VIEW intent actions (e.g. broadcast receiver / service actions) -> `NodeKind::Endpoint`
            for action in intent_actions {
                let act_id = ids::endpoint_id(proj_key, "INTENT", &action);
                if seen_endpoints.insert(act_id.clone()) {
                    pf.add_node(
                        ExtractedNode::new(&act_id, NodeKind::Endpoint, format!("INTENT {action}"))
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("android")
                            .with_line_range(line, line)
                            .with_prop("http_method", json!("INTENT"))
                            .with_prop("route", json!(action))
                            .with_prop("protocol", json!("AndroidIntent"))
                            .with_prop("component", json!(&fq_name)),
                    );
                    pf.add_edge(ExtractedEdge::new(
                        &ep_id,
                        &act_id,
                        RelationshipKind::Exposes,
                    ));
                }
            }
        }

        // 2. Permissions -> `NodeKind::Policy`
        for cap in PERMISSION_RE.captures_iter(src) {
            let Some(full) = cap.get(0) else { continue; };
            let tag = cap.get(1).map(|m| m.as_str()).unwrap_or("uses-permission");
            let perm_name = cap.get(2).map(|m| m.as_str()).unwrap_or("");
            if perm_name.is_empty() || !seen_permissions.insert(perm_name.to_string()) {
                continue;
            }
            let policy_id = ids::symbol_id(ctx.file_path, NodeKind::Policy, perm_name);
            let line = byte_offset_to_line(src, full.start());

            pf.add_node(
                ExtractedNode::new(&policy_id, NodeKind::Policy, perm_name)
                    .with_path(ctx.file_path)
                    .with_file_path(ctx.file_path)
                    .with_language("android")
                    .with_line_range(line, line)
                    .with_prop("policy_kind", json!(tag)),
            );
            pf.add_edge(ExtractedEdge::new(
                &file_id,
                &policy_id,
                RelationshipKind::Contains,
            ));
        }

        Ok(pf)
    }
}

fn resolve_android_class_name(package: Option<&str>, raw: &str) -> String {
    if let Some(pkg) = package {
        if raw.starts_with('.') {
            let mut s = String::with_capacity(pkg.len() + raw.len());
            s.push_str(pkg);
            s.push_str(raw);
            return s;
        }
        if !raw.contains('.') {
            let mut s = String::with_capacity(pkg.len() + 1 + raw.len());
            s.push_str(pkg);
            s.push('.');
            s.push_str(raw);
            return s;
        }
    }
    raw.to_string()
}

fn byte_offset_to_line(src: &str, offset: usize) -> u32 {
    src.as_bytes()[..offset.min(src.len())]
        .iter()
        .filter(|&&b| b == b'\n')
        .count() as u32
        + 1
}

#[cfg(test)]
#[path = "android_tests.rs"]
mod tests;
