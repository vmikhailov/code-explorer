use crate::ast::*;
use crate::error::{CypherError, Result};

use super::compiler::Compiler;
use super::templates::JoinModel;

impl<'a> Compiler<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn process_var_len_step(
        &mut self,
        prev_node: &NodePattern<'a>,
        prev_var: &str,
        rel: &RelationshipPattern<'a>,
        target_node: &NodePattern<'a>,
        target_var: &str,
        rel_var: &str,
        prev_declared: bool,
        target_already_declared: bool,
        _is_optional: bool,
        join_keyword: &str,
        optional_where_extra: &[String],
        is_shortest_path: bool,
        path_var: &str,
    ) -> Result<()> {
        let min_hops = rel.min_hops.unwrap_or(1);
        let max_hops = rel.max_hops.unwrap_or(10);

        let esc_rel = self.escape_var(rel_var).into_owned();
        let esc_target = self.escape_var(target_var).into_owned();
        let esc_prev = self.escape_var(prev_var).into_owned();

        self.declared_rels.insert(rel_var.to_string());
        self.var_len_rels.insert(rel_var.to_string());
        self.var_len_rels.insert(esc_rel.clone());

        let mut edge_filter_conds = Vec::new();
        if let Some(pred) = self.compile_rel_type_predicate("e", &rel.types) {
            edge_filter_conds.push(pred);
        }

        for (k, v) in &rel.properties {
            if let Ok(val_sql) = self.visit_expression(v) {
                let lower_k = k.to_ascii_lowercase();
                if lower_k == self.schema.edge_kind_col.to_ascii_lowercase()
                    || lower_k == "kind"
                    || lower_k == "type"
                {
                    edge_filter_conds
                        .push(format!("e.{} = {}", self.schema.edge_kind_col, val_sql));
                } else if lower_k == self.schema.edge_from_col.to_ascii_lowercase()
                    || lower_k == "from"
                    || lower_k == "from_id"
                {
                    edge_filter_conds
                        .push(format!("e.{} = {}", self.schema.edge_from_col, val_sql));
                } else if lower_k == self.schema.edge_to_col.to_ascii_lowercase()
                    || lower_k == "to"
                    || lower_k == "to_id"
                {
                    edge_filter_conds.push(format!("e.{} = {}", self.schema.edge_to_col, val_sql));
                } else {
                    let prop_sql = self.edge_prop_sql("e", k, self.is_numeric_expr(v));
                    edge_filter_conds.push(format!("{} = {}", prop_sql, val_sql));
                }
            }
        }

        let edge_filter_sql = edge_filter_conds.join(" AND ");

        let prev_neighbor_conds = self.collect_neighbor_anchor_filters(prev_var, "seed_n");
        let target_neighbor_conds = self.collect_neighbor_anchor_filters(target_var, "seed_n");

        let mut prev_filters = self.collect_node_pattern_filters(prev_node, "seed_n");
        prev_filters.extend(self.collect_where_conjuncts_for_var(prev_var, "seed_n"));
        prev_filters.extend(prev_neighbor_conds.iter().cloned());

        let mut target_filters = self.collect_node_pattern_filters(target_node, "seed_n");
        target_filters.extend(self.collect_where_conjuncts_for_var(target_var, "seed_n"));
        target_filters.extend(target_neighbor_conds.iter().cloned());

        let prev_score =
            self.score_anchor_selectivity(prev_node, prev_var, !prev_neighbor_conds.is_empty());
        let target_score =
            self.score_anchor_selectivity(target_node, target_var, !target_neighbor_conds.is_empty());

        let is_unanchored = prev_score == 0 && target_score == 0;
        if is_unanchored && !self.schema.allow_unanchored_varlen {
            return Err(CypherError::Compile(
                "variable-length traversal requires an anchored start or target node with property filters (e.g. {id: ...} or WHERE x.name = ...) to prevent full-graph traversal; node label alone (e.g. :Person) is not selective enough".to_string(),
            ));
        }
        // For unanchored reachability queries without a projected path variable, deduplicate
        // (start_id, end_id, depth) via UNION so diamond DAGs do not blow up exponentially.
        let use_dedup_union = is_unanchored
            && path_var.is_empty()
            && !is_shortest_path
            && self.schema.dialect.name() != "clickhouse";
        let anchor_end = if prev_score >= target_score {
            "prev"
        } else {
            "target"
        };

        let is_undirected = rel.direction == Direction::Undirected;
        let edges_source = if is_undirected {
            format!(
                "(SELECT {}, {}, {}, {} FROM {} UNION ALL SELECT {} AS {}, {} AS {}, {}, {} FROM {})",
                self.schema.edge_from_col,
                self.schema.edge_to_col,
                self.schema.edge_kind_col,
                self.schema.edge_props_col,
                self.schema.edges_table,
                self.schema.edge_to_col,
                self.schema.edge_from_col,
                self.schema.edge_from_col,
                self.schema.edge_to_col,
                self.schema.edge_kind_col,
                self.schema.edge_props_col,
                self.schema.edges_table
            )
        } else {
            self.schema.edges_table.to_string()
        };

        let char_fn = if self.schema.dialect.name() == "postgres" {
            "chr"
        } else {
            "char"
        };
        let edge_key = if is_undirected {
            format!(
                "{cf}(31) || (CASE WHEN e.{f} < e.{t} THEN e.{f} || {cf}(30) || e.{t} ELSE e.{t} || {cf}(30) || e.{f} END) || {cf}(30) || e.{k} || {cf}(31)",
                cf = char_fn,
                f = self.schema.edge_from_col,
                t = self.schema.edge_to_col,
                k = self.schema.edge_kind_col
            )
        } else {
            format!(
                "{cf}(31) || e.{f} || {cf}(30) || e.{t} || {cf}(30) || e.{k} || {cf}(31)",
                cf = char_fn,
                f = self.schema.edge_from_col,
                t = self.schema.edge_to_col,
                k = self.schema.edge_kind_col
            )
        };

        let no_cycle_check = match self.schema.dialect.name() {
            "clickhouse" => format!("position(v.trail, {}) = 0", edge_key),
            "postgres" => format!("strpos(v.trail, {}) = 0", edge_key),
            _ => format!("instr(v.trail, {}) = 0", edge_key),
        };

        let cte_name = format!("_vl{}", self.ctes.len() + 1);
        let mut seed_where = Vec::new();
        let seed_sql: String;
        

        let forward_from_prev = (rel.direction == Direction::Outgoing || is_undirected)
            && anchor_end == "prev"
            || (rel.direction == Direction::Incoming && anchor_end == "target");

        // On SQLite, `CROSS JOIN` disables join reordering in the recursive step so the
        // planner always drives from the working table `v` into the `edges` covering index
        // instead of scanning `edges` and nested-loop scanning `v`.
        let rec_join_kw = if self.schema.dialect.name() == "sqlite" {
            "CROSS JOIN"
        } else {
            "JOIN"
        };

        let recursive_sql: String = if forward_from_prev {
            let filters = if anchor_end == "prev" {
                &prev_filters
            } else {
                &target_filters
            };
            if min_hops == 0 {
                let node_where = if filters.is_empty() {
                    String::new()
                } else {
                    format!(" WHERE {}", filters.join(" AND "))
                };
                seed_sql = format!(
                    "SELECT seed_n.{id}, seed_n.{id}, 0, '' FROM {nodes} seed_n{node_where}",
                    id = self.schema.node_id_col,
                    nodes = self.schema.nodes_table,
                );
            } else {
                if !filters.is_empty() {
                    seed_where.push(format!(
                        "e.{} IN (SELECT {} FROM {} seed_n WHERE {})",
                        self.schema.edge_from_col,
                        self.schema.node_id_col,
                        self.schema.nodes_table,
                        filters.join(" AND ")
                    ));
                }
                if !edge_filter_sql.is_empty() {
                    seed_where.push(edge_filter_sql.clone());
                }
                let seed_where_clause = if seed_where.is_empty() {
                    String::new()
                } else {
                    format!(" WHERE {}", seed_where.join(" AND "))
                };
                let seed_trail = if use_dedup_union { "''" } else { edge_key.as_str() };
                seed_sql = format!(
                    "SELECT e.{}, e.{}, 1, {} FROM {} e{}",
                    self.schema.edge_from_col,
                    self.schema.edge_to_col,
                    seed_trail,
                    edges_source,
                    seed_where_clause
                );
            }

            let mut rec_join = format!("e.{} = v.end_id", self.schema.edge_from_col);
            if !edge_filter_sql.is_empty() {
                rec_join.push_str(" AND ");
                rec_join.push_str(&edge_filter_sql);
            }
            if use_dedup_union {
                format!(
                    "SELECT v.start_id, e.{}, v.depth + 1, '' FROM {} v {} {} e ON {} WHERE v.depth < {}",
                    self.schema.edge_to_col, cte_name, rec_join_kw, edges_source, rec_join, max_hops
                )
            } else {
                format!(
                    "SELECT v.start_id, e.{}, v.depth + 1, v.trail || {} FROM {} v {} {} e ON {} WHERE v.depth < {} AND {}",
                    self.schema.edge_to_col,
                    edge_key,
                    cte_name,
                    rec_join_kw,
                    edges_source,
                    rec_join,
                    max_hops,
                    no_cycle_check
                )
            }
        } else {
            let filters = if anchor_end == "prev" {
                &prev_filters
            } else {
                &target_filters
            };
            if min_hops == 0 {
                let node_where = if filters.is_empty() {
                    String::new()
                } else {
                    format!(" WHERE {}", filters.join(" AND "))
                };
                seed_sql = format!(
                    "SELECT seed_n.{id}, seed_n.{id}, 0, '' FROM {nodes} seed_n{node_where}",
                    id = self.schema.node_id_col,
                    nodes = self.schema.nodes_table,
                );
            } else {
                if !filters.is_empty() {
                    seed_where.push(format!(
                        "e.{} IN (SELECT {} FROM {} seed_n WHERE {})",
                        self.schema.edge_to_col,
                        self.schema.node_id_col,
                        self.schema.nodes_table,
                        filters.join(" AND ")
                    ));
                }
                if !edge_filter_sql.is_empty() {
                    seed_where.push(edge_filter_sql.clone());
                }
                let seed_where_clause = if seed_where.is_empty() {
                    String::new()
                } else {
                    format!(" WHERE {}", seed_where.join(" AND "))
                };
                let seed_trail = if use_dedup_union { "''" } else { edge_key.as_str() };
                seed_sql = format!(
                    "SELECT e.{}, e.{}, 1, {} FROM {} e{}",
                    self.schema.edge_from_col,
                    self.schema.edge_to_col,
                    seed_trail,
                    edges_source,
                    seed_where_clause
                );
            }

            let mut rec_join = format!("e.{} = v.start_id", self.schema.edge_to_col);
            if !edge_filter_sql.is_empty() {
                rec_join.push_str(" AND ");
                rec_join.push_str(&edge_filter_sql);
            }
            if use_dedup_union {
                format!(
                    "SELECT e.{}, v.end_id, v.depth + 1, '' FROM {} v {} {} e ON {} WHERE v.depth < {}",
                    self.schema.edge_from_col, cte_name, rec_join_kw, edges_source, rec_join, max_hops
                )
            } else {
                format!(
                    "SELECT e.{}, v.end_id, v.depth + 1, v.trail || {} FROM {} v {} {} e ON {} WHERE v.depth < {} AND {}",
                    self.schema.edge_from_col,
                    edge_key,
                    cte_name,
                    rec_join_kw,
                    edges_source,
                    rec_join,
                    max_hops,
                    no_cycle_check
                )
            }
        };

        let union_kw = if use_dedup_union { "UNION" } else { "UNION ALL" };
        let cte_def = format!(
            "{}(start_id, end_id, depth, trail) AS (\n  {}\n  {}\n  {}\n)",
            cte_name, seed_sql, union_kw, recursive_sql
        );
        self.ctes.push(cte_def);

        let cte_table =
            if self.schema.max_path_traversals > 0 && self.schema.dialect.name() != "clickhouse" {
                format!(
                    "(SELECT * FROM {} LIMIT {})",
                    cte_name, self.schema.max_path_traversals
                )
            } else {
                cte_name.clone()
            };

        let prev_id_src = self.get_node_id_sql(prev_var);
        let target_id_src = self.get_node_id_sql(target_var);

        let mut cte_on_conds = Vec::new();
        if !prev_declared && target_already_declared {
            if rel.direction == Direction::Outgoing || is_undirected {
                cte_on_conds.push(format!("{}.end_id = {}", esc_rel, target_id_src));
                cte_on_conds.push(format!("{}.depth >= {}", esc_rel, min_hops));
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: cte_table,
                    alias: esc_rel.clone(),
                    on: cte_on_conds.join(" AND "),
                });
                let mut prev_on_conds = vec![format!(
                    "{}.{} = {}.start_id",
                    esc_prev, self.schema.node_id_col, esc_rel
                )];
                if is_shortest_path {
                    prev_on_conds.push(format!(
                        "{}.depth = (SELECT min(depth) FROM {} WHERE start_id = {}.{} AND end_id = {})",
                        esc_rel, cte_name, esc_prev, self.schema.node_id_col, target_id_src
                    ));
                }
                self.add_node_filters_to_conditions(prev_node, prev_var, &mut prev_on_conds);
                prev_on_conds.extend(optional_where_extra.iter().cloned());
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: self.schema.nodes_table.to_string(),
                    alias: esc_prev,
                    on: prev_on_conds.join(" AND "),
                });
            } else {
                cte_on_conds.push(format!("{}.start_id = {}", esc_rel, target_id_src));
                cte_on_conds.push(format!("{}.depth >= {}", esc_rel, min_hops));
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: cte_table,
                    alias: esc_rel.clone(),
                    on: cte_on_conds.join(" AND "),
                });
                let mut prev_on_conds = vec![format!(
                    "{}.{} = {}.end_id",
                    esc_prev, self.schema.node_id_col, esc_rel
                )];
                if is_shortest_path {
                    prev_on_conds.push(format!(
                        "{}.depth = (SELECT min(depth) FROM {} WHERE start_id = {} AND end_id = {}.{})",
                        esc_rel, cte_name, target_id_src, esc_prev, self.schema.node_id_col
                    ));
                }
                self.add_node_filters_to_conditions(prev_node, prev_var, &mut prev_on_conds);
                prev_on_conds.extend(optional_where_extra.iter().cloned());
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: self.schema.nodes_table.to_string(),
                    alias: esc_prev,
                    on: prev_on_conds.join(" AND "),
                });
            }
        } else if rel.direction == Direction::Outgoing || is_undirected {
            cte_on_conds.push(format!("{}.start_id = {}", esc_rel, prev_id_src));
            cte_on_conds.push(format!("{}.depth >= {}", esc_rel, min_hops));
            if is_shortest_path {
                cte_on_conds.push(format!(
                    "{}.depth = (SELECT min(depth) FROM {} WHERE start_id = {} AND end_id = {})",
                    esc_rel, cte_name, prev_id_src, target_id_src
                ));
            }
            if target_already_declared {
                cte_on_conds.push(format!("{} = {}.end_id", target_id_src, esc_rel));
                self.add_node_filters_to_conditions(target_node, target_var, &mut cte_on_conds);
                cte_on_conds.extend(optional_where_extra.iter().cloned());
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: cte_table,
                    alias: esc_rel.clone(),
                    on: cte_on_conds.join(" AND "),
                });
            } else {
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: cte_table,
                    alias: esc_rel.clone(),
                    on: cte_on_conds.join(" AND "),
                });
                let mut target_on_conds = vec![format!(
                    "{}.{} = {}.end_id",
                    esc_target, self.schema.node_id_col, esc_rel
                )];
                self.add_node_filters_to_conditions(target_node, target_var, &mut target_on_conds);
                target_on_conds.extend(optional_where_extra.iter().cloned());
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: self.schema.nodes_table.to_string(),
                    alias: esc_target,
                    on: target_on_conds.join(" AND "),
                });
            }
        } else {
            cte_on_conds.push(format!("{}.end_id = {}", esc_rel, prev_id_src));
            cte_on_conds.push(format!("{}.depth >= {}", esc_rel, min_hops));
            if is_shortest_path {
                cte_on_conds.push(format!(
                    "{}.depth = (SELECT min(depth) FROM {} WHERE start_id = {} AND end_id = {})",
                    esc_rel, cte_name, target_id_src, prev_id_src
                ));
            }
            if target_already_declared {
                cte_on_conds.push(format!("{} = {}.start_id", target_id_src, esc_rel));
                self.add_node_filters_to_conditions(target_node, target_var, &mut cte_on_conds);
                cte_on_conds.extend(optional_where_extra.iter().cloned());
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: cte_table,
                    alias: esc_rel.clone(),
                    on: cte_on_conds.join(" AND "),
                });
            } else {
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: cte_table,
                    alias: esc_rel.clone(),
                    on: cte_on_conds.join(" AND "),
                });
                let mut target_on_conds = vec![format!(
                    "{}.{} = {}.start_id",
                    esc_target, self.schema.node_id_col, esc_rel
                )];
                self.add_node_filters_to_conditions(target_node, target_var, &mut target_on_conds);
                target_on_conds.extend(optional_where_extra.iter().cloned());
                self.joins.push(JoinModel {
                    join_type: join_keyword.to_string(),
                    table: self.schema.nodes_table.to_string(),
                    alias: esc_target,
                    on: target_on_conds.join(" AND "),
                });
            }
        }

        self.declared_nodes.insert(prev_var.to_string());
        self.declared_nodes.insert(target_var.to_string());

        if !path_var.is_empty() {
            self.var_aliases.insert(path_var.to_string(), esc_rel);
        }

        Ok(())
    }

    fn collect_node_pattern_filters(&mut self, node: &NodePattern<'a>, seed_alias: &str) -> Vec<String> {
        let mut conds = Vec::new();
        self.add_node_filters_to_conditions(node, seed_alias, &mut conds);
        conds
    }

    fn score_anchor_selectivity(
        &self,
        node: &NodePattern<'_>,
        var_name: &str,
        has_anchored_neighbor: bool,
    ) -> i32 {
        let mut score = 0;
        for (k, _) in &node.properties {
            let lower_k = k.to_ascii_lowercase();
            if lower_k == self.schema.node_id_col.to_ascii_lowercase() || lower_k == "id" {
                score += 100;
            } else if lower_k != self.schema.node_kind_col.to_ascii_lowercase()
                && lower_k != "kind"
                && lower_k != "label"
            {
                score += 50;
            }
        }
        for conj in self.collect_non_optional_where_conjuncts() {
            if self.references_only_var(conj, var_name) {
                score += self.score_where_expr_selectivity(conj);
            }
        }
        if has_anchored_neighbor {
            score += 40;
        }
        if score > 0 && !node.labels.is_empty() {
            score += 10;
        }
        score
    }

    fn score_where_expr_selectivity(&self, expr: &Expr<'_>) -> i32 {
        if let Expr::Binary { left, op, right } = expr {
            let prop = extract_property_name(left).or_else(|| extract_property_name(right));
            let lower_prop = prop.unwrap_or_default().to_ascii_lowercase();
            if lower_prop == "kind"
                || lower_prop == "label"
                || lower_prop == self.schema.node_kind_col.to_ascii_lowercase()
            {
                return 0;
            }
            let is_id =
                lower_prop == "id" || lower_prop == self.schema.node_id_col.to_ascii_lowercase();
            return match op {
                BinaryOp::Eq => {
                    if is_id {
                        100
                    } else {
                        50
                    }
                }
                BinaryOp::In => {
                    if is_id {
                        80
                    } else {
                        40
                    }
                }
                BinaryOp::StartsWith => 30,
                BinaryOp::Contains
                | BinaryOp::EndsWith
                | BinaryOp::Lt
                | BinaryOp::Lte
                | BinaryOp::Gt
                | BinaryOp::Gte => 20,
                _ => 10,
            };
        }
        if matches!(
            expr,
            Expr::HasLabel { .. }
                | Expr::Unary {
                    op: UnaryOp::Not,
                    ..
                }
        ) {
            return 0;
        }
        10
    }

    fn collect_neighbor_anchor_filters(
        &mut self,
        endpoint_var: &str,
        seed_alias: &str,
    ) -> Vec<String> {
        if endpoint_var.is_empty() {
            return Vec::new();
        }
        let mut conds = Vec::new();
        for m in &self.query.matches {
            if m.is_optional {
                continue;
            }
            for p in &m.paths {
                let mut nodes: Vec<&NodePattern> = Vec::with_capacity(p.chain.len() + 1);
                nodes.push(&p.head);
                for el in &p.chain {
                    nodes.push(&el.target);
                }
                for (i, el) in p.chain.iter().enumerate() {
                    if el.relationship.min_hops.is_some() || el.relationship.max_hops.is_some() {
                        continue;
                    }
                    let left_node = nodes[i];
                    let right_node = nodes[i + 1];
                    let (neighbor_node, neighbor_is_left) = if left_node.variable == endpoint_var
                        && !right_node.variable.is_empty()
                        && right_node.variable != endpoint_var
                    {
                        (right_node, false)
                    } else if right_node.variable == endpoint_var
                        && !left_node.variable.is_empty()
                        && left_node.variable != endpoint_var
                    {
                        (left_node, true)
                    } else {
                        continue;
                    };
                    if !self.node_has_property_anchor(neighbor_node, &neighbor_node.variable) {
                        continue;
                    }
                    let mut nb_filters = self.collect_node_pattern_filters(neighbor_node, "nb_n");
                    nb_filters
                        .extend(self.collect_where_conjuncts_for_var(&neighbor_node.variable, "nb_n"));
                    if nb_filters.is_empty() {
                        continue;
                    }
                    let mut edge_conds = Vec::new();
                    if let Some(pred) =
                        self.compile_rel_type_predicate("nb_e", &el.relationship.types)
                    {
                        edge_conds.push(pred);
                    }

                    let (seed_col, nb_col) = if (!neighbor_is_left
                        && el.relationship.direction == Direction::Outgoing)
                        || (neighbor_is_left && el.relationship.direction == Direction::Incoming)
                    {
                        (
                            format!("nb_e.{}", self.schema.edge_from_col),
                            format!("nb_e.{}", self.schema.edge_to_col),
                        )
                    } else if (!neighbor_is_left
                        && el.relationship.direction == Direction::Incoming)
                        || (neighbor_is_left && el.relationship.direction == Direction::Outgoing)
                    {
                        (
                            format!("nb_e.{}", self.schema.edge_to_col),
                            format!("nb_e.{}", self.schema.edge_from_col),
                        )
                    } else {
                        let edge_where = if edge_conds.is_empty() {
                            String::new()
                        } else {
                            format!(" AND {}", edge_conds.join(" AND "))
                        };
                        let subq = format!(
                            "{}.{} IN (SELECT CASE WHEN nb_e.{} = nb_n.{} THEN nb_e.{} ELSE nb_e.{} END FROM {} nb_e JOIN {} nb_n ON (nb_e.{} = nb_n.{} OR nb_e.{} = nb_n.{}){} WHERE {})",
                            seed_alias,
                            self.schema.node_id_col,
                            self.schema.edge_from_col,
                            self.schema.node_id_col,
                            self.schema.edge_to_col,
                            self.schema.edge_from_col,
                            self.schema.edges_table,
                            self.schema.nodes_table,
                            self.schema.edge_from_col,
                            self.schema.node_id_col,
                            self.schema.edge_to_col,
                            self.schema.node_id_col,
                            edge_where,
                            nb_filters.join(" AND ")
                        );
                        conds.push(subq);
                        continue;
                    };
                    edge_conds.insert(0, format!("{} = nb_n.{}", nb_col, self.schema.node_id_col));
                    let subq = format!(
                        "{}.{} IN (SELECT {} FROM {} nb_e JOIN {} nb_n ON {} WHERE {})",
                        seed_alias,
                        self.schema.node_id_col,
                        seed_col,
                        self.schema.edges_table,
                        self.schema.nodes_table,
                        edge_conds.join(" AND "),
                        nb_filters.join(" AND ")
                    );
                    conds.push(subq);
                }
            }
        }
        conds
    }

    fn node_has_property_anchor(&mut self, node: &NodePattern<'_>, var_name: &str) -> bool {
        for (k, _) in &node.properties {
            let lower_k = k.to_ascii_lowercase();
            if lower_k != self.schema.node_kind_col.to_ascii_lowercase()
                && lower_k != "kind"
                && lower_k != "label"
            {
                return true;
            }
        }
        let where_conds = self.collect_where_conjuncts_for_var(var_name, "seed_n");
        let kind_prefix = format!("seed_n.{} = ", self.schema.node_kind_col);
        where_conds.iter().any(|c| !c.starts_with(&kind_prefix))
    }

    fn collect_non_optional_where_conjuncts(&self) -> Vec<&'a Expr<'a>> {
        let mut out = Vec::new();
        for m in &self.query.matches {
            if !m.is_optional
                && let Some(ref w) = m.r#where {
                    out.extend(flatten_and(w));
                }
        }
        if let Some(ref w) = self.query.r#where {
            out.extend(flatten_and(w));
        }
        out
    }

    fn collect_where_conjuncts_for_var(&mut self, var_name: &str, seed_alias: &str) -> Vec<String> {
        let conjuncts = self.collect_non_optional_where_conjuncts();
        let mut res = Vec::new();
        for conj in conjuncts {
            if self.references_only_var(conj, var_name) {
                let prev_alias = self
                    .var_aliases
                    .insert(var_name.to_string(), seed_alias.to_string());
                let saved_id = self.node_id_source.remove(var_name);
                let saved_ext = self.node_ext_id_source.remove(var_name);
                let saved_kind = self.node_kind_source.remove(var_name);
                let saved_props = self.node_props_source.remove(var_name);
                let expr_res = self.visit_expression(conj);
                if let Some(v) = saved_id {
                    self.node_id_source.insert(var_name.to_string(), v);
                }
                if let Some(v) = saved_ext {
                    self.node_ext_id_source.insert(var_name.to_string(), v);
                }
                if let Some(v) = saved_kind {
                    self.node_kind_source.insert(var_name.to_string(), v);
                }
                if let Some(v) = saved_props {
                    self.node_props_source.insert(var_name.to_string(), v);
                }
                if let Some(prev) = prev_alias {
                    self.var_aliases.insert(var_name.to_string(), prev);
                } else {
                    self.var_aliases.remove(var_name);
                }
                if let Ok(expr_sql) = expr_res
                    && !expr_sql.is_empty() {
                        res.push(expr_sql);
                    }
            }
        }
        res
    }

    fn references_only_var(&self, expr: &Expr<'_>, target_var: &str) -> bool {
        let vars = collect_expr_vars(expr);
        let mut saw_target = false;
        for v in vars {
            if v == target_var {
                saw_target = true;
            } else if !self.is_bound_variable(v) && self.schema.find_enum(v).is_some() {
                continue;
            } else {
                return false;
            }
        }
        saw_target
    }
}

fn extract_property_name(expr: &Expr<'_>) -> Option<String> {
    match expr {
        Expr::PropertyAccess { property, .. } => Some(property.to_string()),
        Expr::FunctionCall { name, args, .. } if args.len() == 1 => {
            let lower = name.to_ascii_lowercase();
            if lower == "id" || lower == "elementid" {
                return Some("id".to_string());
            }
            extract_property_name(&args[0])
        }
        _ => None,
    }
}

pub(crate) fn flatten_and<'b, 'a>(expr: &'b Expr<'a>) -> Vec<&'b Expr<'a>> {
    if let Expr::Binary {
        left,
        op: BinaryOp::And,
        right,
    } = expr
    {
        let mut out = flatten_and(left);
        out.extend(flatten_and(right));
        out
    } else {
        vec![expr]
    }
}

fn collect_expr_vars<'b>(expr: &'b Expr<'b>) -> Vec<&'b str> {
    let mut vars = Vec::new();
    match expr {
        Expr::Identifier(name) => vars.push(name.as_ref()),
        Expr::PropertyAccess { variable, .. } => vars.push(variable.as_ref()),
        Expr::Binary { left, right, .. } => {
            vars.extend(collect_expr_vars(left));
            vars.extend(collect_expr_vars(right));
        }
        Expr::Unary { operand, .. } => vars.extend(collect_expr_vars(operand)),
        Expr::FunctionCall { args, .. } => {
            for arg in args {
                vars.extend(collect_expr_vars(arg));
            }
        }
        Expr::ListComprehension {
            list,
            filter,
            projection,
            ..
        } => {
            vars.extend(collect_expr_vars(list));
            if let Some(f) = filter {
                vars.extend(collect_expr_vars(f));
            }
            if let Some(p) = projection {
                vars.extend(collect_expr_vars(p));
            }
        }
        Expr::ListPredicate {
            list, predicate, ..
        } => {
            vars.extend(collect_expr_vars(list));
            vars.extend(collect_expr_vars(predicate));
        }
        Expr::List(items) => {
            for item in items {
                vars.extend(collect_expr_vars(item));
            }
        }
        Expr::Map(entries) => {
            for (_, v) in entries {
                vars.extend(collect_expr_vars(v));
            }
        }
        Expr::Case {
            test,
            when_branches,
            else_expr,
        } => {
            if let Some(t) = test {
                vars.extend(collect_expr_vars(t));
            }
            for w in when_branches {
                vars.extend(collect_expr_vars(&w.when));
                vars.extend(collect_expr_vars(&w.then));
            }
            if let Some(e) = else_expr {
                vars.extend(collect_expr_vars(e));
            }
        }
        Expr::HasLabel { node, .. } => vars.extend(collect_expr_vars(node)),
        Expr::MapProjection { base, elements } => {
            vars.extend(collect_expr_vars(base));
            for el in elements {
                if let Some(ref v) = el.value {
                    vars.extend(collect_expr_vars(v));
                }
            }
        }
        Expr::ListSlice { list, from, to } => {
            vars.extend(collect_expr_vars(list));
            if let Some(f) = from {
                vars.extend(collect_expr_vars(f));
            }
            if let Some(t) = to {
                vars.extend(collect_expr_vars(t));
            }
        }
        Expr::Reduce {
            initial,
            list,
            expression,
            ..
        } => {
            vars.extend(collect_expr_vars(initial));
            vars.extend(collect_expr_vars(list));
            vars.extend(collect_expr_vars(expression));
        }
        Expr::Pattern(path) => {
            if !path.head.variable.is_empty() {
                vars.push(path.head.variable.as_ref());
            }
            for elem in &path.chain {
                if !elem.relationship.variable.is_empty() {
                    vars.push(elem.relationship.variable.as_ref());
                }
                if !elem.target.variable.is_empty() {
                    vars.push(elem.target.variable.as_ref());
                }
            }
        }
        Expr::PatternComprehension { .. }
        | Expr::ExistsSubquery { .. }
        | Expr::CountSubquery { .. } => {
            // Subquery expressions may reference multiple variables or graph topology;
            // never push them into a single-node CTE seed filter.
            vars.push("");
        }
        _ => {}
    }
    vars
}
