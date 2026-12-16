//! C/C++/CMake platform semantics bundle (`ce-semantics/src/cpp.rs` — zero `tree-sitter`).

use ce_ontology::{NodeKind, RelationshipKind};
use ce_parser_sdk::ParserId;
use ce_uast::enricher::ScopeAnalysisProfile;
use ce_uast::{NodeId, NodePayload, NodeRange, UastArena};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;

use crate::{
    ExtractedEdge, ExtractedNode, LanguageSemanticProfile, LanguageSemantics, ParameterNature,
    PlatformSemantics, SemanticFileContext, SemanticsRegistry, UastExtractOutput, UnresolvedRef,
    ids,
};

pub static C_CPP_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: true,
    sink_methods: &[
        ("sqlite3_exec", 1, ParameterNature::SqlQuery),
        ("sqlite3_prepare", 1, ParameterNature::SqlQuery),
        ("sqlite3_prepare_v2", 1, ParameterNature::SqlQuery),
        ("PQexec", 1, ParameterNature::SqlQuery),
        ("PQexecParams", 1, ParameterNature::SqlQuery),
        ("mysql_query", 1, ParameterNature::SqlQuery),
        ("mysql_real_query", 1, ParameterNature::SqlQuery),
        ("fopen", 0, ParameterNature::FilePath),
        ("open", 0, ParameterNature::FilePath),
        ("system", 0, ParameterNature::CommandOrScript),
        ("popen", 0, ParameterNature::CommandOrScript),
    ],
    object_prop_roles: &[
        ("sql", ParameterNature::SqlQuery),
        ("url", ParameterNature::UrlOrRoute),
        ("uri", ParameterNature::UrlOrRoute),
        ("endpoint", ParameterNature::UrlOrRoute),
    ],
    sql_option_callees: &["query", "exec", "execute", "prepare"],
    http_option_callees: &["request", "get", "post", "curl_easy_setopt"],
    test_annotations: &["TEST", "TEST_F", "TEST_P", "TEST_CASE"],
    relative_import_suffixes: &[".h", ".hpp", ".hh", ".hxx", ".inl"],
    ..LanguageSemanticProfile::EMPTY
};

pub static CMAKE_SEMANTIC_PROFILE: LanguageSemanticProfile = LanguageSemanticProfile {
    is_code_language: false,
    ..LanguageSemanticProfile::EMPTY
};

const CPP_SCOPE_PROFILE: ScopeAnalysisProfile<'static> = ScopeAnalysisProfile {
    linear_scan_methods: &["find", "find_if", "count", "count_if", "any_of", "all_of"],
    functional_loop_methods: &["for_each", "transform"],
    ..ScopeAnalysisProfile::EMPTY
};

/// Registers all C/C++/CMake language semantics (`c`, `cpp`, `cmake`) into [`SemanticsRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct CppSemantics;

impl PlatformSemantics for CppSemantics {
    fn name(&self) -> &'static str {
        "cpp"
    }

    fn register(&self, registry: &mut SemanticsRegistry) {
        registry.register(CSemantics);
        registry.register(CppLangSemantics);
        registry.register(CmakeSemantics);
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CSemantics;

impl LanguageSemantics for CSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("c")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &C_CPP_SEMANTIC_PROFILE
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
        apply_c_cpp_entry_and_test_semantics(ctx, out, "c");
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CppLangSemantics;

impl LanguageSemantics for CppLangSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("cpp")
    }

    fn scope_profile(&self) -> ScopeAnalysisProfile<'static> {
        CPP_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &C_CPP_SEMANTIC_PROFILE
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
        apply_c_cpp_entry_and_test_semantics(ctx, out, "cpp");
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct CmakeSemantics;

impl LanguageSemantics for CmakeSemantics {
    fn parser_id(&self) -> ParserId {
        ParserId("cmake")
    }

    fn semantic_profile(&self) -> &'static LanguageSemanticProfile {
        &CMAKE_SEMANTIC_PROFILE
    }

    fn requires_live_uast(&self) -> bool {
        true
    }

    fn apply_uast_semantics<'a>(
        &self,
        arena: &UastArena,
        root: NodeId,
        ctx: &SemanticFileContext<'a>,
        out: &mut UastExtractOutput<'a>,
    ) {
        apply_cmake_uast_semantics(arena, root, ctx, out);
    }
}

fn apply_c_cpp_entry_and_test_semantics<'a>(
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
    lang: &'static str,
) {
    let file_id = ctx.file_id();
    let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

    let mut main_fns: Vec<(String, u32, u32)> = Vec::new();
    for node in &mut out.parsed.nodes {
        if node.kind == NodeKind::Function {
            if node.name.starts_with("test_") || node.name.starts_with("Test") {
                node.set_prop("is_test", true);
            } else if !out.is_test && node.name == "main" {
                let sl = node
                    .prop("start_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as u32;
                let el = node
                    .prop("end_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(sl as u64) as u32;
                main_fns.push((node.id.clone(), sl, el));
            }
        }
    }

    for (fn_id, sl, el) in main_fns {
        let ep_id = ids::entrypoint_id(project_key, lang, "main");
        out.parsed.add_node(
            ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "main")
                .with_path(ctx.file_path)
                .with_file_path(ctx.file_path)
                .with_language(lang)
                .with_line_range(sl, el)
                .with_prop("entrypoint_kind", "main-function"),
        );
        out.parsed.add_edge(ExtractedEdge::new(
            &file_id,
            &ep_id,
            RelationshipKind::HasEntrypoint,
        ));
        out.parsed.add_edge(ExtractedEdge::new(
            &ep_id,
            &fn_id,
            RelationshipKind::ImplementedBy,
        ));
    }
}

const LINK_KEYWORDS: &[&str] = &[
    "PUBLIC",
    "PRIVATE",
    "INTERFACE",
    "LINK_PRIVATE",
    "LINK_PUBLIC",
    "LINK_INTERFACE_LIBRARIES",
    "DEBUG",
    "OPTIMIZED",
    "GENERAL",
];

fn apply_cmake_uast_semantics<'a>(
    arena: &UastArena,
    root: NodeId,
    ctx: &SemanticFileContext<'a>,
    out: &mut UastExtractOutput<'a>,
) {
    let src = ctx.source;
    let file_id = ctx.file_id();
    let mut seen_nodes: FxHashSet<String> = out.parsed.nodes.iter().map(|n| n.id.clone()).collect();
    let mut target_ids: FxHashMap<String, String> = FxHashMap::default();
    let mut pending_links: Vec<(String, String, u32)> = Vec::new();

    arena.walk_preorder_pruning(root, |id| {
        let Some(node) = arena.get(id) else {
            return false;
        };
        let (sl, el) = node.span.line_range_1based();
        match &node.payload {
            NodePayload::TypeDeclaration {
                name, annotations, ..
            } => {
                let tname = arena.slice_trimmed(*name, src);
                if tname.is_empty() || tname.starts_with('$') {
                    return true;
                }
                for &aid in arena.children_of(*annotations) {
                    let Some(an) = arena.get(aid) else {
                        continue;
                    };
                    let NodePayload::Annotation {
                        name: aname,
                        arguments,
                    } = &an.payload
                    else {
                        continue;
                    };
                    let kind_tag = match arena.slice_trimmed(*aname, src) {
                        "cmake:project" => Some("cmake_project"),
                        "cmake:executable" => Some("executable"),
                        "cmake:library" => Some("library"),
                        "cmake:custom_target" => Some("custom_target"),
                        _ => None,
                    };
                    if let Some(klabel) = kind_tag {
                        let mod_id = ids::symbol_id(ctx.file_path, NodeKind::Module, tname);
                        if seen_nodes.insert(mod_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&mod_id, NodeKind::Module, tname)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("cmake")
                                    .with_symbol(tname)
                                    .with_line_range(sl, el)
                                    .with_prop("kind", json!(klabel)),
                            );
                            out.parsed.add_edge(ExtractedEdge::new(
                                &file_id,
                                &mod_id,
                                RelationshipKind::Contains,
                            ));
                        }
                        if klabel != "cmake_project" {
                            target_ids.insert(tname.to_owned(), mod_id.clone());
                            for arg in collect_string_args(arena, *arguments, src) {
                                if looks_like_cpp_source(arg) {
                                    out.parsed.add_unresolved(
                                        UnresolvedRef::new(&mod_id, arg, RelationshipKind::DependsOn)
                                            .with_line(sl),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            NodePayload::CallExpression {
                method, arguments, ..
            } => {
                let cmd = arena.slice_trimmed(*method, src);
                if cmd.eq_ignore_ascii_case("find_package") {
                    let args = collect_string_args(arena, *arguments, src);
                    if let Some(&pkg) = args.first()
                        && !pkg.is_empty()
                        && !pkg.starts_with('$')
                    {
                        let pkg_id = ids::package_id("cmake", pkg);
                        if seen_nodes.insert(pkg_id.clone()) {
                            out.parsed.add_node(
                                ExtractedNode::new(&pkg_id, NodeKind::Package, pkg)
                                    .with_path(ctx.file_path)
                                    .with_file_path(ctx.file_path)
                                    .with_language("cmake")
                                    .with_line_range(sl, el)
                                    .with_prop("ecosystem", json!("cmake")),
                            );
                        }
                        out.parsed.add_edge(ExtractedEdge::new(
                            &file_id,
                            &pkg_id,
                            RelationshipKind::DependsOn,
                        ));
                    }
                } else if cmd.eq_ignore_ascii_case("target_link_libraries") {
                    let args = collect_string_args(arena, *arguments, src);
                    if args.len() >= 2 {
                        let target = args[0];
                        for &dep in &args[1..] {
                            if LINK_KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(dep))
                                || dep.starts_with('$')
                                || dep.starts_with('-')
                            {
                                continue;
                            }
                            pending_links.push((target.to_owned(), dep.to_owned(), sl));
                        }
                    }
                }
            }
            _ => {}
        }
        true
    });

    for (target, dep, line) in pending_links {
        let from_id = target_ids
            .get(&target)
            .map(String::as_str)
            .unwrap_or(&file_id);
        if let Some(local_dep) = target_ids.get(&dep) {
            out.parsed.add_edge(ExtractedEdge::new(
                from_id,
                local_dep,
                RelationshipKind::DependsOn,
            ));
        } else {
            out.parsed.add_unresolved(
                UnresolvedRef::new(from_id, dep, RelationshipKind::DependsOn).with_line(line),
            );
        }
    }
}

fn collect_string_args<'a>(arena: &'a UastArena, range: NodeRange, src: &'a str) -> Vec<&'a str> {
    let mut out = Vec::new();
    for &aid in arena.children_of(range) {
        let Some(arg_node) = arena.get(aid) else {
            continue;
        };
        let expr_id = match &arg_node.payload {
            NodePayload::Argument {
                expression: Some(e),
                ..
            } => *e,
            _ => aid,
        };
        if let Some(en) = arena.get(expr_id)
            && let NodePayload::LiteralExpression { value, .. } = &en.payload
        {
            let v = arena.slice_trimmed(*value, src).trim_matches(['"', '\'']);
            if !v.is_empty() {
                out.push(v);
            }
        }
    }
    out
}

fn looks_like_cpp_source(arg: &str) -> bool {
    matches!(
        arg.rsplit('.').next().map(str::to_ascii_lowercase).as_deref(),
        Some(
            "c" | "cc"
                | "cpp"
                | "cxx"
                | "h"
                | "hh"
                | "hpp"
                | "hxx"
                | "m"
                | "mm"
                | "s"
                | "asm"
                | "cu"
                | "proto"
        )
    )
}
