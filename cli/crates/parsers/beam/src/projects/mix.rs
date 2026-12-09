//! Pure UAST BEAM project manifest parser (`mix.exs`, `rebar.config`).
//!
//! Zero `std::fs`: parses only `ctx.source` into `ProjectDeclaration` or `WorkspaceDeclaration`
//! + `PackageDependency` + `ProjectReference` + `BuildProperty`.

use ce_parser_sdk::{
    ParseContext, ParseResult, ParserId, ProjectParser, line_span, subslice_offset,
};
use ce_uast::{
    DependencyScope, NodeId, NodePayload, NodeRange, ProjectRefKind, ProjectRoleHint, SourceSlice,
    TextSpan, UastArena,
};

use crate::files;

pub const ID: ParserId = ParserId("beam.mix");

pub const BEAM_PREFERRED_PARSERS: &[ParserId] = &[
    files::elixir::ID,
    files::erlang::ID,
    ce_parser_common::json::ID,
    ce_parser_common::yaml::ID,
];

#[derive(Debug, Default, Clone, Copy)]
pub struct MixProjectParser;

impl ProjectParser for MixProjectParser {
    #[inline]
    fn id(&self) -> ParserId {
        ID
    }

    #[inline]
    fn ecosystem(&self) -> &'static str {
        "hex"
    }

    fn manifest_patterns(&self) -> &'static [&'static str] {
        &["mix.exs", "rebar.config"]
    }

    fn is_config_file(&self, file_name: &str) -> bool {
        let low = file_name.to_ascii_lowercase();
        low == "mix.lock"
            || low == "rebar.lock"
            || low == "sys.config"
            || low == "vm.args"
            || low == "runtime.exs"
            || low == "config.exs"
    }

    fn ignore_dirs(&self) -> &'static [&'static str] {
        &["_build", "deps", ".elixir_ls", "cover", "priv/static"]
    }

    fn preferred_parsers(&self) -> &'static [ParserId] {
        BEAM_PREFERRED_PARSERS
    }

    fn parse_manifest_to_uast(&self, ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
        if ctx.file_name().eq_ignore_ascii_case("rebar.config") {
            parse_rebar_config(ctx)
        } else {
            parse_mix_exs(ctx)
        }
    }
}

fn parse_mix_exs(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut deps = Vec::new();
    let mut proj_refs = Vec::new();
    let mut props = Vec::new();

    let mut app_name: Option<&str> = None;
    let mut apps_path: Option<&str> = None;
    let mut is_web = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            if app_name.is_none()
                && let Some(idx) = trimmed.find("app:")
            {
                let rest = trimmed[idx + 4..].trim();
                if let Some(atom) = rest.strip_prefix(':') {
                    let n = atom
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or("");
                    if !n.is_empty() {
                        app_name = Some(n);
                    }
                }
            }
            if let Some(idx) = trimmed.find("apps_path:")
                && let Some(val) = extract_first_quoted(&trimmed[idx + 10..])
            {
                apps_path = Some(val);
                let off = subslice_offset(source, val);
                proj_refs.push(arena.alloc(
                    sp,
                    NodePayload::ProjectReference {
                        target_path: SourceSlice::new(off, off + val.len()),
                        alias: SourceSlice::EMPTY,
                        kind: ProjectRefKind::WorkspaceGlob,
                    },
                ));
            }
            if let Some(idx) = trimmed.find("elixir:")
                && let Some(ver) = extract_first_quoted(&trimmed[idx + 7..])
            {
                let k = arena.intern_str("elixir");
                let off = subslice_offset(source, ver);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + ver.len()),
                    },
                ));
            }
            if let Some(idx) = trimmed.find("version:")
                && let Some(ver) = extract_first_quoted(&trimmed[idx + 8..])
            {
                let k = arena.intern_str("version");
                let off = subslice_offset(source, ver);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + ver.len()),
                    },
                ));
            }
            if let Some(rest) = trimmed.strip_prefix("{:") {
                let pkg = rest
                    .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or("");
                if !pkg.is_empty() {
                    if matches!(pkg, "phoenix" | "plug" | "bandit" | "cowboy") {
                        is_web = true;
                    }
                    let ver = extract_first_quoted(rest);
                    let scope = if rest.contains("only: :test") {
                        DependencyScope::Test
                    } else if rest.contains("only: :dev") || rest.contains("only: [:dev") {
                        DependencyScope::Dev
                    } else {
                        DependencyScope::Runtime
                    };
                    let p_off = subslice_offset(source, pkg);
                    let v_slice = match ver {
                        Some(v) => {
                            let off = subslice_offset(source, v);
                            SourceSlice::new(off, off + v.len())
                        }
                        None => SourceSlice::EMPTY,
                    };
                    deps.push(arena.alloc(
                        sp,
                        NodePayload::PackageDependency {
                            name: SourceSlice::new(p_off, p_off + pkg.len()),
                            version: v_slice,
                            scope,
                            is_workspace_inherited: rest.contains("in_umbrella: true"),
                        },
                    ));
                }
            }
        }

        line_start += raw_line.len();
    }

    let fallback = parent_dir_name(ctx.file_path).unwrap_or("elixir-app");
    let name_str = app_name.unwrap_or(fallback);
    let name_slice = arena.intern_str(name_str);
    let pkg_slice = arena.intern_str(name_str);
    let eco_slice = arena.intern_str("hex");
    let ptype_slice = arena.intern_str("mix");

    let dep_range = arena.push_children(&deps);
    let ref_range = arena.push_children(&proj_refs);
    let prop_range = arena.push_children(&props);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };

    let root_child = if apps_path.is_some() && app_name.is_none() {
        let ws = arena.alloc(
            doc_span,
            NodePayload::WorkspaceDeclaration {
                name: name_slice,
                ecosystem: eco_slice,
                members: ref_range,
                dependencies: dep_range,
                properties: prop_range,
            },
        );
        arena.set_parents(ref_range, ws);
        arena.set_parents(dep_range, ws);
        arena.set_parents(prop_range, ws);
        ws
    } else {
        let role_hint = if is_web {
            ProjectRoleHint::Service
        } else {
            ProjectRoleHint::Library
        };
        let proj = arena.alloc(
            doc_span,
            NodePayload::ProjectDeclaration {
                name: name_slice,
                package_name: pkg_slice,
                ecosystem: eco_slice,
                project_type: ptype_slice,
                role_hint,
                is_test: false,
                dependencies: dep_range,
                project_refs: ref_range,
                properties: prop_range,
                entries: NodeRange::EMPTY,
            },
        );
        arena.set_parents(dep_range, proj);
        arena.set_parents(ref_range, proj);
        arena.set_parents(prop_range, proj);
        proj
    };

    let children = arena.push_children(&[root_child]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn parse_rebar_config(ctx: &ParseContext<'_>) -> ParseResult<(UastArena, NodeId)> {
    let source = ctx.source;
    let mut arena = UastArena::with_capacity((source.len() / 48).max(32));
    let mut deps = Vec::new();
    let mut props = Vec::new();
    let mut is_web = false;
    let mut in_deps = false;

    let (body, mut line_start) = ce_parser_sdk::strip_utf8_bom(source);
    for (line_idx, raw_line) in body.split_inclusive('\n').enumerate() {
        let trimmed = raw_line.trim();
        let abs_start = line_start + (raw_line.len() - raw_line.trim_start().len());
        let sp = line_span(abs_start, abs_start + trimmed.len(), line_idx as u32);

        if !trimmed.is_empty() && !trimmed.starts_with('%') {
            if trimmed.contains("{deps,") {
                in_deps = true;
            }
            if let Some(rest) = trimmed.strip_prefix("{erl_opts,") {
                let k = arena.intern_str("erl_opts");
                let v = rest.trim().trim_end_matches("}.").trim_end_matches('}');
                let off = subslice_offset(source, v);
                props.push(arena.alloc(
                    sp,
                    NodePayload::BuildProperty {
                        key: k,
                        value: SourceSlice::new(off, off + v.len()),
                    },
                ));
            }
            if in_deps {
                // Scan `{pkg, "1.2.3"}` or `{pkg, {git, ...}}` entries on the line
                let mut scan = trimmed;
                while let Some(open) = scan.find('{') {
                    let after = &scan[open + 1..];
                    let pkg = after
                        .trim_start()
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .next()
                        .unwrap_or("");
                    if !pkg.is_empty() && !matches!(pkg, "deps" | "git" | "tag" | "branch" | "ref")
                    {
                        if matches!(pkg, "cowboy" | "elli" | "nova" | "ranch") {
                            is_web = true;
                        }
                        let after_pkg = &after[after.find(pkg).unwrap_or(0) + pkg.len()..];
                        let entry_end = after_pkg.find('}').unwrap_or(after_pkg.len());
                        let ver = extract_first_quoted(&after_pkg[..entry_end]);
                        let p_off = subslice_offset(source, pkg);
                        let v_slice = match ver {
                            Some(v) => {
                                let off = subslice_offset(source, v);
                                SourceSlice::new(off, off + v.len())
                            }
                            None => SourceSlice::EMPTY,
                        };
                        deps.push(arena.alloc(
                            sp,
                            NodePayload::PackageDependency {
                                name: SourceSlice::new(p_off, p_off + pkg.len()),
                                version: v_slice,
                                scope: DependencyScope::Runtime,
                                is_workspace_inherited: false,
                            },
                        ));
                    }
                    scan = after;
                }
                if trimmed.contains("]}.") || trimmed.ends_with("].") {
                    in_deps = false;
                }
            }
        }

        line_start += raw_line.len();
    }

    let name_str = parent_dir_name(ctx.file_path).unwrap_or("erlang-app");
    let name_slice = arena.intern_str(name_str);
    let pkg_slice = arena.intern_str(name_str);
    let eco_slice = arena.intern_str("hex");
    let ptype_slice = arena.intern_str("rebar3");

    let dep_range = arena.push_children(&deps);
    let prop_range = arena.push_children(&props);
    let doc_span = TextSpan {
        start_byte: 0,
        end_byte: source.len() as u32,
        start_line: 0,
        start_col: 0,
        end_line: source.lines().count().saturating_sub(1) as u32,
        end_col: 0,
    };

    let proj = arena.alloc(
        doc_span,
        NodePayload::ProjectDeclaration {
            name: name_slice,
            package_name: pkg_slice,
            ecosystem: eco_slice,
            project_type: ptype_slice,
            role_hint: if is_web {
                ProjectRoleHint::Service
            } else {
                ProjectRoleHint::Library
            },
            is_test: false,
            dependencies: dep_range,
            project_refs: NodeRange::EMPTY,
            properties: prop_range,
            entries: NodeRange::EMPTY,
        },
    );
    arena.set_parents(dep_range, proj);
    arena.set_parents(prop_range, proj);

    let children = arena.push_children(&[proj]);
    let doc = arena.alloc(doc_span, NodePayload::Document { children });
    arena.set_parents(children, doc);
    arena.root = Some(doc);
    Ok((arena, doc))
}

fn extract_first_quoted(s: &str) -> Option<&str> {
    let s = s.trim();
    for q in ['"', '\''] {
        if let Some(start) = s.find(q) {
            let rest = &s[start + 1..];
            if let Some(end) = rest.find(q) {
                let inner = rest[..end].trim();
                if !inner.is_empty() {
                    return Some(inner);
                }
            }
        }
    }
    None
}

fn parent_dir_name(rel_path: &str) -> Option<&str> {
    let norm = rel_path.trim_matches(['/', '\\']);
    let (dir, _) = norm.rsplit_once(['/', '\\'])?;
    let base = dir.rsplit(['/', '\\']).next().unwrap_or(dir);
    (!base.is_empty()).then_some(base)
}
