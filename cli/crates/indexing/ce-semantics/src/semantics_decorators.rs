//! Decorator / attribute rule execution passes for [`crate::semantics_structural`].

use ce_ontology::RelationshipKind;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::ast_common::emit_external_service_call;
use crate::ir::{ExtractedEdge, ParsedFile};
use crate::semantics::{DeclarativeExtension, DecoratorSite, SemanticContext};
use crate::semantics_structural::{
    DecoratorAction, combine_routes, decorator_arg_by_names, decorator_name_matches,
    effective_route_prefix, emit_decorator_query, emit_entrypoint_node, emit_server_endpoint,
    emit_space_endpoint, emit_topic_edge, ensure_table_node, first_decorator_string,
    join_route_segments, normalize_decorator_name, replace_token_ci,
};

const ROUTE_ARG_NAMES: &[&str] = &["value", "path", "uri"];
const ENTRY_ARG_NAMES: &[&str] = &["name", "value"];

pub(crate) fn apply_decorator_rules(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    decorators: &[DecoratorSite<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    seen_endpoints: &mut FxHashSet<String>,
) {
    if decorators.is_empty() {
        return;
    }

    let mut query_seq: usize = 0;
    let mut type_idx =
        collect_type_prefixes_and_explicit_tables(extensions, active, decorators, ctx, pf, seen_tables);

    apply_type_level_decorator_actions(
        extensions,
        active,
        decorators,
        ctx,
        pf,
        seen_tables,
        seen_endpoints,
        &mut type_idx.explicit_table_targets,
        &mut query_seq,
    );

    let consumed_sites = apply_external_http_decorators(
        extensions,
        active,
        decorators,
        &type_idx.class_prefixes,
        ctx,
        pf,
    );

    apply_method_level_decorators(
        extensions,
        active,
        decorators,
        &type_idx.class_prefixes,
        &type_idx.external_client_types,
        &consumed_sites,
        ctx,
        pf,
        seen_tables,
        seen_endpoints,
        &mut query_seq,
    );
}

struct TypeDecoratorIndex {
    class_prefixes: FxHashMap<String, String>,
    explicit_table_targets: FxHashSet<String>,
    external_client_types: FxHashMap<String, (String, String)>,
}

fn collect_type_prefixes_and_explicit_tables(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    decorators: &[DecoratorSite<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
) -> TypeDecoratorIndex {
    let mut class_prefixes: FxHashMap<String, String> = FxHashMap::default();
    let mut explicit_table_targets: FxHashSet<String> = FxHashSet::default();
    let mut external_client_types: FxHashMap<String, (String, String)> = FxHashMap::default();

    for dec in decorators {
        if !dec.is_type_level {
            continue;
        }
        let simple = normalize_decorator_name(dec.name);
        for (ext_idx, ext) in extensions.iter().enumerate() {
            for rule in ext.decorator_rules {
                if (rule.require_import && !active[ext_idx])
                    || !rule.is_type_level
                    || !decorator_name_matches(rule.names, dec.name, simple)
                {
                    continue;
                }
                match rule.action {
                    DecoratorAction::RoutePrefix {
                        strip_type_suffix,
                        type_token,
                    } => {
                        if let Some(raw_route) = decorator_arg_by_names(dec, ROUTE_ARG_NAMES) {
                            let stem = if !strip_type_suffix.is_empty() {
                                dec.target_name
                                    .strip_suffix(strip_type_suffix)
                                    .unwrap_or(&dec.target_name)
                            } else {
                                &dec.target_name
                            };
                            let resolved = if !type_token.is_empty() {
                                replace_token_ci(raw_route, type_token, stem)
                            } else {
                                raw_route.to_owned()
                            };
                            class_prefixes
                                .entry(dec.target_id.clone())
                                .or_insert(resolved);
                        }
                    }
                    DecoratorAction::EntityTable { arg_names } => {
                        if let Some(tbl) = decorator_arg_by_names(dec, arg_names)
                            && !tbl.is_empty()
                        {
                            explicit_table_targets.insert(dec.target_id.clone());
                            let tbl_id = ensure_table_node(pf, seen_tables, ctx.file_path, tbl);
                            pf.add_edge(ExtractedEdge::new(
                                &dec.target_id,
                                &tbl_id,
                                RelationshipKind::PersistedIn,
                            ));
                        }
                    }
                    DecoratorAction::NamedExternalClient {
                        service_arg_names,
                        url_arg_names,
                        ..
                    } => {
                        let svc = decorator_arg_by_names(dec, service_arg_names)
                            .filter(|s| !s.is_empty())
                            .unwrap_or(&dec.target_name);
                        let url = decorator_arg_by_names(dec, url_arg_names).unwrap_or("");
                        external_client_types
                            .entry(dec.target_id.clone())
                            .or_insert_with(|| (svc.to_owned(), url.to_owned()));
                    }
                    _ => {}
                }
            }
        }
    }
    TypeDecoratorIndex {
        class_prefixes,
        explicit_table_targets,
        external_client_types,
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_type_level_decorator_actions(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    decorators: &[DecoratorSite<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    seen_endpoints: &mut FxHashSet<String>,
    explicit_table_targets: &mut FxHashSet<String>,
    query_seq: &mut usize,
) {
    for dec in decorators {
        if !dec.is_type_level {
            continue;
        }
        let simple = normalize_decorator_name(dec.name);
        for (ext_idx, ext) in extensions.iter().enumerate() {
            for rule in ext.decorator_rules {
                if (rule.require_import && !active[ext_idx])
                    || !rule.is_type_level
                    || !decorator_name_matches(rule.names, dec.name, simple)
                {
                    continue;
                }
                dispatch_single_type_decorator(
                    rule.action,
                    dec,
                    ctx,
                    pf,
                    seen_tables,
                    seen_endpoints,
                    explicit_table_targets,
                    query_seq,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_single_type_decorator(
    action: DecoratorAction,
    dec: &DecoratorSite<'_>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    seen_endpoints: &mut FxHashSet<String>,
    explicit_table_targets: &mut FxHashSet<String>,
    query_seq: &mut usize,
) {
    match action {
        DecoratorAction::EntityTable { .. } => {
            if !explicit_table_targets.contains(&dec.target_id) && !dec.target_name.is_empty() {
                explicit_table_targets.insert(dec.target_id.clone());
                let tbl_id = ensure_table_node(pf, seen_tables, ctx.file_path, &dec.target_name);
                pf.add_edge(ExtractedEdge::new(
                    &dec.target_id,
                    &tbl_id,
                    RelationshipKind::PersistedIn,
                ));
            }
        }
        DecoratorAction::NamedExternalClient {
            http_method,
            service_arg_names,
            url_arg_names,
        } => {
            let svc = decorator_arg_by_names(dec, service_arg_names)
                .filter(|s| !s.is_empty())
                .unwrap_or(&dec.target_name);
            let url = decorator_arg_by_names(dec, url_arg_names).unwrap_or("");
            emit_external_service_call(
                pf,
                ctx.file_path,
                &dec.target_id,
                svc,
                http_method,
                url,
                dec.line,
            );
        }
        DecoratorAction::MessagingTopic {
            broker,
            arg_names,
            default_topic,
            is_publish,
            ..
        } => {
            let explicit_arg = decorator_arg_by_names(dec, arg_names).filter(|s| !s.is_empty());
            if ce_ontology::BrokerKind::is_in_process_label(broker) {
                if let Some(msg_name) = explicit_arg {
                    emit_topic_edge(pf, &dec.target_id, broker, msg_name, is_publish, dec.line);
                }
            } else {
                let topic = explicit_arg.unwrap_or(default_topic);
                emit_topic_edge(pf, &dec.target_id, broker, topic, is_publish, dec.line);
            }
        }
        DecoratorAction::SqlQuery { arg_names } => {
            if let Some(sql) = decorator_arg_by_names(dec, arg_names).filter(|s| !s.is_empty()) {
                *query_seq += 1;
                emit_decorator_query(
                    pf,
                    seen_tables,
                    ctx.file_path,
                    &dec.target_id,
                    &dec.target_name,
                    sql,
                    dec.line,
                    *query_seq,
                );
            }
        }
        DecoratorAction::EntryPoint { kind, label_prefix } => {
            let target = decorator_arg_by_names(dec, ENTRY_ARG_NAMES)
                .filter(|s| !s.is_empty())
                .unwrap_or(&dec.target_name);
            let label = format!("{label_prefix}:{target}");
            emit_entrypoint_node(
                pf,
                ctx.project_name,
                ctx.file_path,
                kind,
                target,
                &label,
                &dec.target_id,
                dec.line,
            );
        }
        DecoratorAction::TypedEndpoint {
            http_method,
            protocol,
            framework,
            arg_names,
            ..
        } => {
            if let Some(raw_route) =
                decorator_arg_by_names(dec, arg_names).filter(|s| !s.is_empty())
            {
                let route = combine_routes(None, raw_route, &dec.target_name, "");
                emit_space_endpoint(
                    pf,
                    seen_endpoints,
                    ctx.project_name,
                    ctx.file_path,
                    &dec.target_id,
                    None,
                    http_method,
                    &route,
                    dec.line,
                    framework,
                    protocol,
                );
            }
        }
        _ => {}
    }
}

fn apply_external_http_decorators(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    decorators: &[DecoratorSite<'_>],
    class_prefixes: &FxHashMap<String, String>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
) -> FxHashSet<(String, u32)> {
    let mut consumed_sites: FxHashSet<(String, u32)> = FxHashSet::default();
    for dec in decorators {
        if dec.is_type_level {
            continue;
        }
        let simple = normalize_decorator_name(dec.name);
        for (ext_idx, ext) in extensions.iter().enumerate() {
            for rule in ext.decorator_rules {
                if (rule.require_import && !active[ext_idx])
                    || rule.is_type_level
                    || !decorator_name_matches(rule.names, dec.name, simple)
                {
                    continue;
                }
                if let DecoratorAction::ExternalHttpCall {
                    http_method,
                    service_prefix,
                } = rule.action
                {
                    let sub_route = first_decorator_string(dec).unwrap_or("");
                    let prefix = effective_route_prefix(dec, class_prefixes);
                    let full_route = combine_routes(prefix, sub_route, &dec.target_name, "");
                    let svc_name = format!("{service_prefix}:{full_route}");
                    emit_external_service_call(
                        pf,
                        ctx.file_path,
                        &dec.target_id,
                        &svc_name,
                        http_method,
                        &full_route,
                        dec.line,
                    );
                    consumed_sites.insert((dec.target_id.clone(), dec.line));
                }
            }
        }
    }
    consumed_sites
}

#[allow(clippy::too_many_arguments)]
fn apply_method_level_decorators(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    decorators: &[DecoratorSite<'_>],
    class_prefixes: &FxHashMap<String, String>,
    external_client_types: &FxHashMap<String, (String, String)>,
    consumed_sites: &FxHashSet<(String, u32)>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    seen_endpoints: &mut FxHashSet<String>,
    query_seq: &mut usize,
) {
    let mut method_route_overrides: FxHashMap<&str, &str> = FxHashMap::default();
    let mut methods_with_explicit_verb: FxHashSet<&str> = FxHashSet::default();
    for dec in decorators {
        if dec.is_type_level || consumed_sites.contains(&(dec.target_id.clone(), dec.line)) {
            continue;
        }
        let simple = normalize_decorator_name(dec.name);
        for (ext_idx, ext) in extensions.iter().enumerate() {
            for rule in ext.decorator_rules {
                if (rule.require_import && !active[ext_idx])
                    || rule.is_type_level
                    || !decorator_name_matches(rule.names, dec.name, simple)
                {
                    continue;
                }
                if let DecoratorAction::ServerEndpoint { http_method, .. } = rule.action {
                    if http_method == "ANY" {
                        if let Some(route_str) = first_decorator_string(dec)
                            && !route_str.is_empty()
                        {
                            method_route_overrides
                                .entry(dec.target_id.as_str())
                                .or_insert(route_str);
                        }
                    } else {
                        methods_with_explicit_verb.insert(dec.target_id.as_str());
                    }
                }
            }
        }
    }

    for dec in decorators {
        if dec.is_type_level || consumed_sites.contains(&(dec.target_id.clone(), dec.line)) {
            continue;
        }
        let simple = normalize_decorator_name(dec.name);
        for (ext_idx, ext) in extensions.iter().enumerate() {
            for rule in ext.decorator_rules {
                if (rule.require_import && !active[ext_idx])
                    || rule.is_type_level
                    || !decorator_name_matches(rule.names, dec.name, simple)
                {
                    continue;
                }
                dispatch_single_method_decorator(
                    rule.action,
                    dec,
                    class_prefixes,
                    external_client_types,
                    &method_route_overrides,
                    &methods_with_explicit_verb,
                    ctx,
                    pf,
                    seen_tables,
                    seen_endpoints,
                    query_seq,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_single_method_decorator(
    action: DecoratorAction,
    dec: &DecoratorSite<'_>,
    class_prefixes: &FxHashMap<String, String>,
    external_client_types: &FxHashMap<String, (String, String)>,
    method_route_overrides: &FxHashMap<&str, &str>,
    methods_with_explicit_verb: &FxHashSet<&str>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    seen_endpoints: &mut FxHashSet<String>,
    query_seq: &mut usize,
) {
    match action {
        DecoratorAction::ServerEndpoint {
            http_method,
            framework,
            action_token,
            route_prefix_literal,
            default_arg_fallback,
        } => {
            if http_method == "ANY" && methods_with_explicit_verb.contains(dec.target_id.as_str()) {
                return;
            }
            let full_route = if !route_prefix_literal.is_empty() {
                let arg = first_decorator_string(dec)
                    .or(default_arg_fallback)
                    .unwrap_or(&dec.target_name);
                format!("{route_prefix_literal}{arg}")
            } else {
                let sub_route = first_decorator_string(dec)
                    .filter(|s| !s.is_empty())
                    .or_else(|| method_route_overrides.get(dec.target_id.as_str()).copied())
                    .unwrap_or("");
                let prefix = effective_route_prefix(dec, class_prefixes);
                combine_method_routes(prefix, sub_route, &dec.target_name, action_token)
            };
            if let Some((svc_name, base_url)) = external_client_types.get(&dec.owner_id) {
                let target_url = compose_client_route_url(svc_name, base_url, &full_route);
                emit_external_service_call(
                    pf,
                    ctx.file_path,
                    &dec.target_id,
                    svc_name,
                    http_method,
                    &target_url,
                    dec.line,
                );
                return;
            }
            let owner = if dec.owner_id.is_empty() {
                &dec.target_id
            } else {
                &dec.owner_id
            };
            emit_server_endpoint(
                pf,
                seen_endpoints,
                ctx.project_name,
                ctx.file_path,
                owner,
                Some(&dec.target_id),
                http_method,
                &full_route,
                dec.line,
                framework,
            );
        }
        DecoratorAction::TypedEndpoint {
            http_method,
            protocol,
            framework,
            arg_names,
            join_with_class_prefix,
            fallback_to_target_name,
            leading_slash_for_fallback,
        } => {
            let full_route = resolve_typed_endpoint_route(
                dec,
                class_prefixes,
                arg_names,
                join_with_class_prefix,
                fallback_to_target_name,
                leading_slash_for_fallback,
            );
            if !full_route.is_empty() {
                if let Some((svc_name, base_url)) = external_client_types.get(&dec.owner_id) {
                    let target_url = compose_client_route_url(svc_name, base_url, &full_route);
                    emit_external_service_call(
                        pf,
                        ctx.file_path,
                        &dec.target_id,
                        svc_name,
                        http_method,
                        &target_url,
                        dec.line,
                    );
                    return;
                }
                let owner = if dec.owner_id.is_empty() {
                    &dec.target_id
                } else {
                    &dec.owner_id
                };
                emit_space_endpoint(
                    pf,
                    seen_endpoints,
                    ctx.project_name,
                    ctx.file_path,
                    owner,
                    Some(&dec.target_id),
                    http_method,
                    &full_route,
                    dec.line,
                    framework,
                    protocol,
                );
            }
        }
        DecoratorAction::SqlQuery { arg_names } => {
            if let Some(sql) = decorator_arg_by_names(dec, arg_names).filter(|s| !s.is_empty()) {
                *query_seq += 1;
                emit_decorator_query(
                    pf,
                    seen_tables,
                    ctx.file_path,
                    &dec.target_id,
                    &dec.target_name,
                    sql,
                    dec.line,
                    *query_seq,
                );
            }
        }
        DecoratorAction::MessagingTopic {
            broker,
            arg_names,
            default_topic,
            is_publish,
            emit_entrypoint,
        } => {
            emit_method_messaging_decorator(
                dec,
                ctx,
                pf,
                broker,
                arg_names,
                default_topic,
                is_publish,
                emit_entrypoint,
            );
        }
        DecoratorAction::EntryPoint { kind, label_prefix } => {
            let target = decorator_arg_by_names(dec, ENTRY_ARG_NAMES)
                .filter(|s| !s.is_empty())
                .unwrap_or(&dec.target_name);
            let label = format!("{label_prefix}:{target}");
            emit_entrypoint_node(
                pf,
                ctx.project_name,
                ctx.file_path,
                kind,
                target,
                &label,
                &dec.target_id,
                dec.line,
            );
        }
        DecoratorAction::NamedExternalClient {
            http_method,
            service_arg_names,
            url_arg_names,
        } => {
            let svc = decorator_arg_by_names(dec, service_arg_names)
                .filter(|s| !s.is_empty())
                .unwrap_or(&dec.target_name);
            let url = decorator_arg_by_names(dec, url_arg_names).unwrap_or("");
            emit_external_service_call(
                pf,
                ctx.file_path,
                &dec.target_id,
                svc,
                http_method,
                url,
                dec.line,
            );
        }
        _ => {}
    }
}

#[inline]
fn has_http_scheme(s: &str) -> bool {
    const SCHEMES: &[&str] = &["http://", "https://"];
    SCHEMES.iter().any(|p| s.starts_with(p))
}

fn compose_client_route_url(svc_name: &str, base_url: &str, route: &str) -> String {
    let trimmed_base = base_url.trim().trim_end_matches('/');
    let trimmed_route = route.trim();
    if has_http_scheme(trimmed_route) {
        return trimmed_route.to_owned();
    }
    let root = if has_http_scheme(trimmed_base) {
        trimmed_base.to_owned()
    } else {
        format!("http://{svc_name}")
    };
    if trimmed_route.is_empty() || trimmed_route == "/" {
        root
    } else if trimmed_route.starts_with('/') {
        format!("{root}{trimmed_route}")
    } else {
        format!("{root}/{trimmed_route}")
    }
}

fn strip_async_action_suffix(name: &str) -> &str {
    if name.len() > 5 && name.ends_with("Async") {
        &name[..name.len() - 5]
    } else {
        name
    }
}

fn combine_method_routes(
    prefix: Option<&str>,
    sub_route: &str,
    target_name: &str,
    action_token: &str,
) -> String {
    let action_stem = strip_async_action_suffix(target_name);
    let resolved_prefix = prefix.map(|p| {
        if !action_token.is_empty()
            && p.to_ascii_lowercase()
                .contains(&action_token.to_ascii_lowercase())
        {
            std::borrow::Cow::Owned(replace_token_ci(p, action_token, action_stem))
        } else {
            std::borrow::Cow::Borrowed(p)
        }
    });
    combine_routes(
        resolved_prefix.as_deref(),
        sub_route,
        action_stem,
        action_token,
    )
}

fn resolve_typed_endpoint_route(
    dec: &DecoratorSite<'_>,
    class_prefixes: &FxHashMap<String, String>,
    arg_names: &[&str],
    join_with_class_prefix: bool,
    fallback_to_target_name: bool,
    leading_slash_for_fallback: bool,
) -> String {
    let raw_arg = decorator_arg_by_names(dec, arg_names).unwrap_or("");
    if join_with_class_prefix {
        let prefix = effective_route_prefix(dec, class_prefixes);
        join_route_segments(prefix, raw_arg)
    } else if !raw_arg.is_empty() {
        if leading_slash_for_fallback && !raw_arg.starts_with('/') {
            format!("/{raw_arg}")
        } else {
            raw_arg.to_owned()
        }
    } else if fallback_to_target_name {
        if leading_slash_for_fallback {
            format!("/{}", dec.target_name)
        } else {
            dec.target_name.clone()
        }
    } else {
        String::new()
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_method_messaging_decorator(
    dec: &DecoratorSite<'_>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    broker: &str,
    arg_names: &[&str],
    default_topic: &str,
    is_publish: bool,
    emit_entrypoint: bool,
) {
    let explicit_arg = decorator_arg_by_names(dec, arg_names).filter(|s| !s.is_empty());
    let topic = if ce_ontology::BrokerKind::is_in_process_label(broker) {
        let Some(msg_name) = explicit_arg else {
            return;
        };
        msg_name
    } else {
        let fallback = if default_topic.is_empty() {
            dec.target_name.as_str()
        } else {
            default_topic
        };
        explicit_arg.unwrap_or(fallback)
    };
    emit_topic_edge(pf, &dec.target_id, broker, topic, is_publish, dec.line);
    if emit_entrypoint && !is_publish {
        let ep_label = if default_topic.is_empty() {
            format!("Task:{topic}")
        } else {
            format!("{broker}:{topic}")
        };
        emit_entrypoint_node(
            pf,
            ctx.project_name,
            ctx.file_path,
            broker,
            topic,
            &ep_label,
            &dec.target_id,
            dec.line,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semantics::CallArg;
    use ce_ontology::NodeKind;

    #[test]
    fn aspnet_method_route_composes_with_http_verb_without_spurious_any() {
        let reg = crate::dotnet::csharp_extension_registry();
        let imports = vec!["Microsoft.AspNetCore.Mvc".to_owned()];
        let ctx = SemanticContext {
            file_path: "Controllers/DbTimeController.cs",
            project_name: "sample",
            imports: &imports,
            project_packages: &[],
            produced_packages: &[],
            is_test: false,
        };
        let active: Vec<bool> = reg
            .extensions()
            .iter()
            .map(|e| e.is_built_in || ctx.matches_any_pattern(e.supported_patterns))
            .collect();
        let decorators = vec![
            DecoratorSite {
                name: "HttpGet",
                args: vec![],
                line: 20,
                owner_id: "type:DbTimeController".to_owned(),
                target_id: "fn:Get".to_owned(),
                target_name: "Get".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: false,
            },
            DecoratorSite {
                name: "Route",
                args: vec![CallArg {
                    raw: "\"api/dbtime\"",
                    string_value: Some("api/dbtime".to_owned()),
                    is_numeric: false,
                }],
                line: 21,
                owner_id: "type:DbTimeController".to_owned(),
                target_id: "fn:Get".to_owned(),
                target_name: "Get".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: false,
            },
            DecoratorSite {
                name: "HttpDelete",
                args: vec![],
                line: 31,
                owner_id: "type:DbTimeController".to_owned(),
                target_id: "fn:DeleteFromCache".to_owned(),
                target_name: "DeleteFromCache".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: false,
            },
            DecoratorSite {
                name: "Route",
                args: vec![CallArg {
                    raw: "\"api/dbtime\"",
                    string_value: Some("api/dbtime".to_owned()),
                    is_numeric: false,
                }],
                line: 32,
                owner_id: "type:DbTimeController".to_owned(),
                target_id: "fn:DeleteFromCache".to_owned(),
                target_name: "DeleteFromCache".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: false,
            },
            // Standalone [Route] with no [Http*] should still emit ANY
            DecoratorSite {
                name: "Route",
                args: vec![CallArg {
                    raw: "\"api/health\"",
                    string_value: Some("api/health".to_owned()),
                    is_numeric: false,
                }],
                line: 40,
                owner_id: "type:DbTimeController".to_owned(),
                target_id: "fn:Health".to_owned(),
                target_name: "Health".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: false,
            },
        ];
        let mut pf = ParsedFile::new("Controllers/DbTimeController.cs", "csharp");
        let mut seen_tables = FxHashSet::default();
        let mut seen_endpoints = FxHashSet::default();
        apply_decorator_rules(
            reg.extensions(),
            &active,
            &decorators,
            &ctx,
            &mut pf,
            &mut seen_tables,
            &mut seen_endpoints,
        );
        let mut eps: Vec<String> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.clone())
            .collect();
        eps.sort();
        assert_eq!(eps, vec!["ANY:/api/health", "DELETE:/api/dbtime", "GET:/api/dbtime"]);
    }

    #[test]
    fn aspnet_bare_http_get_binds_controller_route_and_action_token_strips_async() {
        let reg = crate::dotnet::csharp_extension_registry();
        let imports = vec!["Microsoft.AspNetCore.Mvc".to_owned()];
        let ctx = SemanticContext {
            file_path: "Controllers/GameController.cs",
            project_name: "sample",
            imports: &imports,
            project_packages: &[],
            produced_packages: &[],
            is_test: false,
        };
        let active: Vec<bool> = reg
            .extensions()
            .iter()
            .map(|e| e.is_built_in || ctx.matches_any_pattern(e.supported_patterns))
            .collect();
        let decorators = vec![
            DecoratorSite {
                name: "Route",
                args: vec![CallArg {
                    raw: "\"api/[controller]\"",
                    string_value: Some("api/[controller]".to_owned()),
                    is_numeric: false,
                }],
                line: 10,
                owner_id: "type:GameController".to_owned(),
                target_id: "type:GameController".to_owned(),
                target_name: "GameController".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: true,
            },
            DecoratorSite {
                name: "HttpPost",
                args: vec![CallArg {
                    raw: "\"connect\"",
                    string_value: Some("connect".to_owned()),
                    is_numeric: false,
                }],
                line: 13,
                owner_id: "type:GameController".to_owned(),
                target_id: "fn:SessionConnectAsync".to_owned(),
                target_name: "SessionConnectAsync".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: false,
            },
            DecoratorSite {
                name: "HttpGet",
                args: vec![],
                line: 16,
                owner_id: "type:GameController".to_owned(),
                target_id: "fn:PlayAsync".to_owned(),
                target_name: "PlayAsync".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: false,
            },
            DecoratorSite {
                name: "Route",
                args: vec![CallArg {
                    raw: "\"api/[controller]/[action]\"",
                    string_value: Some("api/[controller]/[action]".to_owned()),
                    is_numeric: false,
                }],
                line: 20,
                owner_id: "type:OrdersController".to_owned(),
                target_id: "type:OrdersController".to_owned(),
                target_name: "OrdersController".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: true,
            },
            DecoratorSite {
                name: "HttpPost",
                args: vec![],
                line: 23,
                owner_id: "type:OrdersController".to_owned(),
                target_id: "fn:CreateAsync".to_owned(),
                target_name: "CreateAsync".to_owned(),
                class_route_prefix: String::new(),
                is_type_level: false,
            },
        ];
        let mut pf = ParsedFile::new("Controllers/GameController.cs", "csharp");
        let mut seen_tables = FxHashSet::default();
        let mut seen_endpoints = FxHashSet::default();
        apply_decorator_rules(
            reg.extensions(),
            &active,
            &decorators,
            &ctx,
            &mut pf,
            &mut seen_tables,
            &mut seen_endpoints,
        );
        let mut eps: Vec<String> = pf
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Endpoint)
            .map(|n| n.name.clone())
            .collect();
        eps.sort();
        assert_eq!(
            eps,
            vec![
                "GET:/api/Game",
                "POST:/api/Game/connect",
                "POST:/api/Orders/Create",
            ]
        );
    }
}
