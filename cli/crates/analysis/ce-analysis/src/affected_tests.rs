//! Test impact analysis (`get_affected_tests`): reverse reachability from modified files/symbols to tests.

use std::collections::{BTreeMap, BTreeSet};

use ce_ontology::{CHANGED_SYMBOL_KINDS, NodeKind, RelationshipKind, TestRunnerKind};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::error::Result;
use crate::helpers::{
    detect_test_framework, extract_class_name_from_symbol, is_lifecycle_or_helper_name,
    is_test_location, normalize_slashes, path_matches_changed,
};
use crate::models::{
    AffectedTestEntry, AffectedTestsReport, ChangedSymbolEntry, StaticCoverageMethodEntry,
    StaticCoverageReport,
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
                && (is_test_flag || is_test_location(&norm_path, ""));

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
                        && (is_test_flag || is_test_location(&norm_path, ""));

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
        for cf in &clean_files {
            let norm = normalize_slashes(cf).into_owned();
            if !is_test_location(&norm, "") {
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

                    let is_test_file = is_test_flag || is_test_location(&dep_path, "");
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

        let runner_commands = build_runner_commands(&affected_tests);

        Ok(AffectedTestsReport {
            changed_symbols_count: changed_symbols.len(),
            affected_tests_count: affected_tests.len(),
            changed_symbols,
            affected_tests,
            affected_test_classes: test_classes.into_iter().collect(),
            runner_commands,
        })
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

            if is_test_flag || is_test_location(&norm_path, "") {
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
        methods.truncate(limit.clamp(1, 1000));

        Ok(StaticCoverageReport {
            mode: "coverage".to_owned(),
            coverage_status: status,
            total_methods,
            covered_methods_count,
            uncovered_methods_count,
            method_coverage_percentage: pct,
            methods,
        })
    }
}

type RunnerTargets = (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>);

fn build_runner_commands(affected: &[AffectedTestEntry]) -> BTreeMap<String, String> {
    let mut by_runner: FxHashMap<TestRunnerKind, RunnerTargets> = FxHashMap::default();
    for entry in affected {
        let runner = resolve_entry_runner(&entry.framework, &entry.file_path);
        let (classes, methods, files) = by_runner.entry(runner).or_default();
        if let Some(ref cls) = entry.class_name
            && !cls.is_empty()
        {
            classes.insert(cls.clone());
        }
        if !entry.test_name.is_empty() {
            methods.insert(entry.test_name.clone());
        }
        if !entry.file_path.is_empty() {
            files.insert(entry.file_path.clone());
        }
    }

    let mut out = BTreeMap::new();
    for (runner, (classes, methods, files)) in by_runner {
        let key = runner.label();
        if key.is_empty() {
            continue;
        }
        let cls_vec: Vec<String> = classes.into_iter().collect();
        let m_vec: Vec<String> = methods.into_iter().collect();
        let f_vec: Vec<String> = files.into_iter().collect();
        if let Some(cmd) = format_runner_command(runner, &cls_vec, &m_vec, &f_vec) {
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

fn format_dotnet_command(classes: &[String], methods: &[String]) -> Option<String> {
    let targets = if !classes.is_empty() {
        classes
            .iter()
            .take(40)
            .map(|c| format!("FullyQualifiedName~{c}"))
            .collect::<Vec<_>>()
    } else {
        methods
            .iter()
            .take(40)
            .map(|m| format!("FullyQualifiedName~{m}"))
            .collect::<Vec<_>>()
    };
    (!targets.is_empty()).then(|| format!("dotnet test --filter \"{}\"", targets.join("|")))
}

fn format_runner_command(
    runner: TestRunnerKind,
    classes: &[String],
    methods: &[String],
    files: &[String],
) -> Option<String> {
    match runner {
        TestRunnerKind::Dotnet => format_dotnet_command(classes, methods),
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
            (!paths.is_empty()).then(|| format!("pytest {}", paths.join(" ")))
        }
        TestRunnerKind::GoTesting => {
            let names: Vec<&str> = methods.iter().take(30).map(String::as_str).collect();
            (!names.is_empty()).then(|| format!("go test ./... -run \"^({})$\"", names.join("|")))
        }
        TestRunnerKind::Junit => {
            let names: Vec<&str> = if !classes.is_empty() {
                classes.iter().take(25).map(String::as_str).collect()
            } else {
                methods.iter().take(25).map(String::as_str).collect()
            };
            (!names.is_empty()).then(|| format!("mvn test -Dtest={}", names.join(",")))
        }
        TestRunnerKind::Generic => None,
    }
}
