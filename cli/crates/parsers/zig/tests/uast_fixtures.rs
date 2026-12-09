//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-zig` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_parser_zig::ZigPlatform;
use ce_parser_zig::files::zig;
use ce_parser_zig::projects::zig_build;
use ce_uast::{NodePayload, ProjectRefKind, ProjectRoleHint};

#[test]
fn zig_emits_typed_uast_nodes() {
    let src = r#"
const std = @import("std");

pub const OrderEngine = struct {
    count: u32,

    pub fn process(self: *OrderEngine, id: u32) void {
        if (id == 0) {
            // noop branch
            return;
        }
        std.debug.print("ok\n", .{});
    }
};

pub fn main() !void {
    var engine = OrderEngine{ .count = 0 };
    engine.process(1);
}

test "engine works" {
    try std.testing.expect(true);
}
"#;
    let ctx = ParseContext::new("src/main.zig", src);
    let (arena, root) = zig::ZigParser.parse_to_uast(&ctx).expect("parse Zig");
    assert_eq!(arena.all_imports.len(), 1);
    assert_eq!(arena.all_types.len(), 1);
    assert!(arena.all_functions.len() >= 3);
    assert!(!arena.all_calls.is_empty());

    let mut has_std_import = false;
    let mut has_commented_block = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::ImportDeclaration { source, alias, .. } => {
                    assert_eq!(source.as_trimmed(src).trim_matches('"'), "std");
                    assert_eq!(alias.as_trimmed(src), "std");
                    has_std_import = true;
                }
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    has_commented_block = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_std_import, "@import must emit ImportDeclaration");
    assert!(has_commented_block, "BlockStatement.has_comment must be preserved");
}

#[test]
fn build_zig_and_zon_emit_project_uast() {
    let zon_src = r#"
.{
    .name = .orders_engine,
    .version = "0.2.0",
    .minimum_zig_version = "0.14.0",
    .dependencies = .{
        .zap = .{
            .url = "https://github.com/zigzap/zap/archive/v0.9.tar.gz",
        },
        .shared = .{
            .path = "../shared",
        },
    },
}
"#;
    let (za, zroot) = zig_build::ZigBuildParser
        .parse_manifest_to_uast(&ParseContext::new("build.zig.zon", zon_src))
        .expect("build.zig.zon");
    let mut found_proj = false;
    let mut found_zap = false;
    let mut found_path_ref = false;
    za.walk_preorder_pruning(zroot, |id| {
        if let Some(n) = za.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration { name, .. } => {
                    assert_eq!(za.slice_trimmed(*name, zon_src), "orders_engine");
                    found_proj = true;
                }
                NodePayload::PackageDependency { name, .. }
                    if za.slice_trimmed(*name, zon_src) == "zap" =>
                {
                    found_zap = true;
                }
                NodePayload::ProjectReference {
                    target_path, kind, ..
                } => {
                    assert_eq!(za.slice_trimmed(*target_path, zon_src), "../shared");
                    assert_eq!(*kind, ProjectRefKind::ProjectRef);
                    found_path_ref = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_zap && found_path_ref);

    let build_src = r#"
const std = @import("std");
pub fn build(b: *std.Build) void {
    const dep = b.dependency("httpz", .{});
    const exe = b.addExecutable(.{
        .name = "orders-cli",
    });
    _ = dep;
    _ = exe;
}
"#;
    let (ba, broot) = zig_build::ZigBuildParser
        .parse_manifest_to_uast(&ParseContext::new("build.zig", build_src))
        .expect("build.zig");
    let mut found_cli = false;
    let mut found_httpz = false;
    ba.walk_preorder_pruning(broot, |id| {
        if let Some(n) = ba.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, role_hint, ..
                } => {
                    assert_eq!(ba.slice_trimmed(*name, build_src), "orders-cli");
                    assert_eq!(*role_hint, ProjectRoleHint::Cli);
                    found_cli = true;
                }
                NodePayload::PackageDependency { name, .. }
                    if ba.slice_trimmed(*name, build_src) == "httpz" =>
                {
                    found_httpz = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_cli && found_httpz);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&ZigPlatform);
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
