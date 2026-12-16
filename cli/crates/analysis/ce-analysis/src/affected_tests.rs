//! Test impact analysis (`get_affected_tests`): reverse reachability from modified files/symbols to tests.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use ce_ontology::{CHANGED_SYMBOL_KINDS, NodeKind, RelationshipKind, TestRunnerKind};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::Result;
use crate::helpers::{
    detect_test_framework, extract_class_name_from_symbol, is_lifecycle_or_helper_name,
    normalize_slashes, path_matches_changed,
};
use crate::models::{
    AffectedTestEntry, AffectedTestGroup, AffectedTestsReport, ChangedHunk, ChangedSymbolEntry,
    CoveredClassEntry, StaticCoverageMethodEntry, StaticCoverageReport, UncoveredClassEntry,
};
use crate::service::{AnalysisService, val_bool, val_i64, val_str};

const REVERSE_TEST_RELS: &[RelationshipKind] = &[
    RelationshipKind::Calls,
    RelationshipKind::UsesType,
    RelationshipKind::Implements,
    RelationshipKind::InheritsFrom,
    RelationshipKind::HasMethod,
];

impl<'a> AnalysisService<'a> {
    /// `get_affected_tests`: discover test methods and test classes transitively
    /// covering modified `file_paths` and/or `symbol_names`.
    pub fn affected_tests(
        &self,
        file_paths: &[&str],
        symbol_names: &[&str],
        max_depth: usize,
    ) -> Result<AffectedTestsReport> {
        let depth_cap = max_depth.clamp(1, 15);
        let clean_files: Vec<&str> = file_paths
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        let clean_symbols: Vec<&str> = symbol_names
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();

        if clean_files.is_empty() && clean_symbols.is_empty() {
            return Ok(AffectedTestsReport::default());
        }

        let fn_kind = NodeKind::Function.id();

        // 1. Load candidate changed symbols from v7 nodes
        let sym_res = self
            .store
            .query_symbols_for_affected_tests(CHANGED_SYMBOL_KINDS)?;

        let mut changed_symbols: Vec<ChangedSymbolEntry> = Vec::new();
        let mut prod_changed_nids: Vec<i64> = Vec::new();
        let mut prod_seed_info: FxHashMap<i64, (String, Vec<String>)> = FxHashMap::default();
        let mut impacted_prod_files: FxHashMap<String, (usize, String, Vec<String>)> =
            FxHashMap::default();
        let mut affected_map: FxHashMap<String, AffectedTestEntry> = FxHashMap::default();
        let mut seen_changed: FxHashSet<i64> = FxHashSet::default();

        for row in &sym_res.rows {
            let nid = val_i64(&row[0]);
            let id = val_str(&row[1]);
            let kind_id = val_i64(&row[2]) as i32;
            let kind_label = val_str(&row[3]);
            let name = val_str(&row[4]);
            let symbol = val_str(&row[5]);
            let file_path = val_str(&row[6]);
            let start_line = val_i64(&row[7]);
            let is_test_flag = val_bool(&row[8]);
            let framework = val_str(&row[9]);

            let sym_match = !clean_symbols.is_empty()
                && clean_symbols.iter().any(|&s| {
                    name.eq_ignore_ascii_case(s)
                        || (!symbol.is_empty() && symbol.eq_ignore_ascii_case(s))
                });
            let file_match = !sym_match
                && !clean_files.is_empty()
                && clean_files
                    .iter()
                    .any(|&cf| path_matches_changed(file_path, cf));

            if !sym_match && !file_match {
                continue;
            }
            if !seen_changed.insert(nid) {
                continue;
            }

            let norm_path = normalize_slashes(file_path).into_owned();
            changed_symbols.push(ChangedSymbolEntry {
                id: id.to_string(),
                name: name.to_string(),
                kind: kind_label.to_string(),
                file_path: norm_path.clone(),
                start_line,
            });

            let is_direct_test = kind_id == fn_kind
                && !is_lifecycle_or_helper_name(name)
                && is_test_flag;

            if is_direct_test {
                let eff_symbol = if symbol.is_empty() { name } else { symbol };
                let eff_fw = if framework.is_empty() {
                    detect_test_framework(&norm_path)
                } else {
                    framework
                };
                affected_map.insert(
                    eff_symbol.to_string(),
                    AffectedTestEntry {
                        test_name: name.to_string(),
                        test_symbol: eff_symbol.to_string(),
                        class_name: extract_class_name_from_symbol(eff_symbol),
                        file_path: norm_path,
                        start_line,
                        framework: eff_fw.to_string(),
                        depth: 0,
                        reason: "Directly modified test code".to_string(),
                        call_path: vec![name.to_string()],
                        affected_target: name.to_string(),
                    },
                );
            } else {
                prod_changed_nids.push(nid);
                prod_seed_info.insert(nid, (name.to_string(), vec![name.to_string()]));
                if !norm_path.is_empty() {
                    impacted_prod_files
                        .entry(norm_path)
                        .or_insert_with(|| (0, name.to_string(), vec![name.to_string()]));
                }
            }
        }

        // 2. Bounded reverse BFS from production changed symbols to test functions
        if !prod_changed_nids.is_empty() {
            let mut visited: FxHashSet<i64> = prod_changed_nids.iter().copied().collect();
            let mut frontier: Vec<i64> = prod_changed_nids;
            for depth in 1..=depth_cap {
                if frontier.is_empty() {
                    break;
                }
                let res = self
                    .store
                    .query_reverse_callers_for_affected_tests(&frontier, REVERSE_TEST_RELS)?;
                let mut next_frontier: Vec<i64> = Vec::new();

                for row in &res.rows {
                    let caller_nid = val_i64(&row[0]);
                    let to_nid = val_i64(&row[1]);
                    let caller_kind = val_i64(&row[2]) as i32;
                    let edge_kind = val_str(&row[3]);
                    let caller_name = val_str(&row[4]);
                    let caller_symbol = val_str(&row[5]);
                    let caller_path = val_str(&row[6]);
                    let start_line = val_i64(&row[7]);
                    let is_test_flag = val_bool(&row[8]);
                    let framework = val_str(&row[9]);

                    let (target_name, base_path) = prod_seed_info
                        .get(&to_nid)
                        .cloned()
                        .unwrap_or_else(|| (String::new(), Vec::new()));

                    let mut new_path = Vec::with_capacity(base_path.len() + 1);
                    new_path.push(caller_name.to_string());
                    new_path.extend(base_path);

                    let norm_path = normalize_slashes(caller_path).into_owned();
                    let is_test = caller_kind == fn_kind
                        && !is_lifecycle_or_helper_name(caller_name)
                        && is_test_flag;

                    if is_test {
                        let eff_symbol = if caller_symbol.is_empty() {
                            caller_name
                        } else {
                            caller_symbol
                        };
                        let eff_fw = if framework.is_empty() {
                            detect_test_framework(&norm_path)
                        } else {
                            framework
                        };
                        let reason = if depth == 1 {
                            format!("Direct {edge_kind} to {target_name}")
                        } else {
                            format!("Transitive {edge_kind} (depth {depth}) to {target_name}")
                        };
                        let entry = AffectedTestEntry {
                            test_name: caller_name.to_string(),
                            test_symbol: eff_symbol.to_string(),
                            class_name: extract_class_name_from_symbol(eff_symbol),
                            file_path: norm_path.clone(),
                            start_line,
                            framework: eff_fw.to_string(),
                            depth,
                            reason,
                            call_path: new_path.clone(),
                            affected_target: target_name.clone(),
                        };

                        let replace = match affected_map.get(eff_symbol) {
                            Some(existing) => depth < existing.depth,
                            None => true,
                        };
                        if replace {
                            affected_map.insert(eff_symbol.to_string(), entry);
                        }
                    }

                    if visited.insert(caller_nid) {
                        if !is_test && !norm_path.is_empty() {
                            impacted_prod_files
                                .entry(norm_path)
                                .or_insert_with(|| (depth, target_name.clone(), new_path.clone()));
                        }
                        prod_seed_info.insert(caller_nid, (target_name, new_path));
                        next_frontier.push(caller_nid);
                    }
                }

                frontier = next_frontier;
            }
        }

        // 3. File-level reverse BFS over `File -[:DEPENDS_ON]-> File` to catch dynamic/closure
        //    test suites (Jest, Vitest, Mocha, Pytest) that import impacted production files.
        let mut test_file_paths: FxHashSet<String> = FxHashSet::default();
        if !clean_files.is_empty()
            && let Ok(tf_res) = self.store.execute_cypher(
                "MATCH (f:File) WHERE coalesce(f.is_test, false) = true \
                 RETURN coalesce(f.file_path, f.path, '')",
                &BTreeMap::new(),
            )
        {
            for row in &tf_res.rows {
                let fp = normalize_slashes(val_str(&row[0])).to_ascii_lowercase();
                if !fp.is_empty() {
                    test_file_paths.insert(fp);
                }
            }
        }
        for cf in &clean_files {
            let norm = normalize_slashes(cf).into_owned();
            let norm_low = norm.to_ascii_lowercase();
            let is_known_test = test_file_paths
                .iter()
                .any(|tf| path_matches_changed(tf, &norm_low));
            if !is_known_test {
                impacted_prod_files
                    .entry(norm.clone())
                    .or_insert_with(|| (0, norm.clone(), vec![norm]));
            }
        }
        if !impacted_prod_files.is_empty() {
            let seed_paths: Vec<String> = impacted_prod_files.keys().cloned().collect();
            let file_rows = self.store.query_file_nids_by_paths(&seed_paths)?;
            let mut file_seed_info: FxHashMap<i64, (usize, String, Vec<String>)> =
                FxHashMap::default();
            let mut f_visited: FxHashSet<i64> = FxHashSet::default();
            let mut f_frontier: Vec<i64> = Vec::new();
            for row in &file_rows.rows {
                let fnid = val_i64(&row[0]);
                let fpath = normalize_slashes(val_str(&row[1])).into_owned();
                if let Some(info) = impacted_prod_files.get(&fpath)
                    && f_visited.insert(fnid)
                {
                    file_seed_info.insert(fnid, info.clone());
                    f_frontier.push(fnid);
                }
            }

            let mut covered_test_files: FxHashSet<String> = affected_map
                .values()
                .map(|t| t.file_path.clone())
                .collect();

            for hop in 1..=depth_cap.min(5) {
                if f_frontier.is_empty() {
                    break;
                }
                let dep_rows = self.store.query_reverse_file_dependents(&f_frontier)?;
                let mut next_f: Vec<i64> = Vec::new();
                for row in &dep_rows.rows {
                    let dep_nid = val_i64(&row[0]);
                    let to_nid = val_i64(&row[1]);
                    let dep_name = val_str(&row[2]);
                    let dep_path = normalize_slashes(val_str(&row[3])).into_owned();
                    let is_test_flag = val_bool(&row[4]);

                    let (base_depth, target_name, base_path) = file_seed_info
                        .get(&to_nid)
                        .cloned()
                        .unwrap_or_else(|| (0, String::new(), Vec::new()));
                    let eff_depth = base_depth + hop;

                    let is_test_file = is_test_flag;
                    if is_test_file {
                        if covered_test_files.insert(dep_path.clone()) {
                            let fw = detect_test_framework(&dep_path);
                            let mut call_path = Vec::with_capacity(base_path.len() + 1);
                            call_path.push(dep_name.to_string());
                            call_path.extend(base_path);
                            let reason = format!(
                                "Imports impacted module (depth {eff_depth}) reaching {target_name}"
                            );
                            affected_map.insert(
                                format!("file:{dep_path}"),
                                AffectedTestEntry {
                                    test_name: dep_name.to_string(),
                                    test_symbol: dep_path.clone(),
                                    class_name: None,
                                    file_path: dep_path,
                                    start_line: 1,
                                    framework: fw.to_string(),
                                    depth: eff_depth,
                                    reason,
                                    call_path,
                                    affected_target: target_name,
                                },
                            );
                        }
                    } else if f_visited.insert(dep_nid) {
                        let mut next_path = Vec::with_capacity(base_path.len() + 1);
                        next_path.push(dep_name.to_string());
                        next_path.extend(base_path);
                        file_seed_info.insert(dep_nid, (base_depth, target_name, next_path));
                        next_f.push(dep_nid);
                    }
                }
                f_frontier = next_f;
            }
        }

        let mut affected_tests: Vec<AffectedTestEntry> = affected_map.into_values().collect();
        affected_tests.sort_by(|a, b| {
            a.depth
                .cmp(&b.depth)
                .then_with(|| a.file_path.cmp(&b.file_path))
                .then_with(|| a.test_name.cmp(&b.test_name))
        });

        let groups = self.build_affected_test_groups(&mut affected_tests);

        let mut test_classes: BTreeSet<String> = BTreeSet::new();
        for t in &affected_tests {
            if let Some(cls) = &t.class_name {
                test_classes.insert(cls.clone());
            }
        }

        changed_symbols.sort_by(|a, b| {
            a.file_path
                .cmp(&b.file_path)
                .then_with(|| a.start_line.cmp(&b.start_line))
                .then_with(|| a.name.cmp(&b.name))
        });

        let runner_commands = build_runner_commands_from_groups(&affected_tests, &groups);

        Ok(AffectedTestsReport {
            changed_symbols_count: changed_symbols.len(),
            affected_tests_count: affected_tests.len(),
            changed_symbols,
            affected_tests,
            affected_test_classes: test_classes.into_iter().collect(),
            groups,
            runner_commands,
        })
    }

    fn build_affected_test_groups(
        &self,
        affected_tests: &mut [AffectedTestEntry],
    ) -> Vec<AffectedTestGroup> {
        if affected_tests.is_empty() {
            return Vec::new();
        }

        let mut class_total_counts: FxHashMap<(String, String), usize> = FxHashMap::default();
        let mut class_total_by_name: FxHashMap<String, usize> = FxHashMap::default();
        let mut file_total_counts: FxHashMap<String, usize> = FxHashMap::default();
        let mut method_to_class: FxHashMap<(String, String), String> = FxHashMap::default();

        let mut file_to_test_class: FxHashMap<String, String> = FxHashMap::default();
        if let Ok(tres) = self.store.execute_cypher(
            "MATCH (t:Type) WHERE coalesce(t.is_test, false) = true \
             RETURN coalesce(t.file_path, t.path, ''), coalesce(t.name, '')",
            &BTreeMap::new(),
        ) {
            for row in &tres.rows {
                let fp = normalize_slashes(val_str(&row[0]))
                    .trim_start_matches('/')
                    .to_owned();
                let tname = val_str(&row[1]).trim();
                if !fp.is_empty() && !tname.is_empty() {
                    file_to_test_class
                        .entry(fp)
                        .or_insert_with(|| tname.to_owned());
                }
            }
        }

        let cypher = "MATCH (f:Function) \
             WHERE coalesce(f.is_test, false) = true \
                OR toLower(coalesce(f.is_test, '')) = 'true' \
             OPTIONAL MATCH (t:Type)-[:HAS_METHOD]->(f) \
             RETURN coalesce(f.name, ''), coalesce(f.symbol, ''), \
                    coalesce(f.file_path, f.path, ''), coalesce(t.name, '')";
        if let Ok(res) = self.store.execute_cypher(cypher, &BTreeMap::new()) {
            for row in &res.rows {
                let name = val_str(&row[0]);
                if is_lifecycle_or_helper_name(name) {
                    continue;
                }
                let symbol = val_str(&row[1]);
                let norm_file = normalize_slashes(val_str(&row[2]))
                    .trim_start_matches('/')
                    .to_owned();
                let mut cls = val_str(&row[3]).to_owned();
                if cls.is_empty() {
                    cls = extract_class_name_from_symbol(symbol)
                        .or_else(|| file_to_test_class.get(&norm_file).cloned())
                        .or_else(|| class_stem_for_oop_file(&norm_file))
                        .unwrap_or_default();
                }
                if !cls.is_empty() {
                    *class_total_counts
                        .entry((norm_file.clone(), cls.clone()))
                        .or_insert(0) += 1;
                    *class_total_by_name
                        .entry(cls.to_ascii_lowercase())
                        .or_insert(0) += 1;
                    method_to_class.insert((norm_file.clone(), name.to_owned()), cls);
                }
                *file_total_counts.entry(norm_file).or_insert(0) += 1;
            }
        }

        for entry in affected_tests.iter_mut() {
            let norm_file = normalize_slashes(&entry.file_path)
                .trim_start_matches('/')
                .to_owned();
            if entry
                .class_name
                .as_deref()
                .is_none_or(|c| c.trim().is_empty())
            {
                let resolved = method_to_class
                    .get(&(norm_file.clone(), entry.test_name.clone()))
                    .cloned()
                    .or_else(|| extract_class_name_from_symbol(&entry.test_symbol))
                    .or_else(|| file_to_test_class.get(&norm_file).cloned())
                    .or_else(|| class_stem_for_oop_file(&norm_file));
                entry.class_name = resolved;
            }
        }

        let mut grouped: BTreeMap<(String, String), Vec<AffectedTestEntry>> = BTreeMap::new();
        for entry in affected_tests.iter() {
            let norm_file = normalize_slashes(&entry.file_path)
                .trim_start_matches('/')
                .to_owned();
            let cls_key = entry.class_name.clone().unwrap_or_default();
            grouped
                .entry((norm_file, cls_key))
                .or_default()
                .push(entry.clone());
        }

        let mut groups = Vec::with_capacity(grouped.len());
        for ((norm_file, cls_key), methods) in grouped {
            let affected_count = methods.len();
            let first = &methods[0];
            let class_name = if cls_key.is_empty() {
                None
            } else {
                Some(cls_key.clone())
            };
            let mut total_count = if let Some(ref c) = class_name {
                class_total_counts
                    .get(&(norm_file.clone(), c.clone()))
                    .copied()
                    .or_else(|| class_total_by_name.get(&c.to_ascii_lowercase()).copied())
                    .unwrap_or(affected_count)
            } else {
                file_total_counts
                    .get(&norm_file)
                    .copied()
                    .unwrap_or(affected_count)
            };
            if total_count < affected_count {
                total_count = affected_count;
            }
            let all_tests_affected = total_count > 0 && affected_count >= total_count;
            let group_name = class_name.clone().unwrap_or_else(|| {
                first
                    .file_path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&first.file_path)
                    .to_owned()
            });
            groups.push(AffectedTestGroup {
                group_name,
                class_name,
                file_path: first.file_path.clone(),
                test_framework: first.framework.clone(),
                affected_test_count: affected_count,
                total_test_count: total_count,
                all_tests_affected,
                methods,
            });
        }
        groups
    }

    /// Computes static call-graph test coverage (`covered` vs `uncovered` production `Function`s)
    /// by running bounded forward reachability from all test functions across `Calls` / `UsesType`.
    pub fn static_test_coverage(
        &self,
        project_filter: Option<&str>,
        path_prefix: Option<&str>,
        coverage_status: Option<&str>,
        limit: usize,
    ) -> Result<StaticCoverageReport> {
        let status = coverage_status
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("all")
            .to_ascii_lowercase();
        let fn_kind = NodeKind::Function.id();
        let sym_res = self
            .store
            .query_symbols_for_affected_tests(&[NodeKind::Function])?;

        struct ProdMethod {
            nid: i64,
            name: String,
            symbol: String,
            file_path: String,
            start_line: i64,
        }

        let fn_proj_map = self.load_function_project_map();

        let mut test_nids: Vec<i64> = Vec::new();
        let mut prod_methods: Vec<ProdMethod> = Vec::new();
        let pref_norm = path_prefix
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|p| normalize_slashes(p).into_owned());
        let proj_lower = project_filter
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);

        for row in &sym_res.rows {
            let nid = val_i64(&row[0]);
            let kind_id = val_i64(&row[2]) as i32;
            if kind_id != fn_kind {
                continue;
            }
            let name = val_str(&row[4]);
            let symbol = val_str(&row[5]);
            let norm_path = normalize_slashes(val_str(&row[6])).into_owned();
            let start_line = val_i64(&row[7]);
            let is_test_flag = val_bool(&row[8]);
            let fn_proj = fn_proj_map.get(&nid).map(String::as_str).unwrap_or("");

            if is_test_flag {
                if !is_lifecycle_or_helper_name(name) {
                    test_nids.push(nid);
                }
                continue;
            }

            if let Some(ref pp) = pref_norm
                && !norm_path.starts_with(pp.as_str())
            {
                continue;
            }
            if let Some(ref pf) = proj_lower
                && !fn_proj.eq_ignore_ascii_case(pf)
                && !norm_path.to_ascii_lowercase().contains(pf.as_str())
                && !symbol.to_ascii_lowercase().contains(pf.as_str())
            {
                continue;
            }

            prod_methods.push(ProdMethod {
                nid,
                name: name.to_owned(),
                symbol: if symbol.is_empty() {
                    name.to_owned()
                } else {
                    symbol.to_owned()
                },
                file_path: norm_path,
                start_line,
            });
        }

        // Reverse-check which production methods can reach a test within 6 hops.
        let mut covering_count_by_prod: FxHashMap<i64, usize> = FxHashMap::default();
        let mut covering_tests_by_prod: FxHashMap<i64, FxHashSet<i64>> = FxHashMap::default();
        let test_set: FxHashSet<i64> = test_nids.into_iter().collect();

        if !test_set.is_empty() && !prod_methods.is_empty() {
            let mut frontier: Vec<i64> = prod_methods.iter().map(|m| m.nid).collect();
            let mut origins_by_nid: FxHashMap<i64, FxHashSet<i64>> = FxHashMap::default();
            for &nid in &frontier {
                origins_by_nid.entry(nid).or_default().insert(nid);
            }
            let mut visited: FxHashSet<i64> = frontier.iter().copied().collect();

            for _ in 1..=6 {
                if frontier.is_empty() {
                    break;
                }
                let res = self
                    .store
                    .query_reverse_callers_for_affected_tests(&frontier, REVERSE_TEST_RELS)?;
                let mut next_frontier: Vec<i64> = Vec::new();
                for row in &res.rows {
                    let caller_nid = val_i64(&row[0]);
                    let to_nid = val_i64(&row[1]);
                    let Some(origins) = origins_by_nid.get(&to_nid).cloned() else {
                        continue;
                    };
                    if test_set.contains(&caller_nid) {
                        for orig in &origins {
                            *covering_count_by_prod.entry(*orig).or_insert(0) += 1;
                            covering_tests_by_prod
                                .entry(*orig)
                                .or_default()
                                .insert(caller_nid);
                        }
                    } else {
                        let entry = origins_by_nid.entry(caller_nid).or_default();
                        let before = entry.len();
                        entry.extend(origins);
                        if visited.insert(caller_nid) || entry.len() > before {
                            next_frontier.push(caller_nid);
                        }
                    }
                }
                next_frontier.sort_unstable();
                next_frontier.dedup();
                frontier = next_frontier;
            }
        }

        let (mut covered_classes, mut uncovered_classes) = self.compute_class_coverage(
            pref_norm.as_deref(),
            proj_lower.as_deref(),
            &covering_count_by_prod,
            &covering_tests_by_prod,
        );
        let total_classes = covered_classes.len() + uncovered_classes.len();
        let covered_classes_count = covered_classes.len();
        let uncovered_classes_count = uncovered_classes.len();
        let class_coverage_percentage = if total_classes == 0 {
            0.0
        } else {
            ((covered_classes_count as f64) * 1000.0 / (total_classes as f64)).round() / 10.0
        };

        let total_methods = prod_methods.len();
        let covered_methods_count = prod_methods
            .iter()
            .filter(|m| covering_count_by_prod.get(&m.nid).copied().unwrap_or(0) > 0)
            .count();
        let uncovered_methods_count = total_methods.saturating_sub(covered_methods_count);
        let pct = if total_methods == 0 {
            100.0
        } else {
            ((covered_methods_count as f64) * 1000.0 / (total_methods as f64)).round() / 10.0
        };

        let mut methods: Vec<StaticCoverageMethodEntry> = prod_methods
            .into_iter()
            .filter_map(|m| {
                let cnt = covering_count_by_prod.get(&m.nid).copied().unwrap_or(0);
                let cov = cnt > 0;
                let keep = match status.as_str() {
                    "covered" => cov,
                    "uncovered" => !cov,
                    _ => true,
                };
                keep.then_some(StaticCoverageMethodEntry {
                    name: m.name,
                    symbol: m.symbol,
                    file_path: m.file_path,
                    start_line: m.start_line,
                    covered: cov,
                    covering_tests_count: cnt,
                })
            })
            .collect();
        methods.sort_by(|a, b| {
            a.covered
                .cmp(&b.covered)
                .then_with(|| a.file_path.cmp(&b.file_path))
                .then_with(|| a.start_line.cmp(&b.start_line))
        });
        let eff_limit = limit.clamp(1, 1000);
        methods.truncate(eff_limit);
        if status == "covered" {
            uncovered_classes.clear();
        } else if status == "uncovered" {
            covered_classes.clear();
        }
        covered_classes.truncate(eff_limit);
        uncovered_classes.truncate(eff_limit);

        Ok(StaticCoverageReport {
            mode: "coverage".to_owned(),
            coverage_status: status,
            total_classes,
            covered_classes_count,
            uncovered_classes_count,
            class_coverage_percentage,
            total_methods,
            covered_methods_count,
            uncovered_methods_count,
            method_coverage_percentage: pct,
            covered_classes,
            uncovered_classes,
            methods,
        })
    }

    fn load_function_project_map(&self) -> FxHashMap<i64, String> {
        let mut out = FxHashMap::default();
        let q = "MATCH (f:Function) RETURN f.nid, coalesce(f.project_name, f.project, '')";
        if let Ok(res) = self.store.execute_cypher(q, &BTreeMap::new()) {
            for row in &res.rows {
                let nid = val_i64(&row[0]);
                let proj = val_str(&row[1]);
                if !proj.is_empty() {
                    out.insert(nid, proj.to_owned());
                }
            }
        }
        out
    }

    fn compute_class_coverage(
        &self,
        pref_norm: Option<&str>,
        proj_lower: Option<&str>,
        covering_count_by_prod: &FxHashMap<i64, usize>,
        covering_tests_by_prod: &FxHashMap<i64, FxHashSet<i64>>,
    ) -> (Vec<CoveredClassEntry>, Vec<UncoveredClassEntry>) {
        let mut type_methods: FxHashMap<i64, Vec<i64>> = FxHashMap::default();
        let hm_q = "MATCH (t:Type)-[:HAS_METHOD]->(f:Function) RETURN t.nid, f.nid";
        if let Ok(res) = self.store.execute_cypher(hm_q, &BTreeMap::new()) {
            for row in &res.rows {
                let tnid = val_i64(&row[0]);
                let fnid = val_i64(&row[1]);
                type_methods.entry(tnid).or_default().push(fnid);
            }
        }

        let mut covered = Vec::new();
        let mut uncovered = Vec::new();
        let t_q = "MATCH (t:Type) RETURN t.nid, coalesce(t.name, ''), coalesce(t.kind, 'Class'), \
                   coalesce(t.file_path, t.path, ''), coalesce(t.project_name, t.project, ''), \
                   coalesce(t.is_test, false)";
        let Ok(t_res) = self.store.execute_cypher(t_q, &BTreeMap::new()) else {
            return (covered, uncovered);
        };

        for row in &t_res.rows {
            let tnid = val_i64(&row[0]);
            let name = val_str(&row[1]);
            let sub_kind = val_str(&row[2]);
            let norm_path = normalize_slashes(val_str(&row[3])).into_owned();
            let project = val_str(&row[4]);
            let is_test_flag = val_bool(&row[5]);

            if name.is_empty()
                || sub_kind.eq_ignore_ascii_case("interface")
                || is_test_flag
            {
                continue;
            }
            if let Some(pp) = pref_norm
                && !norm_path.starts_with(pp)
            {
                continue;
            }
            if let Some(pf) = proj_lower
                && !project.eq_ignore_ascii_case(pf)
                && !norm_path.to_ascii_lowercase().contains(pf)
            {
                continue;
            }

            let methods = type_methods.get(&tnid).map(Vec::as_slice).unwrap_or(&[]);
            let total_methods_count = methods.len();
            let mut covered_methods_count = 0usize;
            let mut covering_tests = FxHashSet::default();
            for &fnid in methods {
                if covering_count_by_prod.get(&fnid).copied().unwrap_or(0) > 0 {
                    covered_methods_count += 1;
                    if let Some(tests) = covering_tests_by_prod.get(&fnid) {
                        covering_tests.extend(tests.iter().copied());
                    }
                }
            }
            let type_direct_cov = covering_count_by_prod.get(&tnid).copied().unwrap_or(0) > 0;
            if type_direct_cov
                && let Some(tests) = covering_tests_by_prod.get(&tnid)
            {
                covering_tests.extend(tests.iter().copied());
            }
            let is_covered = covered_methods_count > 0 || type_direct_cov;
            if is_covered {
                let pct = if total_methods_count > 0 {
                    ((covered_methods_count as f64) * 1000.0 / (total_methods_count as f64))
                        .round()
                        / 10.0
                } else {
                    100.0
                };
                covered.push(CoveredClassEntry {
                    name: name.to_owned(),
                    file_path: norm_path,
                    project: project.to_owned(),
                    covered_methods_count,
                    total_methods_count,
                    method_coverage_percentage: pct,
                    total_covering_tests: covering_tests.len(),
                });
            } else {
                uncovered.push(UncoveredClassEntry {
                    name: name.to_owned(),
                    file_path: norm_path,
                    project: project.to_owned(),
                    method_count: total_methods_count,
                });
            }
        }
        covered.sort_by(|a, b| a.name.cmp(&b.name));
        uncovered.sort_by(|a, b| a.name.cmp(&b.name));
        (covered, uncovered)
    }
}

/// Parses unified git diff output into modified file hunk line ranges (`ChangedHunk`).
pub fn parse_diff_hunks(diff_content: &str) -> Vec<ChangedHunk> {
    let mut out = Vec::new();
    let mut current_file: Option<String> = None;
    for raw_line in diff_content.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.starts_with("diff --git ") {
            current_file = None;
            continue;
        }
        if let Some(rest) = line.strip_prefix("+++ ") {
            let trimmed = rest.trim();
            if trimmed == "/dev/null" || trimmed.is_empty() {
                current_file = None;
            } else {
                let path = trimmed.strip_prefix("b/").unwrap_or(trimmed).trim();
                current_file = (!path.is_empty()).then(|| normalize_slashes(path).into_owned());
            }
            continue;
        }
        if let Some(ref file) = current_file
            && let Some(after_at) = line.strip_prefix("@@ ")
            && let Some((range_part, _)) = after_at.split_once(" @@")
        {
            for tok in range_part.split_whitespace() {
                if let Some(plus_spec) = tok.strip_prefix('+') {
                    let (start_s, count_s) = plus_spec
                        .split_once(',')
                        .map_or((plus_spec, None), |(a, b)| (a, Some(b)));
                    if let Ok(start) = start_s.parse::<i64>() {
                        let count = count_s
                            .and_then(|c| c.parse::<i64>().ok())
                            .unwrap_or(1);
                        let end = if count > 0 { start + count - 1 } else { start };
                        out.push(ChangedHunk {
                            file: file.clone(),
                            start_line: start,
                            end_line: end,
                        });
                    }
                }
            }
        }
    }
    out
}

/// Renders a human-readable Markdown summary for an [`AffectedTestsReport`].
pub fn format_impact_markdown(report: &AffectedTestsReport) -> String {
    let mut sb = String::from("# Test Impact Analysis (TIA)\n\n");
    let _ = writeln!(sb, "Impacted Tests: {}", report.affected_tests_count);
    for g in &report.groups {
        let label = g.class_name.as_deref().unwrap_or(&g.group_name);
        if g.all_tests_affected {
            let _ = writeln!(
                sb,
                "- `{label}` (`{}`): All tests affected ({}/{})",
                g.file_path, g.affected_test_count, g.total_test_count
            );
        } else {
            let _ = writeln!(
                sb,
                "- `{label}` (`{}`): {}/{} tests affected",
                g.file_path, g.affected_test_count, g.total_test_count
            );
        }
    }
    for t in &report.affected_tests {
        let _ = writeln!(sb, "- `{}` ({}, depth {})", t.test_name, t.file_path, t.depth);
    }
    for (fw, cmd) in &report.runner_commands {
        let _ = writeln!(sb, "\n**{fw}**:\n```bash\n{cmd}\n```");
    }
    sb
}

/// Renders a human-readable Markdown summary for a [`StaticCoverageReport`].
pub fn format_coverage_markdown(report: &StaticCoverageReport) -> String {
    let mut sb = String::from("# Test Coverage Report\n\n");
    let _ = writeln!(
        sb,
        "Classes: {}/{} ({:.1}%) | Methods: {}/{} ({:.1}%)",
        report.covered_classes_count,
        report.total_classes,
        report.class_coverage_percentage,
        report.covered_methods_count,
        report.total_methods,
        report.method_coverage_percentage
    );
    sb
}

fn class_stem_for_oop_file(file_path: &str) -> Option<String> {
    let ext = file_path.rsplit('.').next().unwrap_or("");
    let runner = crate::helpers::resolve_test_runner(ext);
    if !matches!(runner, TestRunnerKind::Dotnet | TestRunnerKind::Junit) {
        return None;
    }
    let norm = normalize_slashes(file_path);
    let fname = norm.rsplit('/').next().unwrap_or(norm.as_ref());
    let stem = fname.split('.').next().unwrap_or(fname);
    (!stem.is_empty()).then(|| stem.to_owned())
}

type RunnerTargets = (Vec<String>, Vec<String>, Vec<String>);

fn push_unique_ordered(vec: &mut Vec<String>, val: &str) {
    if !val.is_empty() && !vec.iter().any(|existing| existing == val) {
        vec.push(val.to_owned());
    }
}

/// Builds per-ecosystem CLI test runner commands from affected test entries and class groups.
pub fn build_runner_commands_from_groups(
    affected: &[AffectedTestEntry],
    groups: &[AffectedTestGroup],
) -> BTreeMap<String, String> {
    if affected.is_empty() {
        return BTreeMap::new();
    }
    let mut by_runner: FxHashMap<TestRunnerKind, RunnerTargets> = FxHashMap::default();
    if !groups.is_empty() {
        for g in groups {
            let runner = resolve_entry_runner(&g.test_framework, &g.file_path);
            let (dotnet_targets, methods, files) = by_runner.entry(runner).or_default();
            push_unique_ordered(files, &g.file_path);
            if g.all_tests_affected
                && let Some(ref cls) = g.class_name
                && !cls.is_empty()
            {
                push_unique_ordered(dotnet_targets, cls);
            } else {
                for m in &g.methods {
                    push_unique_ordered(dotnet_targets, &m.test_name);
                }
            }
            for m in &g.methods {
                push_unique_ordered(methods, &m.test_name);
            }
        }
    } else {
        for entry in affected {
            let runner = resolve_entry_runner(&entry.framework, &entry.file_path);
            let (dotnet_targets, methods, files) = by_runner.entry(runner).or_default();
            push_unique_ordered(files, &entry.file_path);
            if let Some(ref cls) = entry.class_name
                && !cls.is_empty()
            {
                push_unique_ordered(dotnet_targets, cls);
            } else {
                push_unique_ordered(dotnet_targets, &entry.test_name);
            }
            push_unique_ordered(methods, &entry.test_name);
        }
    }

    let mut out = BTreeMap::new();
    for (runner, (targets, methods, files)) in by_runner {
        let key = runner.label();
        if key.is_empty() {
            continue;
        }
        if let Some(cmd) = format_runner_command(runner, &targets, &methods, &files) {
            out.insert(key.to_owned(), cmd);
        }
    }
    out
}

fn resolve_entry_runner(framework: &str, file_path: &str) -> TestRunnerKind {
    let parsed = crate::helpers::resolve_test_runner(framework);
    if parsed != TestRunnerKind::Generic {
        return parsed;
    }
    let ext = file_path.rsplit('.').next().unwrap_or("");
    crate::helpers::resolve_test_runner(ext)
}

fn format_dotnet_command(targets: &[String]) -> Option<String> {
    let filters: Vec<String> = targets
        .iter()
        .take(40)
        .map(|t| format!("FullyQualifiedName~{t}"))
        .collect();
    (!filters.is_empty()).then(|| format!("dotnet test --filter \"{}\"", filters.join("|")))
}

fn format_runner_command(
    runner: TestRunnerKind,
    targets: &[String],
    methods: &[String],
    files: &[String],
) -> Option<String> {
    match runner {
        TestRunnerKind::Dotnet => format_dotnet_command(targets),
        TestRunnerKind::CargoTest => {
            let names: Vec<&str> = methods.iter().take(25).map(String::as_str).collect();
            (!names.is_empty()).then(|| format!("cargo test {}", names.join(" ")))
        }
        TestRunnerKind::Jest => {
            let paths: Vec<&str> = files.iter().take(25).map(String::as_str).collect();
            (!paths.is_empty()).then(|| format!("npx jest {}", paths.join(" ")))
        }
        TestRunnerKind::Pytest => {
            let paths: Vec<&str> = files.iter().take(25).map(String::as_str).collect();
            let k_names: Vec<&str> = methods.iter().take(25).map(String::as_str).collect();
            if paths.is_empty() {
                None
            } else if k_names.is_empty() {
                Some(format!("pytest {}", paths.join(" ")))
            } else {
                Some(format!("pytest {} -k \"{}\"", paths.join(" "), k_names.join(" or ")))
            }
        }
        TestRunnerKind::GoTesting => {
            let names: Vec<&str> = methods.iter().take(30).map(String::as_str).collect();
            (!names.is_empty()).then(|| format!("go test ./... -run \"^({})$\"", names.join("|")))
        }
        TestRunnerKind::Junit => {
            let names: Vec<&str> = if !targets.is_empty() {
                targets.iter().take(25).map(String::as_str).collect()
            } else {
                methods.iter().take(25).map(String::as_str).collect()
            };
            (!names.is_empty()).then(|| format!("mvn test -Dtest={}", names.join(",")))
        }
        TestRunnerKind::Generic => None,
    }
}
