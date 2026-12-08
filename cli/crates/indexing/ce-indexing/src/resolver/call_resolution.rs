use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{ExtractedEdge, UnresolvedRef};
use rustc_hash::FxHashMap;

use super::{SymbolEntry, SymbolTable, is_self_like_ident, pick_best_candidate};

const FAMILY_PYTHON: u8 = 2;
const MAX_BASE_TYPE_HOPS: u8 = 6;
const MAX_IMPL_TARGETS: usize = 8;

/// Pre-resolved inheritance and interface-implementation maps built before call resolution,
/// mirroring C# `ResolveInheritanceReferences` (`BaseTypesByDerived` + `interfaceToImplementors`).
pub(super) struct InheritanceLookup<'a> {
    pub inherits_by_name: FxHashMap<&'a str, Vec<&'a str>>,
    pub interface_to_implementors: FxHashMap<&'a str, Vec<&'a str>>,
}

impl<'a> SymbolTable<'a> {
    pub(super) fn lookup_member_in_hierarchy(
        &self,
        start_type: &'a str,
        member_name: &str,
        inherits_by_name: &FxHashMap<&'a str, Vec<&'a str>>,
    ) -> Option<(&'a str, Option<&'a str>)> {
        if let Some(&hit) = self.members_by_type.get(&(start_type, member_name)) {
            return Some(hit);
        }
        let mut stack: Vec<(&'a str, u8)> = Vec::new();
        if let Some(bases) = inherits_by_name.get(start_type) {
            for &b in bases {
                stack.push((b, 1));
            }
        }
        while let Some((curr, depth)) = stack.pop() {
            if let Some(&hit) = self.members_by_type.get(&(curr, member_name)) {
                return Some(hit);
            }
            if depth < MAX_BASE_TYPE_HOPS
                && let Some(bases) = inherits_by_name.get(curr)
            {
                for &b in bases {
                    stack.push((b, depth + 1));
                }
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_one_with_hierarchy(
        &self,
        uref: &UnresolvedRef,
        from_id: &str,
        from_file: &str,
        caller_family: u8,
        inh: &InheritanceLookup<'a>,
    ) -> Option<&'a str> {
        let target = uref.target_name.trim();
        if target.is_empty() {
            return None;
        }

        if let Some(&id) = self.existing_ids.get(target) {
            return Some(id);
        }

        if uref.kind == RelationshipKind::References
            && let Some(file_id) = self.resolve_import_path(target, from_file)
        {
            return Some(file_id);
        }
        if uref.kind == RelationshipKind::DependsOn
            && (target.contains('/')
                || target.contains('\\')
                || target.contains('@')
                || target == ".")
        {
            return None;
        }

        let preferred_kind = match uref.kind {
            RelationshipKind::Calls => Some(NodeKind::Function),
            RelationshipKind::ReadsFrom | RelationshipKind::WritesTo => Some(NodeKind::Table),
            RelationshipKind::DependsOn
            | RelationshipKind::InheritsFrom
            | RelationshipKind::Inherits
            | RelationshipKind::Implements
            | RelationshipKind::UsesType
            | RelationshipKind::Instantiates => Some(NodeKind::Type),
            _ => None,
        };

        let from_is_test = self.node_is_test.contains(from_id);
        let from_project = self.node_project.get(from_id).copied();
        let qual_opt = uref.qualifier.as_deref().filter(|q| !q.is_empty());
        let is_self_receiver = qual_opt.is_some_and(is_self_like_ident);
        let is_callback_arg = uref
            .properties
            .iter()
            .any(|(k, v)| k == "arg_flow" && v.as_str() == Some("callback_arg"));
        let is_ctor = uref
            .properties
            .iter()
            .any(|(k, v)| k == "is_ctor" && v.as_bool() == Some(true));

        // Qualified match (`qualifier.target` or `qualifier::target` or qualified `target`).
        if let Some(qual) = qual_opt {
            if let Some(id) = self.lookup_qualified_pair(
                qual,
                target,
                preferred_kind,
                from_file,
                from_is_test,
                from_project,
                caller_family,
            ) {
                return Some(id);
            }
        } else if (target.contains('.')
            || target.contains("::")
            || uref.kind != RelationshipKind::Calls)
            && let Some(entries) = self.by_qualified.get(target)
            && let Some(id) = pick_best_candidate(
                entries,
                preferred_kind,
                from_file,
                from_is_test,
                from_project,
                caller_family,
                false,
                0,
            )
        {
            return Some(id);
        }

        // Type-binding & inheritance-hierarchy lookup for `Calls` with explicit receiver.
        if uref.kind == RelationshipKind::Calls
            && let Some(recv) = self.extract_call_receiver(uref)
            && let Some(id) = self.resolve_receiver_bound_call(
                recv,
                target,
                from_id,
                from_file,
                from_is_test,
                from_project,
                caller_family,
                preferred_kind,
                inh,
            )
        {
            return Some(id);
        }

        let has_explicit_receiver = uref.kind == RelationshipKind::Calls
            && ((qual_opt.is_some() && !is_self_receiver)
                || target.contains('.')
                || target.contains("::"));

        let short = target
            .rsplit(['.', ':'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(target);

        if has_explicit_receiver {
            if let Some(entries) = self.by_name.get(short) {
                let ext_entries: Vec<SymbolEntry<'a>> =
                    entries.iter().copied().filter(|e| e.is_extension).collect();
                if !ext_entries.is_empty() {
                    return pick_best_candidate(
                        &ext_entries,
                        preferred_kind,
                        from_file,
                        from_is_test,
                        from_project,
                        caller_family,
                        false,
                        0,
                    );
                }
            }
            return None;
        }

        // Constructor `new Foo()` or Python class call `Foo()`: check `Foo.constructor` first, then `Type:Foo`.
        if uref.kind == RelationshipKind::Calls && is_ctor {
            if let Some(ctor_fn) = self.lookup_qualified_pair(
                short,
                "constructor",
                Some(NodeKind::Function),
                from_file,
                from_is_test,
                from_project,
                caller_family,
            ) {
                return Some(ctor_fn);
            }
            if let Some(entries) = self.by_name.get(short)
                && let Some(tid) = pick_best_candidate(
                    entries,
                    Some(NodeKind::Type),
                    from_file,
                    from_is_test,
                    from_project,
                    caller_family,
                    true,
                    if from_project.is_some() { 20 } else { 0 },
                )
            {
                return Some(tid);
            }
        }

        // Unqualified call inside an enclosing type: prefer enclosing type or base type method first.
        if uref.kind == RelationshipKind::Calls
            && !is_self_receiver
            && let Some(enc_type) = self.fn_enclosing_type.get(from_id).copied()
            && let Some(id) = self.lookup_method_in_type_hierarchy(
                enc_type,
                short,
                preferred_kind,
                from_file,
                from_is_test,
                from_project,
                caller_family,
                &inh.inherits_by_name,
            )
            && (!is_callback_arg || id != from_id)
        {
            return Some(id);
        }

        let min_score = if is_callback_arg {
            50
        } else if from_project.is_some()
            && matches!(
                uref.kind,
                RelationshipKind::UsesType
                    | RelationshipKind::DependsOn
                    | RelationshipKind::Instantiates
            )
        {
            20
        } else {
            0
        };
        if let Some(entries) = self.by_name.get(short) {
            if is_self_receiver {
                let same_file: Vec<SymbolEntry<'a>> = entries
                    .iter()
                    .copied()
                    .filter(|e| e.file_path == from_file)
                    .collect();
                if !same_file.is_empty() {
                    return pick_best_candidate(
                        &same_file,
                        preferred_kind,
                        from_file,
                        from_is_test,
                        from_project,
                        caller_family,
                        false,
                        0,
                    );
                }
                return None;
            }
            let reject_ambiguous_cross_project = uref.kind == RelationshipKind::Calls;
            if let Some(id) = pick_best_candidate(
                entries,
                preferred_kind,
                from_file,
                from_is_test,
                from_project,
                caller_family,
                reject_ambiguous_cross_project,
                min_score,
            ) && (!is_callback_arg || id != from_id)
            {
                return Some(id);
            }
            // Fallback to `NodeKind::Type` for Python `ClassName(...)` or uppercase callback/enum symbol
            if uref.kind == RelationshipKind::Calls
                && short.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
                && (caller_family == FAMILY_PYTHON || is_callback_arg)
                && let Some(tid) = pick_best_candidate(
                    entries,
                    Some(NodeKind::Type),
                    from_file,
                    from_is_test,
                    from_project,
                    caller_family,
                    true,
                    if is_callback_arg { 50 } else { 0 },
                )
            {
                return Some(tid);
            }
        }

        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_receiver_bound_call(
        &self,
        recv: &str,
        target: &str,
        from_id: &str,
        from_file: &str,
        from_is_test: bool,
        from_project: Option<&str>,
        caller_family: u8,
        preferred_kind: Option<NodeKind>,
        inh: &InheritanceLookup<'a>,
    ) -> Option<&'a str> {
        let method = target
            .rsplit(['.', ':'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(target);
        let enc_type = self.fn_enclosing_type.get(from_id).copied();
        let mut candidate_types: Vec<String> = Vec::with_capacity(2);

        if is_self_like_ident(recv) {
            if let Some(et) = enc_type {
                candidate_types.push(et.to_owned());
            }
        } else {
            if let Some(et) = enc_type
                && let Some((_, Some(tname))) =
                    self.lookup_member_in_hierarchy(et, recv, &inh.inherits_by_name)
            {
                candidate_types.push(tname.to_owned());
            }
            if candidate_types.is_empty()
                && let Some((_, Some(tname))) = self.bindings_by_file.get(&(from_file, recv))
            {
                candidate_types.push((*tname).to_owned());
            }
            if candidate_types.is_empty() {
                self.push_inferred_receiver_type(recv, enc_type, &mut candidate_types);
            }
        }

        for tname in &candidate_types {
            if let Some(id) = self.lookup_method_in_type_hierarchy(
                tname,
                method,
                preferred_kind,
                from_file,
                from_is_test,
                from_project,
                caller_family,
                &inh.inherits_by_name,
            ) {
                return Some(id);
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn lookup_method_in_type_hierarchy(
        &self,
        start_type: &str,
        method: &str,
        preferred_kind: Option<NodeKind>,
        from_file: &str,
        from_is_test: bool,
        from_project: Option<&str>,
        caller_family: u8,
        inherits_by_name: &FxHashMap<&'a str, Vec<&'a str>>,
    ) -> Option<&'a str> {
        if let Some(id) = self.lookup_qualified_pair(
            start_type,
            method,
            preferred_kind,
            from_file,
            from_is_test,
            from_project,
            caller_family,
        ) {
            return Some(id);
        }
        let mut stack: Vec<(&'a str, u8)> = Vec::new();
        if let Some(bases) = inherits_by_name.get(start_type) {
            for &b in bases {
                stack.push((b, 1));
            }
        }
        while let Some((curr, depth)) = stack.pop() {
            if let Some(id) = self.lookup_qualified_pair(
                curr,
                method,
                preferred_kind,
                from_file,
                from_is_test,
                from_project,
                caller_family,
            ) {
                return Some(id);
            }
            if depth < MAX_BASE_TYPE_HOPS
                && let Some(bases) = inherits_by_name.get(curr)
            {
                for &b in bases {
                    stack.push((b, depth + 1));
                }
            }
        }
        None
    }

    /// Expands interface method calls (`IRepo.Save`) to visible concrete implementors (`Repo.Save`),
    /// plus appends Python `Class.__init__` calls when instantiating a Python `Type`, mirroring C#
    /// `Layer5GlobalAnalyzer.Messaging.cs` (`interfaceToImplementors` + `TryAppendPythonInitCall`).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn append_secondary_call_targets(
        &self,
        uref: &UnresolvedRef,
        from_id: &'a str,
        from_file: &str,
        caller_family: u8,
        primary_target_id: &'a str,
        inh: &InheritanceLookup<'a>,
        out: &mut Vec<&'a str>,
    ) {
        let from_is_test = self.node_is_test.contains(from_id);
        let from_project = self.node_project.get(from_id).copied();

        // Python `Foo(...)` -> `Type:Foo` also calls `Foo.__init__`
        if caller_family == FAMILY_PYTHON
            && self.known_type_ids.contains(primary_target_id)
            && let Some(&type_name) = self.node_name.get(primary_target_id)
            && let Some(init_id) = self.lookup_qualified_pair(
                type_name,
                "__init__",
                Some(NodeKind::Function),
                from_file,
                from_is_test,
                from_project,
                caller_family,
            )
            && init_id != from_id
        {
            out.push(init_id);
        }

        if !self.interface_type_ids.is_empty()
            && let Some(&enc_iface) = self.fn_enclosing_type.get(primary_target_id)
            && let Some(impls) = inh.interface_to_implementors.get(enc_iface)
        {
            let method = self
                .node_name
                .get(primary_target_id)
                .copied()
                .map(|n| n.rsplit(['.', ':']).next().unwrap_or(n))
                .unwrap_or_else(|| {
                    uref.target_name
                        .rsplit(['.', ':'])
                        .next()
                        .unwrap_or(uref.target_name.as_str())
                });
            let mut scored: Vec<(i32, &'a str)> = Vec::new();
            for &impl_class in impls {
                if let Some(impl_fn_id) = self.lookup_qualified_pair(
                    impl_class,
                    method,
                    Some(NodeKind::Function),
                    from_file,
                    from_is_test,
                    from_project,
                    caller_family,
                ) && impl_fn_id != primary_target_id
                    && impl_fn_id != from_id
                {
                    let impl_proj = self.node_project.get(impl_fn_id).copied();
                    let impl_file = self.node_file.get(impl_fn_id).copied().unwrap_or("");
                    let mut sc = 0i32;
                    if !from_file.is_empty() && impl_file == from_file {
                        sc += 100;
                    }
                    if from_project.is_some() && impl_proj == from_project {
                        sc += 50;
                    }
                    scored.push((sc, impl_fn_id));
                }
            }
            if !scored.is_empty() {
                let best = scored.iter().map(|(s, _)| *s).max().unwrap_or(0);
                for (sc, id) in scored {
                    if (best <= 0 || sc == best) && out.len() < MAX_IMPL_TARGETS && !out.contains(&id)
                    {
                        out.push(id);
                    }
                }
            }
        }
    }

    pub(super) fn push_inferred_receiver_type(
        &self,
        recv: &str,
        enc_type: Option<&str>,
        candidate_types: &mut Vec<String>,
    ) {
        let trimmed = recv.trim_start_matches('_');
        if let Some(first_ch) = trimmed.chars().next()
            && first_ch.is_ascii_lowercase()
            && trimmed.len() >= 3
        {
            let mut pascal = String::with_capacity(trimmed.len());
            pascal.push(first_ch.to_ascii_uppercase());
            pascal.push_str(&trimmed[first_ch.len_utf8()..]);
            if self.known_types.contains(pascal.as_str()) {
                candidate_types.push(pascal);
            } else {
                let iface = format!("I{pascal}");
                if self.known_types.contains(iface.as_str()) {
                    candidate_types.push(iface);
                }
            }
        } else if recv.len() <= 2
            && let Some(et) = enc_type
        {
            candidate_types.push(et.to_owned());
        }
    }
}

pub(super) fn build_edge_with_ref_props(
    from_id: &str,
    to_id: &str,
    kind: RelationshipKind,
    uref: &UnresolvedRef,
) -> ExtractedEdge {
    let mut edge = ExtractedEdge::new(from_id, to_id, kind);
    if let Some(line) = uref.line {
        edge = edge.with_prop("line", line);
    }
    for (k, v) in &uref.properties {
        if k != "is_ctor" {
            edge = edge.with_prop(k.as_str(), v.clone());
        }
    }
    edge
}
