//! Pure UAST parser for Ansible playbooks and role task files (YAML).

use ce_parser_sdk::{FileParser, ParseContext, ParseResult, ParserId};
use ce_uast::{
    FunctionSyntaxKind, NodeId, NodePayload, NodeRange, SourceSlice, SyntaxModifiers,
    TypeSyntaxKind, UastArena,
};
use serde_yaml::Value;

use crate::uast_util::{LineIndex, make_tag_ann};

pub const ID: ParserId = ParserId("ansible");

/// Pure-Rust UAST Ansible playbook & role tasks parser.
#[derive(Debug, Default, Clone, Copy)]
pub struct AnsibleParser;

impl FileParser for AnsibleParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    #[inline]
    fn has_path_matcher(&self) -> Option<bool> {
        Some(true)
    }

    #[inline]
    fn path_matcher_extensions(&self) -> &'static [&'static str] {
        &["yml", "yaml"]
    }

    fn matches_path(&self, rel_path: &str) -> bool {
        is_ansible_path(rel_path)
    }

    #[inline]
    fn extraction_policy(
        &self,
        _ctx: &ce_parser_sdk::ExtractionContext<'_>,
    ) -> ce_parser_sdk::ExtractionPolicy {
        ce_parser_sdk::ExtractionPolicy::INFRA_DECLARATIVE
    }

    #[inline]
    fn supports_live_uast_hooks(&self) -> bool {
        true
    }

    fn parse_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let li = LineIndex::new(ctx.source);
        let mut arena = UastArena::with_capacity(64);
        let mut doc_children = Vec::new();

        if let Ok(Value::Sequence(items)) = serde_yaml::from_str::<Value>(ctx.source) {
            for item in &items {
                let Some(map) = item.as_mapping() else {
                    continue;
                };
                if let Some(hosts) = map.get("hosts").and_then(Value::as_str) {
                    let play_name = map
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(hosts);
                    let (mut name_slice, span) = li.find_slice(ctx.source, play_name, 0);
                    if name_slice.is_empty() {
                        name_slice = arena.intern_str(play_name);
                    }
                    let hint = span.start_byte as usize;

                    let mut anns = vec![make_tag_ann(&mut arena, span, "ansible:play", &[hosts])];
                    if let Some(roles) = map.get("roles").and_then(Value::as_sequence) {
                        for r in roles {
                            let rname = r
                                .as_str()
                                .or_else(|| r.get("role").and_then(Value::as_str))
                                .or_else(|| r.get("name").and_then(Value::as_str));
                            if let Some(rn) = rname {
                                anns.push(make_tag_ann(
                                    &mut arena,
                                    span,
                                    "ansible:role_ref",
                                    &[rn],
                                ));
                                let (r_slice, r_span) = li.find_slice(ctx.source, rn, hint);
                                doc_children.push(arena.alloc(
                                    r_span,
                                    NodePayload::ImportDeclaration {
                                        source: r_slice,
                                        alias: SourceSlice::EMPTY,
                                        modifiers: SyntaxModifiers::NONE,
                                        is_reexport: false,
                                        is_wildcard: false,
                                        specifiers: NodeRange::EMPTY,
                                    },
                                ));
                            }
                        }
                    }

                    let mut task_nodes = Vec::new();
                    for key in ["pre_tasks", "tasks", "post_tasks", "handlers"] {
                        if let Some(tasks) = map.get(key).and_then(Value::as_sequence) {
                            lower_tasks(&mut arena, ctx.source, &li, hint, tasks, &mut task_nodes);
                        }
                    }

                    let annotations = arena.push_children(&anns);
                    let members = arena.push_children(&task_nodes);
                    let play_id = arena.alloc(
                        span,
                        NodePayload::TypeDeclaration {
                            kind: TypeSyntaxKind::Struct,
                            name: name_slice,
                            modifiers: SyntaxModifiers::PUBLIC,
                            annotations,
                            base_types: NodeRange::EMPTY,
                            members,
                        },
                    );
                    arena.set_parents(annotations, play_id);
                    arena.set_parents(members, play_id);
                    doc_children.push(play_id);
                } else if map.get("name").is_some()
                    || map.get("include_role").is_some()
                    || map.get("import_role").is_some()
                    || map.get("include_tasks").is_some()
                {
                    lower_tasks(
                        &mut arena,
                        ctx.source,
                        &li,
                        0,
                        std::slice::from_ref(item),
                        &mut doc_children,
                    );
                }
            }
        }

        let range = arena.push_children(&doc_children);
        let root = arena.alloc(li.full_span(), NodePayload::Document { children: range });
        arena.set_parents(range, root);
        arena.root = Some(root);
        Ok((arena, root))
    }
}

fn lower_tasks(
    arena: &mut UastArena,
    src: &str,
    li: &LineIndex,
    hint: usize,
    tasks: &[Value],
    out: &mut Vec<NodeId>,
) {
    for (idx, task) in tasks.iter().enumerate() {
        let Some(map) = task.as_mapping() else {
            continue;
        };
        let task_name_owned;
        let task_name = if let Some(n) = map.get("name").and_then(Value::as_str) {
            n
        } else {
            task_name_owned = format!("task_{idx}");
            &task_name_owned
        };
        let (mut name_slice, span) = li.find_slice(src, task_name, hint);
        if name_slice.is_empty() {
            name_slice = arena.intern_str(task_name);
        }

        let mut anns = vec![make_tag_ann(arena, span, "ansible:task", &[])];
        for inc_key in [
            "include_role",
            "import_role",
            "ansible.builtin.include_role",
            "ansible.builtin.import_role",
        ] {
            if let Some(val) = map.get(inc_key)
                && let Some(rn) = val.get("name").and_then(Value::as_str)
            {
                anns.push(make_tag_ann(arena, span, "ansible:dep", &[rn]));
            }
        }
        for inc_key in [
            "include_tasks",
            "import_tasks",
            "ansible.builtin.include_tasks",
            "ansible.builtin.import_tasks",
        ] {
            if let Some(val) = map.get(inc_key) {
                let target = val
                    .as_str()
                    .or_else(|| val.get("file").and_then(Value::as_str));
                if let Some(t) = target {
                    anns.push(make_tag_ann(arena, span, "ansible:dep", &[t]));
                }
            }
        }

        let annotations = arena.push_children(&anns);
        let fid = arena.alloc(
            span,
            NodePayload::FunctionDeclaration {
                kind: FunctionSyntaxKind::Function,
                name: name_slice,
                receiver_type: SourceSlice::EMPTY,
                modifiers: SyntaxModifiers::PUBLIC,
                annotations,
                parameters: NodeRange::EMPTY,
                return_type: None,
                body: None,
            },
        );
        arena.set_parents(annotations, fid);
        out.push(fid);
    }
}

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
