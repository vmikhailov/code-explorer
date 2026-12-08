//! Pure-Rust parser for Ansible playbooks and role task files (YAML).
//!
//! Extracts plays (`Job`), tasks (`Function`), and role/task includes (`include_role`,
//! `import_role`, `include_tasks`, `import_tasks`, `roles:` -> `DependsOn`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parsers_shared::{
    extract_file_node, ids, ExtractedEdge, ExtractedNode, LanguageParser, ParseContext,
    ParseResult, ParsedFile, UnresolvedRef,
};
use rustc_hash::FxHashSet;
use serde_json::json;
use serde_yaml::Value;

/// Pure-Rust Ansible playbook & role tasks parser.
#[derive(Debug, Default, Clone, Copy)]
pub struct AnsibleParser;

fn is_ansible_path(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    let fname = lower.rsplit('/').next().unwrap_or(&lower);
    if !(fname.ends_with(".yml") || fname.ends_with(".yaml")) {
        return false;
    }
    lower.contains("/playbooks/")
        || lower.starts_with("playbooks/")
        || lower.contains("/ansible/")
        || lower.starts_with("ansible/")
        || lower.starts_with("tasks/")
        || lower.starts_with("handlers/")
        || lower.contains("/tasks/")
        || lower.contains("/handlers/")
        || fname == "playbook.yml"
        || fname == "playbook.yaml"
        || fname == "site.yml"
        || fname == "site.yaml"
        || fname == "converge.yml"
}

impl LanguageParser for AnsibleParser {
    fn name(&self) -> &'static str {
        "ansible"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    fn has_path_matcher(&self) -> bool {
        true
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_ansible_path(rel_path)
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::GENERIC_CODE_TIER2_PROFILE
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let mut pf = ParsedFile::new(ctx.file_path, self.name());
        pf.add_node(extract_file_node(ctx, self.name()));

        let Ok(Value::Sequence(items)) = serde_yaml::from_str::<Value>(ctx.source) else {
            return Ok(pf);
        };

        let file_id = ctx.file_id();
        let mut seen_nodes: FxHashSet<String> = FxHashSet::default();
        let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = FxHashSet::default();

        for (idx, item) in items.iter().enumerate() {
            let Some(map) = item.as_mapping() else {
                continue;
            };
            // Playbook play has `hosts:`
            if let Some(hosts) = map.get("hosts").and_then(Value::as_str) {
                let play_name = map
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(hosts);
                let job_id = ids::symbol_id(ctx.file_path, NodeKind::Job, &format!("play:{idx}:{play_name}"));
                if seen_nodes.insert(job_id.clone()) {
                    pf.add_node(
                        ExtractedNode::new(&job_id, NodeKind::Job, play_name)
                            .with_path(ctx.file_path)
                            .with_file_path(ctx.file_path)
                            .with_language("ansible")
                            .with_prop("hosts", json!(hosts)),
                    );
                }
                add_edge_once(&mut pf, &mut seen_edges, &file_id, &job_id, RelationshipKind::Contains);

                if let Some(roles) = map.get("roles").and_then(Value::as_sequence) {
                    for r in roles {
                        let rname = r
                            .as_str()
                            .or_else(|| r.get("role").and_then(Value::as_str))
                            .or_else(|| r.get("name").and_then(Value::as_str));
                        if let Some(rn) = rname {
                            pf.add_unresolved(UnresolvedRef::new(
                                &job_id,
                                rn,
                                RelationshipKind::DependsOn,
                            ));
                        }
                    }
                }

                for key in ["pre_tasks", "tasks", "post_tasks", "handlers"] {
                    if let Some(tasks) = map.get(key).and_then(Value::as_sequence) {
                        extract_tasks(
                            ctx.file_path,
                            &job_id,
                            tasks,
                            &mut pf,
                            &mut seen_nodes,
                            &mut seen_edges,
                        );
                    }
                }
            } else if map.get("name").is_some()
                || map.get("include_role").is_some()
                || map.get("import_role").is_some()
                || map.get("include_tasks").is_some()
            {
                // Role task list file (`roles/<role>/tasks/main.yml`)
                extract_tasks(
                    ctx.file_path,
                    &file_id,
                    std::slice::from_ref(item),
                    &mut pf,
                    &mut seen_nodes,
                    &mut seen_edges,
                );
            }
        }

        Ok(pf)
    }
}

fn extract_tasks(
    file_path: &str,
    owner_id: &str,
    tasks: &[Value],
    pf: &mut ParsedFile,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    for (idx, task) in tasks.iter().enumerate() {
        let Some(map) = task.as_mapping() else {
            continue;
        };
        let task_name = map
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("task_{idx}"));
        let fn_id = ids::function_id(file_path, &task_name);
        if seen_nodes.insert(fn_id.clone()) {
            pf.add_node(
                ExtractedNode::new(&fn_id, NodeKind::Function, &task_name)
                    .with_path(file_path)
                    .with_file_path(file_path)
                    .with_language("ansible"),
            );
        }
        add_edge_once(pf, seen_edges, owner_id, &fn_id, RelationshipKind::Contains);

        for inc_key in ["include_role", "import_role", "ansible.builtin.include_role", "ansible.builtin.import_role"] {
            if let Some(val) = map.get(inc_key)
                && let Some(rn) = val.get("name").and_then(Value::as_str)
            {
                pf.add_unresolved(UnresolvedRef::new(&fn_id, rn, RelationshipKind::DependsOn));
            }
        }
        for inc_key in ["include_tasks", "import_tasks", "ansible.builtin.include_tasks", "ansible.builtin.import_tasks"] {
            if let Some(val) = map.get(inc_key) {
                let target = val
                    .as_str()
                    .or_else(|| val.get("file").and_then(Value::as_str));
                if let Some(t) = target {
                    pf.add_unresolved(UnresolvedRef::new(&fn_id, t, RelationshipKind::DependsOn));
                }
            }
        }
    }
}

fn add_edge_once(
    pf: &mut ParsedFile,
    seen: &mut FxHashSet<(String, String, RelationshipKind)>,
    from: &str,
    to: &str,
    kind: RelationshipKind,
) {
    if seen.insert((from.to_owned(), to.to_owned(), kind)) {
        pf.add_edge(ExtractedEdge::new(from, to, kind));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ansible_playbook_roles_and_tasks() {
        let src = r#"
- name: Deploy web tier
  hosts: webservers
  roles:
    - nginx
  tasks:
    - name: Install dependencies
      ansible.builtin.apt:
        name: curl
    - name: Run common hardening
      include_role:
        name: security-baseline
"#;
        let ctx = ParseContext::new("playbooks/deploy.yml", src);
        let pf = AnsibleParser.parse(&ctx).expect("Ansible parse");

        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Job && n.name == "Deploy web tier"));
        assert!(pf.nodes.iter().any(|n| n.kind == NodeKind::Function && n.name == "Install dependencies"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "nginx"));
        assert!(pf.unresolved_refs.iter().any(|r| r.kind == RelationshipKind::DependsOn && r.target_name == "security-baseline"));
    }
}
