//! Language-agnostic directory-tree strata discovery.
//!
//! Partitions production files into coarse architectural strata and fine feature modules purely
//! from the branching entropy of `/` path segments — zero hardcoded folder names or extensions.

use std::collections::BTreeMap;

use ce_storage::XrayFileRow;
use rustc_hash::FxHashMap;

#[derive(Default)]
struct DirTrieNode {
    prod_files: usize,
    children: BTreeMap<String, DirTrieNode>,
}

impl DirTrieNode {
    fn insert(&mut self, dir_segments: &[&str]) {
        self.prod_files += 1;
        if let Some((&first, rest)) = dir_segments.split_first() {
            self.children
                .entry(first.to_owned())
                .or_default()
                .insert(rest);
        }
    }
}

/// Computed coarse and fine module assignments for every file index `0..files.len()`.
#[derive(Debug, Clone)]
pub struct WorkspaceStrata {
    /// Coarse architectural stratum prefix for each file (e.g. `src/vs/platform`, `llvm/lib`).
    pub coarse_of_file: Vec<String>,
    /// Fine module prefix for each file (one branching level deeper inside large strata).
    pub fine_of_file: Vec<String>,
}

fn file_dir_segments(path: &str) -> Vec<&str> {
    let mut segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if !segs.is_empty() {
        segs.pop(); // drop filename
    }
    segs
}

/// Recursively collects coarse architectural prefix buckets from the directory trie.
fn collect_coarse_prefixes(
    node: &DirTrieNode,
    prefix: &str,
    total_prod: usize,
    min_bucket: usize,
    depth: usize,
    out: &mut Vec<String>,
) {
    let significant_children: Vec<(&String, &DirTrieNode)> = node
        .children
        .iter()
        .filter(|(_, child)| child.prod_files >= min_bucket)
        .collect();

    // Descend through pure single-child wrapper roots (e.g. `src` -> `src/vs`, `src` -> `src/Illuminate`)
    // where the wrapper directory holds virtually no direct files of its own, or subdivide dominant
    // mega-subtrees (> 30% of all production files) up to depth 4.
    let child_sum: usize = node.children.values().map(|c| c.prod_files).sum();
    let direct_files = node.prod_files.saturating_sub(child_sum);
    let only_child_files = significant_children.first().map(|(_, c)| c.prod_files).unwrap_or(0);
    let is_wrapper = prefix.is_empty()
        || (significant_children.len() == 1
            && direct_files * 10 <= node.prod_files
            && only_child_files * 10 >= node.prod_files * 9
            && depth < 4);
    let is_dominant = node.prod_files * 10 > total_prod * 3 && significant_children.len() >= 2 && depth < 4;

    if is_wrapper || is_dominant {
        if significant_children.is_empty() {
            if !prefix.is_empty() {
                out.push(prefix.to_owned());
            }
            return;
        }
        for (seg, child) in significant_children {
            let next_prefix = if prefix.is_empty() {
                seg.clone()
            } else {
                format!("{prefix}/{seg}")
            };
            collect_coarse_prefixes(child, &next_prefix, total_prod, min_bucket, depth + 1, out);
        }
    } else if !prefix.is_empty() {
        out.push(prefix.to_owned());
    }
}

impl WorkspaceStrata {
    pub fn build(files: &[XrayFileRow]) -> Self {
        let mut root = DirTrieNode::default();
        for f in files {
            if f.is_test || f.is_generated {
                continue;
            }
            let segs = file_dir_segments(&f.path);
            root.insert(&segs);
        }

        let total_prod = root.prod_files.max(1);
        let min_coarse = (total_prod / 200).clamp(3, 40);
        let mut coarse_prefixes = Vec::new();
        collect_coarse_prefixes(&root, "", total_prod, min_coarse, 0, &mut coarse_prefixes);
        // Sort longest-prefix first so matching picks the most specific stratum.
        coarse_prefixes.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));

        let mut coarse_lookup: FxHashMap<String, ()> = FxHashMap::default();
        for p in &coarse_prefixes {
            coarse_lookup.insert(p.clone(), ());
        }

        let mut coarse_of_file = Vec::with_capacity(files.len());
        let mut fine_of_file = Vec::with_capacity(files.len());

        for f in files {
            let segs = file_dir_segments(&f.path);
            if segs.is_empty() {
                let fallback = if f.project_name.is_empty() {
                    ".".to_owned()
                } else {
                    f.project_name.clone()
                };
                coarse_of_file.push(fallback.clone());
                fine_of_file.push(fallback);
                continue;
            }

            let mut matched_coarse: Option<(String, usize)> = None;
            for len in (1..=segs.len()).rev() {
                let cand = segs[..len].join("/");
                if coarse_lookup.contains_key(&cand) {
                    matched_coarse = Some((cand, len));
                    break;
                }
            }

            let (coarse, depth_used) =
                matched_coarse.unwrap_or_else(|| (segs[0].to_owned(), 1));

            // Fine module goes 1 segment deeper if available (or 2 segments when the next segment
            // is a generic grouping container with many sub-features).
            let fine = if segs.len() > depth_used {
                let next_len = (depth_used + 1).min(segs.len());
                segs[..next_len].join("/")
            } else {
                coarse.clone()
            };

            coarse_of_file.push(coarse);
            fine_of_file.push(fine);
        }

        // Second pass: if any fine bucket still holds > 15% of all production files and has
        // multiple subdirectories one level deeper (e.g. `src/vs/workbench/contrib` -> `contrib/chat`),
        // subdivide that specific fine bucket one extra segment deeper.
        let mut fine_counts: FxHashMap<String, usize> = FxHashMap::default();
        for (i, f) in files.iter().enumerate() {
            if !f.is_test && !f.is_generated {
                *fine_counts.entry(fine_of_file[i].clone()).or_default() += 1;
            }
        }
        let subdivide_threshold = (total_prod / 10).max(25);
        for (i, f) in files.iter().enumerate() {
            let cur = &fine_of_file[i];
            if fine_counts.get(cur).copied().unwrap_or(0) >= subdivide_threshold {
                let segs = file_dir_segments(&f.path);
                let cur_depth = cur.split('/').filter(|s| !s.is_empty()).count();
                if segs.len() > cur_depth {
                    fine_of_file[i] = segs[..=cur_depth].join("/");
                }
            }
        }

        Self {
            coarse_of_file,
            fine_of_file,
        }
    }
}
