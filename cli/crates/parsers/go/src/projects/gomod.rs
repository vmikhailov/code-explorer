//! Pure UAST Go module & workspace manifest parser (`go.mod`, `go.work`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` (`go.mod`) or
//! `WorkspaceDeclaration` (`go.work`) + `PackageDependency` + `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("go.gomod");

pub const GO_PREFERRED_PARSERS: &[ParserId] = &[
    files::go::ID,
    files::gotemplate::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
    ce_parser_common::toml::ID,
    ce_parser_common::sql::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct GoModParser;

impl ProjectParser for GoModParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "go"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["go.mod", "go.work"]
    }

    fn is_aggregator_manifest(&self, file_name: &str) -> bool {
        file_name.eq_ignore_ascii_case("go.work")
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["vendor", ".git", "bin", "testdata"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        GO_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        let fname = ctx.file_name();
        if fname.eq_ignore_ascii_case("go.work") {
            parse_go_work(ctx)
        } else {
            parse_go_mod(ctx)
        }
    }
}

fn doc_span(source: &str) -> TextSpan {
    TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    }
}

fn dir_name_from_path(rel_path: &str) -> &str {
    let norm = rel_path.trim_end_matches(['/', '\\']);
    match norm.rsplit_once(['/', '\\']) {
        Some((dir, _)) => dir.rsplit(['/', '\\']).next().unwrap_or("go-module"),
        None => "go-module",
    }
}

fn parse_go_work(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 32).max(16));
    let mut members = Vec::new();
    let mut props = Vec::new();
    let mut in_use_block = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    let mut line_idx = 0u32;
    for raw_line in body.split_inclusive('\n') {
        process_go_work_line(
            source,
            raw_line,
            line_start,
            line_idx,
            &mut in_use_block,
            &mut arena,
            &mut members,
            &mut props,
        );
        line_start += raw_line.len();
        line_idx += 1;
    }
    if line_start < source.len() {
        process_go_work_line(
            source,
            &source[line_start..],
            line_start,
            line_idx,
            &mut in_use_block,
            &mut arena,
            &mut members,
            &mut props,
        );
    }

    let ws_name = ctx.project_name.unwrap_or_else(|| dir_name_from_path(ctx.file_path));
    let name_slice = arena.intern_str(ws_name);
    let eco = arena.intern_str("go");
    let member_range = arena.push_children(&members);
    let prop_range = arena.push_children(&props);
    let dspan = doc_span(source);

    let ws_id = arena.alloc(
        dspan,
        NodePayload::WorkspaceDeclaration {
            name: name_slice,
            ecosystem: eco,
            members: member_range,
            dependencies: NodeRange::EMPTY,
            properties: prop_range,
        },
    );
    arena.set_parents(member_range, ws_id);
    arena.set_parents(prop_range, ws_id);

    let children = arena.push_children(&[ws_id]);
    let doc = arena.alloc(dspan, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

#[allow(clippy::too_many_arguments)]
fn process_go_work_line(
    source: &str,
    raw_line: &str,
    line_start: usize,
    line_idx: u32,
    in_use_block: &mut bool,
    arena: &mut UastArena,
    members: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
) {
    let stripped = raw_line.split("//").next().unwrap_or("");
    let line = stripped.trim();
    if line.is_empty() {
        return;
    }
    let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
    let sp = line_span(abs_start, abs_start + line.len(), line_idx);

    if let Some(ver) = line.strip_prefix("go ") {
        let ver = ver.trim();
        if !ver.is_empty() {
            let k = arena.intern_str("go_version");
            let off = subslice_offset(source, ver);
            props.push(arena.alloc(
                sp,
                NodePayload::BuildProperty {
                    key: k,
                    value: SourceSlice::new(off, off + ver.len()),
                },
            ));
        }
    } else if line.starts_with("use (") || line == "use(" {
        *in_use_block = true;
    } else if *in_use_block && line == ")" {
        *in_use_block = false;
    } else if *in_use_block {
        let target = line.trim_matches('"');
        if !target.is_empty() {
            let off = subslice_offset(source, target);
            members.push(arena.alloc(
                sp,
                NodePayload::ProjectReference {
                    target_path: SourceSlice::new(off, off + target.len()),
                    alias: SourceSlice::EMPTY,
                    kind: ProjectRefKind::SolutionMember,
                },
            ));
        }
    } else if let Some(rest) = line.strip_prefix("use ") {
        let target = rest.trim().trim_matches('"');
        if !target.is_empty() {
            let off = subslice_offset(source, target);
            members.push(arena.alloc(
                sp,
                NodePayload::ProjectReference {
                    target_path: SourceSlice::new(off, off + target.len()),
                    alias: SourceSlice::EMPTY,
                    kind: ProjectRefKind::SolutionMember,
                },
            ));
        }
    }
}

fn parse_go_mod(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 32).max(32));
    let mut deps = Vec::new();
    let mut proj_refs = Vec::new();
    let mut props = Vec::new();

    let mut module_path: Option<&str> = None;
    let mut in_require_block = false;
    let mut in_replace_block = false;
    let mut has_web_dep = false;
    let mut has_cli_dep = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    let mut line_idx = 0u32;
    for raw_line in body.split_inclusive('\n') {
        process_go_mod_line(
            source,
            raw_line,
            line_start,
            line_idx,
            &mut module_path,
            &mut in_require_block,
            &mut in_replace_block,
            &mut has_web_dep,
            &mut has_cli_dep,
            &mut arena,
            &mut deps,
            &mut proj_refs,
            &mut props,
        );
        line_start += raw_line.len();
        line_idx += 1;
    }
    if line_start < source.len() {
        process_go_mod_line(
            source,
            &source[line_start..],
            line_start,
            line_idx,
            &mut module_path,
            &mut in_require_block,
            &mut in_replace_block,
            &mut has_web_dep,
            &mut has_cli_dep,
            &mut arena,
            &mut deps,
            &mut proj_refs,
            &mut props,
        );
    }

    let mod_str = module_path.unwrap_or_else(|| dir_name_from_path(ctx.file_path));
    // Go Modules semantic import versioning appends `/v2`, `/v3`, ... to module paths;
    // skip trailing major-version segments so `github.com/org/migrate/v4` names as `migrate`.
    let short_name = mod_str
        .rsplit('/')
        .find(|seg| {
            !seg.is_empty()
                && !seg
                    .strip_prefix('v')
                    .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
        })
        .unwrap_or(mod_str);

    let name_slice = arena.intern_str(short_name);
    let pkg_slice = arena.intern_str(mod_str);
    let eco = arena.intern_str("go");
    let ptype = arena.intern_str("go");
    // `go.mod` cannot distinguish a Go library from a runnable web service solely from
    // `require` entries (middleware/framework libraries also require gin/chi/grpc/etc.).
    // Leave web-dependency modules as `Unknown` so L4 attribution inspects real L3
    // `func main()` / server bootstrap / route evidence.
    let role_hint = if has_web_dep {
        ProjectRoleHint::Unknown
    } else if has_cli_dep {
        ProjectRoleHint::Cli
    } else {
        ProjectRoleHint::Library
    };

    let dep_range = arena.push_children(&deps);
    let ref_range = arena.push_children(&proj_refs);
    let prop_range = arena.push_children(&props);
    let dspan = doc_span(source);

    let proj_id = arena.alloc(
        dspan,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: pkg_slice,
            ecosystem: eco,
            project_type: ptype,
            role_hint,
            is_test: false,
            dependencies: dep_range,
            project_refs: ref_range,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    arena.set_parents(dep_range, proj_id);
    arena.set_parents(ref_range, proj_id);
    arena.set_parents(prop_range, proj_id);

    let children = arena.push_children(&[proj_id]);
    let doc = arena.alloc(dspan, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

#[allow(clippy::too_many_arguments)]
fn process_go_mod_line<'a>(
    source: &'a str,
    raw_line: &'a str,
    line_start: usize,
    line_idx: u32,
    module_path: &mut Option<&'a str>,
    in_require_block: &mut bool,
    in_replace_block: &mut bool,
    has_web_dep: &mut bool,
    has_cli_dep: &mut bool,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
    proj_refs: &mut Vec<NodeId>,
    props: &mut Vec<NodeId>,
) {
    let (stripped, comment) = match raw_line.split_once("//") {
        Some((code, cmt)) => (code, cmt),
        None => (raw_line, ""),
    };
    let is_indirect = comment
        .split_whitespace()
        .any(|tok| tok.eq_ignore_ascii_case("indirect"));
    let line = stripped.trim();
    if line.is_empty() {
        return;
    }
    let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
    let sp = line_span(abs_start, abs_start + line.len(), line_idx);

    if let Some(rest) = line.strip_prefix("module ") {
        let m = rest.trim().trim_matches('"');
        if !m.is_empty() {
            *module_path = Some(m);
        }
    } else if let Some(ver) = line.strip_prefix("go ") {
        let ver = ver.trim();
        if !ver.is_empty() {
            let k = arena.intern_str("go_version");
            let off = subslice_offset(source, ver);
            props.push(arena.alloc(
                sp,
                NodePayload::BuildProperty {
                    key: k,
                    value: SourceSlice::new(off, off + ver.len()),
                },
            ));
        }
    } else if line.starts_with("require (") || line == "require(" {
        *in_require_block = true;
    } else if *in_require_block && line == ")" {
        *in_require_block = false;
    } else if line.starts_with("replace (") || line == "replace(" {
        *in_replace_block = true;
    } else if *in_replace_block && line == ")" {
        *in_replace_block = false;
    } else if *in_replace_block {
        push_local_replace(source, line, sp, arena, proj_refs);
    } else if let Some(rest) = line.strip_prefix("replace ") {
        push_local_replace(source, rest, sp, arena, proj_refs);
    } else if *in_require_block {
        push_go_require(
            source,
            line,
            is_indirect,
            sp,
            has_web_dep,
            has_cli_dep,
            arena,
            deps,
        );
    } else if let Some(rest) = line.strip_prefix("require ") {
        push_go_require(
            source,
            rest,
            is_indirect,
            sp,
            has_web_dep,
            has_cli_dep,
            arena,
            deps,
        );
    }
}

fn push_local_replace(
    source: &str,
    line: &str,
    sp: TextSpan,
    arena: &mut UastArena,
    proj_refs: &mut Vec<NodeId>,
) {
    let Some((lhs, rhs)) = line.split_once("=>") else {
        return;
    };
    let Some(target) = rhs.split_whitespace().next() else {
        return;
    };
    if target.starts_with("./")
        || target.starts_with("../")
        || target == "."
        || target == ".."
    {
        let alias = lhs
            .split_whitespace()
            .next()
            .map(|a| {
                let off = subslice_offset(source, a);
                SourceSlice::new(off, off + a.len())
            })
            .unwrap_or(SourceSlice::EMPTY);
        let off = subslice_offset(source, target);
        proj_refs.push(arena.alloc(
            sp,
            NodePayload::ProjectReference {
                target_path: SourceSlice::new(off, off + target.len()),
                alias,
                kind: ProjectRefKind::ProjectRef,
            },
        ));
    }
}

#[allow(clippy::too_many_arguments)]
fn push_go_require(
    source: &str,
    line: &str,
    is_indirect: bool,
    sp: TextSpan,
    has_web_dep: &mut bool,
    has_cli_dep: &mut bool,
    arena: &mut UastArena,
    deps: &mut Vec<NodeId>,
) {
    let mut parts = line.split_whitespace();
    let Some(pkg) = parts.next() else {
        return;
    };
    let ver = parts.next();
    if !is_indirect {
        let low = pkg.to_ascii_lowercase();
        if low.contains("gin-gonic/gin")
            || low.contains("labstack/echo")
            || low.contains("gofiber/fiber")
            || low.contains("go-chi/chi")
            || low.contains("gorilla/mux")
            || low.contains("google.golang.org/grpc")
            || low.contains("connectrpc.com/connect")
        {
            *has_web_dep = true;
        } else if low.contains("spf13/cobra") || low.contains("urfave/cli") {
            *has_cli_dep = true;
        }
    }

    let p_off = subslice_offset(source, pkg);
    let v_slice = match ver {
        Some(v) => {
            let v_off = subslice_offset(source, v);
            SourceSlice::new(v_off, v_off + v.len())
        }
        None => SourceSlice::EMPTY,
    };
    deps.push(arena.alloc(
        sp,
        NodePayload::PackageDependency {
            name: SourceSlice::new(p_off, p_off + pkg.len()),
            version: v_slice,
            scope: if is_indirect {
                DependencyScope::Optional
            } else {
                DependencyScope::Runtime
            },
            is_workspace_inherited: false,
        },
    ));
}
