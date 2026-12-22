//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-js` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_js::files::{sfc, typescript};
use ce_parser_js::projects::{package_json, tsconfig, wrangler};
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{DependencyScope, NodePayload, ProjectRefKind, ProjectRoleHint, PropertySheetKind};

#[test]
fn typescript_emits_typed_uast_nodes() {
    let src = r#"
import { Controller, Get } from '@nestjs/common';

@Controller('/orders')
export class OrdersController extends BaseController implements IOrders {
    @Get('/:id')
    async getOrder(id: string): Promise<Order> {
        try {
            return await this.service.findById(id);
        } catch (err) {
            /* intentionally ignored */
        }
    }
}
"#;
    let ctx = ParseContext::new("src/orders.controller.ts", src);
    let (arena, root) = typescript::TypeScriptParser
        .parse_to_uast(&ctx)
        .expect("parse TypeScript");

    assert_eq!(arena.all_imports.len(), 2); // import + export_statement
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 1);

    let mut has_controller_ann = false;
    let mut has_get_ann = false;
    let mut has_base_type = false;
    let mut has_commented_catch_block = false;

    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::TypeDeclaration {
                    annotations,
                    base_types,
                    ..
                } => {
                    for &aid in arena.children_of(*annotations) {
                        if let Some(an) = arena.get(aid)
                            && let NodePayload::Annotation { name, .. } = &an.payload
                            && arena.slice_trimmed(*name, src) == "Controller"
                        {
                            has_controller_ann = true;
                        }
                    }
                    if !base_types.is_empty() {
                        has_base_type = true;
                    }
                }
                NodePayload::FunctionDeclaration { annotations, .. } => {
                    for &aid in arena.children_of(*annotations) {
                        if let Some(an) = arena.get(aid)
                            && let NodePayload::Annotation { name, .. } = &an.payload
                            && arena.slice_trimmed(*name, src) == "Get"
                        {
                            has_get_ann = true;
                        }
                    }
                }
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    has_commented_catch_block = true;
                }
                _ => {}
            }
        }
        true
    });

    assert!(has_controller_ann, "class @Controller annotation must be populated");
    assert!(has_get_ann, "method @Get annotation must be populated");
    assert!(has_base_type, "BaseTypeClause must be populated");
    assert!(
        has_commented_catch_block,
        "BlockStatement.has_comment must be preserved"
    );
}

#[test]
fn tsx_emits_ui_elements_and_arrow_functions() {
    let src = r#"
import React from 'react';

export const OrderCard = ({ id }: { id: string }) => {
    return (
        <CardWrapper>
            <OrderBadge orderId={id} />
        </CardWrapper>
    );
};
"#;
    let ctx = ParseContext::new("src/OrderCard.tsx", src);
    let (arena, root) = typescript::TypeScriptParser
        .parse_to_uast(&ctx)
        .expect("parse TSX");

    assert_eq!(arena.all_functions.len(), 1);
    let mut ui_tags = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::UiElement { tag_name, .. } = &n.payload
        {
            ui_tags.push(arena.slice_trimmed(*tag_name, src));
        }
        true
    });
    assert!(ui_tags.contains(&"CardWrapper"));
    assert!(ui_tags.contains(&"OrderBadge"));
}

#[test]
fn sfc_splices_vue_and_astro_scripts_via_registry_and_splice_from_window() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&JsPlatform);

    let vue_src = r#"<template>
  <div class="card">
    <UserAvatar :id="userId" />
    <ActionButton @click="save" />
  </div>
</template>

<script setup lang="ts">
import { ref } from 'vue';
const userId = ref('42');
async function save() {
  await fetch('/api/users');
}
</script>
"#;
    let ctx = ParseContext::new("src/components/UserCard.vue", vue_src).with_registry(&reg);
    let (arena, root) = sfc::SfcParser.parse_to_uast(&ctx).expect("parse Vue SFC");

    assert!(arena.all_functions.iter().any(|&id| {
        arena.get(id).is_some_and(|n| match &n.payload {
            NodePayload::FunctionDeclaration { name, .. } => {
                arena.slice_trimmed(*name, vue_src) == "save"
            }
            _ => false,
        })
    }));
    let mut ui_tags = Vec::new();
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id)
            && let NodePayload::UiElement { tag_name, .. } = &n.payload
        {
            ui_tags.push(arena.slice_trimmed(*tag_name, vue_src));
        }
        true
    });
    assert!(ui_tags.contains(&"UserAvatar"));
    assert!(ui_tags.contains(&"ActionButton"));

    let astro_src = r#"---
import Layout from '../layouts/Layout.astro';
function loadTitle(id: string) { return id; }
---
<Layout title="Home"><HeroBanner /></Layout>
"#;
    let actx = ParseContext::new("src/pages/index.astro", astro_src).with_registry(&reg);
    let (a_arena, _) = sfc::SfcParser.parse_to_uast(&actx).expect("parse Astro");
    assert!(a_arena.all_functions.iter().any(|&id| {
        a_arena.get(id).is_some_and(|n| match &n.payload {
            NodePayload::FunctionDeclaration { name, .. } => {
                a_arena.slice_trimmed(*name, astro_src) == "loadTitle"
            }
            _ => false,
        })
    }));
}

#[test]
fn package_json_pnpm_tsconfig_and_wrangler_emit_manifest_uast() {
    let pkg_src = r#"{
  "name": "@acme/web",
  "version": "1.2.0",
  "dependencies": {
    "react": "^19.0.0",
    "@acme/ui": "workspace:*"
  },
  "devDependencies": {
    "typescript": "^5.7.0"
  },
  "workspaces": ["packages/*"]
}"#;
    let (pa, proot) = package_json::PackageJsonParser
        .parse_manifest_to_uast(&ParseContext::new("package.json", pkg_src))
        .expect("package.json");
    let mut found_proj = false;
    let mut found_ws = false;
    let mut found_react = false;
    pa.walk_preorder_pruning(proot, |id| {
        if let Some(n) = pa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name,
                    package_name,
                    role_hint,
                    ..
                } => {
                    assert_eq!(pa.slice_trimmed(*name, pkg_src), "web");
                    assert_eq!(pa.slice_trimmed(*package_name, pkg_src), "@acme/web");
                    // Workspace roots (`"workspaces": [...]`) stay `Library` (workspace aggregator),
                    // never promoted to `Frontend` app by bare `react`.
                    assert_eq!(*role_hint, ProjectRoleHint::Library);
                    found_proj = true;
                }
                NodePayload::WorkspaceDeclaration { .. } => found_ws = true,
                NodePayload::PackageDependency { name, scope, .. }
                    if pa.slice_trimmed(*name, pkg_src) == "react" =>
                {
                    assert_eq!(*scope, DependencyScope::Runtime);
                    found_react = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_proj && found_ws && found_react);

    let pnpm_src = "packages:\n  - 'apps/*'\n  - 'packages/*'\n";
    let (pwa, pwroot) = package_json::PackageJsonParser
        .parse_manifest_to_uast(&ParseContext::new("pnpm-workspace.yaml", pnpm_src))
        .expect("pnpm-workspace.yaml");
    let mut glob_count = 0;
    pwa.walk_preorder_pruning(pwroot, |id| {
        if let Some(n) = pwa.get(id)
            && let NodePayload::ProjectReference { kind, .. } = &n.payload
            && *kind == ProjectRefKind::WorkspaceGlob
        {
            glob_count += 1;
        }
        true
    });
    assert_eq!(glob_count, 2);

    let ts_src = r#"{
  // Base config
  "extends": "../tsconfig.base.json",
  "compilerOptions": {
    "target": "ES2022",
    "strict": true,
  },
  "references": [{ "path": "../shared" }]
}"#;
    let (ta, troot) = tsconfig::TsconfigParser
        .parse_manifest_to_uast(&ParseContext::new("apps/web/tsconfig.json", ts_src))
        .expect("tsconfig.json");
    let mut found_sheet = false;
    let mut found_ref = false;
    ta.walk_preorder_pruning(troot, |id| {
        if let Some(n) = ta.get(id) {
            match &n.payload {
                NodePayload::PropertySheetDeclaration { kind, extends, .. } => {
                    assert_eq!(*kind, PropertySheetKind::CompilerConfig);
                    assert_eq!(ta.slice_trimmed(*extends, ts_src), "../tsconfig.base.json");
                    found_sheet = true;
                }
                NodePayload::ProjectReference { target_path, .. } => {
                    assert_eq!(ta.slice_trimmed(*target_path, ts_src), "../shared");
                    found_ref = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_sheet && found_ref);

    let wrangler_src = r#"
name = "orders-worker"
main = "src/index.ts"
compatibility_date = "2025-01-01"

[[d1_databases]]
binding = "DB"
database_name = "orders-db"

[[services]]
binding = "AUTH"
service = "auth-worker"
"#;
    let (wa, wroot) = wrangler::WranglerParser
        .parse_manifest_to_uast(&ParseContext::new("workers/orders/wrangler.toml", wrangler_src))
        .expect("wrangler.toml");
    let mut found_worker = false;
    let mut found_svc_ref = false;
    wa.walk_preorder_pruning(wroot, |id| {
        if let Some(n) = wa.get(id) {
            match &n.payload {
                NodePayload::ProjectDeclaration {
                    name, project_type, ..
                } => {
                    assert_eq!(wa.slice_trimmed(*name, wrangler_src), "orders-worker");
                    assert_eq!(wa.slice_trimmed(*project_type, wrangler_src), "cloudflare-worker");
                    found_worker = true;
                }
                NodePayload::ProjectReference { target_path, .. }
                    if wa.slice_trimmed(*target_path, wrangler_src) == "auth-worker" =>
                {
                    found_svc_ref = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_worker && found_svc_ref);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&JsPlatform);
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

#[test]
fn plain_ts_template_string_does_not_allocate_orphan_literal() {
    let src = "const x = `hello`;\n";
    let ctx = ParseContext::new("plain.ts", src);
    let (arena, _root) = typescript::TypeScriptParser
        .parse_to_uast(&ctx)
        .expect("parse TypeScript");
    let lit_count = arena
        .nodes
        .iter()
        .filter(|n| matches!(n.payload, NodePayload::LiteralExpression { .. }))
        .count();
    assert_eq!(
        lit_count, 1,
        "expected 1 LiteralExpression without orphan string_fragment node, got {lit_count}"
    );
}

#[test]
fn astro_frontmatter_with_leading_utf8_bom_extracts_imports() {
    let src = "\u{feff}---\nimport Layout from '../layouts/Layout.astro';\n---\n<Layout />\n";
    let ctx = ParseContext::new("src/pages/index.astro", src);
    let (arena, _root) = sfc::SfcParser
        .parse_to_uast(&ctx)
        .expect("parse Astro with BOM");
    assert_eq!(arena.all_imports.len(), 1);
}

#[test]
fn typescript_pkg2_grammar_constructs_parse_without_syntax_errors() {
    let ts_src = r#"
export type * from './models'
export type * as Filters from './filters'

export class Client<const in out Route extends string = '', in Req = unknown, out Res = unknown> {
    handle(): Res { return undefined as unknown as Res }
}

export const dualFn: {
    (transform: (x: number) => number): <A, E>(self: A) => A
    <A, E>(self: A, transform: (x: number) => number): A
} = undefined as any

export type Filter = {
    equals?: string
    in?: string[]
    notIn?: string[]
}

export type Esc = `line1\nline2\`${string}`
export type Named = [type: string, readonly?: number]

export async function withUsing(pool: { getConnection(): Promise<AsyncDisposable> }) {
    using res: Disposable = { [Symbol.dispose]() {} };
    await using conn: AsyncDisposable = await pool.getConnection();
    return [res, conn];
}
"#;
    let (ts_arena, _root) = typescript::TypeScriptParser
        .parse_to_uast(&ParseContext::new("src/pkg2.ts", ts_src))
        .expect("parse TS 5.x");
    assert!(
        ts_arena.syntax_errors.is_empty(),
        "unexpected TS syntax errors: {:?}",
        ts_arena.syntax_errors
    );
    assert!(ts_arena.all_imports.len() >= 2);
    assert!(!ts_arena.all_types.is_empty());

    let tsx_src = r#"
export interface Props {
    onChange: ({ target: { value }, }: { target: { value: string } }) => void;
}
export const Input = ({ onChange }: Props) => <input onChange={() => onChange({ target: { value: 'a&b' } })} />;
"#;
    let (tsx_arena, _root) = typescript::TypeScriptParser
        .parse_to_uast(&ParseContext::new("src/Input.tsx", tsx_src))
        .expect("parse TSX");
    assert!(
        tsx_arena.syntax_errors.is_empty(),
        "unexpected TSX syntax errors: {:?}",
        tsx_arena.syntax_errors
    );
}
