//! Layer 5 `Cache` lineage enricher (`CacheLineageEnricher.cs`).
//!
//! Resolves cache backing engines (`redis`, `hybrid`, `distributed`, `memcached`, `memory`,
//! `http-output`) from enclosing field/parameter/variable types as well as cache annotations,
//! extracts first-argument cache key patterns where available, and emits `Cache`, `AccessedBy`,
//! `ReadsCache`, `WritesCache`, and `InvalidatesCache`.

use ce_ontology::{CacheEngineKind, CacheOperationKind, NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, UnresolvedRef, ids};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use super::{TypeSummary, extract_attr_strings, is_test_node, prop, split_receiver_and_method};

#[allow(clippy::too_many_arguments)]
pub(super) fn enrich_caches(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
    unresolved: &[UnresolvedRef],
    var_bindings: &[(String, String, String)],
    fn_to_type: &FxHashMap<&str, TypeSummary<'_>>,
    registry: &ce_parsers_shared::ParserRegistry,
    existing_ids: &mut FxHashSet<String>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    let receiver_engines = build_cache_receiver_map(nodes, var_bindings, registry);
    let call_keys_by_fn = build_arg0_cache_keys(nodes, edges);
    let urefs_by_fn = group_calls_by_fn(unresolved);
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();

    for node in nodes {
        if node.kind != NodeKind::Function
            || node.name == "<module_init>"
            || is_test_node(node)
        {
            continue;
        }
        let parent_type = fn_to_type.get(node.id.as_str());
        if parent_type.is_some_and(|t| t.is_test) {
            continue;
        }
        let file_path = node
            .file_path
            .as_deref()
            .or(node.path.as_deref())
            .unwrap_or("");
        let profile = node
            .prop("language")
            .and_then(|v| v.as_str())
            .map(|l| registry.semantic_profile_for_language(l))
            .unwrap_or_else(|| registry.semantic_profile_for_path(file_path));

        let default_region = normalize_region_name(parent_type.map_or(node.name.as_str(), |t| t.name));

        // 1. Function & enclosing-type cache annotations (`@Cacheable`, `[OutputCache]`, `@lru_cache`)
        let mut all_attrs = extract_attr_strings(node);
        if let Some(pt) = parent_type {
            all_attrs.extend(pt.attrs.iter().copied());
        }
        for attr in all_attrs {
            if let Some((eng, is_read, is_write, is_inv)) = classify_cache_annotation(attr, profile)
            {
                let cid = ensure_cache_and_access(
                    &node.id,
                    file_path,
                    &default_region,
                    eng,
                    existing_ids,
                    &mut seen_edges,
                    new_nodes,
                    new_edges,
                );
                emit_polarity_edges(
                    &node.id,
                    &cid,
                    is_read,
                    is_write,
                    is_inv,
                    &mut seen_edges,
                    new_edges,
                );
            }
        }

        // 2. Call-site cache operations (`this.client.hget(...)`, `_cache.GetOrCreateAsync(...)`)
        let Some(call_refs) = urefs_by_fn.get(node.id.as_str()) else {
            continue;
        };
        let fn_keys = call_keys_by_fn.get(node.id.as_str());

        for uref in call_refs {
            let Some((recv, method)) = extract_cache_receiver_and_method(uref) else {
                continue;
            };
            let Some(engine) = resolve_receiver_engine(file_path, recv, &receiver_engines, profile)
            else {
                continue;
            };
            let op = profile.classify_cache_operation(method);
            let Some(op) = op else {
                continue;
            };

            let region = uref
                .line
                .and_then(|ln| fn_keys.and_then(|m| m.get(&ln)).cloned())
                .unwrap_or_else(|| default_region.clone());

            let cid = ensure_cache_and_access(
                &node.id,
                file_path,
                &region,
                engine,
                existing_ids,
                &mut seen_edges,
                new_nodes,
                new_edges,
            );
            let (r, w, inv) = match op {
                CacheOperationKind::ReadThrough => (true, true, false),
                CacheOperationKind::ReadOnly => (true, false, false),
                CacheOperationKind::Write => (false, true, false),
                CacheOperationKind::Invalidate => (false, false, true),
            };
            emit_polarity_edges(&node.id, &cid, r, w, inv, &mut seen_edges, new_edges);
        }
    }
}

fn build_cache_receiver_map<'a>(
    nodes: &'a [ExtractedNode],
    var_bindings: &'a [(String, String, String)],
    registry: &ce_parsers_shared::ParserRegistry,
) -> FxHashMap<(&'a str, &'a str), CacheEngineKind> {
    let mut map: FxHashMap<(&'a str, &'a str), CacheEngineKind> = FxHashMap::default();
    for n in nodes {
        if !matches!(n.kind, NodeKind::Member | NodeKind::Parameter) || n.name.is_empty() {
            continue;
        }
        let fp = n.file_path.as_deref().or(n.path.as_deref()).unwrap_or("");
        if fp.is_empty() {
            continue;
        }
        let profile = n
            .prop("language")
            .and_then(|v| v.as_str())
            .map(|l| registry.semantic_profile_for_language(l))
            .unwrap_or_else(|| registry.semantic_profile_for_path(fp));
        if let Some(dt) = prop(n, "data_type")
            .or_else(|| prop(n, "field_type"))
            .and_then(|v| v.as_str())
            && let Some(eng) = profile.classify_cache_engine_from_type(dt)
        {
            map.insert((fp, n.name.as_str()), eng);
        }
    }
    for (fp, var_name, raw_ty) in var_bindings {
        if !fp.is_empty()
            && !var_name.is_empty()
            && let Some(eng) = registry
                .semantic_profile_for_path(fp)
                .classify_cache_engine_from_type(raw_ty)
        {
            map.entry((fp.as_str(), var_name.as_str())).or_insert(eng);
        }
    }
    map
}

fn build_arg0_cache_keys(
    nodes: &[ExtractedNode],
    edges: &[ExtractedEdge],
) -> FxHashMap<String, FxHashMap<u32, String>> {
    let mut arg0_by_id: FxHashMap<&str, (u32, String)> = FxHashMap::default();
    for n in nodes {
        if !matches!(n.kind, NodeKind::CallArgument | NodeKind::CallLiteral) {
            continue;
        }
        let idx = prop(n, "arg_index")
            .or_else(|| prop(n, "index"))
            .and_then(|v| v.as_u64());
        if idx != Some(0) {
            continue;
        }
        let line = prop(n, "line")
            .or_else(|| prop(n, "start_line"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        if line == 0 {
            continue;
        }
        let raw = prop(n, "resolved_value")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| prop(n, "value").and_then(|v| v.as_str()))
            .unwrap_or(n.name.as_str());
        if let Some(norm) = normalize_cache_key(raw) {
            arg0_by_id.insert(n.id.as_str(), (line, norm));
        }
    }

    let mut by_fn: FxHashMap<String, FxHashMap<u32, String>> = FxHashMap::default();
    for e in edges {
        if matches!(
            e.kind,
            RelationshipKind::PassesArgument | RelationshipKind::PassesLiteral
        ) && let Some((line, key)) = arg0_by_id.get(e.to_id.as_str())
        {
            by_fn
                .entry(e.from_id.clone())
                .or_default()
                .entry(*line)
                .or_insert_with(|| key.clone());
        }
    }
    by_fn
}

fn group_calls_by_fn(unresolved: &[UnresolvedRef]) -> FxHashMap<&str, Vec<&UnresolvedRef>> {
    let mut map: FxHashMap<&str, Vec<&UnresolvedRef>> = FxHashMap::default();
    for r in unresolved {
        if r.kind == RelationshipKind::Calls {
            map.entry(r.from_id.as_str()).or_default().push(r);
        }
    }
    map
}

fn extract_cache_receiver_and_method(uref: &UnresolvedRef) -> Option<(&str, &str)> {
    if let Some(q) = uref.qualifier.as_deref().filter(|s| !s.is_empty()) {
        let leaf = q
            .trim_start_matches("this.")
            .trim_start_matches("self.")
            .rsplit('.')
            .next()
            .unwrap_or(q);
        let method = uref
            .target_name
            .rsplit(['.', ':'])
            .next()
            .unwrap_or(uref.target_name.as_str());
        return (!leaf.is_empty() && !method.is_empty()).then_some((leaf, method));
    }
    if let Some(rest) = uref.target_name.strip_prefix("Cache::") {
        return (!rest.is_empty()).then_some(("Cache::", rest));
    }
    let (Some(recv), method) = split_receiver_and_method(&uref.target_name) else {
        return None;
    };
    Some((recv, method))
}

fn resolve_receiver_engine(
    file_path: &str,
    recv: &str,
    receiver_engines: &FxHashMap<(&str, &str), CacheEngineKind>,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<CacheEngineKind> {
    if let Some(&eng) = receiver_engines.get(&(file_path, recv)) {
        return Some(eng);
    }
    profile.classify_cache_engine_from_receiver(recv)
}

fn classify_cache_annotation(
    attr: &str,
    profile: &ce_parsers_shared::LanguageSemanticProfile,
) -> Option<(CacheEngineKind, bool, bool, bool)> {
    let trimmed = attr.trim().trim_start_matches('@');
    if trimmed.contains("Cacheable") {
        return Some((CacheEngineKind::Distributed, true, true, false));
    }
    if trimmed.contains("OutputCache")
        || trimmed.contains("ResponseCache")
        || trimmed.contains("CacheInterceptor")
    {
        return Some((CacheEngineKind::HttpOutput, true, true, false));
    }
    if trimmed.to_ascii_lowercase().contains("lru_cache") {
        return Some((CacheEngineKind::Memory, true, true, false));
    }
    for &(prefix, rel) in profile.cache_attr_rules {
        if trimmed.starts_with(prefix) {
            return match rel {
                RelationshipKind::WritesCache => {
                    Some((CacheEngineKind::Distributed, false, true, false))
                }
                RelationshipKind::InvalidatesCache => {
                    Some((CacheEngineKind::Distributed, false, false, true))
                }
                _ => Some((CacheEngineKind::Distributed, true, false, false)),
            };
        }
    }
    None
}

fn normalize_cache_key(raw: &str) -> Option<String> {
    let mut s = raw.trim().trim_matches(['"', '\'', '`', '$']);
    for sep in [':', '{', '+'] {
        if let Some(idx) = s.find(sep)
            && idx > 1
        {
            s = &s[..idx];
        }
    }
    s = s.trim_matches(['_', '-', '.', '/', ' ']);
    if (2..=64).contains(&s.len()) && s.as_bytes()[0].is_ascii_alphabetic() {
        Some(s.to_ascii_lowercase())
    } else {
        None
    }
}

fn normalize_region_name(owner_or_fn: &str) -> String {
    let short = owner_or_fn.rsplit('.').next().unwrap_or(owner_or_fn);
    format!("{}:cache", short.to_ascii_lowercase())
}

#[allow(clippy::too_many_arguments)]
fn ensure_cache_and_access(
    fn_id: &str,
    file_path: &str,
    region: &str,
    engine: CacheEngineKind,
    existing_ids: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_nodes: &mut Vec<ExtractedNode>,
    new_edges: &mut Vec<ExtractedEdge>,
) -> String {
    let eng_str = engine.as_str();
    let cache_id = format!("ws:cache:{eng_str}:{region}");
    if existing_ids.insert(cache_id.clone()) {
        new_nodes.push(
            ExtractedNode::new(&cache_id, NodeKind::Cache, region)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_prop("engine", json!(eng_str))
                .with_prop("key_pattern", json!(region))
                .with_prop("framework", json!(engine.default_framework()))
                .with_prop("is_semantic_entity", json!(true)),
        );
        if !file_path.is_empty() {
            push_unique(
                &cache_id,
                &ids::file_id(file_path),
                RelationshipKind::DeclaredIn,
                seen_edges,
                new_edges,
            );
        }
    }
    push_unique(
        &cache_id,
        fn_id,
        RelationshipKind::AccessedBy,
        seen_edges,
        new_edges,
    );
    cache_id
}

fn emit_polarity_edges(
    fn_id: &str,
    cache_id: &str,
    is_read: bool,
    is_write: bool,
    is_inv: bool,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
    new_edges: &mut Vec<ExtractedEdge>,
) {
    if is_read {
        push_unique(
            fn_id,
            cache_id,
            RelationshipKind::ReadsCache,
            seen_edges,
            new_edges,
        );
    }
    if is_write {
        push_unique(
            fn_id,
            cache_id,
            RelationshipKind::WritesCache,
            seen_edges,
            new_edges,
        );
    }
    if is_inv {
        push_unique(
            fn_id,
            cache_id,
            RelationshipKind::InvalidatesCache,
            seen_edges,
            new_edges,
        );
    }
}

fn push_unique(
    from: &str,
    to: &str,
    kind: RelationshipKind,
    seen: &mut FxHashSet<(String, String, RelationshipKind)>,
    out: &mut Vec<ExtractedEdge>,
) {
    if seen.insert((from.to_owned(), to.to_owned(), kind)) {
        out.push(ExtractedEdge::new(from, to, kind));
    }
}
