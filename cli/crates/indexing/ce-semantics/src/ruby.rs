//! Ruby platform semantics bundle (`ce-semantics/src/ruby.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::{NodeId, UastArena};
use rustc_hash::FxHashSet;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, PlatformSemantics,
    SemanticFileContext, SemanticsRegistry, UastExtractOutput, emit_external_service_call, ids,
    normalize_http_route,
};

pub static RUBY_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    relative_import_suffixes: &[".rb"],
    worker_packages: &["sidekiq"],
    ..LanguageSemanticProfile::EMPTY
};

const RAILS_HTTP_VERBS: &[&str] = &["get", "post", "put", "patch", "delete", "match"];
const HTTP_CLIENT_METHODS: &[&str] = &["get", "post", "put", "patch", "delete", "head"];

/// Registers Ruby language semantics (`ruby`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct RubySemantics;

impl PlatformSemantics for RubySemantics {
    fn name(&self) -> &'static str {
        "ruby"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(RubyLangSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RubyLangSemantics;

impl LanguageSemantics for RubyLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("ruby")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &RUBY_SEMANTIC_PROFILE
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        _arena: &UastArena,
        _root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        apply_ruby_uast_semantics(ctx, out);
    }
}

fn apply_ruby_uast_semantics<'a>(
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let project_name = ctx.project_name.unwrap_or(ctx.file_path);

    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut seen_edges: FxHashSet<(String, String, RelationshipKind)> = out
        .parsed
        .edges
        .iter()
        .map(|e| (e.from_id.clone(), e.to_id.clone(), e.kind))
        .collect();

    // 1. ActiveRecord models, ActiveJob, and Sidekiq workers from BaseTypeSites.
    let base_sites: Vec<_> = out.semantics.base_types.clone();
    for bt in &base_sites {
        let base = bt.base_raw;
        if base.ends_with("ApplicationRecord") || base.ends_with("ActiveRecord::Base") {
            let table_name = ruby_model_to_table(bt.type_name);
            let table_id = ids::table_id(&table_name);
            if seen_nodes.insert(table_id.clone()) {
                out.parsed.add_node(
                    ExtractedNode::new(&table_id, NodeKind::Table, table_name.as_str())
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("sql")
                        .with_prop("source", "activerecord"),
                );
            }
            if seen_edges.insert((
                bt.type_id.clone(),
                table_id.clone(),
                RelationshipKind::PersistedIn,
            )) {
                out.parsed.add_edge(ExtractedEdge::new(
                    &bt.type_id,
                    &table_id,
                    RelationshipKind::PersistedIn,
                ));
            }
        } else if base.ends_with("ApplicationJob") || base.ends_with("ActiveJob::Base") {
            emit_ruby_job(
                out,
                ctx.file_path,
                bt.type_name,
                &bt.type_id,
                "activejob",
                bt.line,
                &mut seen_nodes,
                &mut seen_edges,
            );
        } else if base.contains("Sidekiq::Worker") || base.contains("Sidekiq::Job") {
            emit_ruby_job(
                out,
                ctx.file_path,
                bt.type_name,
                &bt.type_id,
                "sidekiq",
                bt.line,
                &mut seen_nodes,
                &mut seen_edges,
            );
        }
    }

    // 2. Rails routes and outbound HTTP client calls from CallSites.
    let calls: Vec<_> = out.semantics.calls.clone();
    for call in &calls {
        let first_str = call
            .args
            .first()
            .and_then(|a| a.string_value.as_deref())
            .map(|s| s.trim_start_matches(':'));

        if call.receiver.is_empty() && RAILS_HTTP_VERBS.contains(&call.method) {
            if let Some(route) = first_str
                && (route.starts_with('/') || ctx.file_path.ends_with("routes.rb"))
            {
                let verb = match call.method {
                    "match" => "ANY",
                    "post" => "POST",
                    "put" => "PUT",
                    "patch" => "PATCH",
                    "delete" => "DELETE",
                    _ => "GET",
                };
                emit_ruby_endpoint(
                    out,
                    ctx.file_path,
                    project_name,
                    verb,
                    route,
                    "rails",
                    &call.enclosing_id,
                    call.line,
                    &mut seen_nodes,
                    &mut seen_edges,
                );
            }
        } else if call.receiver.is_empty()
            && (call.method == "resources" || call.method == "resource")
            && let Some(res_name) = first_str
            && !res_name.is_empty()
        {
            let route = format!("/{res_name}");
            emit_ruby_endpoint(
                out,
                ctx.file_path,
                project_name,
                "ANY",
                &route,
                "rails",
                &call.enclosing_id,
                call.line,
                &mut seen_nodes,
                &mut seen_edges,
            );
        } else if !call.receiver.is_empty()
            && HTTP_CLIENT_METHODS.contains(&call.method)
            && let Some(url) = first_str
            && (url.starts_with("http://") || url.starts_with("https://"))
        {
            emit_external_service_call(
                &mut out.parsed,
                ctx.file_path,
                &call.enclosing_id,
                url,
                &call.method.to_ascii_uppercase(),
                url,
                call.line,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_ruby_endpoint(
    out: &mut UastExtractOutput<'_>,
    file_path: &str,
    project_name: &str,
    verb: &str,
    raw_route: &str,
    framework: &str,
    owner: &str,
    line: u32,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let route = normalize_http_route("", raw_route);
    let ep_id = ids::endpoint_id(project_name, verb, &route);
    let ep_name = format!("{verb} {route}");
    if seen_nodes.insert(ep_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name.as_str())
                .with_path(file_path)
                .with_file_path(file_path)
                .with_language("ruby")
                .with_line_range(line, line)
                .with_prop("http_method", verb)
                .with_prop("route", route.as_str())
                .with_prop("framework", framework),
        );
    }
    if seen_edges.insert((
        owner.to_owned(),
        ep_id.clone(),
        RelationshipKind::ExposesEndpoint,
    )) {
        out.parsed.add_edge(ExtractedEdge::new(
            owner,
            &ep_id,
            RelationshipKind::ExposesEndpoint,
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_ruby_job(
    out: &mut UastExtractOutput<'_>,
    file_path: &str,
    name: &str,
    owner: &str,
    provider: &str,
    line: u32,
    seen_nodes: &mut FxHashSet<String>,
    seen_edges: &mut FxHashSet<(String, String, RelationshipKind)>,
) {
    let job_id = ids::symbol_id(file_path, NodeKind::Job, name);
    if seen_nodes.insert(job_id.clone()) {
        out.parsed.add_node(
            ExtractedNode::new(&job_id, NodeKind::Job, name)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_language("ruby")
                .with_line_range(line, line)
                .with_prop("provider", provider),
        );
    }
    if seen_edges.insert((
        owner.to_owned(),
        job_id.clone(),
        RelationshipKind::Implements,
    )) {
        out.parsed.add_edge(ExtractedEdge::new(
            owner,
            &job_id,
            RelationshipKind::Implements,
        ));
    }
}

fn ruby_model_to_table(pascal: &str) -> String {
    let mut snake = String::with_capacity(pascal.len() + 4);
    for (i, ch) in pascal.chars().enumerate() {
        if ch.is_uppercase() {
            if i > 0 {
                snake.push('_');
            }
            for lc in ch.to_lowercase() {
                snake.push(lc);
            }
        } else {
            snake.push(ch);
        }
    }
    if snake.ends_with('s') {
        snake
    } else if let Some(stem) = snake.strip_suffix('y') {
        format!("{stem}ies")
    } else {
        format!("{snake}s")
    }
}
