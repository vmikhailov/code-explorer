//! Stage 5.6d: Authorization `Policy` guards, scheduled `Job`s, and `CloudService` hosting links.

use ce_ontology::{EdgeData, GraphNode, JobProps, NodeData, NodeKind, PolicyProps, RelationshipKind};

use crate::ids;
use crate::passes::{GraphPass, PassContext, PassStats};

pub struct JobsPoliciesPass;

impl GraphPass for JobsPoliciesPass {
    fn name(&self) -> &'static str {
        "5.6d_jobs_policies"
    }

    fn run(&self, ctx: &mut PassContext<'_>) -> PassStats {
        let mut stats = PassStats::default();

        // 1. Authorization policies on `Type` and `Function` declarations.
        for kind in [NodeKind::Type, NodeKind::Function] {
            let indices = ctx.graph.collect_kind(kind);
            for idx in indices {
                let (attrs, lang) = match ctx.graph.data(idx) {
                    NodeData::Type(tp) => (tp.attributes.clone(), tp.language.clone()),
                    NodeData::Function(fp) => (fp.attributes.clone(), fp.language.clone()),
                    _ => continue,
                };
                let profile = ctx
                    .semantics
                    .profile_for_language(lang.as_deref().unwrap_or(""));
                for attr in attrs {
                    let short = attr.rsplit(['.', ':']).next().unwrap_or(&attr).trim();
                    let clean = short.strip_suffix("Attribute").unwrap_or(short);
                    if profile
                        .auth_annotations
                        .iter()
                        .any(|a| a.eq_ignore_ascii_case(clean))
                    {
                        let (pidx, inserted) = ctx.graph.add_node_or_get(GraphNode::new(
                            ids::policy_id("auth", clean),
                            clean,
                            NodeData::Policy(PolicyProps {
                                kind: "authorization".to_owned(),
                                expression: Some(attr.clone()),
                            }),
                        ));
                        if inserted {
                            stats.nodes_added += 1;
                        }
                        if ctx
                            .graph
                            .add_edge(idx, pidx, RelationshipKind::GuardedBy, EdgeData::None)
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                    }

                    if kind == NodeKind::Function
                        && profile
                            .job_annotations
                            .iter()
                            .any(|j| j.eq_ignore_ascii_case(clean))
                    {
                        let (proj_key, line, fn_name, file_path) = match ctx.graph.data(idx) {
                            NodeData::Function(fp) => (
                                fp.project_name.as_deref().unwrap_or("default").to_owned(),
                                fp.start_line,
                                ctx.graph.node(idx).name.clone(),
                                ctx.graph.node(idx).file_path.clone(),
                            ),
                            _ => continue,
                        };
                        let mut jnode = GraphNode::new(
                            ids::job_id(&proj_key, &fn_name, line),
                            fn_name,
                            NodeData::Job(JobProps {
                                schedule: None,
                                framework: Some(clean.to_owned()),
                                line,
                            }),
                        );
                        jnode.file_path = file_path;
                        let (jidx, inserted) = ctx.graph.add_node_or_get(jnode);
                        if inserted {
                            stats.nodes_added += 1;
                        }
                        if ctx
                            .graph
                            .add_edge(jidx, idx, RelationshipKind::Triggers, EdgeData::None)
                            .is_some()
                        {
                            stats.edges_added += 1;
                        }
                    }
                }
            }
        }

        // 2. Connect projects to owned `CloudService` / `Container` / `CloudResource` hosting nodes.
        for cidx in ctx.graph.collect_kind(NodeKind::CloudService) {
            if let Some(pidx) = ctx.graph.owner_project(cidx)
                && ctx
                    .graph
                    .add_edge(pidx, cidx, RelationshipKind::HostedIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }
        for cidx in ctx.graph.collect_kind(NodeKind::Container) {
            if let Some(pidx) = ctx.graph.owner_project(cidx)
                && ctx
                    .graph
                    .add_edge(pidx, cidx, RelationshipKind::HostedIn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }
        for ridx in ctx.graph.collect_kind(NodeKind::CloudResource) {
            if let Some(pidx) = ctx.graph.owner_project(ridx)
                && ctx
                    .graph
                    .add_edge(pidx, ridx, RelationshipKind::DependsOn, EdgeData::None)
                    .is_some()
            {
                stats.edges_added += 1;
            }
        }

        // 3. Synthesize message-driven `Topic -[:TRIGGERS]-> subscriber` edges for `SubscribesTo`.
        let topics = ctx.graph.collect_kind(NodeKind::Topic);
        for tidx in topics {
            let subscribers: Vec<_> = ctx
                .graph
                .in_edges(tidx)
                .filter(|e| e.kind == RelationshipKind::SubscribesTo)
                .map(|e| e.from)
                .collect();
            for sub in subscribers {
                if ctx
                    .graph
                    .add_edge(tidx, sub, RelationshipKind::Triggers, EdgeData::None)
                    .is_some()
                {
                    stats.edges_added += 1;
                }
            }
        }

        stats
    }
}
