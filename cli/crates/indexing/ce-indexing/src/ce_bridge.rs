//! Pure-UAST, strictly-typed bridge connecting all 21 `ce-semantics` platform bundles
//! into `ce-indexing`'s [`SemanticsRegistry`] with zero `serde_json::Value` properties.

use std::sync::{Arc, LazyLock};

use ce_ontology::{CallLiteralRole, GraphNode, NodeData};
use ce_parser_sdk::ParserId;
use ce_semantics::{
    abap::AbapSemantics, apple::AppleSemantics, beam::BeamSemantics, cobol::CobolSemantics,
    coldfusion::ColdfusionSemantics, cpp::CppSemantics, dart::DartSemantics,
    dotnet::DotnetSemantics, go::GoSemantics, haskell::HaskellSemantics, infra::InfraSemantics,
    js::JsSemantics, jvm::JvmSemantics, lua::LuaSemantics, ocaml::OcamlSemantics,
    perl::PerlSemantics, php::PhpSemantics, python::PythonSemantics, ruby::RubySemantics,
    rust::RustSemantics, typed_bridge, zig::ZigSemantics, BaseTypeSite, CallArg, CallSite,
    DecoratorSite, FileSemantics, LanguageSemantics as CeLanguageSemantics, MemberTypeSite,
    MethodSite, SemanticContext as CeSemanticContext,
    SemanticFileContext as CeSemanticFileContext, SemanticsRegistry as CeSemanticsRegistry,
};
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ids;
use crate::semantics::{
    ExtensionRuleSet, LanguageSemanticProfile, LanguageSemantics, SemanticFileContext,
    SemanticsRegistry,
};
use crate::snapshot::{
    Layer3FilePayload, Layer4Edge, Layer4FilePayload, Layer4UnresolvedRef, LocalNodeIdx,
    SnapshotNodeRef,
};

/// Compiled once per process so repeated scans in long-running `ce mcp` / `ce serve`
/// processes never leak profile allocations or recompile all 21 platform bundles.
static ALL_PLATFORM_ADAPTERS: LazyLock<Vec<Arc<dyn LanguageSemantics>>> = LazyLock::new(|| {
    let mut ce_reg = CeSemanticsRegistry::new();
    ce_reg
        .register_platform(&AbapSemantics)
        .register_platform(&AppleSemantics)
        .register_platform(&BeamSemantics)
        .register_platform(&CobolSemantics)
        .register_platform(&ColdfusionSemantics)
        .register_platform(&CppSemantics)
        .register_platform(&DartSemantics)
        .register_platform(&DotnetSemantics)
        .register_platform(&GoSemantics)
        .register_platform(&HaskellSemantics)
        .register_platform(&InfraSemantics)
        .register_platform(&JsSemantics)
        .register_platform(&JvmSemantics)
        .register_platform(&LuaSemantics)
        .register_platform(&OcamlSemantics)
        .register_platform(&PerlSemantics)
        .register_platform(&PhpSemantics)
        .register_platform(&PythonSemantics)
        .register_platform(&RubySemantics)
        .register_platform(&RustSemantics)
        .register_platform(&ZigSemantics);

    let mut adapters: Vec<Arc<dyn LanguageSemantics>> = ce_reg
        .entries()
        .map(|(_id, sem)| Arc::new(CeSemanticsAdapter::new(Arc::clone(sem))) as Arc<dyn LanguageSemantics>)
        .collect();
    for cfg_id in [
        ParserId("json"),
        ParserId("xml"),
        ParserId("yaml"),
        ParserId("toml"),
    ] {
        adapters.push(Arc::new(ConfigFileSemantics(cfg_id)));
    }
    adapters
});

/// Registers all 21 `ce-semantics` platform bundles into a v2 [`SemanticsRegistry`].
pub fn register_all_platforms(target: &mut SemanticsRegistry) {
    for adapter in ALL_PLATFORM_ADAPTERS.iter() {
        target.register_shared(Arc::clone(adapter));
    }
}

struct CeSemanticsAdapter {
    inner: Arc<dyn CeLanguageSemantics>,
    profile: &'static LanguageSemanticProfile,
}

impl CeSemanticsAdapter {
    fn new(inner: Arc<dyn CeLanguageSemantics>) -> Self {
        let ce_prof = inner.semantic_profile();
        let ext_reg = inner.extension_registry();

        let mut sql_sink_methods: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.sql_sink_methods.to_vec();
        let mut http_client_methods: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.http_client_methods.to_vec();
        let mut entity_set_wrappers: Vec<&'static str> =
            LanguageSemanticProfile::EMPTY.entity_set_wrappers.to_vec();

        if let Some(reg) = ext_reg {
            for ext in reg.extensions() {
                for r in ext.sql_sink_rules {
                    for &m in r.methods {
                        if !sql_sink_methods.contains(&m) {
                            sql_sink_methods.push(m);
                        }
                    }
                }
                for r in ext.outbound_http_rules {
                    for &m in r.methods {
                        if !http_client_methods.contains(&m) {
                            http_client_methods.push(m);
                        }
                    }
                }
                for r in ext.entity_set_rules {
                    for &w in r.wrapper_types {
                        if !entity_set_wrappers.contains(&w) {
                            entity_set_wrappers.push(w);
                        }
                    }
                }
            }
        }

        let mut cache_read = Vec::new();
        cache_read.extend_from_slice(ce_prof.cache_read_through_methods);
        cache_read.extend_from_slice(ce_prof.cache_read_methods);
        if cache_read.is_empty() {
            cache_read.extend_from_slice(LanguageSemanticProfile::EMPTY.cache_read_methods);
        }

        let cache_write = if ce_prof.cache_write_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.cache_write_methods
        } else {
            ce_prof.cache_write_methods
        };
        let cache_inv = if ce_prof.cache_invalidate_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.cache_invalidate_methods
        } else {
            ce_prof.cache_invalidate_methods
        };
        let test_anns = if ce_prof.test_annotations.is_empty() {
            LanguageSemanticProfile::EMPTY.test_annotations
        } else {
            ce_prof.test_annotations
        };
        let tx_methods = if ce_prof.explicit_tx_methods.is_empty() {
            LanguageSemanticProfile::EMPTY.transaction_methods
        } else {
            ce_prof.explicit_tx_methods
        };
        let auth_anns = if ce_prof.auth_annotations.is_empty() {
            LanguageSemanticProfile::EMPTY.auth_annotations
        } else {
            ce_prof.auth_annotations
        };

        let leaked_profile: &'static LanguageSemanticProfile =
            Box::leak(Box::new(LanguageSemanticProfile {
                test_annotations: test_anns,
                transaction_methods: tx_methods,
                transaction_annotations: LanguageSemanticProfile::EMPTY.transaction_annotations,
                cache_read_methods: Box::leak(cache_read.into_boxed_slice()),
                cache_write_methods: cache_write,
                cache_invalidate_methods: cache_inv,
                auth_annotations: auth_anns,
                job_annotations: LanguageSemanticProfile::EMPTY.job_annotations,
                cqrs_publish_methods: LanguageSemanticProfile::EMPTY.cqrs_publish_methods,
                cqrs_handler_bases: LanguageSemanticProfile::EMPTY.cqrs_handler_bases,
                db_context_bases: LanguageSemanticProfile::EMPTY.db_context_bases,
                entity_set_wrappers: Box::leak(entity_set_wrappers.into_boxed_slice()),
                sql_sink_methods: Box::leak(sql_sink_methods.into_boxed_slice()),
                http_client_methods: Box::leak(http_client_methods.into_boxed_slice()),
                route_mount_methods: LanguageSemanticProfile::EMPTY.route_mount_methods,
                global_prefix_methods: LanguageSemanticProfile::EMPTY.global_prefix_methods,
            }));

        Self {
            inner,
            profile: leaked_profile,
        }
    }
}

impl LanguageSemantics for CeSemanticsAdapter {
    fn parser_id(&self) -> ParserId {
        self.inner.parser_id()
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        typed_bridge::enrich_scope_profile(self.inner.scope_profile())
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        self.profile
    }

    fn extension_rules(&self) -> Option<&ExtensionRuleSet> {
        None
    }

    fn requires_live_uast_for_l4(&self) -> bool {
        typed_bridge::is_live_uast_hook_parser(self.inner.parser_id())
    }

    fn classify_call_literal_role(
        &self,
        callee: &str,
        value: &str,
        is_numeric: bool,
    ) -> CallLiteralRole {
        self.inner
            .classify_call_literal_role(callee, value, is_numeric)
    }

    fn apply_uast_hook(
        &self,
        arena: Option<&UastArena>,
        root: Option<NodeId>,
        ctx: &SemanticFileContext<'_>,
        l3: &Layer3FilePayload,
        l4: &mut Layer4FilePayload,
    ) {
        let mut delta = typed_bridge::TypedLayer4Delta::default();
        let has_ext_reg = self.inner.extension_registry().is_some();
        let run_uast_hook = matches!((arena, root, ctx.source), (Some(_), Some(_), Some(_)))
            && typed_bridge::is_live_uast_hook_parser(self.inner.parser_id());

        let file_sem = if has_ext_reg || run_uast_hook {
            Some(build_ce_file_semantics(ctx.rel_path, l3))
        } else {
            None
        };

        if let (Some(reg), Some(sem)) = (self.inner.extension_registry(), file_sem.as_ref()) {
            let sem_ctx = CeSemanticContext {
                file_path: ctx.rel_path,
                project_name: ctx.project_key,
                imports: &l3.semantics.imports,
                project_packages: ctx.project_packages,
                is_test: ctx.is_test,
            };
            delta.extend(typed_bridge::apply_extension_registry_typed(
                reg,
                sem,
                &sem_ctx,
                self.inner.parser_id().as_str(),
            ));
        }

        if run_uast_hook
            && let (Some(arena), Some(root), Some(source)) = (arena, root, ctx.source)
        {
            let ce_ctx = CeSemanticFileContext {
                file_path: ctx.rel_path,
                source,
                project_id: None,
                project_name: Some(ctx.project_key),
                is_test_project: ctx.is_test,
                project_packages: ctx.project_packages,
                is_test_file: ctx.is_test,
            };
            delta.extend(typed_bridge::apply_uast_hook_typed(
                self.inner.as_ref(),
                arena,
                root,
                &ce_ctx,
                file_sem.unwrap_or_default(),
                l3.semantics.imports.clone(),
            ));
        }

        merge_typed_delta(ctx, l3, delta, l4);
    }
}

/// Pure-UAST configuration file semantics adapter (`appsettings*.json`, `web.config`,
/// `wrangler.toml`/`.jsonc`/`.json`, `application*.yml`, `bootstrap*.yml`, `persistence.xml`, `web.xml`).
struct ConfigFileSemantics(ParserId);

impl LanguageSemantics for ConfigFileSemantics {
    fn parser_id(&self) -> ParserId {
        self.0
    }

    fn requires_live_uast_for_l4(&self) -> bool {
        true
    }

    fn apply_uast_hook(
        &self,
        arena: Option<&UastArena>,
        root: Option<NodeId>,
        ctx: &SemanticFileContext<'_>,
        l3: &Layer3FilePayload,
        l4: &mut Layer4FilePayload,
    ) {
        if let (Some(arena), Some(root), Some(source)) = (arena, root, ctx.source) {
            let delta = typed_bridge::apply_config_uast_typed(
                arena,
                root,
                source,
                ctx.rel_path,
                self.0.as_str(),
            );
            merge_typed_delta(ctx, l3, delta, l4);
        }
    }
}

fn l3_node_id<'a>(l3: &'a Layer3FilePayload, local: LocalNodeIdx, file_id: &'a str) -> String {
    if local.0 == 0 {
        return file_id.to_owned();
    }
    l3.nodes
        .get(local.index().saturating_sub(1))
        .map(|n| n.id.clone())
        .unwrap_or_else(|| file_id.to_owned())
}

fn build_ce_file_semantics<'a>(
    rel_path: &str,
    l3: &'a Layer3FilePayload,
) -> FileSemantics<'a> {
    let file_id = ids::file_id(rel_path);
    let sem = &l3.semantics;

    let calls = sem
        .calls
        .iter()
        .map(|c| CallSite {
            receiver: c.receiver.as_str(),
            method: c.method.as_str(),
            full_callee: c.method.as_str(),
            args: c
                .args
                .iter()
                .map(|a| CallArg {
                    raw: a.raw.as_str(),
                    string_value: a.string_value.clone(),
                    is_numeric: a.is_numeric,
                })
                .collect(),
            line: c.line,
            col: c.col,
            enclosing_id: l3_node_id(l3, c.enclosing, &file_id),
        })
        .collect();

    let decorators = sem
        .decorators
        .iter()
        .map(|d| DecoratorSite {
            name: d.name.as_str(),
            args: d
                .args
                .iter()
                .map(|a| CallArg {
                    raw: a.raw.as_str(),
                    string_value: a.string_value.clone(),
                    is_numeric: a.is_numeric,
                })
                .collect(),
            line: d.line,
            owner_id: l3_node_id(l3, d.owner, &file_id),
            target_id: l3_node_id(l3, d.target, &file_id),
            target_name: d.target_name.clone(),
            class_route_prefix: String::new(),
            is_type_level: d.is_type_level,
        })
        .collect();

    let member_types = sem
        .member_types
        .iter()
        .map(|m| MemberTypeSite {
            parent_id: l3_node_id(l3, m.owner, &file_id),
            member_id: l3_node_id(l3, m.member, &file_id),
            member_name: m.member_name.as_str(),
            type_raw: m.type_raw.as_str(),
            line: m.line,
        })
        .collect();

    let base_types = sem
        .base_types
        .iter()
        .map(|b| {
            let simple = b
                .base_raw
                .split('<')
                .next()
                .unwrap_or(b.base_raw.as_str())
                .rsplit(['.', ':'])
                .next()
                .unwrap_or(b.base_raw.as_str())
                .trim();
            BaseTypeSite {
                type_id: l3_node_id(l3, b.owner, &file_id),
                type_name: b.owner_name.as_str(),
                base_raw: b.base_raw.as_str(),
                base_simple: simple,
                line: b.line,
                is_test: l3.is_test,
            }
        })
        .collect();

    // Map methods to their owning type via `HasMethod` edges inside `l3.edges`.
    let mut fn_owner: FxHashMap<LocalNodeIdx, LocalNodeIdx> = FxHashMap::default();
    for e in &l3.edges {
        if e.kind == ce_ontology::RelationshipKind::HasMethod {
            fn_owner.insert(e.to, e.from);
        }
    }
    let mut methods = Vec::new();
    for (idx, node) in l3.nodes.iter().enumerate() {
        if let NodeData::Function(fp) = &node.data {
            let local = LocalNodeIdx((idx + 1) as u32);
            let owner_local = fn_owner.get(&local).copied().unwrap_or(LocalNodeIdx(0));
            let owner_type_name = if owner_local.0 > 0 {
                l3.nodes
                    .get(owner_local.index().saturating_sub(1))
                    .map(|n| n.name.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            methods.push(MethodSite {
                owner_id: l3_node_id(l3, owner_local, &file_id),
                owner_type_name,
                method_id: node.id.clone(),
                method_name: node.name.as_str(),
                visibility: fp.visibility.as_str(),
                line: fp.start_line,
                is_test: fp.is_test,
            });
        }
    }

    FileSemantics {
        calls,
        decorators,
        member_types,
        base_types,
        methods,
    }
}

fn canonicalize_l4_node(ctx: &SemanticFileContext<'_>, node: &mut GraphNode) {
    let new_id = match &node.data {
        NodeData::Database(_) => Some(ids::database_id(&node.name)),
        NodeData::DbSchema(p) => Some(ids::db_schema_id(&p.schema_name)),
        NodeData::Table(p) => Some(ids::table_id(p.schema.as_deref(), &node.name)),
        NodeData::Topic(p) => Some(ids::topic_id(
            p.channel.as_deref().unwrap_or(&node.name),
        )),
        NodeData::Cache(_) => Some(ids::cache_id(&node.name)),
        NodeData::Endpoint(p) => {
            let norm = ids::normalize_route("", &p.route);
            if p.protocol.is_rest() {
                node.name = format!("{}:{norm}", p.http_method.as_str());
            }
            Some(ids::endpoint_id(ctx.project_key, p.http_method.as_str(), &norm))
        }
        NodeData::EntryPoint(p) => Some(ids::entrypoint_id(ctx.project_key, &p.kind, &node.name)),
        NodeData::Procedure(_) => Some(ids::procedure_id(&node.name)),
        _ => None,
    };
    if let Some(cid) = new_id {
        node.id = cid;
    }
    if node.file_path.is_none() && !matches!(node.data, NodeData::ApiInUse(_)) {
        node.file_path = Some(ctx.rel_path.to_owned());
    }
}

fn merge_typed_delta(
    ctx: &SemanticFileContext<'_>,
    l3: &Layer3FilePayload,
    delta: typed_bridge::TypedLayer4Delta,
    l4: &mut Layer4FilePayload,
) {
    if delta.nodes.is_empty() && delta.edges.is_empty() && delta.unresolved_refs.is_empty() {
        return;
    }

    let mut id_map: FxHashMap<String, SnapshotNodeRef> = FxHashMap::default();
    id_map.insert(ids::file_id(ctx.rel_path), SnapshotNodeRef::File);
    id_map.insert(ce_semantics::ids::file_id(ctx.rel_path), SnapshotNodeRef::File);

    for (idx, n) in l3.nodes.iter().enumerate() {
        id_map.insert(n.id.clone(), SnapshotNodeRef::Layer3(LocalNodeIdx((idx + 1) as u32)));
    }

    let mut existing_l4: FxHashMap<String, u32> = FxHashMap::default();
    for (idx, n) in l4.nodes.iter().enumerate() {
        existing_l4.insert(n.id.clone(), idx as u32);
        id_map.insert(n.id.clone(), SnapshotNodeRef::Layer4(idx as u32));
    }

    for mut node in delta.nodes {
        let orig_id = node.id.clone();
        canonicalize_l4_node(ctx, &mut node);
        let l4_idx = if let Some(&existing) = existing_l4.get(&node.id) {
            existing
        } else {
            let idx = l4.nodes.len() as u32;
            existing_l4.insert(node.id.clone(), idx);
            l4.nodes.push(node);
            idx
        };
        let target_ref = SnapshotNodeRef::Layer4(l4_idx);
        id_map.insert(orig_id, target_ref.clone());
        id_map.insert(l4.nodes[l4_idx as usize].id.clone(), target_ref);
    }

    let mut seen_edges: FxHashSet<(String, String, u16)> = FxHashSet::default();
    for edge in delta.edges {
        if !seen_edges.insert((edge.from_id.clone(), edge.to_id.clone(), edge.kind.id() as u16)) {
            continue;
        }
        let from = id_map
            .get(&edge.from_id)
            .cloned()
            .unwrap_or(SnapshotNodeRef::ById(edge.from_id));
        let to = id_map
            .get(&edge.to_id)
            .cloned()
            .unwrap_or(SnapshotNodeRef::ById(edge.to_id));
        l4.edges.push(Layer4Edge {
            from,
            to,
            kind: edge.kind,
            data: edge.data,
        });
    }

    for uref in delta.unresolved_refs {
        let source = id_map
            .get(&uref.from_id)
            .cloned()
            .unwrap_or(SnapshotNodeRef::File);
        l4.unresolved_refs.push(Layer4UnresolvedRef {
            source,
            target_name: uref.target_name,
            receiver: uref.receiver,
            kind: uref.kind,
            line: uref.line,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_platforms_and_config_adapters_register() {
        let reg = SemanticsRegistry::with_all_platforms();
        assert!(reg.get(ParserId("terraform")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("razor")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("json")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("yaml")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("toml")).requires_live_uast_for_l4());
        assert!(reg.get(ParserId("xml")).requires_live_uast_for_l4());
    }
}
