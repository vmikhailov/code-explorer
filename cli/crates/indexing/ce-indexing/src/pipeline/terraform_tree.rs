//! Structural Layer 2 aggregation for plain Terraform / OpenTofu directory trees.
//!
//! Unlike Terragrunt (`root.hcl` / `find_in_parent_folders()`), plain Terraform workspaces
//! organize environments and internal modules across nested `*.tf` / `*.tofu` directories
//! without a dedicated workspace manifest file. Without subtree aggregation, a single
//! `terraform/` or `infra/` folder with 20 subdirectories explodes into 20 standalone
//! `:Project` / `:Service` nodes.
//!
//! This pass identifies cohesive plain-Terraform subtrees (respecting `.git` boundaries,
//! enclosing non-Terraform projects, Terragrunt trees, and externally referenced reusable
//! module catalogs) and marks them with the standard `hierarchy_role = "root"` /
//! `"aggregatable"` properties consumed by `project_resolver`.

use std::collections::BTreeMap;

use ce_ontology::NodeKind;
use rustc_hash::FxHashSet;

use crate::discovery::DiscoveryResult;
use crate::snapshot::{ManifestKind, ManifestSnapshot, ParsedManifestData};

struct PlainTfDir {
    dir_low: String,
    orig_dir: String,
    all_opentofu: bool,
}

type PlainTfBuckets = BTreeMap<(String, String), Vec<PlainTfDir>>;

struct PlainTfDirInfo {
    orig_dir: String,
    all_opentofu: bool,
    has_root_tf_config: bool,
}

/// Aggregates nested plain Terraform / OpenTofu subdirectories (`>= 2` dirs under a shared
/// pure-Terraform root) into a single root `:Project` while preserving all Layer 3–5 files,
/// cloud resources, module dependencies, and externally-referenced module catalogs.
pub(crate) fn aggregate_plain_terraform_trees(
    discovery: &DiscoveryResult,
    snapshots: &mut Vec<ManifestSnapshot>,
) {
    let git_roots_low: Vec<String> = discovery
        .git_repos
        .iter()
        .map(|(d, _)| d.trim_matches('/').to_ascii_lowercase())
        .collect();

    let (mut non_plain_tf_dirs, hier_terragrunt_roots) = classify_non_plain_dirs(snapshots);
    let mut plain_tf_dirs = collect_plain_tf_dirs(
        snapshots,
        &non_plain_tf_dirs,
        &hier_terragrunt_roots,
        &git_roots_low,
    );
    if plain_tf_dirs.len() < 2 {
        return;
    }

    pin_independent_example_root_modules(snapshots, &mut non_plain_tf_dirs, &mut plain_tf_dirs);
    if plain_tf_dirs.len() < 2 {
        return;
    }

    pin_externally_targeted_modules(snapshots, &mut non_plain_tf_dirs, &mut plain_tf_dirs);
    if plain_tf_dirs.len() < 2 {
        return;
    }

    let buckets = partition_plain_tf_buckets(&plain_tf_dirs, &non_plain_tf_dirs, &git_roots_low);
    apply_bucket_roots(buckets, &non_plain_tf_dirs, &git_roots_low, snapshots);
}

fn decl_hierarchy_role(decl: &ParsedManifestData) -> Option<&str> {
    decl.properties
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("hierarchy_role"))
        .map(|(_, v)| v.as_str())
}

fn is_plain_terraform_decl(decl: &ParsedManifestData) -> bool {
    decl.kind == ManifestKind::Project
        && !decl.is_aggregator
        && !decl.is_test
        && decl.ecosystem.eq_ignore_ascii_case("terraform")
        && (decl.project_type.eq_ignore_ascii_case("terraform")
            || decl.project_type.eq_ignore_ascii_case("opentofu"))
        && decl_hierarchy_role(decl).is_none()
}

fn classify_non_plain_dirs(
    snapshots: &[ManifestSnapshot],
) -> (FxHashSet<String>, FxHashSet<String>) {
    let mut non_plain: FxHashSet<String> = FxHashSet::default();
    let mut hier_roots: FxHashSet<String> = FxHashSet::default();
    for snap in snapshots {
        let dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        for decl in &snap.declarations {
            if decl.kind != ManifestKind::Project || decl.is_aggregator {
                continue;
            }
            if decl.ecosystem.eq_ignore_ascii_case("terraform") {
                if matches!(decl_hierarchy_role(decl), Some("root" | "aggregatable")) {
                    hier_roots.insert(dir_low.clone());
                    non_plain.insert(dir_low.clone());
                } else if decl.project_type.eq_ignore_ascii_case("terragrunt") {
                    non_plain.insert(dir_low.clone());
                }
            } else {
                non_plain.insert(dir_low.clone());
            }
        }
    }
    (non_plain, hier_roots)
}

fn decl_has_root_tf_config(decl: &ParsedManifestData) -> bool {
    decl.properties.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("has_root_tf_config") && v.eq_ignore_ascii_case("true")
    })
}

fn collect_plain_tf_dirs(
    snapshots: &[ManifestSnapshot],
    non_plain_tf_dirs: &FxHashSet<String>,
    hier_terragrunt_roots: &FxHashSet<String>,
    git_roots_low: &[String],
) -> BTreeMap<String, PlainTfDirInfo> {
    let mut plain: BTreeMap<String, PlainTfDirInfo> = BTreeMap::new();
    for snap in snapshots {
        let dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        if non_plain_tf_dirs.contains(&dir_low) {
            continue;
        }
        let min_root = enclosing_git_root(&dir_low, git_roots_low);
        if has_strict_ancestor_in(&dir_low, min_root, hier_terragrunt_roots) {
            continue;
        }
        for decl in &snap.declarations {
            if !is_plain_terraform_decl(decl) {
                continue;
            }
            let is_tofu = decl.project_type.eq_ignore_ascii_case("opentofu");
            let has_root_cfg = decl_has_root_tf_config(decl);
            plain
                .entry(dir_low.clone())
                .and_modify(|info| {
                    info.all_opentofu &= is_tofu;
                    info.has_root_tf_config |= has_root_cfg;
                })
                .or_insert_with(|| PlainTfDirInfo {
                    orig_dir: snap.rel_dir.trim_matches('/').to_owned(),
                    all_opentofu: is_tofu,
                    has_root_tf_config: has_root_cfg,
                });
        }
    }
    plain
}

/// Preserves independent root-module directories under docs/example subtrees that declare
/// their own root Terraform/provider/backend configuration (`has_root_tf_config`) and are not
/// referenced as reusable child modules by another Terraform directory.
fn pin_independent_example_root_modules(
    snapshots: &[ManifestSnapshot],
    non_plain_tf_dirs: &mut FxHashSet<String>,
    plain_tf_dirs: &mut BTreeMap<String, PlainTfDirInfo>,
) {
    let mut module_targets: FxHashSet<String> = FxHashSet::default();
    for snap in snapshots {
        for decl in &snap.declarations {
            for pref in &decl.project_refs {
                let raw = pref.target_path.trim().replace('\\', "/");
                if raw.is_empty() {
                    continue;
                }
                let resolved = if raw.starts_with('/') {
                    normalize_segments(raw.trim_start_matches('/')).to_ascii_lowercase()
                } else {
                    normalize_rel_join(&snap.rel_dir, &raw).to_ascii_lowercase()
                };
                if !resolved.is_empty() {
                    module_targets.insert(resolved);
                }
            }
        }
    }

    let independent: Vec<String> = plain_tf_dirs
        .iter()
        .filter(|(dir_low, info)| {
            info.has_root_tf_config
                && ce_semantics::lexicon::is_docs_or_example_dir(dir_low)
                && !module_targets.contains(dir_low.as_str())
        })
        .map(|(dir_low, _)| dir_low.clone())
        .collect();

    for key in independent {
        plain_tf_dirs.remove(&key);
        non_plain_tf_dirs.insert(key);
    }
}

fn pin_externally_targeted_modules(
    snapshots: &[ManifestSnapshot],
    non_plain_tf_dirs: &mut FxHashSet<String>,
    plain_tf_dirs: &mut BTreeMap<String, PlainTfDirInfo>,
) {
    let mut pinned: Vec<String> = Vec::new();
    for snap in snapshots {
        let dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        if !non_plain_tf_dirs.contains(&dir_low) {
            continue;
        }
        for decl in &snap.declarations {
            for pref in &decl.project_refs {
                let raw = pref.target_path.trim().replace('\\', "/");
                if raw.is_empty() {
                    continue;
                }
                let is_rooted = raw.starts_with('/');
                let resolved = if is_rooted {
                    normalize_segments(raw.trim_start_matches('/')).to_ascii_lowercase()
                } else {
                    normalize_rel_join(&snap.rel_dir, &raw).to_ascii_lowercase()
                };
                if plain_tf_dirs.contains_key(&resolved) {
                    pinned.push(resolved);
                } else if is_rooted && !resolved.is_empty() {
                    let suffix = format!("/{resolved}");
                    for key in plain_tf_dirs.keys() {
                        if key.ends_with(&suffix) {
                            pinned.push(key.clone());
                        }
                    }
                }
            }
        }
    }
    for key in pinned {
        plain_tf_dirs.remove(&key);
        non_plain_tf_dirs.insert(key);
    }
}

fn partition_plain_tf_buckets(
    plain_tf_dirs: &BTreeMap<String, PlainTfDirInfo>,
    non_plain_tf_dirs: &FxHashSet<String>,
    git_roots_low: &[String],
) -> PlainTfBuckets {
    let mut buckets: PlainTfBuckets = BTreeMap::new();
    for (dir_low, info) in plain_tf_dirs {
        let min_root = enclosing_git_root(dir_low, git_roots_low);
        let stop_dir = nearest_strict_ancestor_in(dir_low, min_root, non_plain_tf_dirs)
            .unwrap_or(min_root);
        let has_mixed_content = dir_contains_any(stop_dir, non_plain_tf_dirs)
            || has_nested_git_root(stop_dir, git_roots_low);
        let sub_seg = if has_mixed_content {
            first_segment_below(dir_low, stop_dir).to_owned()
        } else {
            String::new()
        };
        buckets
            .entry((stop_dir.to_owned(), sub_seg))
            .or_default()
            .push(PlainTfDir {
                dir_low: dir_low.clone(),
                orig_dir: info.orig_dir.clone(),
                all_opentofu: info.all_opentofu,
            });
    }
    buckets
}

fn apply_bucket_roots(
    buckets: PlainTfBuckets,
    non_plain_tf_dirs: &FxHashSet<String>,
    git_roots_low: &[String],
    snapshots: &mut Vec<ManifestSnapshot>,
) {
    let mut root_dirs: FxHashSet<String> = FxHashSet::default();
    let mut leaf_dirs: FxHashSet<String> = FxHashSet::default();
    let mut synthetic_roots: Vec<(String, String, &'static str)> = Vec::new();

    for members in buckets.into_values() {
        if members.len() < 2 {
            continue;
        }
        let lca_orig = longest_common_dir_prefix(members.iter().map(|m| m.orig_dir.as_str()));
        let lca_low = lca_orig.to_ascii_lowercase();
        if non_plain_tf_dirs.contains(&lca_low) || has_nested_git_root(&lca_low, git_roots_low) {
            continue;
        }
        let all_tofu = members.iter().all(|m| m.all_opentofu);
        let root_ptype = if all_tofu { "opentofu" } else { "terraform" };
        let has_existing_root_manifest = members.iter().any(|m| m.dir_low == lca_low);
        if has_existing_root_manifest {
            root_dirs.insert(lca_low.clone());
        } else {
            synthetic_roots.push((lca_low.clone(), lca_orig, root_ptype));
        }
        for m in members {
            if m.dir_low != lca_low {
                leaf_dirs.insert(m.dir_low);
            }
        }
    }

    if root_dirs.is_empty() && leaf_dirs.is_empty() && synthetic_roots.is_empty() {
        return;
    }

    for snap in snapshots.iter_mut() {
        let dir_low = snap.rel_dir.trim_matches('/').to_ascii_lowercase();
        let target_role = if root_dirs.contains(&dir_low) {
            Some("root")
        } else if leaf_dirs.contains(&dir_low) {
            Some("aggregatable")
        } else {
            None
        };
        if let Some(role) = target_role {
            for decl in &mut snap.declarations {
                if is_plain_terraform_decl(decl) {
                    set_hierarchy_role(decl, role);
                }
            }
        }
    }

    for (_, lca_orig, root_ptype) in synthetic_roots {
        let root_name = lca_orig
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(root_ptype)
            .to_owned();
        snapshots.push(ManifestSnapshot {
            parser_id: "infra.terraform".to_owned(),
            rel_path: String::new(),
            rel_dir: lca_orig,
            content_hash: String::new(),
            declarations: vec![ParsedManifestData {
                kind: ManifestKind::Project,
                name: root_name.clone(),
                package_name: Some(root_name),
                ecosystem: "terraform".to_owned(),
                project_type: root_ptype.to_owned(),
                role: NodeKind::Project,
                is_test: false,
                is_aggregator: false,
                extends: None,
                dependencies: Vec::new(),
                project_refs: Vec::new(),
                properties: vec![("hierarchy_role".to_owned(), "root".to_owned())],
                excluded_paths: Vec::new(),
            }],
        });
    }
}

fn set_hierarchy_role(decl: &mut ParsedManifestData, role: &str) {
    if let Some((_, val)) = decl
        .properties
        .iter_mut()
        .find(|(k, _)| k.eq_ignore_ascii_case("hierarchy_role"))
    {
        *val = role.to_owned();
    } else {
        decl.properties
            .push(("hierarchy_role".to_owned(), role.to_owned()));
    }
}

fn enclosing_git_root<'a>(dir_low: &str, git_roots_low: &'a [String]) -> &'a str {
    let mut best: &str = "";
    for r in git_roots_low {
        if r.is_empty() {
            continue;
        }
        if is_same_or_descendant(dir_low, r) && r.len() > best.len() {
            best = r.as_str();
        }
    }
    best
}

fn is_same_or_descendant(path: &str, ancestor: &str) -> bool {
    if ancestor.is_empty() {
        return true;
    }
    path == ancestor
        || (path.len() > ancestor.len()
            && path.starts_with(ancestor)
            && path.as_bytes().get(ancestor.len()) == Some(&b'/'))
}

fn is_strict_descendant(path: &str, ancestor: &str) -> bool {
    if ancestor.is_empty() {
        return !path.is_empty();
    }
    path.len() > ancestor.len()
        && path.starts_with(ancestor)
        && path.as_bytes().get(ancestor.len()) == Some(&b'/')
}

fn dir_contains_any(dir: &str, set: &FxHashSet<String>) -> bool {
    set.iter().any(|cand| is_same_or_descendant(cand, dir))
}

fn has_nested_git_root(dir: &str, git_roots_low: &[String]) -> bool {
    git_roots_low
        .iter()
        .any(|r| !r.is_empty() && is_strict_descendant(r, dir))
}

fn has_strict_ancestor_in(dir_low: &str, min_root: &str, set: &FxHashSet<String>) -> bool {
    nearest_strict_ancestor_in(dir_low, min_root, set).is_some()
}

fn nearest_strict_ancestor_in<'a>(
    dir_low: &'a str,
    min_root: &str,
    set: &FxHashSet<String>,
) -> Option<&'a str> {
    if dir_low.is_empty() || dir_low == min_root {
        return None;
    }
    let mut cur = dir_low;
    loop {
        match cur.rsplit_once('/') {
            Some((parent, _)) => {
                if !min_root.is_empty() && parent.len() < min_root.len() {
                    return None;
                }
                if set.contains(parent) {
                    return Some(parent);
                }
                if parent == min_root {
                    return None;
                }
                cur = parent;
            }
            None => {
                if min_root.is_empty() && set.contains("") {
                    return Some("");
                }
                return None;
            }
        }
    }
}

fn first_segment_below<'a>(dir_low: &'a str, stop_dir: &str) -> &'a str {
    let rest = if stop_dir.is_empty() {
        dir_low
    } else {
        dir_low
            .strip_prefix(stop_dir)
            .and_then(|s| s.strip_prefix('/'))
            .unwrap_or(dir_low)
    };
    rest.split('/').next().unwrap_or("")
}

fn longest_common_dir_prefix<'a>(mut iter: impl Iterator<Item = &'a str>) -> String {
    let Some(first) = iter.next() else {
        return String::new();
    };
    let mut prefix: Vec<&str> = if first.is_empty() {
        Vec::new()
    } else {
        first.split('/').collect()
    };
    for next in iter {
        let segs: Vec<&str> = if next.is_empty() {
            Vec::new()
        } else {
            next.split('/').collect()
        };
        let common = prefix
            .iter()
            .zip(segs.iter())
            .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
            .count();
        prefix.truncate(common);
        if prefix.is_empty() {
            break;
        }
    }
    prefix.join("/")
}

fn normalize_rel_join(base_dir: &str, target: &str) -> String {
    let base = base_dir.trim_matches('/');
    let combined = if base.is_empty() {
        target.to_owned()
    } else {
        format!("{base}/{target}")
    };
    normalize_segments(&combined)
}

fn normalize_segments(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            parts.pop();
        } else {
            parts.push(seg);
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tf_snap(rel_dir: &str, has_root_cfg: bool) -> ManifestSnapshot {
        let name = rel_dir.rsplit('/').next().unwrap_or(rel_dir).to_owned();
        let mut props = Vec::new();
        if has_root_cfg {
            props.push(("has_root_tf_config".to_owned(), "true".to_owned()));
        }
        ManifestSnapshot {
            parser_id: "infra.terraform".to_owned(),
            rel_path: format!("{rel_dir}/main.tf"),
            rel_dir: rel_dir.to_owned(),
            content_hash: String::new(),
            declarations: vec![ParsedManifestData {
                kind: ManifestKind::Project,
                name,
                package_name: None,
                ecosystem: "terraform".to_owned(),
                project_type: "terraform".to_owned(),
                role: NodeKind::Project,
                is_test: false,
                is_aggregator: false,
                extends: None,
                dependencies: Vec::new(),
                project_refs: Vec::new(),
                properties: props,
                excluded_paths: Vec::new(),
            }],
        }
    }

    #[test]
    fn preserves_independent_example_root_modules_while_aggregating_plain_env_trees() {
        let discovery = DiscoveryResult::default();
        let mut snapshots = vec![
            tf_snap("examples/complete", true),
            tf_snap("examples/without_authentication", true),
            tf_snap("terraform/envs/dev", true),
            tf_snap("terraform/envs/qa", true),
            tf_snap("terraform/modules/vpc", false),
        ];

        aggregate_plain_terraform_trees(&discovery, &mut snapshots);

        let role_for = |dir: &str| -> Option<String> {
            snapshots
                .iter()
                .find(|s| s.rel_dir == dir)
                .and_then(|s| decl_hierarchy_role(&s.declarations[0]).map(str::to_owned))
        };

        assert_eq!(role_for("examples/complete"), None);
        assert_eq!(role_for("examples/without_authentication"), None);
        assert_eq!(role_for("terraform/envs/dev").as_deref(), Some("aggregatable"));
        assert_eq!(role_for("terraform/envs/qa").as_deref(), Some("aggregatable"));
        assert_eq!(role_for("terraform").as_deref(), Some("root"));
    }
}
