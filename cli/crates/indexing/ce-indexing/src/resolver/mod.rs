mod call_resolution;
mod derived;
pub use derived::{deduplicate_query_nodes, materialize_derived_edges, normalize_structural_edges};
mod late_bind;
#[cfg(test)]
mod tests;

pub use late_bind::{late_bind_external_services, resolve_and_prune_internal_external_services};

use std::collections::VecDeque;

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, ExtractedNode, UnresolvedRef};
use rustc_hash::{FxHashMap, FxHashSet};

use call_resolution::{InheritanceLookup, build_edge_with_ref_props};

/// Lightweight borrowed entry inside `SymbolTable`.
#[derive(Clone, Copy)]
pub(super) struct SymbolEntry<'a> {
    id: &'a str,
    kind: NodeKind,
    file_path: &'a str,
    is_test: bool,
    is_extension: bool,
    project_name: Option<&'a str>,
    runtime_family: u8,
}

/// `(file_path, var_or_member_name) -> (member_id_if_member, cleaned_type_name)`
type FileBindingsMap<'a> = FxHashMap<(&'a str, &'a str), (Option<&'a str>, Option<&'a str>)>;

/// Cross-file symbol table built from all extracted nodes for fast `FxHashMap` resolution.
pub struct SymbolTable<'a> {
    existing_ids: FxHashSet<&'a str>,
    node_file: FxHashMap<&'a str, &'a str>,
    node_is_test: FxHashSet<&'a str>,
    node_project: FxHashMap<&'a str, &'a str>,
    node_family: FxHashMap<&'a str, u8>,
    by_name: FxHashMap<&'a str, Vec<SymbolEntry<'a>>>,
    by_qualified: FxHashMap<&'a str, Vec<SymbolEntry<'a>>>,
    by_file_path: FxHashMap<&'a str, &'a str>,
    known_types: FxHashSet<&'a str>,
    known_type_ids: FxHashSet<&'a str>,
    interface_type_ids: FxHashSet<&'a str>,
    fn_enclosing_type: FxHashMap<&'a str, &'a str>,
    /// `(enclosing_type, member_name) -> (member_id, cleaned_type_name)`
    members_by_type: FxHashMap<(&'a str, &'a str), (&'a str, Option<&'a str>)>,
    bindings_by_file: FileBindingsMap<'a>,
    /// `(member_id, file_path, cleaned_type_name)` for emitting `Member -[OfType]-> Type`.
    member_types: Vec<(&'a str, &'a str, &'a str)>,
    /// `node_id -> node_name` (used for unifying `partial` class inheritance chains).
    node_name: FxHashMap<&'a str, &'a str>,
    /// Optional parser registry supplying per-language relative import suffixes.
    registry: Option<&'a ce_parsers_shared::ParserRegistry>,
}

/// Extracts the last 2 segments (`Type.Method` or `Type::Method`) of a qualified symbol,
/// plus the enclosing type name (the second-to-last segment).
fn split_enclosing_type_and_pair(sym: &str) -> Option<(&str, &str)> {
    if let Some(colon_idx) = sym.rfind("::") {
        let prefix = &sym[..colon_idx];
        let enc_start = prefix
            .rfind("::")
            .map(|i| i + 2)
            .or_else(|| prefix.rfind('.').map(|i| i + 1))
            .unwrap_or(0);
        let enc = &prefix[enc_start..];
        if !enc.is_empty() {
            return Some((enc, &sym[enc_start..]));
        }
    }
    if let Some(dot_idx) = sym.rfind('.') {
        let prefix = &sym[..dot_idx];
        let enc_start = prefix
            .rfind('.')
            .map(|i| i + 1)
            .or_else(|| prefix.rfind("::").map(|i| i + 2))
            .unwrap_or(0);
        let enc = &prefix[enc_start..];
        if !enc.is_empty() {
            return Some((enc, &sym[enc_start..]));
        }
    }
    None
}

const TYPE_MODIFIER_PREFIXES: &[&str] = &["mut ", "readonly ", "ref ", "out ", "in "];
const INTERFACE_TYPE_KINDS: &[&str] = &["interface", "trait", "protocol"];

fn is_interface_like_type_node(node: &ExtractedNode) -> bool {
    node.prop("type_kind")
        .and_then(|v| v.as_str())
        .is_some_and(|tk| INTERFACE_TYPE_KINDS.contains(&tk))
}

/// Strips pointer/reference/nullable/generic wrapper noise from a raw type annotation
/// to recover the core workspace type name (e.g. `Arc<SqliteStore>` -> `SqliteStore`,
/// `*UseCase` -> `UseCase`, `List<Order>?` -> `List`).
fn clean_type_name_with_registry<'a>(
    raw: &'a str,
    registry: Option<&ce_parsers_shared::ParserRegistry>,
) -> Option<&'a str> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    loop {
        let prev = s;
        s = s.trim_start_matches(['&', '*']);
        for &pref in TYPE_MODIFIER_PREFIXES {
            if let Some(rest) = s.strip_prefix(pref) {
                s = rest;
            }
        }
        s = s.trim_end_matches('?').trim_end_matches("[]").trim();
        if s == prev {
            break;
        }
    }
    if let Some(lt) = s.find('<') {
        let outer = s[..lt].trim();
        let outer_short = outer.rsplit(['.', ':']).next().unwrap_or(outer);
        let is_wrapper = registry.is_some_and(|r| r.is_any_type_wrapper(outer_short));
        if is_wrapper
            && let Some(gt) = s.rfind('>')
            && gt > lt + 1
        {
            let inner = s[lt + 1..gt].split(',').next().unwrap_or("").trim();
            if let Some(cleaned) = clean_type_name_with_registry(inner, registry) {
                return Some(cleaned);
            }
        }
        s = outer;
    }
    let short = s.rsplit(['.', ':']).next().unwrap_or(s).trim();
    if short.is_empty() {
        None
    } else {
        Some(short)
    }
}

impl<'a> SymbolTable<'a> {
    pub fn build(nodes: &'a [ExtractedNode]) -> Self {
        Self::build_with_bindings_and_registry(nodes, &[], None)
    }

    pub fn build_with_bindings(
        nodes: &'a [ExtractedNode],
        file_var_bindings: &'a [(String, String, String)],
    ) -> Self {
        Self::build_with_bindings_and_registry(nodes, file_var_bindings, None)
    }

    pub fn build_with_bindings_and_registry(
        nodes: &'a [ExtractedNode],
        file_var_bindings: &'a [(String, String, String)],
        registry: Option<&'a ce_parsers_shared::ParserRegistry>,
    ) -> Self {
        let cap = nodes.len();
        let mut existing_ids = FxHashSet::with_capacity_and_hasher(cap, Default::default());
        let mut node_file = FxHashMap::with_capacity_and_hasher(cap, Default::default());
        let mut node_is_test = FxHashSet::default();
        let mut node_project = FxHashMap::with_capacity_and_hasher(cap / 2 + 1, Default::default());
        let mut node_family = FxHashMap::with_capacity_and_hasher(cap / 2 + 1, Default::default());
        let mut by_name: FxHashMap<&'a str, Vec<SymbolEntry<'a>>> =
            FxHashMap::with_capacity_and_hasher(cap / 2 + 1, Default::default());
        let mut by_qualified: FxHashMap<&'a str, Vec<SymbolEntry<'a>>> =
            FxHashMap::with_capacity_and_hasher(cap / 4 + 1, Default::default());
        let mut by_file_path: FxHashMap<&'a str, &'a str> = FxHashMap::default();
        let mut known_types: FxHashSet<&'a str> = FxHashSet::default();
        let mut known_type_ids: FxHashSet<&'a str> = FxHashSet::default();
        let mut interface_type_ids: FxHashSet<&'a str> = FxHashSet::default();
        let mut fn_enclosing_type: FxHashMap<&'a str, &'a str> = FxHashMap::default();
        let mut members_by_type: FxHashMap<(&'a str, &'a str), (&'a str, Option<&'a str>)> =
            FxHashMap::default();
        let mut bindings_by_file: FileBindingsMap<'a> = FxHashMap::default();
        let mut member_types: Vec<(&'a str, &'a str, &'a str)> = Vec::new();
        let mut node_name: FxHashMap<&'a str, &'a str> =
            FxHashMap::with_capacity_and_hasher(cap / 2 + 1, Default::default());

        let mut proj_dirs: Vec<(&'a str, &'a str)> = nodes
            .iter()
            .filter_map(|n| {
                if n.kind != NodeKind::Project {
                    return None;
                }
                let dir = n.path.as_deref()?.trim_end_matches('/');
                (!dir.is_empty()).then_some((dir, n.name.as_str()))
            })
            .collect();
        proj_dirs.sort_unstable_by_key(|(d, _)| std::cmp::Reverse(d.len()));

        for node in nodes {
            let id = node.id.as_str();
            existing_ids.insert(id);
            if !node.name.is_empty() {
                node_name.insert(id, node.name.as_str());
            }

            let fp = node
                .file_path
                .as_deref()
                .or(node.path.as_deref())
                .unwrap_or("");
            if !fp.is_empty() {
                node_file.insert(id, fp);
            }

            let parser_opt = if !fp.is_empty() {
                registry.and_then(|r| r.get_for_path(fp))
            } else {
                None
            };
            let runtime_family = parser_opt.map_or(0, |p| p.runtime_family());
            if runtime_family != 0 {
                node_family.insert(id, runtime_family);
            }
            let is_test = node
                .prop("is_test")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || (!fp.is_empty()
                    && parser_opt.map_or_else(
                        || ce_parsers_shared::ast_common::is_test_file_path(fp),
                        |p| p.is_test_file(fp),
                    ));
            if is_test {
                node_is_test.insert(id);
            }
            let project_name = node
                .prop("project_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    if fp.is_empty() {
                        return None;
                    }
                    proj_dirs.iter().find_map(|&(dir, pname)| {
                        (fp == dir
                            || (fp.len() > dir.len()
                                && fp.as_bytes().get(dir.len()) == Some(&b'/')
                                && fp.starts_with(dir)))
                            .then_some(pname)
                    })
                });
            if let Some(pn) = project_name {
                node_project.insert(id, pn);
            }

            if node.kind == NodeKind::File {
                if let Some(p) = node.path.as_deref() {
                    by_file_path.insert(p, id);
                }
                continue;
            }

            if node.kind == NodeKind::Parameter {
                let tname = extract_node_clean_type(node, registry);
                if !fp.is_empty() && !node.name.is_empty() && tname.is_some() {
                    bindings_by_file
                        .entry((fp, node.name.as_str()))
                        .or_insert((None, tname));
                }
                continue;
            }

            if !matches!(
                node.kind,
                NodeKind::Function
                    | NodeKind::Type
                    | NodeKind::Member
                    | NodeKind::Project
                    | NodeKind::Table
                    | NodeKind::Endpoint
                    | NodeKind::Message
            ) {
                continue;
            }

            if node.kind == NodeKind::Type {
                known_type_ids.insert(id);
                if !node.name.is_empty() {
                    known_types.insert(node.name.as_str());
                }
                if is_interface_like_type_node(node) {
                    interface_type_ids.insert(id);
                }
            }

            let is_extension = node
                .prop("is_extension")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let entry = SymbolEntry {
                id,
                kind: node.kind,
                file_path: fp,
                is_test,
                is_extension,
                project_name,
                runtime_family,
            };

            if !node.name.is_empty() {
                by_name.entry(node.name.as_str()).or_default().push(entry);
            }

            let sym_opt = node.prop("symbol").and_then(|v| v.as_str()).filter(|s| !s.is_empty());
            if let Some(sym) = sym_opt {
                by_qualified.entry(sym).or_default().push(entry);
                if let Some((enc_type, short_pair)) = split_enclosing_type_and_pair(sym) {
                    if short_pair != sym {
                        by_qualified.entry(short_pair).or_default().push(entry);
                    }
                    if node.kind == NodeKind::Function {
                        fn_enclosing_type.insert(id, enc_type);
                    } else if node.kind == NodeKind::Member && !node.name.is_empty() {
                        let tname = extract_node_clean_type(node, registry);
                        members_by_type.insert((enc_type, node.name.as_str()), (id, tname));
                        if let Some(tn) = tname {
                            member_types.push((id, fp, tn));
                        }
                        if !fp.is_empty() {
                            bindings_by_file
                                .entry((fp, node.name.as_str()))
                                .or_insert((Some(id), tname));
                        }
                    }
                }
            } else if node.kind == NodeKind::Member && !fp.is_empty() && !node.name.is_empty() {
                let tname = extract_node_clean_type(node, registry);
                if let Some(tn) = tname {
                    member_types.push((id, fp, tn));
                }
                bindings_by_file
                    .entry((fp, node.name.as_str()))
                    .or_insert((Some(id), tname));
            }
        }

        for (fp, var_name, raw_ty) in file_var_bindings {
            if !fp.is_empty()
                && !var_name.is_empty()
                && let Some(tname) = clean_type_name_with_registry(raw_ty, registry)
            {
                bindings_by_file
                    .entry((fp.as_str(), var_name.as_str()))
                    .or_insert((None, Some(tname)));
            }
        }

        Self {
            existing_ids,
            node_file,
            node_is_test,
            node_project,
            node_family,
            by_name,
            by_qualified,
            by_file_path,
            known_types,
            known_type_ids,
            interface_type_ids,
            fn_enclosing_type,
            members_by_type,
            bindings_by_file,
            member_types,
            node_name,
            registry,
        }
    }

    /// Resolves all `UnresolvedRef` entries into deduplicated `ExtractedEdge`s.
    /// Returns `(resolved_edges, resolved_count)`.
    pub fn resolve_all(&self, refs: &[UnresolvedRef]) -> (Vec<ExtractedEdge>, usize) {
        let mut edges = Vec::with_capacity(refs.len() / 2);
        let mut seen: FxHashSet<(&str, &str, RelationshipKind)> =
            FxHashSet::with_capacity_and_hasher(refs.len() / 2 + 1, Default::default());
        let mut resolved_count = 0usize;
        let mut direct_inherits: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
        let mut direct_implements: FxHashMap<&str, Vec<&str>> = FxHashMap::default();

        // Emit `Member -[:OF_TYPE]-> Type` for typed fields/properties matching workspace types.
        for &(member_id, member_file, cleaned_type) in &self.member_types {
            let m_family = self.node_family.get(member_id).copied().unwrap_or(0);
            let m_proj = self.node_project.get(member_id).copied();
            let min_score = if m_proj.is_some() { 20 } else { 0 };
            if let Some(entries) = self.by_name.get(cleaned_type)
                && let Some(type_id) = pick_best_candidate(
                    entries,
                    Some(NodeKind::Type),
                    member_file,
                    self.node_is_test.contains(member_id),
                    m_proj,
                    m_family,
                    false,
                    min_score,
                )
                && type_id != member_id
                && seen.insert((member_id, type_id, RelationshipKind::OfType))
            {
                edges.push(ExtractedEdge::new(
                    member_id,
                    type_id,
                    RelationshipKind::OfType,
                ));
            }
        }

        let empty_inh = InheritanceLookup {
            inherits_by_name: FxHashMap::default(),
            interface_to_implementors: FxHashMap::default(),
        };

        // Pass 1: Resolve `InheritsFrom` / `Implements` first so `inherits_by_name` and
        // `interface_to_implementors` are populated before resolving `Calls` (matching C# Layer 5).
        for uref in refs {
            if !matches!(
                uref.kind,
                RelationshipKind::InheritsFrom
                    | RelationshipKind::Inherits
                    | RelationshipKind::Implements
            ) {
                continue;
            }
            let from_id = uref.from_id.as_str();
            let Some(&actual_from) = self.existing_ids.get(from_id) else {
                continue;
            };
            let from_file = self.node_file.get(actual_from).copied().unwrap_or("");
            let caller_family = self.node_family.get(actual_from).copied().unwrap_or(0);
            if let Some(target_id) =
                self.resolve_one_with_hierarchy(uref, actual_from, from_file, caller_family, &empty_inh)
                && target_id != actual_from
            {
                resolved_count += 1;
                let effective_kind = self.refine_resolved_kind(uref.kind, actual_from, target_id);
                if seen.insert((actual_from, target_id, effective_kind)) {
                    if effective_kind == RelationshipKind::InheritsFrom {
                        direct_inherits.entry(actual_from).or_default().push(target_id);
                    } else if effective_kind == RelationshipKind::Implements {
                        direct_implements.entry(actual_from).or_default().push(target_id);
                    }
                    edges.push(build_edge_with_ref_props(
                        actual_from,
                        target_id,
                        effective_kind,
                        uref,
                    ));
                }
            }
        }

        // Propagate transitive `Implements` through `InheritsFrom` and `Implements` chains (depth <= 8),
        // unifying `partial` class declarations by type name (matching C# `PropagateTransitiveImplements`).
        let mut inherits_by_name: FxHashMap<&'a str, Vec<&'a str>> = FxHashMap::default();
        let mut implements_by_name: FxHashMap<&'a str, Vec<&'a str>> = FxHashMap::default();
        for (&from_id, targets) in &direct_inherits {
            if let Some(&fname) = self.node_name.get(from_id) {
                for &tid in targets {
                    if let Some(&tname) = self.node_name.get(tid) {
                        let list = inherits_by_name.entry(fname).or_default();
                        if !list.contains(&tname) {
                            list.push(tname);
                        }
                    }
                }
            }
        }
        for (&from_id, targets) in &direct_implements {
            if let Some(&fname) = self.node_name.get(from_id) {
                implements_by_name
                    .entry(fname)
                    .or_default()
                    .extend(targets.iter().copied());
            }
        }

        if !direct_implements.is_empty() {
            const MAX_INHERITANCE_DEPTH: u8 = 8;
            let mut inherits_ids_by_name: FxHashMap<&str, Vec<&str>> = FxHashMap::default();
            for (&from_id, targets) in &direct_inherits {
                if let Some(&fname) = self.node_name.get(from_id) {
                    inherits_ids_by_name
                        .entry(fname)
                        .or_default()
                        .extend(targets.iter().copied());
                }
            }

            let mut all_derived: Vec<&'a str> = direct_inherits
                .keys()
                .chain(direct_implements.keys())
                .copied()
                .collect();
            all_derived.sort_unstable();
            all_derived.dedup();

            let mut visited: FxHashSet<&str> = FxHashSet::default();
            let mut queue: VecDeque<(&'a str, u8)> = VecDeque::new();
            let mut new_transitive_impls: Vec<(&'a str, &'a str)> = Vec::new();
            for derived_id in all_derived {
                visited.clear();
                queue.clear();
                visited.insert(derived_id);
                if let Some(bases) = direct_inherits.get(derived_id) {
                    for &b in bases {
                        if visited.insert(b) {
                            queue.push_back((b, 1));
                        }
                    }
                }
                if let Some(ifaces) = direct_implements.get(derived_id) {
                    for &iface in ifaces {
                        if visited.insert(iface) {
                            queue.push_back((iface, 1));
                        }
                    }
                }
                while let Some((curr_id, depth)) = queue.pop_front() {
                    let curr_name = self.node_name.get(curr_id).copied();
                    let impl_iter = direct_implements
                        .get(curr_id)
                        .into_iter()
                        .flatten()
                        .chain(
                            curr_name
                                .and_then(|n| implements_by_name.get(n))
                                .into_iter()
                                .flatten(),
                        );
                    for &iface_id in impl_iter {
                        if derived_id != iface_id
                            && seen.insert((derived_id, iface_id, RelationshipKind::Implements))
                        {
                            new_transitive_impls.push((derived_id, iface_id));
                            edges.push(ExtractedEdge::new(
                                derived_id,
                                iface_id,
                                RelationshipKind::Implements,
                            ));
                        }
                        if depth < MAX_INHERITANCE_DEPTH && visited.insert(iface_id) {
                            queue.push_back((iface_id, depth + 1));
                        }
                    }
                    if depth < MAX_INHERITANCE_DEPTH {
                        let base_iter = direct_inherits
                            .get(curr_id)
                            .into_iter()
                            .flatten()
                            .chain(
                                curr_name
                                    .and_then(|n| inherits_ids_by_name.get(n))
                                    .into_iter()
                                    .flatten(),
                            );
                        for &nb in base_iter {
                            if visited.insert(nb) {
                                queue.push_back((nb, depth + 1));
                            }
                        }
                    }
                }
            }
            for (d, i) in new_transitive_impls {
                direct_implements.entry(d).or_default().push(i);
            }
        }

        let mut interface_to_implementors: FxHashMap<&'a str, Vec<&'a str>> = FxHashMap::default();
        for (&derived_id, ifaces) in &direct_implements {
            if !self.interface_type_ids.contains(derived_id)
                && let Some(&dname) = self.node_name.get(derived_id)
            {
                for &iface_id in ifaces {
                    if let Some(&iname) = self.node_name.get(iface_id) {
                        let list = interface_to_implementors.entry(iname).or_default();
                        if !list.contains(&dname) {
                            list.push(dname);
                        }
                    }
                }
            }
        }

        let inh = InheritanceLookup {
            inherits_by_name,
            interface_to_implementors,
        };
        let mut secondary_targets: Vec<&'a str> = Vec::new();

        // Pass 2: Resolve all remaining references (`Calls`, `DependsOn`, `UsesType`, `Instantiates`, etc.).
        for uref in refs {
            if matches!(
                uref.kind,
                RelationshipKind::InheritsFrom
                    | RelationshipKind::Inherits
                    | RelationshipKind::Implements
            ) {
                continue;
            }
            let Some(&from_id) = self.existing_ids.get(uref.from_id.as_str()) else {
                continue;
            };
            let from_file = self.node_file.get(from_id).copied().unwrap_or("");
            let caller_family = self.node_family.get(from_id).copied().unwrap_or(0);

            if uref.kind == RelationshipKind::Calls
                && let Some(recv) = self.extract_call_receiver(uref)
            {
                let enc_type = self.fn_enclosing_type.get(from_id).copied();
                let member_id_opt = enc_type
                    .and_then(|et| {
                        self.lookup_member_in_hierarchy(et, recv, &inh.inherits_by_name)
                            .map(|(mid, _)| mid)
                    })
                    .or_else(|| {
                        self.bindings_by_file
                            .get(&(from_file, recv))
                            .and_then(|(mid, _)| *mid)
                    });
                if let Some(member_id) = member_id_opt
                    && member_id != from_id
                    && seen.insert((member_id, from_id, RelationshipKind::AccessedBy))
                {
                    let mut acc =
                        ExtractedEdge::new(member_id, from_id, RelationshipKind::AccessedBy);
                    if let Some(line) = uref.line {
                        acc = acc.with_prop("line", line);
                    }
                    edges.push(acc);
                }
            }

            if let Some(target_id) =
                self.resolve_one_with_hierarchy(uref, from_id, from_file, caller_family, &inh)
            {
                if target_id == from_id {
                    continue;
                }
                resolved_count += 1;
                let effective_kind = self.refine_resolved_kind(uref.kind, from_id, target_id);
                if seen.insert((from_id, target_id, effective_kind)) {
                    edges.push(build_edge_with_ref_props(
                        from_id,
                        target_id,
                        effective_kind,
                        uref,
                    ));
                }
                if effective_kind == RelationshipKind::Calls {
                    secondary_targets.clear();
                    self.append_secondary_call_targets(
                        uref,
                        from_id,
                        from_file,
                        caller_family,
                        target_id,
                        &inh,
                        &mut secondary_targets,
                    );
                    for &sec_id in &secondary_targets {
                        if seen.insert((from_id, sec_id, RelationshipKind::Calls)) {
                            edges.push(build_edge_with_ref_props(
                                from_id,
                                sec_id,
                                RelationshipKind::Calls,
                                uref,
                            ));
                        }
                    }
                }
            }
        }

        (edges, resolved_count)
    }

    pub(super) fn extract_call_receiver<'b>(&self, uref: &'b UnresolvedRef) -> Option<&'b str> {
        if let Some(q) = uref.qualifier.as_deref().filter(|s| !s.is_empty()) {
            // Handle chained receivers like `self.pf` or `this._repo` -> extract `pf` / `_repo`
            let last = q
                .rsplit(['.', ':'])
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(q);
            return Some(last);
        }
        let t = uref.target_name.trim();
        if let Some((lhs, _)) = t.rsplit_once("::") {
            let last = lhs.rsplit(['.', ':']).next().filter(|s| !s.is_empty()).unwrap_or(lhs);
            return Some(last);
        }
        if let Some((lhs, _)) = t.rsplit_once('.') {
            let last = lhs.rsplit(['.', ':']).next().filter(|s| !s.is_empty()).unwrap_or(lhs);
            return Some(last);
        }
        None
    }

    fn refine_resolved_kind(
        &self,
        raw_kind: RelationshipKind,
        from_id: &str,
        target_id: &str,
    ) -> RelationshipKind {
        if matches!(
            raw_kind,
            RelationshipKind::InheritsFrom | RelationshipKind::Inherits | RelationshipKind::Implements
        ) && self.known_type_ids.contains(from_id)
            && self.known_type_ids.contains(target_id)
        {
            if !self.interface_type_ids.contains(from_id)
                && self.interface_type_ids.contains(target_id)
            {
                return RelationshipKind::Implements;
            }
            if !self.interface_type_ids.contains(target_id) {
                return RelationshipKind::InheritsFrom;
            }
        }
        raw_kind
    }

    pub(super) fn resolve_import_path(&self, import_spec: &str, from_file: &str) -> Option<&'a str> {
        if let Some(&fid) = self.by_file_path.get(import_spec) {
            return Some(fid);
        }

        if import_spec.starts_with("./") || import_spec.starts_with("../") {
            let base_dir = match from_file.rfind('/') {
                Some(idx) => &from_file[..idx],
                None => "",
            };
            let resolved = resolve_rel_path(base_dir, import_spec);
            if let Some(&fid) = self.by_file_path.get(resolved.as_str()) {
                return Some(fid);
            }
            let suffixes: &[&str] = self
                .registry
                .map(|r| r.semantic_profile_for_path(from_file).relative_import_suffixes)
                .unwrap_or(&[]);
            for &suffix in suffixes {
                let mut cand = String::with_capacity(resolved.len() + suffix.len());
                cand.push_str(&resolved);
                cand.push_str(suffix);
                if let Some(&fid) = self.by_file_path.get(cand.as_str()) {
                    return Some(fid);
                }
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn lookup_qualified_pair(
        &self,
        owner: &str,
        member: &str,
        preferred_kind: Option<NodeKind>,
        from_file: &str,
        from_is_test: bool,
        from_project: Option<&str>,
        caller_family: u8,
    ) -> Option<&'a str> {
        let min_score = if from_project.is_some() && preferred_kind == Some(NodeKind::Function) {
            50
        } else {
            0
        };
        let mut dot_buf = String::with_capacity(owner.len() + 1 + member.len());
        dot_buf.push_str(owner);
        dot_buf.push('.');
        dot_buf.push_str(member);
        if let Some(entries) = self.by_qualified.get(dot_buf.as_str())
            && let Some(id) = pick_best_candidate(
                entries,
                preferred_kind,
                from_file,
                from_is_test,
                from_project,
                caller_family,
                false,
                min_score,
            )
        {
            return Some(id);
        }

        let mut colon_buf = String::with_capacity(owner.len() + 2 + member.len());
        colon_buf.push_str(owner);
        colon_buf.push_str("::");
        colon_buf.push_str(member);
        if let Some(entries) = self.by_qualified.get(colon_buf.as_str())
            && let Some(id) = pick_best_candidate(
                entries,
                preferred_kind,
                from_file,
                from_is_test,
                from_project,
                caller_family,
                false,
                min_score,
            )
        {
            return Some(id);
        }
        None
    }
}

fn extract_node_clean_type<'a>(
    node: &'a ExtractedNode,
    registry: Option<&ce_parsers_shared::ParserRegistry>,
) -> Option<&'a str> {
    node.prop("data_type")
        .or_else(|| node.prop("field_type"))
        .and_then(|v| v.as_str())
        .and_then(|s| clean_type_name_with_registry(s, registry))
}

#[inline]
pub(super) fn is_self_like_ident(ident: &str) -> bool {
    const SELF_IDENTS: &[&str] = &["self", "Self", "this", "base", "super", "cls"];
    SELF_IDENTS.contains(&ident)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn pick_best_candidate<'a>(
    entries: &[SymbolEntry<'a>],
    preferred_kind: Option<NodeKind>,
    from_file: &str,
    from_is_test: bool,
    from_project: Option<&str>,
    caller_family: u8,
    reject_ambiguous_cross_project: bool,
    min_score: i32,
) -> Option<&'a str> {
    if entries.is_empty() {
        return None;
    }

    let is_lang_compatible = |e: &SymbolEntry<'a>| {
        caller_family == 0 || e.runtime_family == 0 || caller_family == e.runtime_family
    };

    let has_preferred = preferred_kind.is_some_and(|pk| {
        entries
            .iter()
            .any(|e| e.kind == pk && (from_is_test || !e.is_test) && is_lang_compatible(e))
    });
    if matches!(
        preferred_kind,
        Some(NodeKind::Type | NodeKind::Function | NodeKind::Table)
    ) && !has_preferred
    {
        return None;
    }
    let mut best: Option<&SymbolEntry<'a>> = None;
    let mut best_score = -1i32;
    let mut eligible_count = 0usize;

    for entry in entries {
        if !from_is_test && entry.is_test {
            continue;
        }
        if !is_lang_compatible(entry) {
            continue;
        }
        if has_preferred && Some(entry.kind) != preferred_kind {
            continue;
        }
        eligible_count += 1;
        let mut score = 0i32;
        if !from_file.is_empty() && entry.file_path == from_file {
            score += 100;
        } else if !from_file.is_empty() && share_directory_prefix(from_file, entry.file_path) {
            score += 20;
        }
        if from_project.is_some() && entry.project_name == from_project {
            score += 50;
        }
        if score > best_score {
            best_score = score;
            best = Some(entry);
        }
    }

    if best_score < min_score {
        return None;
    }
    if best_score < 20 && eligible_count > 8 {
        return None;
    }
    if reject_ambiguous_cross_project && best_score == 0 && eligible_count > 1 {
        return None;
    }

    best.map(|e| e.id)
}

#[inline]
fn share_directory_prefix(a: &str, b: &str) -> bool {
    let dir_a = a.rfind('/').map(|i| &a[..i]).unwrap_or("");
    let dir_b = b.rfind('/').map(|i| &b[..i]).unwrap_or("");
    !dir_a.is_empty() && dir_a == dir_b
}

fn resolve_rel_path(base_dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = if base_dir.is_empty() {
        Vec::new()
    } else {
        base_dir.split('/').collect()
    };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

