//! Stage 5.3: Global symbol resolution (`SymbolTable`) with runtime-family isolation and
//! `var_bindings` receiver disambiguation.

use ce_ontology::{CallEdgeProps, EdgeData, NodeData, NodeKind, RelationshipKind, Visibility};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::graph::{NodeIdx, WorkGraph};
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct SymbolResolutionPass;

impl GraphPass for SymbolResolutionPass {
    fn name(&self) -> &'static str {
        "5.3_symbol_resolution"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();
        if ctx.scratch.unresolved_refs.is_empty() {
            return stats;
        }

        let mut table = SymbolIndex::build(
            ctx.graph,
            &ctx.scratch.var_bindings,
            &ctx.scratch.type_hints,
            &ctx.scratch.config_kv,
            &ctx.scratch.call_slices,
        );

        let refs = ctx.scratch.unresolved_refs.clone();
        // Pass 1: resolve file-level `DependsOn` imports first so call/type lookup can prefer imported files.
        for uref in refs.iter().filter(|r| r.kind == RelationshipKind::DependsOn) {
            if !ctx.graph.is_alive(uref.source) {
                continue;
            }
            if let Some(target_idx) = table.resolve(
                ctx.graph,
                uref.source,
                &uref.target_name,
                uref.receiver.as_deref(),
                uref.kind,
                uref.runtime_family,
            ) && target_idx != uref.source
            {
                stats.refs_resolved += 1;
                if ctx
                    .graph
                    .add_edge(uref.source, target_idx, uref.kind, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
                if let Some(src_file) = ctx.graph.owner_file(uref.source)
                    && ctx.graph.node(target_idx).kind() == NodeKind::File
                {
                    table.record_file_import(src_file, target_idx);
                }
            }
        }

        // Pass 2: resolve type, inheritance, instantiation, render, and call references.
        for uref in refs.iter().filter(|r| r.kind != RelationshipKind::DependsOn) {
            if !ctx.graph.is_alive(uref.source) {
                continue;
            }
            let target = table.resolve(
                ctx.graph,
                uref.source,
                &uref.target_name,
                uref.receiver.as_deref(),
                uref.kind,
                uref.runtime_family,
            );
            if let Some(target_idx) = target {
                if target_idx == uref.source {
                    continue;
                }
                let data = if matches!(uref.kind, RelationshipKind::Calls | RelationshipKind::Instantiates)
                    && (uref.line.is_some() || uref.col.is_some())
                {
                    EdgeData::Call(CallEdgeProps {
                        line: uref.line,
                        col: uref.col,
                        is_dynamic: false,
                    })
                } else {
                    EdgeData::None
                };
                stats.refs_resolved += 1;
                if ctx.graph.add_edge(uref.source, target_idx, uref.kind, data).is_some() {
                    stats.edges_added += 1;
                }
            }
        }
        stats
    }
}

struct SymbolIndex {
    types_by_name: FxHashMap<String, Vec<NodeIdx>>,
    fns_by_name: FxHashMap<String, Vec<NodeIdx>>,
    methods_by_type: FxHashMap<(String, String), Vec<NodeIdx>>,
    /// `type_name -> direct base class / interface simple names`.
    type_bases: FxHashMap<String, Vec<String>>,
    /// `interface_or_base_name -> implementing / derived type simple names`.
    type_impls: FxHashMap<String, Vec<String>>,
    files_by_stem: FxHashMap<String, Vec<NodeIdx>>,
    /// Normalized lowercase relative path -> `File` node.
    files_by_path: FxHashMap<String, NodeIdx>,
    /// Exact lowercase filename (`foo.h`, `utils.ts`) -> candidate `File` nodes for `#include` suffix matching.
    files_by_filename: FxHashMap<String, Vec<NodeIdx>>,
    /// Directory path -> index/module entry files (`index`, `mod`, `__init__`).
    files_by_dir_index: FxHashMap<String, Vec<NodeIdx>>,
    /// `(project_idx, normalized_pkg_name)` -> `Package` node for external `use`/`import` resolution.
    project_packages: FxHashMap<(NodeIdx, String), NodeIdx>,
    /// `src_file -> explicitly imported target files` populated during Pass 1.
    imported_files: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// `(scope_node_idx, var_name) -> type_name`.
    var_types: FxHashMap<(NodeIdx, String), String>,
    /// `fn_idx -> owner_type_idx` (including nested lambdas/local functions inside methods).
    fn_owner_type: FxHashMap<NodeIdx, NodeIdx>,
    /// `nested_type_idx -> enclosing_type_idx`.
    type_owner_type: FxHashMap<NodeIdx, NodeIdx>,
    /// Direct Layer 2 `Project -[:DEPENDS_ON]-> Project` edges.
    direct_proj_deps: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// Transitive closure of declared Layer 2 `Project -[:DEPENDS_ON]-> Project` edges.
    reachable_projects: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// `target_proj -> friend_projects` granted access to `Visibility::Internal` (`InternalsVisibleTo`).
    friend_projects: FxHashMap<NodeIdx, FxHashSet<NodeIdx>>,
    /// Ecosystems that declare explicit local `Project -[:DEPENDS_ON]-> Project` edges in this workspace.
    strict_ecosystems: FxHashSet<String>,
}

impl SymbolIndex {
    fn build(
        graph: &WorkGraph,
        bindings: &[crate::graph::scratch::VarBinding],
        type_hints: &FxHashMap<NodeIdx, crate::graph::scratch::TypeScratchHints>,
        config_kv: &FxHashMap<NodeIdx, Vec<crate::graph::scratch::ConfigEntry>>,
        call_slices: &[crate::graph::scratch::CallSliceSignal],
    ) -> Self {
        let mut types_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut fns_by_name: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut methods_by_type: FxHashMap<(String, String), Vec<NodeIdx>> = FxHashMap::default();
        let mut type_bases: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut type_impls: FxHashMap<String, Vec<String>> = FxHashMap::default();
        let mut files_by_stem: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut files_by_path: FxHashMap<String, NodeIdx> = FxHashMap::default();
        let mut files_by_filename: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut files_by_dir_index: FxHashMap<String, Vec<NodeIdx>> = FxHashMap::default();
        let mut fn_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();
        let mut type_owner_type: FxHashMap<NodeIdx, NodeIdx> = FxHashMap::default();

        for tidx in graph.nodes_of_kind(NodeKind::Type) {
            let n = graph.node(tidx);
            types_by_name.entry(n.name.clone()).or_default().push(tidx);
            if let Some(hints) = type_hints.get(&tidx) {
                for raw_base in &hints.base_types {
                    let base = clean_type_name(raw_base);
                    if !base.is_empty() && base != n.name {
                        let bases = type_bases.entry(n.name.clone()).or_default();
                        if !bases.iter().any(|b| b == base) {
                            bases.push(base.to_owned());
                        }
                        let impls = type_impls.entry(base.to_owned()).or_default();
                        if !impls.iter().any(|t| t == &n.name) {
                            impls.push(n.name.clone());
                        }
                    }
                }
            }
            for e in graph.out_edges(tidx) {
                if e.kind == RelationshipKind::HasMethod && graph.node(e.to).kind() == NodeKind::Function {
                    fn_owner_type.insert(e.to, tidx);
                    methods_by_type
                        .entry((n.name.clone(), graph.node(e.to).name.clone()))
                        .or_default()
                        .push(e.to);
                } else if e.kind == RelationshipKind::Contains && graph.node(e.to).kind() == NodeKind::Type {
                    type_owner_type.insert(e.to, tidx);
                }
            }
        }

        // Propagate `fn_owner_type` to nested local functions / named lambdas inside methods.
        for fidx in graph.nodes_of_kind(NodeKind::Function) {
            if fn_owner_type.contains_key(&fidx) {
                continue;
            }
            let mut cur = fidx;
            for _ in 0..4 {
                let parent = graph
                    .in_edges(cur)
                    .find(|e| e.kind == RelationshipKind::HasMethod)
                    .map(|e| e.from);
                let Some(p) = parent else {
                    break;
                };
                if graph.node(p).kind() == NodeKind::Type {
                    fn_owner_type.insert(fidx, p);
                    break;
                }
                if let Some(&ty) = fn_owner_type.get(&p) {
                    fn_owner_type.insert(fidx, ty);
                    break;
                }
                cur = p;
            }
        }

        for fidx in graph.nodes_of_kind(NodeKind::Function) {
            let name = graph.node(fidx).name.clone();
            fns_by_name.entry(name).or_default().push(fidx);
        }

        for file_idx in graph.nodes_of_kind(NodeKind::File) {
            if let Some(p) = graph.node(file_idx).path.as_deref() {
                let norm = p.replace('\\', "/");
                let lower = norm.to_ascii_lowercase();
                files_by_path.insert(lower.clone(), file_idx);
                if let Some(fname) = lower.rsplit('/').next() {
                    files_by_filename.entry(fname.to_owned()).or_default().push(file_idx);
                }
                let no_ext = norm.rsplit_once('.').map(|(s, _)| s).unwrap_or(&norm);
                files_by_stem.entry(no_ext.to_owned()).or_default().push(file_idx);
                let no_ext_low = no_ext.to_ascii_lowercase();
                if no_ext_low != no_ext {
                    files_by_stem.entry(no_ext_low.clone()).or_default().push(file_idx);
                }
                let stem = no_ext.rsplit('/').next().unwrap_or(no_ext);
                files_by_stem.entry(stem.to_owned()).or_default().push(file_idx);
                if matches!(stem, "index" | "mod" | "__init__")
                    && let Some((dir, _)) = no_ext_low.rsplit_once('/')
                {
                    files_by_dir_index.entry(dir.to_owned()).or_default().push(file_idx);
                }
            }
        }

        let mut var_types: FxHashMap<(NodeIdx, String), String> = FxHashMap::default();
        for vb in bindings {
            var_types.insert((vb.scope, vb.var_name.clone()), vb.type_name.clone());
        }

        let mut direct_proj_deps: FxHashMap<NodeIdx, FxHashSet<NodeIdx>> = FxHashMap::default();
        let mut project_packages: FxHashMap<(NodeIdx, String), NodeIdx> = FxHashMap::default();
        let mut strict_ecosystems: FxHashSet<String> = FxHashSet::default();
        for pidx in graph.nodes_of_kind(NodeKind::Project) {
            let src_eco = project_ecosystem(graph, pidx);
            for e in graph.out_edges(pidx) {
                if e.kind != RelationshipKind::DependsOn || e.to == pidx {
                    continue;
                }
                match graph.node(e.to).kind() {
                    NodeKind::Project => {
                        direct_proj_deps.entry(pidx).or_default().insert(e.to);
                        if let Some(eco) = src_eco {
                            strict_ecosystems.insert(eco.to_ascii_lowercase());
                        }
                    }
                    NodeKind::Package => {
                        let pkg_low = graph.node(e.to).name.to_ascii_lowercase();
                        project_packages.insert((pidx, pkg_low.clone()), e.to);
                        let underscored = pkg_low.replace('-', "_");
                        if underscored != pkg_low {
                            project_packages.insert((pidx, underscored), e.to);
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut reachable_projects: FxHashMap<NodeIdx, FxHashSet<NodeIdx>> = FxHashMap::default();
        for &root in direct_proj_deps.keys() {
            let mut visited: FxHashSet<NodeIdx> = FxHashSet::default();
            let mut stack = vec![root];
            while let Some(cur) = stack.pop() {
                if let Some(neighbors) = direct_proj_deps.get(&cur) {
                    for &next in neighbors {
                        if next != root && visited.insert(next) {
                            stack.push(next);
                        }
                    }
                }
            }
            reachable_projects.insert(root, visited);
        }

        let friend_projects = build_friend_projects(graph, config_kv, call_slices);

        Self {
            types_by_name,
            fns_by_name,
            methods_by_type,
            type_bases,
            type_impls,
            files_by_stem,
            files_by_path,
            files_by_filename,
            files_by_dir_index,
            project_packages,
            imported_files: FxHashMap::default(),
            var_types,
            fn_owner_type,
            type_owner_type,
            direct_proj_deps,
            reachable_projects,
            friend_projects,
            strict_ecosystems,
        }
    }

    fn record_file_import(&mut self, src_file: NodeIdx, dst_file: NodeIdx) {
        self.imported_files.entry(src_file).or_default().insert(dst_file);
    }

    #[allow(clippy::too_many_arguments)]
    fn lookup_method_with_hierarchy(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        start_type: &str,
        method_name: &str,
        skip_self: bool,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        if !skip_self
            && let Some(cands) =
                self.methods_by_type.get(&(start_type.to_owned(), method_name.to_owned()))
            && let Some(hit) = self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
        {
            return Some(hit);
        }

        // Walk base classes / inherited interfaces (bounded depth 4).
        let mut visited: FxHashSet<&str> = FxHashSet::default();
        visited.insert(start_type);
        let mut frontier: Vec<&str> = vec![start_type];
        for _ in 0..4 {
            let mut next = Vec::new();
            for ty in frontier {
                if let Some(bases) = self.type_bases.get(ty) {
                    for b in bases {
                        if visited.insert(b.as_str()) {
                            if let Some(cands) =
                                self.methods_by_type.get(&(b.clone(), method_name.to_owned()))
                                && let Some(hit) =
                                    self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
                            {
                                return Some(hit);
                            }
                            next.push(b.as_str());
                        }
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }

        // If receiver is an interface without a matching method body, check concrete implementors.
        if !skip_self
            && let Some(impls) = self.type_impls.get(start_type)
        {
            let mut impl_cands = Vec::new();
            for imp in impls {
                if let Some(cands) =
                    self.methods_by_type.get(&(imp.clone(), method_name.to_owned()))
                {
                    impl_cands.extend_from_slice(cands);
                }
            }
            if !impl_cands.is_empty()
                && let Some(hit) =
                    self.pick_best(graph, source, &impl_cands, src_file, src_proj, src_family, true)
            {
                return Some(hit);
            }
        }
        None
    }

    fn allows_cross_project(
        &self,
        graph: &WorkGraph,
        src_proj: Option<NodeIdx>,
        dst_proj: Option<NodeIdx>,
    ) -> bool {
        let (Some(sp), Some(dp)) = (src_proj, dst_proj) else {
            return true;
        };
        if sp == dp {
            return true;
        }
        let Some(eco) = project_ecosystem(graph, sp) else {
            return true;
        };
        if !self.strict_ecosystems.contains(&eco.to_ascii_lowercase()) {
            return true;
        }
        self.reachable_projects
            .get(&sp)
            .is_some_and(|set| set.contains(&dp))
    }

    fn resolve(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        target_name: &str,
        receiver: Option<&str>,
        kind: RelationshipKind,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let src_file = graph.owner_file(source);
        let src_proj = graph.owner_project(source);

        match kind {
            RelationshipKind::UsesType
            | RelationshipKind::InheritsFrom
            | RelationshipKind::Implements
            | RelationshipKind::Instantiates
            | RelationshipKind::Renders => {
                let clean = clean_type_name(target_name);
                let cands = self
                    .types_by_name
                    .get(clean)
                    .or_else(|| self.types_by_name.get(target_name))?;
                self.pick_best(graph, source, cands, src_file, src_proj, src_family, true)
            }
            RelationshipKind::DependsOn => {
                self.resolve_import_target(graph, source, target_name, src_file, src_proj, src_family)
            }
            RelationshipKind::Calls => {
                if let Some(recv) = receiver {
                    let clean_recv = recv
                        .strip_prefix("this.")
                        .or_else(|| recv.strip_prefix("self."))
                        .unwrap_or(recv)
                        .trim();

                    // Direct `this` / `self` / `base` / `super` call inside an enclosing type.
                    if matches!(recv, "this" | "self" | "Self" | "base" | "super")
                        && let Some(&owner_ty) = self.fn_owner_type.get(&source)
                    {
                        let tname = &graph.node(owner_ty).name;
                        let skip_self = matches!(recv, "base" | "super");
                        if let Some(hit) = self.lookup_method_with_hierarchy(
                            graph,
                            source,
                            tname,
                            target_name,
                            skip_self,
                            src_file,
                            src_proj,
                            src_family,
                        ) {
                            return Some(hit);
                        }
                    }

                    // Resolve receiver via function-local, enclosing-type, or file-level `var_bindings`.
                    let bound_type = self
                        .var_types
                        .get(&(source, clean_recv.to_owned()))
                        .or_else(|| {
                            self.fn_owner_type
                                .get(&source)
                                .and_then(|&t| self.var_types.get(&(t, clean_recv.to_owned())))
                        })
                        .or_else(|| {
                            src_file.and_then(|f| self.var_types.get(&(f, clean_recv.to_owned())))
                        })
                        .map(String::as_str)
                        .unwrap_or(clean_recv);

                    let short_ty = clean_type_name(bound_type);
                    if !short_ty.is_empty()
                        && let Some(hit) = self.lookup_method_with_hierarchy(
                            graph,
                            source,
                            short_ty,
                            target_name,
                            false,
                            src_file,
                            src_proj,
                            src_family,
                        )
                    {
                        return Some(hit);
                    }
                } else if let Some(&owner_ty) = self.fn_owner_type.get(&source) {
                    // Unqualified call inside a class — check sibling or inherited method first.
                    let tname = &graph.node(owner_ty).name;
                    if let Some(hit) = self.lookup_method_with_hierarchy(
                        graph,
                        source,
                        tname,
                        target_name,
                        false,
                        src_file,
                        src_proj,
                        src_family,
                    ) {
                        return Some(hit);
                    }
                }

                // Fallback to unambiguous, imported, or single-owner-type function match.
                let cands = self.fns_by_name.get(target_name)?;
                self.pick_best(graph, source, cands, src_file, src_proj, src_family, false)
            }
            _ => None,
        }
    }

    fn owner_type_of(&self, idx: NodeIdx) -> Option<NodeIdx> {
        self.fn_owner_type
            .get(&idx)
            .copied()
            .or_else(|| self.type_owner_type.get(&idx).copied())
    }

    fn type_inherits_from(&self, derived_name: &str, ancestor_name: &str) -> bool {
        if derived_name == ancestor_name {
            return true;
        }
        let mut visited: FxHashSet<&str> = FxHashSet::default();
        visited.insert(derived_name);
        let mut frontier: Vec<&str> = vec![derived_name];
        for _ in 0..6 {
            let mut next = Vec::new();
            for ty in frontier {
                if let Some(bases) = self.type_bases.get(ty) {
                    for b in bases {
                        if b == ancestor_name {
                            return true;
                        }
                        if visited.insert(b.as_str()) {
                            next.push(b.as_str());
                        }
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        false
    }

    /// Enforces production-to-test isolation, `Private` / `Protected` / `Internal` visibility,
    /// and `InternalsVisibleTo` friend-project grants.
    fn is_symbol_visible(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        cand: NodeIdx,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        cand_file: Option<NodeIdx>,
        cand_proj: Option<NodeIdx>,
    ) -> bool {
        let src_is_test = node_is_test(graph, source);
        let cand_is_test = node_is_test(graph, cand);
        if !src_is_test && cand_is_test {
            return false;
        }

        let Some(vis) = node_visibility(graph, cand) else {
            return true;
        };
        let same_file = src_file.is_some() && cand_file == src_file;
        let same_proj = same_file || (src_proj.is_some() && cand_proj == src_proj);

        match vis {
            Visibility::Public | Visibility::Unknown => true,
            Visibility::Private => {
                if let Some(cand_owner) = self.owner_type_of(cand) {
                    let src_owner = if graph.node(source).kind() == NodeKind::Type {
                        Some(source)
                    } else {
                        self.owner_type_of(source)
                    };
                    if src_owner == Some(cand_owner) {
                        return true;
                    }
                    return same_file && src_owner.is_none();
                }
                same_file
            }
            Visibility::Protected => {
                if let Some(cand_owner) = self.owner_type_of(cand) {
                    let src_owner = if graph.node(source).kind() == NodeKind::Type {
                        Some(source)
                    } else {
                        self.owner_type_of(source)
                    };
                    if let Some(so) = src_owner {
                        if so == cand_owner {
                            return true;
                        }
                        return self.type_inherits_from(
                            &graph.node(so).name,
                            &graph.node(cand_owner).name,
                        );
                    }
                    return same_file;
                }
                same_proj
            }
            Visibility::Internal => {
                if same_proj || src_is_test {
                    return true;
                }
                if let (Some(cp), Some(sp)) = (cand_proj, src_proj)
                    && self
                        .friend_projects
                        .get(&cp)
                        .is_some_and(|friends| friends.contains(&sp))
                {
                    return true;
                }
                false
            }
        }
    }

    /// Ranks candidates deterministically while strictly enforcing `runtime_family` isolation,
    /// declared Layer 2 project dependency reachability, and symbol visibility rules.
    ///
    /// Score tiers:
    /// - `4`: same source file
    /// - `3`: explicitly imported file (`DependsOn`)
    /// - `2`: same project
    /// - `1`: direct Layer 2 project dependency (`direct_proj_deps`)
    /// - `0`: transitive dependency or unowned workspace symbol
    #[allow(clippy::too_many_arguments)]
    fn pick_best(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        candidates: &[NodeIdx],
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
        allow_overloads: bool,
    ) -> Option<NodeIdx> {
        let imported = src_file.and_then(|f| self.imported_files.get(&f));
        let direct_deps = src_proj.and_then(|p| self.direct_proj_deps.get(&p));

        let mut best_score: Option<u8> = None;
        let mut best_idx: Option<NodeIdx> = None;
        let mut top_tier_count = 0usize;
        let mut top_tier_same_owner = true;
        let mut top_tier_owner: Option<Option<NodeIdx>> = None;

        for &cand in candidates {
            if !graph.is_alive(cand) {
                continue;
            }
            let cfam = graph.runtime_family(cand);
            if src_family != 0 && cfam != 0 && src_family != cfam {
                continue;
            }
            let cand_proj = graph.owner_project(cand);
            if !self.allows_cross_project(graph, src_proj, cand_proj) {
                continue;
            }
            let cand_file = graph.owner_file(cand);
            if !self.is_symbol_visible(graph, source, cand, src_file, src_proj, cand_file, cand_proj) {
                continue;
            }

            let score = if src_file.is_some() && cand_file == src_file {
                4
            } else if let (Some(imp_set), Some(cf)) = (imported, cand_file)
                && imp_set.contains(&cf)
            {
                3
            } else if src_proj.is_some() && cand_proj == src_proj {
                2
            } else if let (Some(deps), Some(cp)) = (direct_deps, cand_proj)
                && deps.contains(&cp)
            {
                1
            } else {
                0
            };

            let owner_ty = self.fn_owner_type.get(&cand).copied();
            match best_score {
                None => {
                    best_score = Some(score);
                    best_idx = Some(cand);
                    top_tier_count = 1;
                    top_tier_owner = Some(owner_ty);
                    top_tier_same_owner = true;
                }
                Some(bs) if score > bs => {
                    best_score = Some(score);
                    best_idx = Some(cand);
                    top_tier_count = 1;
                    top_tier_owner = Some(owner_ty);
                    top_tier_same_owner = true;
                }
                Some(bs) if score == bs => {
                    top_tier_count += 1;
                    if top_tier_owner != Some(owner_ty) {
                        top_tier_same_owner = false;
                    }
                    if best_idx.is_none_or(|cur| cand.0 < cur.0) {
                        best_idx = Some(cand);
                    }
                }
                _ => {}
            }
        }

        match (best_score, best_idx) {
            (Some(score), Some(idx)) if score >= 2 => Some(idx),
            (Some(_), Some(idx)) if top_tier_count == 1 => Some(idx),
            (Some(_), Some(idx)) if allow_overloads => Some(idx),
            // Multiple overloads of the same method on the exact same owning type in a direct dependency.
            (Some(1), Some(idx)) if top_tier_same_owner && top_tier_owner.flatten().is_some() => {
                Some(idx)
            }
            _ => None,
        }
    }

    fn resolve_import_target(
        &self,
        graph: &WorkGraph,
        source: NodeIdx,
        raw_spec: &str,
        src_file: Option<NodeIdx>,
        src_proj: Option<NodeIdx>,
        src_family: u8,
    ) -> Option<NodeIdx> {
        let spec = raw_spec.trim().trim_matches(|c| c == '"' || c == '\'' || c == '<' || c == '>');
        if spec.is_empty() {
            return None;
        }
        let spec_slash = spec.replace('\\', "/");
        let src_path = src_file.and_then(|f| graph.node(f).path.as_deref()).unwrap_or("");

        // 1. Relative file imports (`./foo`, `../bar/baz`) resolved against importer's directory.
        if spec_slash.starts_with("./") || spec_slash.starts_with("../") {
            if let Some(rel_path) = resolve_relative_import_path(src_path, &spec_slash) {
                let low = rel_path.to_ascii_lowercase();
                if let Some(&hit) = self.files_by_path.get(&low) {
                    return Some(hit);
                }
                if let Some(cands) = self.files_by_stem.get(&low)
                    && let Some(hit) = self.pick_best(graph, source, cands, src_file, src_proj, src_family, false)
                {
                    return Some(hit);
                }
                if let Some(cands) = self.files_by_dir_index.get(&low)
                    && let Some(hit) = self.pick_best(graph, source, cands, src_file, src_proj, src_family, false)
                {
                    return Some(hit);
                }
            }
        }

        // 2. Exact path or C/C++/PHP `#include "sub/header.h"` suffix match.
        let clean = spec_slash.trim_start_matches("./").trim_start_matches('/');
        let clean_low = clean.to_ascii_lowercase();
        if let Some(&hit) = self.files_by_path.get(&clean_low) {
            return Some(hit);
        }
        if let Some(fname) = clean_low.rsplit('/').next()
            && fname.contains('.')
            && let Some(cands) = self.files_by_filename.get(fname)
        {
            let suffix = format!("/{clean_low}");
            let mut best: Option<(usize, NodeIdx)> = None;
            for &cand in cands {
                let cpath = graph
                    .node(cand)
                    .path
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if cpath == clean_low || cpath.ends_with(&suffix) {
                    let prefix_score = common_path_prefix_len(src_path, &cpath);
                    if best.is_none_or(|(bs, bi)| prefix_score > bs || (prefix_score == bs && cand.0 < bi.0)) {
                        best = Some((prefix_score, cand));
                    }
                }
            }
            if let Some((_, hit)) = best {
                return Some(hit);
            }
        }

        // 3. Stem / directory-index match for language module paths (`foo::bar`, `pkg.mod`).
        let trimmed = clean.trim_start_matches("../");
        if let Some(cands) = self.files_by_stem.get(trimmed)
            && let Some(hit) = self.pick_best(graph, source, cands, src_file, src_proj, src_family, false)
        {
            return Some(hit);
        }
        if let Some(cands) = self.files_by_dir_index.get(&clean_low)
            && let Some(hit) = self.pick_best(graph, source, cands, src_file, src_proj, src_family, false)
        {
            return Some(hit);
        }
        let tail = trimmed.rsplit(['.', '/', ':']).next().unwrap_or(trimmed);
        if let Some(cands) = self.files_by_stem.get(tail)
            && let Some(hit) = self.pick_best(graph, source, cands, src_file, src_proj, src_family, false)
        {
            return Some(hit);
        }

        // 4. External package dependency resolution (`File -[:DEPENDS_ON]-> Package`).
        if let Some(proj) = src_proj {
            if let Some(hit) = self.resolve_external_package(proj, clean) {
                return Some(hit);
            }
        }
        None
    }

    fn resolve_external_package(&self, proj: NodeIdx, spec: &str) -> Option<NodeIdx> {
        let low = spec.to_ascii_lowercase();
        if let Some(&pkg) = self.project_packages.get(&(proj, low.clone())) {
            return Some(pkg);
        }
        // Scoped packages (`@scope/pkg/subpath` -> `@scope/pkg`).
        if low.starts_with('@') {
            let mut parts = low.split('/');
            if let (Some(scope), Some(name)) = (parts.next(), parts.next()) {
                let scoped = format!("{scope}/{name}");
                if let Some(&pkg) = self.project_packages.get(&(proj, scoped)) {
                    return Some(pkg);
                }
            }
        }
        // Root crate / module / package segment (`tree_sitter::Node` -> `tree_sitter`, `lodash/fp` -> `lodash`).
        let root = low
            .split("::")
            .next()
            .unwrap_or(&low)
            .split('/')
            .next()
            .unwrap_or(&low);
        if !root.is_empty()
            && let Some(&pkg) = self.project_packages.get(&(proj, root.to_owned()))
        {
            return Some(pkg);
        }
        None
    }
}

fn resolve_relative_import_path(importer_path: &str, spec: &str) -> Option<String> {
    let base_dir = importer_path
        .replace('\\', "/")
        .rsplit_once('/')
        .map(|(d, _)| d.to_owned())
        .unwrap_or_default();
    let combined = if base_dir.is_empty() {
        spec.to_owned()
    } else {
        format!("{base_dir}/{spec}")
    };
    let mut stack: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            stack.pop();
        } else {
            stack.push(seg);
        }
    }
    if stack.is_empty() {
        None
    } else {
        Some(stack.join("/"))
    }
}

fn common_path_prefix_len(a: &str, b: &str) -> usize {
    a.bytes()
        .zip(b.bytes())
        .take_while(|(x, y)| x.eq_ignore_ascii_case(y))
        .count()
}

/// Strips generic type arguments (`<T>`), nullable/slice/pointer decorators (`?`, `[]`, `&`, `*`),
/// and leading namespace/module qualifiers to yield the bare type identifier.
fn clean_type_name(raw: &str) -> &str {
    let trimmed = raw
        .trim()
        .trim_start_matches(['&', '*'])
        .trim_start_matches("mut ")
        .trim();
    let without_generic = trimmed.split('<').next().unwrap_or(trimmed).trim();
    let leaf = without_generic
        .rsplit(['.', ':'])
        .next()
        .unwrap_or(without_generic)
        .trim();
    leaf.trim_end_matches(['?', '!', '[', ']']).trim()
}

#[inline]
fn project_ecosystem(graph: &WorkGraph, pidx: NodeIdx) -> Option<&str> {
    match graph.data(pidx) {
        NodeData::Project(p) if !p.ecosystem.is_empty() && !p.is_aggregator => {
            Some(p.ecosystem.as_str())
        }
        _ => None,
    }
}

#[inline]
fn node_is_test(graph: &WorkGraph, idx: NodeIdx) -> bool {
    match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => fp.is_test,
        NodeData::Type(tp) => tp.is_test,
        NodeData::Member(mp) => mp.is_test,
        NodeData::File(f) => f.is_test,
        NodeData::Project(p) => p.is_test,
        _ => false,
    }
}

#[inline]
fn node_visibility(graph: &WorkGraph, idx: NodeIdx) -> Option<Visibility> {
    match graph.data(idx) {
        NodeData::Function(fp) | NodeData::Test(fp) => Some(fp.visibility),
        NodeData::Type(tp) => Some(tp.visibility),
        NodeData::Member(mp) => Some(mp.visibility),
        _ => None,
    }
}

/// Builds `target_project -> friend_projects` from UAST `config_kv` / `call_slices`
/// carrying `InternalsVisibleTo` grants (language-agnostic, zero regex/filesystem I/O).
fn build_friend_projects(
    graph: &WorkGraph,
    config_kv: &FxHashMap<NodeIdx, Vec<crate::graph::scratch::ConfigEntry>>,
    call_slices: &[crate::graph::scratch::CallSliceSignal],
) -> FxHashMap<NodeIdx, FxHashSet<NodeIdx>> {
    let mut proj_by_name: FxHashMap<String, NodeIdx> = FxHashMap::default();
    for pidx in graph.nodes_of_kind(NodeKind::Project) {
        proj_by_name.insert(graph.node(pidx).name.to_ascii_lowercase(), pidx);
        if let NodeData::Project(p) = graph.data(pidx)
            && let Some(ref pkg) = p.package_name
        {
            proj_by_name.insert(pkg.to_ascii_lowercase(), pidx);
        }
    }
    let mut friends: FxHashMap<NodeIdx, FxHashSet<NodeIdx>> = FxHashMap::default();
    if proj_by_name.is_empty() {
        return friends;
    }

    let mut register = |owner_proj: Option<NodeIdx>, raw_friend: &str| {
        let Some(owner) = owner_proj else {
            return;
        };
        let friend_name = raw_friend
            .trim()
            .trim_matches(|c| c == '"' || c == '\'' || c == '@')
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if let Some(&friend_idx) = proj_by_name.get(&friend_name)
            && friend_idx != owner
        {
            friends.entry(owner).or_default().insert(friend_idx);
        }
    };

    for (&file_idx, entries) in config_kv {
        let owner_proj = graph.owner_project(file_idx);
        for e in entries {
            let key_low = e.key.to_ascii_lowercase();
            let tail = key_low.rsplit(['.', ':']).next().unwrap_or(&key_low);
            if tail == "internalsvisibleto" {
                register(owner_proj, &e.value);
            }
        }
    }

    for cs in call_slices {
        if cs.arg_index != 0 {
            continue;
        }
        let callee_low = cs.callee_name.to_ascii_lowercase();
        let tail = callee_low.rsplit(['.', ':']).next().unwrap_or(&callee_low);
        if tail == "internalsvisibleto" {
            let val = cs.resolved_value.as_deref().unwrap_or(&cs.raw_expr);
            register(graph.owner_project(cs.caller), val);
        }
    }

    friends
}

#[cfg(test)]
mod tests {
    use ce_ontology::{
        CallLiteralRole, EdgeData, FileProps, FunctionProps, GraphNode, NodeData, ProjectProps,
        RelationshipKind, TypeKind, TypeProps, Visibility,
    };
    use ce_parser_sdk::ParserRegistry;

    use super::*;
    use crate::graph::scratch::{
        AnalysisScratch, CallSliceSignal, ConfigEntry, ScratchUnresolvedRef, TypeScratchHints,
    };
    use crate::graph::WorkGraph;
    use crate::options::IndexOptions;
    use crate::semantics::SemanticsRegistry;

    fn run_pass(graph: &mut WorkGraph, scratch: &mut AnalysisScratch) -> PassStats {
        let parsers = ParserRegistry::new();
        let semantics = SemanticsRegistry::new();
        let options = IndexOptions::new(".", "test.db");
        let mut ctx = PassContext {
            graph,
            scratch,
            parsers: &parsers,
            semantics: &semantics,
            options: &options,
        };
        SymbolResolutionPass.run(&mut ctx)
    }

    #[test]
    fn enforces_private_protected_internal_friend_and_test_visibility() {
        let mut g = WorkGraph::new();
        let mut scratch = AnalysisScratch::default();

        let (proj_core, _) = g.add_node_or_get(GraphNode::new(
            "proj:core",
            "Core",
            NodeData::Project(ProjectProps {
                ecosystem: "dotnet".into(),
                ..Default::default()
            }),
        ));
        let (proj_friend, _) = g.add_node_or_get(GraphNode::new(
            "proj:friend",
            "FriendApp",
            NodeData::Project(ProjectProps {
                ecosystem: "dotnet".into(),
                ..Default::default()
            }),
        ));
        let (proj_other, _) = g.add_node_or_get(GraphNode::new(
            "proj:other",
            "OtherApp",
            NodeData::Project(ProjectProps {
                ecosystem: "dotnet".into(),
                ..Default::default()
            }),
        ));
        g.add_edge(proj_friend, proj_core, RelationshipKind::DependsOn, EdgeData::None);
        g.add_edge(proj_other, proj_core, RelationshipKind::DependsOn, EdgeData::None);

        let (f_core, _) = g.add_node_or_get(GraphNode::new(
            "file:core.cs",
            "core.cs",
            NodeData::File(FileProps::default()),
        ));
        g.set_owner(f_core, Some(f_core), Some(proj_core), 1);

        let (f_friend, _) = g.add_node_or_get(GraphNode::new(
            "file:friend.cs",
            "friend.cs",
            NodeData::File(FileProps::default()),
        ));
        g.set_owner(f_friend, Some(f_friend), Some(proj_friend), 1);

        let (f_other, _) = g.add_node_or_get(GraphNode::new(
            "file:other.cs",
            "other.cs",
            NodeData::File(FileProps::default()),
        ));
        g.set_owner(f_other, Some(f_other), Some(proj_other), 1);

        // Internal type in Core + InternalsVisibleTo("FriendApp")
        let (internal_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:core.cs:Type:InternalHelper",
            "InternalHelper",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                visibility: Visibility::Internal,
                ..Default::default()
            }),
        ));
        g.set_owner(internal_ty, Some(f_core), Some(proj_core), 1);
        scratch.config_kv.insert(
            f_core,
            vec![ConfigEntry {
                key: "ItemGroup.InternalsVisibleTo".into(),
                value: "FriendApp".into(),
                line: 1,
            }],
        );

        // Base class with private + protected methods
        let (base_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:core.cs:Type:BaseSvc",
            "BaseSvc",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(base_ty, Some(f_core), Some(proj_core), 1);
        let (priv_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:core.cs:Function:SecretStep",
            "SecretStep",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Private,
                ..Default::default()
            }),
        ));
        g.set_owner(priv_fn, Some(f_core), Some(proj_core), 1);
        g.add_edge(base_ty, priv_fn, RelationshipKind::HasMethod, EdgeData::None);

        let (prot_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:core.cs:Function:ProtectedHook",
            "ProtectedHook",
            NodeData::Function(FunctionProps {
                visibility: Visibility::Protected,
                ..Default::default()
            }),
        ));
        g.set_owner(prot_fn, Some(f_core), Some(proj_core), 1);
        g.add_edge(base_ty, prot_fn, RelationshipKind::HasMethod, EdgeData::None);

        // Derived class in FriendApp inherits BaseSvc
        let (derived_ty, _) = g.add_node_or_get(GraphNode::new(
            "sym:friend.cs:Type:DerivedSvc",
            "DerivedSvc",
            NodeData::Type(TypeProps {
                kind: TypeKind::Class,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(derived_ty, Some(f_friend), Some(proj_friend), 1);
        scratch.type_hints.insert(
            derived_ty,
            TypeScratchHints {
                base_types: vec!["BaseSvc".into()],
                ..Default::default()
            },
        );
        let (derived_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:friend.cs:Function:Run",
            "Run",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(derived_fn, Some(f_friend), Some(proj_friend), 1);
        g.add_edge(derived_ty, derived_fn, RelationshipKind::HasMethod, EdgeData::None);

        // Unrelated caller in OtherApp
        let (other_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:other.cs:Function:Invoke",
            "Invoke",
            NodeData::Function(FunctionProps::default()),
        ));
        g.set_owner(other_fn, Some(f_other), Some(proj_other), 1);

        // Test helper function (must not be resolved by non-test callers)
        let (test_fn, _) = g.add_node_or_get(GraphNode::new(
            "sym:other.cs:Function:TestOnlyHelper",
            "TestOnlyHelper",
            NodeData::Function(FunctionProps {
                is_test: true,
                visibility: Visibility::Public,
                ..Default::default()
            }),
        ));
        g.set_owner(test_fn, Some(f_other), Some(proj_other), 1);

        // FriendApp -> InternalHelper (ALLOWED via InternalsVisibleTo)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: derived_fn,
            target_name: "InternalHelper".into(),
            receiver: None,
            kind: RelationshipKind::UsesType,
            line: Some(10),
            col: None,
            runtime_family: 1,
        });
        // OtherApp -> InternalHelper (BLOCKED: not a friend project)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: other_fn,
            target_name: "InternalHelper".into(),
            receiver: None,
            kind: RelationshipKind::UsesType,
            line: Some(11),
            col: None,
            runtime_family: 1,
        });
        // DerivedSvc -> ProtectedHook (ALLOWED via inheritance)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: derived_fn,
            target_name: "ProtectedHook".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(12),
            col: None,
            runtime_family: 1,
        });
        // DerivedSvc -> SecretStep (BLOCKED: private on BaseSvc)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: derived_fn,
            target_name: "SecretStep".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(13),
            col: None,
            runtime_family: 1,
        });
        // OtherApp -> ProtectedHook (BLOCKED: unrelated class)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: other_fn,
            target_name: "ProtectedHook".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(14),
            col: None,
            runtime_family: 1,
        });
        // OtherApp (non-test) -> TestOnlyHelper (BLOCKED: test isolation)
        scratch.unresolved_refs.push(ScratchUnresolvedRef {
            source: other_fn,
            target_name: "TestOnlyHelper".into(),
            receiver: None,
            kind: RelationshipKind::Calls,
            line: Some(15),
            col: None,
            runtime_family: 1,
        });
        // Exercise `call_slices` InternalsVisibleTo path too (no-op duplicate).
        scratch.call_slices.push(CallSliceSignal {
            caller: f_core,
            callee_name: "InternalsVisibleTo".into(),
            receiver: None,
            arg_index: 0,
            raw_expr: "\"FriendApp\"".into(),
            resolved_value: Some("FriendApp".into()),
            role: CallLiteralRole::Business,
            line: 1,
        });

        run_pass(&mut g, &mut scratch);

        assert!(g.out_edges(derived_fn).any(|e| e.to == internal_ty && e.kind == RelationshipKind::UsesType));
        assert!(!g.out_edges(other_fn).any(|e| e.to == internal_ty));
        assert!(g.out_edges(derived_fn).any(|e| e.to == prot_fn && e.kind == RelationshipKind::Calls));
        assert!(!g.out_edges(derived_fn).any(|e| e.to == priv_fn));
        assert!(!g.out_edges(other_fn).any(|e| e.to == prot_fn));
        assert!(!g.out_edges(other_fn).any(|e| e.to == test_fn));
    }
}
