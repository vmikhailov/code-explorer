//! Deepest-match project ownership index and 3-tier `FileParser` dispatch.
//!
//! Outer projects never know about nested inner projects: every file belongs to the
//! nearest-ancestor **non-aggregator** project whose directory prefix contains it.

use std::sync::Arc;

use ce_parser_sdk::{FileParser, ParserId, ParserRegistry};
use rustc_hash::FxHashMap;

use crate::graph::NodeIdx;
use crate::ids::sha256_hex;

/// Resolved metadata for a single non-aggregator or aggregator project in the workspace.
#[derive(Debug, Clone)]
pub struct ResolvedProject {
    pub id: String,
    pub name: String,
    pub rel_dir: String,
    pub manifest_path: String,
    pub ecosystem: String,
    pub project_type: String,
    pub role: ce_ontology::NodeKind,
    pub is_test: bool,
    pub is_aggregator: bool,
    pub parser_id: ParserId,
    pub package_name: Option<String>,
    pub package_version: Option<String>,
    pub target_framework: Option<String>,
    /// Sorted unique lowercase dependency names (used for Layer 4 matching & `layer4_context_hash`).
    pub packages: Vec<String>,
    /// Precomputed Layer 4 invalidation digest: `sha256(project_id + sorted packages + semantics_version)`.
    pub layer4_context_hash: String,
    /// `WorkGraph` handle assigned during Phase 2.
    pub graph_node: Option<NodeIdx>,
    /// `ProjectSyntax` handle assigned during Phase 3 (if `max_layer >= L3`).
    pub syntax_node: Option<NodeIdx>,
    /// `ProjectSemantic` handle assigned during Phase 4 (if `max_layer >= L4`).
    pub semantic_node: Option<NodeIdx>,
}

/// Fast deepest-ancestor lookup from any normalized relative path to its owning [`ResolvedProject`].
#[derive(Debug, Default)]
pub struct OwnershipIndex {
    projects: Vec<ResolvedProject>,
    /// Non-aggregator projects indexed by normalized directory (`""` for workspace root).
    owner_by_dir: FxHashMap<String, usize>,
    unowned_l4_hash: String,
}

impl OwnershipIndex {
    pub fn build(mut projects: Vec<ResolvedProject>, semantics_version: &str) -> Self {
        for p in &mut projects {
            p.packages.sort();
            p.packages.dedup();
            p.layer4_context_hash = compute_l4_context_hash(&p.id, &p.packages, semantics_version);
        }
        // Sort deterministically by `(rel_dir, manifest_path, id)`.
        projects.sort_by(|a, b| {
            a.rel_dir
                .cmp(&b.rel_dir)
                .then_with(|| a.manifest_path.cmp(&b.manifest_path))
                .then_with(|| a.id.cmp(&b.id))
        });

        let mut owner_by_dir: FxHashMap<String, usize> = FxHashMap::default();
        for (idx, proj) in projects.iter().enumerate() {
            if !proj.is_aggregator {
                owner_by_dir.entry(proj.rel_dir.clone()).or_insert(idx);
            }
        }

        let unowned_l4_hash = compute_l4_context_hash("__unowned__", &[], semantics_version);
        Self {
            projects,
            owner_by_dir,
            unowned_l4_hash,
        }
    }

    #[inline]
    pub fn projects(&self) -> &[ResolvedProject] {
        &self.projects
    }

    #[inline]
    pub fn projects_mut(&mut self) -> &mut [ResolvedProject] {
        &mut self.projects
    }

    #[inline]
    pub fn get(&self, idx: usize) -> &ResolvedProject {
        &self.projects[idx]
    }

    #[inline]
    pub fn unowned_l4_hash(&self) -> &str {
        &self.unowned_l4_hash
    }

    /// Finds the deepest (nearest-ancestor) non-aggregator project owning `rel_path`.
    pub fn owner_of(&self, rel_path: &str) -> Option<(usize, &ResolvedProject)> {
        let mut dir = match rel_path.rsplit_once('/') {
            Some((d, _)) => d,
            None => "",
        };
        loop {
            if let Some(&idx) = self.owner_by_dir.get(dir) {
                return Some((idx, &self.projects[idx]));
            }
            if dir.is_empty() {
                return None;
            }
            dir = match dir.rsplit_once('/') {
                Some((parent, _)) => parent,
                None => "",
            };
        }
    }

    /// Runs the 3-tier [`FileParser`] dispatch (§3.5 of `parser-architecture.md`):
    /// 1. `owner.preferred_parsers()`,
    /// 2. Shared `common` + `infra` parsers,
    /// 3. Global `ParserRegistry` fallback.
    pub fn dispatch_file_parser<'a>(
        &self,
        rel_path: &str,
        owner: Option<&ResolvedProject>,
        registry: &'a ParserRegistry,
    ) -> Option<&'a Arc<dyn FileParser>> {
        let owner_pp = owner
            .and_then(|p| registry.get_project_parser(p.parser_id))
            .map(Arc::as_ref);
        registry.resolve_file_parser(rel_path, owner_pp)
    }
}

fn compute_l4_context_hash(project_id: &str, sorted_packages: &[String], sem_ver: &str) -> String {
    let mut buf = String::with_capacity(project_id.len() + sem_ver.len() + sorted_packages.len() * 16 + 8);
    buf.push_str(sem_ver);
    buf.push('|');
    buf.push_str(project_id);
    for pkg in sorted_packages {
        buf.push('|');
        buf.push_str(pkg);
    }
    sha256_hex(buf.as_bytes())
}
