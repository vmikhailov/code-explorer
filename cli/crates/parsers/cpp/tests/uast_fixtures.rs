//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-cpp` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_cpp::CppPlatform;
use ce_parser_cpp::files::{c, cmake, cpp};
use ce_parser_cpp::projects::cmake::CmakeProjectParser;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{NodePayload, ProjectRefKind, ProjectRoleHint};

#[test]
fn c_emits_typed_uast_nodes_and_block_comments() {
    let src = r#"
#include <stdio.h>
#include "orders.h"

typedef struct Order {
    int id;
    double total;
} Order;

#define CLAMP(x, hi) ((x) > (hi) ? (hi) : (x))

int process_order(Order *o) {
    if (o == NULL) {
        /* empty guard */
    }
    return compute_total(o->id);
}
"#;
    let ctx = ParseContext::new("src/orders.c", src);
    let (arena, root) = c::CParser.parse_to_uast(&ctx).expect("parse C");
    assert_eq!(arena.all_imports.len(), 2);
    let import_sources: Vec<&str> = arena
        .all_imports
        .iter()
        .filter_map(|&id| match &arena.get(id)?.payload {
            NodePayload::ImportDeclaration { source, .. } => Some(arena.slice_trimmed(*source, src)),
            _ => None,
        })
        .collect();
    assert_eq!(
        import_sources,
        vec!["<stdio.h>", "orders.h"],
        "angle-bracket includes must preserve <> while quoted includes strip quotes"
    );
    assert!(!arena.all_types.is_empty());
    assert!(arena.all_functions.len() >= 2);
    assert!(!arena.all_calls.is_empty());

    let mut has_commented_block = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::BlockStatement { has_comment, .. } = &n.payload
            && *has_comment
        {
            has_commented_block = true;
        }
        true
    });
    assert!(has_commented_block, "BlockStatement.has_comment must be preserved");
}

#[test]
fn cpp_emits_namespaces_classes_bases_methods_and_try_catch() {
    let src = r#"
#include <string>

namespace acme::orders {

class BaseService {
public:
    virtual ~BaseService() = default;
};

class OrderService : public BaseService {
public:
    int submit(const std::string& id) {
        try {
            return validate(id);
        } catch (const std::exception& ex) {
            // handled
            return -1;
        }
    }
};

}
"#;
    let ctx = ParseContext::new("src/order_service.cpp", src);
    let (arena, root) = cpp::CppParser.parse_to_uast(&ctx).expect("parse C++");
    assert_eq!(arena.all_imports.len(), 1);
    assert!(arena.all_types.len() >= 2);
    assert!(!arena.all_functions.is_empty());
    assert!(!arena.all_calls.is_empty());

    let mut found_ns = false;
    let mut found_base = false;
    let mut found_catch = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. } => {
                    if arena.slice_trimmed(*name, src) == "acme::orders" {
                        found_ns = true;
                    }
                }
                NodePayload::BaseTypeClause { type_ref, .. } => {
                    if let Some(tr) = arena.get(*type_ref)
                        && let NodePayload::TypeReference { name, .. } = &tr.payload
                        && arena.slice_trimmed(*name, src) == "BaseService"
                    {
                        found_base = true;
                    }
                }
                NodePayload::CatchClause { .. } => {
                    found_catch = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_ns && found_base && found_catch);
}

#[test]
fn cpp_and_c_deep_unnamed_pointer_declarators_stay_linear() {
    let stars = "*".repeat(45);
    let src = format!("struct X {{}};\nvoid f(X{stars}, X{stars}) {{}}\n");
    let t0 = std::time::Instant::now();
    let (cpp_arena, _) = cpp::CppParser
        .parse_to_uast(&ParseContext::new("mangle-extreme.cpp", &src))
        .expect("parse deep C++ pointers");
    let (c_arena, _) = c::CParser
        .parse_to_uast(&ParseContext::new("mangle-extreme.c", &src))
        .expect("parse deep C pointers");
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(2),
        "deep unnamed pointer declarators must not trigger exponential recursion (took {:?})",
        t0.elapsed()
    );
    assert!(!cpp_arena.all_functions.is_empty());
    assert!(!c_arena.all_functions.is_empty());
}

#[test]
fn cpp_and_c_deeply_nested_expressions_do_not_overflow_stack() {
    let open = "(".repeat(1200);
    let close = ")".repeat(1200);
    let src = format!("int f(int x) {{ return {open}x{close}; }}\n");
    let handle = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let (cpp_arena, _) = cpp::CppParser
                .parse_to_uast(&ParseContext::new("deep.cpp", &src))
                .expect("parse deeply nested C++");
            let (c_arena, _) = c::CParser
                .parse_to_uast(&ParseContext::new("deep.c", &src))
                .expect("parse deeply nested C");
            assert!(!cpp_arena.all_functions.is_empty());
            assert!(!c_arena.all_functions.is_empty());
        })
        .expect("spawn thread");
    handle.join().expect("must not overflow stack on 1200-deep nesting");
}

#[test]
fn cmake_file_and_project_parsers_emit_canonical_uast() {
    let src = r#"
cmake_minimum_required(VERSION 3.24)
project(OrderEngine VERSION 1.2.0)
set(CMAKE_CXX_STANDARD 20)

find_package(OpenSSL 3.0 REQUIRED)
add_subdirectory(libs/core)

add_executable(order_cli src/main.cpp src/orders.cpp)
target_link_libraries(order_cli PRIVATE core OpenSSL::SSL)

function(configure_warnings target)
    target_compile_options(${target} PRIVATE -Wall)
endfunction()
"#;
    let ctx = ParseContext::new("CMakeLists.txt", src);
    let (fa, _) = cmake::CmakeParser.parse_to_uast(&ctx).expect("cmake file");
    assert!(!fa.all_types.is_empty());
    assert!(!fa.all_functions.is_empty());
    assert!(!fa.all_imports.is_empty());

    let (pa, proot) = CmakeProjectParser
        .parse_manifest_to_uast(&ctx)
        .expect("cmake project");
    let mut found_proj = false;
    let mut found_openssl = false;
    let mut found_sub = false;
    let mut found_entry = false;
    pa.walk_preorder_pruning(proot, |id| {
        if let Some(n) = pa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(pa.slice_trimmed(*name, src), "OrderEngine");
                    assert_eq!(*role_hint, ProjectRoleHint::Cli);
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, version, .. } => {
                    if pa.slice_trimmed(*name, src) == "OpenSSL" {
                        assert_eq!(pa.slice_trimmed(*version, src), "3.0");
                        found_openssl = true;
                    }
                }
                NodePayload::ProjectReference {
                    target_path, kind, ..
                } => {
                    assert_eq!(pa.slice_trimmed(*target_path, src), "libs/core");
                    assert_eq!(*kind, ProjectRefKind::ProjectRef);
                    found_sub = true;
                }
                NodePayload::FileEntry { path, .. }
                    if pa.slice_trimmed(*path, src) == "src/main.cpp" =>
                {
                    found_entry = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_openssl && found_sub && found_entry);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&CppPlatform);
    for pp in reg.all_project_parsers() {
        for &pid in pp.preferred_parsers() {
            assert!(
                reg.get_file_parser(pid).is_some(),
                "ProjectParser '{}' references unregistered preferred ParserId '{}'",
                pp.id(),
                pid
            );
        }
    }
}
