//! Structural declarative semantic rules for [`crate::semantics::ExtensionRegistry`].
//!
//! Extends the library/framework extension contract beyond flat call-sites so language parsers
//! never need to hardcode ORM (`DbSet<T>`), web framework (`[HttpGet]`, `[Route]`), cloud
//! function (`[Function]`), messaging handler (`IConsumer<T>`, `IRequestHandler<T>`), or
//! GraphQL resolver conventions inside CST walkers.

use ce_ontology::{NodeKind, RelationshipKind};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::ids;
use crate::ir::{ExtractedEdge, ExtractedNode, ParsedFile};
use crate::semantics::{CallSite, DeclarativeExtension, DecoratorSite, SemanticContext};
use crate::sql::{extract_sql_table_ops, looks_like_sql};

/// Lightweight property/field type record collected by any language parser.
#[derive(Debug, Clone)]
pub struct MemberTypeSite<'a> {
    pub parent_id: String,
    pub member_id: String,
    pub member_name: &'a str,
    pub type_raw: &'a str,
    pub line: u32,
}

/// Lightweight base-class / implemented-interface record collected by any language parser.
#[derive(Debug, Clone)]
pub struct BaseTypeSite<'a> {
    pub type_id: String,
    pub type_name: &'a str,
    pub base_raw: &'a str,
    pub base_simple: &'a str,
    pub line: u32,
    pub is_test: bool,
    pub is_interface_decl: bool,
}

/// Lightweight method declaration record for convention-based frameworks (e.g. GraphQL resolvers).
#[derive(Debug, Clone)]
pub struct MethodSite<'a> {
    pub owner_id: String,
    pub owner_type_name: String,
    pub method_id: String,
    pub method_name: &'a str,
    pub visibility: &'a str,
    pub line: u32,
    pub is_test: bool,
}

/// All semantic sites extracted from a single file for [`crate::semantics::ExtensionRegistry::apply`].
#[derive(Debug, Default)]
pub struct FileSemantics<'a> {
    pub calls: Vec<CallSite<'a>>,
    pub decorators: Vec<DecoratorSite<'a>>,
    pub member_types: Vec<MemberTypeSite<'a>>,
    pub base_types: Vec<BaseTypeSite<'a>>,
    pub methods: Vec<MethodSite<'a>>,
}

/// Declarative rule matching ORM entity-set properties (`DbSet<T>`, `Repository<T>`) and
/// chained entity-set data access calls (`_db.Orders.FirstOrDefaultAsync()`, `_db.Orders.Add(...)`).
#[derive(Debug, Clone)]
pub struct EntitySetRule {
    pub wrapper_types: &'static [&'static str],
    pub context_receiver_hints: &'static [&'static str],
    pub ignored_props: &'static [&'static str],
    pub write_methods: &'static [&'static str],
    pub read_methods: &'static [&'static str],
    pub require_import: bool,
}

/// Semantic effect emitted when a [`BaseTypeRule`] matches a type's base class or interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseTypeTarget {
    ConsumesTopic {
        broker: &'static str,
        use_type_name_if_no_generic: bool,
    },
    CqrsEndpoint {
        framework: &'static str,
        protocol: &'static str,
        default_prefix: &'static str,
        base_name_prefixes: &'static [(&'static str, &'static str)],
        type_suffix_prefixes: &'static [(&'static str, &'static str)],
    },
    /// Emits a `Table` node from either the first generic type argument (`JpaRepository<Entity, ID>`),
    /// a constructor string literal (`Table("users")`), or the declaring type's own name (`RealmObject`).
    EntityTable {
        use_first_generic_arg: bool,
        rel_kind: RelationshipKind,
    },
    /// Emits an RPC / GraphQL service endpoint for the type (and optionally for its methods).
    RpcService {
        suffix_match: bool,
        strip_suffix: &'static str,
        verb: &'static str,
        framework: &'static str,
        emit_method_endpoints: bool,
    },
}

/// Declarative rule matching a type's base class or implemented interface.
#[derive(Debug, Clone)]
pub struct BaseTypeRule {
    pub base_names: &'static [&'static str],
    pub target: BaseTypeTarget,
    pub require_import: bool,
}

/// Semantic effect emitted when a [`DecoratorRule`] matches a class or method attribute/decorator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecoratorAction {
    RoutePrefix {
        strip_type_suffix: &'static str,
        type_token: &'static str,
    },
    ServerEndpoint {
        http_method: &'static str,
        framework: &'static str,
        action_token: &'static str,
        route_prefix_literal: &'static str,
        default_arg_fallback: Option<&'static str>,
    },
    ExternalHttpCall {
        http_method: &'static str,
        service_prefix: &'static str,
    },
    /// Emits a `Table` node (`PersistedIn`) from a named/positional decorator arg or type name.
    EntityTable {
        arg_names: &'static [&'static str],
    },
    /// Emits a `Query` node (`QueriesDb`) and parses inline SQL table ops (`ReadsFrom` / `WritesTo`).
    SqlQuery {
        arg_names: &'static [&'static str],
    },
    /// Emits a `Topic` node (`Consumes` / `Publishes`) and optionally an `EntryPoint`.
    MessagingTopic {
        broker: &'static str,
        arg_names: &'static [&'static str],
        default_topic: &'static str,
        is_publish: bool,
        emit_entrypoint: bool,
    },
    /// Emits an `EntryPoint` node (e.g. `@Scheduled`, `@WorkflowMethod`).
    EntryPoint {
        kind: &'static str,
        label_prefix: &'static str,
    },
    /// Emits a server `Endpoint` formatted with space separator (`"GET /api/orders"`, `"QUERY itemById"`).
    TypedEndpoint {
        http_method: &'static str,
        protocol: &'static str,
        framework: &'static str,
        arg_names: &'static [&'static str],
        join_with_class_prefix: bool,
        fallback_to_target_name: bool,
        leading_slash_for_fallback: bool,
    },
    /// Emits an outbound `ExternalService` call from named service/url decorator args
    /// (e.g. `@FeignClient(name = "billing-service", url = "https://...")`, `@GrpcClient`).
    NamedExternalClient {
        http_method: &'static str,
        service_arg_names: &'static [&'static str],
        url_arg_names: &'static [&'static str],
    },
}

/// Declarative rule matching a class-level or method-level attribute/decorator.
#[derive(Debug, Clone)]
pub struct DecoratorRule {
    pub names: &'static [&'static str],
    pub is_type_level: bool,
    pub action: DecoratorAction,
    pub require_import: bool,
}

/// Declarative rule matching public methods on types whose name ends with a framework suffix
/// (e.g. HotChocolate `*Queries` / `*Mutations` / `*Subscriptions`).
#[derive(Debug, Clone)]
pub struct MethodConventionRule {
    pub type_suffix_verbs: &'static [(&'static str, &'static str)],
    pub required_visibility: &'static str,
    pub framework: &'static str,
}

pub(crate) fn apply_entity_set_members(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    member_types: &[MemberTypeSite<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
) -> FxHashSet<String> {
    let mut known_entity_sets: FxHashSet<String> = FxHashSet::default();
    if member_types.is_empty() {
        return known_entity_sets;
    }

    for member in member_types {
        let Some((outer, inner_entity)) = parse_generic_wrapper(member.type_raw) else {
            continue;
        };
        if is_generic_type_param_name(inner_entity) {
            continue;
        }
        for (ext_idx, ext) in extensions.iter().enumerate() {
            if ext.entity_set_rules.is_empty() {
                continue;
            }
            for rule in ext.entity_set_rules {
                if rule.require_import && !active[ext_idx] {
                    continue;
                }
                if rule.wrapper_types.contains(&outer) {
                    known_entity_sets.insert(member.member_name.to_owned());
                    let tbl_id = ensure_table_node(pf, seen_tables, ctx.file_path, inner_entity);
                    pf.add_edge(ExtractedEdge::new(
                        &member.parent_id,
                        &tbl_id,
                        RelationshipKind::UsesDb,
                    ));
                    pf.add_edge(ExtractedEdge::new(
                        &member.member_id,
                        &tbl_id,
                        RelationshipKind::AccessesTable,
                    ));
                    if !member.member_name.is_empty()
                        && !member.member_name.eq_ignore_ascii_case(inner_entity)
                        && !rule
                            .wrapper_types
                            .iter()
                            .any(|w| w.eq_ignore_ascii_case(member.member_name))
                        && !is_generic_type_param_name(member.member_name)
                    {
                        let set_tbl_id =
                            ensure_table_node(pf, seen_tables, ctx.file_path, member.member_name);
                        pf.add_edge(ExtractedEdge::new(
                            &member.parent_id,
                            &set_tbl_id,
                            RelationshipKind::UsesDb,
                        ));
                        pf.add_edge(ExtractedEdge::new(
                            &member.member_id,
                            &set_tbl_id,
                            RelationshipKind::AccessesTable,
                        ));
                    }
                }
            }
        }
    }
    known_entity_sets
}

pub(crate) fn apply_entity_set_calls(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    calls: &[CallSite<'_>],
    known_entity_sets: &FxHashSet<String>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
) {
    if ctx.is_test || calls.is_empty() {
        return;
    }

    for call in calls {
        if call.receiver.is_empty() {
            continue;
        }
        let Some(dot_pos) = call.receiver.rfind('.') else {
            continue;
        };
        let owner = call.receiver[..dot_pos].trim();
        let owner_ident = owner.rsplit('.').next().unwrap_or(owner).trim();
        let prop = call.receiver[dot_pos + 1..].trim();
        if prop.is_empty()
            || !prop.as_bytes()[0].is_ascii_uppercase()
            || prop.contains('(')
            || prop.contains('[')
        {
            continue;
        }

        'ext_loop: for (ext_idx, ext) in extensions.iter().enumerate() {
            if ext.entity_set_rules.is_empty() {
                continue;
            }
            for rule in ext.entity_set_rules {
                if rule.require_import && !active[ext_idx] {
                    continue;
                }
                let is_write = rule.write_methods.contains(&call.method);
                let is_read = !is_write && rule.read_methods.contains(&call.method);
                if !is_write && !is_read {
                    continue;
                }
                if rule.ignored_props.contains(&prop) {
                    continue;
                }
                let is_known_prop = known_entity_sets.contains(prop);
                let owner_matches =
                    active[ext_idx] && is_context_receiver(owner_ident, rule.context_receiver_hints);
                if !is_known_prop && !owner_matches {
                    continue;
                }
                let tbl_id = ensure_table_node(pf, seen_tables, ctx.file_path, prop);
                let rel = if is_write {
                    RelationshipKind::WritesTo
                } else {
                    RelationshipKind::ReadsFrom
                };
                pf.add_edge(ExtractedEdge::new(&call.enclosing_id, &tbl_id, rel));
                break 'ext_loop;
            }
        }
    }
}

pub(crate) struct RpcServiceInfo {
    pub verb: &'static str,
    pub service_name: String,
    pub framework: &'static str,
}

pub(crate) fn apply_base_type_rules(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    base_types: &[BaseTypeSite<'_>],
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    seen_endpoints: &mut FxHashSet<String>,
) -> FxHashMap<String, RpcServiceInfo> {
    let mut rpc_services: FxHashMap<String, RpcServiceInfo> = FxHashMap::default();
    if base_types.is_empty() {
        return rpc_services;
    }

    for bt in base_types {
        for (ext_idx, ext) in extensions.iter().enumerate() {
            if ext.base_type_rules.is_empty() {
                continue;
            }
            for rule in ext.base_type_rules {
                if rule.require_import && !active[ext_idx] {
                    continue;
                }
                let matched = match rule.target {
                    BaseTypeTarget::RpcService {
                        suffix_match: true, ..
                    } => rule.base_names.iter().any(|suf| bt.base_simple.ends_with(suf)),
                    _ => rule.base_names.contains(&bt.base_simple),
                };
                if !matched {
                    continue;
                }
                match rule.target {
                    BaseTypeTarget::ConsumesTopic {
                        broker,
                        use_type_name_if_no_generic,
                    } => {
                        if bt.is_test || ctx.is_test || bt.is_interface_decl {
                            continue;
                        }
                        let topic_name = extract_first_generic_arg(bt.base_raw).map(str::to_owned).or_else(|| {
                            if use_type_name_if_no_generic {
                                Some(bt.type_name.to_owned())
                            } else {
                                None
                            }
                        });
                        if let Some(topic) = topic_name {
                            let tb = topic.as_bytes();
                            // Reject lowercase primitive type arguments (`bool`, `int`) and
                            // unresolved generic type parameters (`T`, `TCommand`, `TEvent`).
                            let is_generic_or_primitive = tb.len() <= 1
                                || !tb[0].is_ascii_uppercase()
                                || (tb[0] == b'T' && tb[1].is_ascii_uppercase());
                            if is_generic_or_primitive {
                                continue;
                            }
                            crate::semantics_structural::emit_messaging_node(
                                pf,
                                &bt.type_id,
                                broker,
                                &topic,
                                false,
                                None,
                                None,
                                None,
                            );
                        }
                    }
                    BaseTypeTarget::CqrsEndpoint {
                        framework,
                        protocol,
                        default_prefix,
                        base_name_prefixes,
                        type_suffix_prefixes,
                    } => {
                        if bt.is_test || ctx.is_test {
                            continue;
                        }
                        let prefix = base_name_prefixes
                            .iter()
                            .find_map(|(bn, p)| (*bn == bt.base_simple).then_some(*p))
                            .or_else(|| {
                                type_suffix_prefixes
                                    .iter()
                                    .find_map(|(suf, p)| bt.type_name.ends_with(suf).then_some(*p))
                            })
                            .unwrap_or(default_prefix);
                        let ep_name = format!("{prefix}:{}", bt.type_name);
                        let ep_id = ids::symbol_id(ctx.file_path, NodeKind::Endpoint, &ep_name);
                        pf.add_node(
                            ExtractedNode::new(&ep_id, NodeKind::Endpoint, &ep_name)
                                .with_path(ctx.file_path)
                                .with_file_path(ctx.file_path)
                                .with_language(pf.language.clone())
                                .with_line_range(bt.line, bt.line)
                                .with_prop("framework", json!(framework))
                                .with_prop("protocol", json!(protocol)),
                        );
                        pf.add_edge(ExtractedEdge::new(
                            &bt.type_id,
                            &ep_id,
                            RelationshipKind::Exposes,
                        ));
                    }
                    BaseTypeTarget::EntityTable {
                        use_first_generic_arg,
                        rel_kind,
                    } => {
                        let table_name = if use_first_generic_arg {
                            extract_first_generic_arg(bt.base_raw).map(str::to_owned)
                        } else {
                            extract_ctor_first_string(bt.base_raw)
                                .map(str::to_owned)
                                .or_else(|| Some(bt.type_name.to_owned()))
                        };
                        if let Some(tbl) = table_name
                            && !tbl.is_empty()
                        {
                            let tbl_id = ensure_table_node(pf, seen_tables, ctx.file_path, &tbl);
                            pf.add_edge(ExtractedEdge::new(&bt.type_id, &tbl_id, rel_kind));
                        }
                    }
                    BaseTypeTarget::RpcService {
                        strip_suffix,
                        verb,
                        framework,
                        emit_method_endpoints,
                        ..
                    } => {
                        if bt.is_test || ctx.is_test {
                            continue;
                        }
                        let svc = if !strip_suffix.is_empty() {
                            bt.base_simple
                                .strip_suffix(strip_suffix)
                                .unwrap_or(bt.type_name)
                        } else {
                            bt.type_name
                        };
                        if svc.is_empty() {
                            continue;
                        }
                        let route = format!("/{svc}");
                        emit_space_endpoint(
                            pf,
                            seen_endpoints,
                            ctx.project_name,
                            ctx.file_path,
                            &bt.type_id,
                            None,
                            verb,
                            &route,
                            bt.line,
                            framework,
                            verb,
                        );
                        if emit_method_endpoints {
                            rpc_services
                                .entry(bt.type_id.clone())
                                .or_insert(RpcServiceInfo {
                                    verb,
                                    service_name: svc.to_owned(),
                                    framework,
                                });
                        }
                        break;
                    }
                }
            }
        }
    }
    rpc_services
}

pub(crate) use crate::semantics_decorators::apply_decorator_rules;

pub(crate) fn apply_method_convention_rules(
    extensions: &[DeclarativeExtension],
    active: &[bool],
    methods: &[MethodSite<'_>],
    rpc_services: &FxHashMap<String, RpcServiceInfo>,
    ctx: &SemanticContext<'_>,
    pf: &mut ParsedFile,
    seen_endpoints: &mut FxHashSet<String>,
) {
    if ctx.is_test || methods.is_empty() {
        return;
    }

    for m in methods {
        if m.is_test {
            continue;
        }
        if m.visibility != "private"
            && let Some(rpc) = rpc_services.get(&m.owner_id)
        {
            let route = format!("/{}/{}", rpc.service_name, m.method_name);
            emit_space_endpoint(
                pf,
                seen_endpoints,
                ctx.project_name,
                ctx.file_path,
                &m.owner_id,
                Some(&m.method_id),
                rpc.verb,
                &route,
                m.line,
                rpc.framework,
                rpc.verb,
            );
        }
        let short_owner = m
            .owner_type_name
            .rsplit('.')
            .next()
            .unwrap_or(&m.owner_type_name);
        for (ext_idx, ext) in extensions.iter().enumerate() {
            if !active[ext_idx] || ext.method_convention_rules.is_empty() {
                continue;
            }
            for rule in ext.method_convention_rules {
                if !rule.required_visibility.is_empty() && m.visibility != rule.required_visibility
                {
                    continue;
                }
                if let Some((_, verb)) = rule
                    .type_suffix_verbs
                    .iter()
                    .find(|(suf, _)| short_owner.ends_with(suf))
                {
                    emit_server_endpoint(
                        pf,
                        seen_endpoints,
                        ctx.project_name,
                        ctx.file_path,
                        &m.owner_id,
                        Some(&m.method_id),
                        verb,
                        m.method_name,
                        m.line,
                        rule.framework,
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_server_endpoint(
    pf: &mut ParsedFile,
    seen_endpoints: &mut FxHashSet<String>,
    project_name: &str,
    file_path: &str,
    owner_id: &str,
    handler_fn_id: Option<&str>,
    http_method: &str,
    route: &str,
    line: u32,
    framework: &str,
) {
    let ep_id = ids::endpoint_id(project_name, http_method, route);
    if seen_endpoints.insert(ep_id.clone()) {
        let ep_name = format!("{http_method}:{route}");
        pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_line_range(line, line)
                .with_prop("http_method", json!(http_method))
                .with_prop("route", json!(route))
                .with_prop("framework", json!(framework)),
        );
    }
    pf.add_edge(ExtractedEdge::new(owner_id, &ep_id, RelationshipKind::Exposes));
    if let Some(fn_id) = handler_fn_id {
        pf.add_edge(ExtractedEdge::new(&ep_id, fn_id, RelationshipKind::Triggers));
    }
}

pub(crate) fn ensure_table_node(
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    file_path: &str,
    table_name: &str,
) -> String {
    let tbl_id = ids::table_id(table_name);
    if seen_tables.insert(tbl_id.clone()) {
        pf.add_node(
            ExtractedNode::new(&tbl_id, NodeKind::Table, table_name)
                .with_path(file_path)
                .with_file_path(file_path),
        );
    }
    tbl_id
}

fn parse_generic_wrapper(type_raw: &str) -> Option<(&str, &str)> {
    let trimmed = type_raw.trim();
    let lt = trimmed.find('<')?;
    let rest = &trimmed[lt + 1..];
    let end = rest.find([',', '>', '<'])?;
    let outer = last_segment(trimmed[..lt].trim());
    let inner = rest[..end].trim();
    let entity = last_segment(strip_generic_args(inner));
    if outer.is_empty()
        || entity.is_empty()
        || entity.contains(['<', '>', ' ', '\t', '(', ')', '[', ']', '?'])
    {
        return None;
    }
    Some((outer, entity))
}

fn extract_first_generic_arg(type_raw: &str) -> Option<&str> {
    parse_generic_wrapper(type_raw).map(|(_, inner)| inner)
}

fn last_segment(s: &str) -> &str {
    s.rsplit('.').next().unwrap_or(s).trim()
}

fn strip_generic_args(s: &str) -> &str {
    s.split('<').next().unwrap_or(s).trim()
}

pub(crate) fn normalize_decorator_name(raw: &str) -> &str {
    let simple = last_segment(raw);
    simple.strip_suffix("Attribute").unwrap_or(simple)
}

pub(crate) fn decorator_name_matches(rule_names: &[&str], raw: &str, simple: &str) -> bool {
    rule_names.iter().any(|r| *r == raw || *r == simple)
}

pub(crate) fn first_decorator_string<'a>(dec: &'a DecoratorSite<'a>) -> Option<&'a str> {
    dec.args
        .iter()
        .find_map(|a| a.string_value.as_deref())
}

pub(crate) fn effective_route_prefix<'a>(
    dec: &'a DecoratorSite<'a>,
    class_prefixes: &'a FxHashMap<String, String>,
) -> Option<&'a str> {
    if !dec.class_route_prefix.is_empty() {
        return Some(dec.class_route_prefix.as_str());
    }
    class_prefixes.get(&dec.owner_id).map(String::as_str)
}

fn is_context_receiver(ident: &str, hints: &[&str]) -> bool {
    let trimmed = ident.trim_start_matches('_');
    if trimmed.is_empty() {
        return false;
    }
    hints.iter().any(|h| {
        trimmed.eq_ignore_ascii_case(h)
            || (h.len() >= 6 && contains_ascii_ci(trimmed, h))
    })
}

fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    if nb.is_empty() || hb.len() < nb.len() {
        return false;
    }
    hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
}

pub(crate) fn combine_routes(prefix: Option<&str>, sub: &str, action_name: &str, action_token: &str) -> String {
    let sub_resolved = if !action_token.is_empty() {
        replace_token_ci(sub, action_token, action_name)
    } else {
        sub.to_owned()
    };
    let sub_trimmed = sub_resolved.trim_matches('/');
    if let Some(stripped) = sub_resolved.strip_prefix("~/") {
        return format!("/{stripped}");
    }
    if sub_resolved.starts_with('/') {
        return sub_resolved;
    }
    match prefix {
        Some(p) => {
            let p_trimmed = p.trim_matches('/');
            let mut out = String::with_capacity(p_trimmed.len() + sub_trimmed.len() + 2);
            out.push('/');
            out.push_str(p_trimmed);
            if !sub_trimmed.is_empty() {
                if !p_trimmed.is_empty() {
                    out.push('/');
                }
                out.push_str(sub_trimmed);
            }
            out
        }
        None => format!("/{sub_trimmed}"),
    }
}

pub(crate) fn replace_token_ci(input: &str, token: &str, replacement: &str) -> String {
    let bytes = input.as_bytes();
    let tok_bytes = token.as_bytes();
    if tok_bytes.is_empty() || bytes.len() < tok_bytes.len() {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len() + replacement.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + tok_bytes.len() <= bytes.len()
            && bytes[i..i + tok_bytes.len()].eq_ignore_ascii_case(tok_bytes)
        {
            out.push_str(replacement);
            i += tok_bytes.len();
        } else {
            let Some(ch) = input[i..].chars().next() else {
                break;
            };
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_space_endpoint(
    pf: &mut ParsedFile,
    seen_endpoints: &mut FxHashSet<String>,
    project_name: &str,
    file_path: &str,
    owner_id: &str,
    handler_fn_id: Option<&str>,
    http_method: &str,
    route: &str,
    line: u32,
    framework: &str,
    protocol: &str,
) {
    let ep_id = ids::endpoint_id(project_name, http_method, route);
    if seen_endpoints.insert(ep_id.clone()) {
        let ep_name = format!("{http_method} {route}");
        pf.add_node(
            ExtractedNode::new(&ep_id, NodeKind::Endpoint, ep_name)
                .with_path(file_path)
                .with_file_path(file_path)
                .with_language(pf.language.clone())
                .with_line_range(line, line)
                .with_prop("http_method", json!(http_method))
                .with_prop("route", json!(route))
                .with_prop("framework", json!(framework))
                .with_prop("protocol", json!(protocol)),
        );
    }
    pf.add_edge(ExtractedEdge::new(owner_id, &ep_id, RelationshipKind::Exposes));
    if let Some(fn_id) = handler_fn_id {
        pf.add_edge(ExtractedEdge::new(&ep_id, fn_id, RelationshipKind::ImplementedBy));
        pf.add_edge(ExtractedEdge::new(fn_id, &ep_id, RelationshipKind::Implements));
    }
}

fn infer_in_proc_message_role(name: &str) -> ce_ontology::CqrsMessageRole {
    if name.ends_with("Query") {
        ce_ontology::CqrsMessageRole::Query
    } else if name.ends_with("Event") || name.ends_with("Notification") {
        ce_ontology::CqrsMessageRole::Event
    } else {
        ce_ontology::CqrsMessageRole::Command
    }
}

/// Canonical L4 messaging emitter that separates in-process CQRS/event-bus `Message` nodes
/// from out-of-process broker `Topic` nodes by construction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_messaging_node(
    pf: &mut ParsedFile,
    from_id: &str,
    broker: &str,
    name: &str,
    is_publish: bool,
    file_path: Option<&str>,
    line: Option<u32>,
    target_kind: Option<ce_ontology::TargetRefKind>,
) {
    let clean = name.trim();
    if clean.is_empty() {
        return;
    }
    if ce_ontology::BrokerKind::is_in_process_label(broker) {
        let role = infer_in_proc_message_role(clean);
        let mid = ids::message_id(role.as_str(), clean);
        if !pf.nodes.iter().any(|n| n.id == mid) {
            let mut mnode = ExtractedNode::new(&mid, NodeKind::Message, clean)
                .with_prop("role", json!(role.as_str()))
                .with_prop("type_name", json!(clean))
                .with_prop("broker", json!(broker));
            if let Some(fp) = file_path {
                mnode = mnode.with_path(fp).with_file_path(fp);
            }
            if let Some(ln) = line {
                mnode = mnode.with_prop("line", json!(ln));
            }
            pf.add_node(mnode);
        }
        let rel = if is_publish {
            RelationshipKind::PublishesTo
        } else {
            role.handles_rel()
        };
        pf.add_edge(ExtractedEdge::new(from_id, &mid, rel));
        return;
    }

    let tid = ids::topic_id(broker, clean);
    if !pf.nodes.iter().any(|n| n.id == tid) {
        let mut tnode =
            ExtractedNode::new(&tid, NodeKind::Topic, clean).with_prop("broker", json!(broker));
        if let Some(fp) = file_path {
            tnode = tnode.with_path(fp).with_file_path(fp);
        }
        if let Some(ln) = line {
            tnode = tnode.with_prop("line", json!(ln));
        }
        if let Some(tk) = target_kind
            && !tk.is_concrete()
        {
            tnode = tnode.with_prop("target_kind", json!(tk.as_str()));
        }
        pf.add_node(tnode);
    }
    let rel = if is_publish {
        RelationshipKind::Publishes
    } else {
        RelationshipKind::Consumes
    };
    pf.add_edge(ExtractedEdge::new(from_id, &tid, rel));
}

pub(crate) fn emit_topic_edge(
    pf: &mut ParsedFile,
    from_id: &str,
    broker: &str,
    topic: &str,
    is_publish: bool,
    line: u32,
) {
    emit_messaging_node(
        pf,
        from_id,
        broker,
        topic,
        is_publish,
        None,
        Some(line),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_decorator_query(
    pf: &mut ParsedFile,
    seen_tables: &mut FxHashSet<String>,
    file_path: &str,
    from_id: &str,
    method_name: &str,
    sql: &str,
    line: u32,
    seq: usize,
) {
    let q_id = ids::query_id(file_path, &format!("ann_{line}_{seq}"));
    let q_name = format!("@Query: {method_name}");
    pf.add_node(
        ExtractedNode::new(&q_id, NodeKind::Query, &q_name)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_prop("raw_sql", json!(sql))
            .with_prop("line", json!(line))
            .with_prop("start_line", json!(line)),
    );
    pf.add_edge(ExtractedEdge::new(from_id, &q_id, RelationshipKind::QueriesDb));

    if looks_like_sql(sql) {
        for op in extract_sql_table_ops(sql) {
            let rel = if op.is_write {
                RelationshipKind::WritesTo
            } else {
                RelationshipKind::ReadsFrom
            };
            let tbl_id = ensure_table_node(pf, seen_tables, file_path, &op.table_name);
            pf.add_edge(ExtractedEdge::new(from_id, &tbl_id, rel));
            pf.add_edge(ExtractedEdge::new(&q_id, &tbl_id, rel));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_entrypoint_node(
    pf: &mut ParsedFile,
    project_name: &str,
    file_path: &str,
    kind: &str,
    target: &str,
    label: &str,
    fn_id: &str,
    line: u32,
) {
    let ep_id = ids::entrypoint_id(project_name, kind, target);
    pf.add_node(
        ExtractedNode::new(&ep_id, NodeKind::EntryPoint, label)
            .with_path(file_path)
            .with_file_path(file_path)
            .with_language(pf.language.clone())
            .with_line_range(line, line)
            .with_prop("entrypoint_kind", json!(kind)),
    );
    pf.add_edge(ExtractedEdge::new(&ep_id, fn_id, RelationshipKind::ImplementedBy));
}

fn split_named_arg_key(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.starts_with('"') || trimmed.starts_with('\'') {
        return None;
    }
    let eq = trimmed.find('=')?;
    let key = trimmed[..eq].trim();
    if !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        Some(key)
    } else {
        None
    }
}

pub(crate) fn join_route_segments(prefix: Option<&str>, sub: &str) -> String {
    let p = prefix.unwrap_or("").trim().trim_end_matches('/');
    let s = sub.trim().trim_start_matches('/');
    if p.is_empty() && s.is_empty() {
        return "/".to_owned();
    }
    let mut out = String::with_capacity(p.len() + s.len() + 2);
    if !p.is_empty() {
        if !p.starts_with('/') {
            out.push('/');
        }
        out.push_str(p);
    }
    if !s.is_empty() {
        out.push('/');
        out.push_str(s);
    }
    out
}

pub(crate) fn decorator_arg_by_names<'a>(dec: &'a DecoratorSite<'a>, names: &[&str]) -> Option<&'a str> {
    // 1. Named argument match: `name = "orders"`, `topics = ["a"]`, etc.
    for target in names {
        for arg in &dec.args {
            if let Some(key) = split_named_arg_key(arg.raw)
                && key.eq_ignore_ascii_case(target)
                && let Some(val) = arg.string_value.as_deref()
                && !val.is_empty()
            {
                return Some(val);
            }
        }
    }
    // 2. Positional fallback when "value" is allowed or names is empty.
    if names.is_empty() || names.iter().any(|n| n.eq_ignore_ascii_case("value")) {
        for arg in &dec.args {
            if split_named_arg_key(arg.raw).is_none()
                && let Some(val) = arg.string_value.as_deref()
                && !val.is_empty()
            {
                return Some(val);
            }
        }
    }
    None
}

fn extract_ctor_first_string(base_raw: &str) -> Option<&str> {
    let lp = base_raw.find('(')?;
    let rp = base_raw.rfind(')')?;
    if rp <= lp + 1 {
        return None;
    }
    let inside = base_raw[lp + 1..rp].trim();
    let q1 = inside.find('"')?;
    let rest = &inside[q1 + 1..];
    let q2 = rest.find('"')?;
    let s = &rest[..q2];
    if s.is_empty() { None } else { Some(s) }
}

pub(crate) fn is_generic_type_param_name(name: &str) -> bool {
    const NON_GENERIC_T_TYPES: &[&str] =
        &["Task", "Table", "Topic", "Transaction", "Token", "Tenant"];
    let t = name.trim();
    if t.len() == 1 {
        return t.as_bytes()[0].is_ascii_uppercase();
    }
    let bytes = t.as_bytes();
    bytes.len() >= 2
        && bytes[0] == b'T'
        && bytes[1].is_ascii_uppercase()
        && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !NON_GENERIC_T_TYPES.contains(&t)
}
