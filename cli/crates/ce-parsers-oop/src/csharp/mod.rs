//! C# language parser (`tree-sitter-c-sharp`) for CodeExplorer.
//!
//! Extracts files, namespaces, types (`class`, `interface`, `struct`, `record`, `enum`),
//! methods, constructors, local functions, properties, fields, events, ASP.NET Core /
//! Minimal API endpoints, SQL queries, EF Core `DbSet<T>` tables, and SIG gate metrics
//! (`cyclomatic_complexity`, `visibility`, `is_async`, `is_static`, `has_empty_catch`,
//! `magic_number_count`, `parameter_count`, `attributes`, `namespace`).

pub mod libraries;
pub mod razor;
pub mod xaml;

pub use libraries::csharp_extension_registry;
pub use razor::RazorParser;
pub use xaml::XamlParser;

use std::sync::LazyLock;

use ce_parsers_shared::{
    BaseTypeSite, CallArg, CallSite, DecoratorSite, ExtractedEdge, ExtractedNode, FileSemantics,
    LanguageParser, MemberTypeSite, MethodSite, NodeKind, ParseContext, ParseResult, ParsedFile,
    RelationshipKind, SemanticContext, UnresolvedRef, child_by_field_text, emit_uast_scopes,
    extract_file_node, first_child_of_kind_id, ids, is_generic_test_dir, line_range, node_text,
    node_text_trimmed, parse_tree, start_position_1based, walk_preorder, walk_preorder_pruning,
};
use ce_uast::UastArena;
use rustc_hash::FxHashSet;
use serde_json::Value;
use tree_sitter::{Language, Node};

static CSHARP_LANGUAGE: LazyLock<Language> = LazyLock::new(|| tree_sitter_c_sharp::LANGUAGE.into());

const CSHARP_SCOPE_PROFILE: ce_uast::enricher::ScopeAnalysisProfile<'static> =
    ce_uast::enricher::ScopeAnalysisProfile {
        linear_scan_methods: &[
            "FirstOrDefault",
            "SingleOrDefault",
            "Any",
            "All",
            "Where",
            "Find",
            "FindIndex",
            "FindLast",
            "RemoveAll",
            "IndexOf",
            "LastIndexOf",
        ],
        functional_loop_methods: &["ForEach", "ForEachAsync", "Select", "Where"],
    };

/// Tree-sitter backed C# parser (`.cs`).
#[derive(Debug, Default, Clone, Copy)]
pub struct CSharpParser;

impl CSharpParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl LanguageParser for CSharpParser {
    #[inline]
    fn name(&self) -> &'static str {
        "csharp"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["cs"]
    }

    fn is_test_file(&self, rel_path: &str) -> bool {
        if is_generic_test_dir(rel_path) {
            return true;
        }
        let fname = rel_path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(rel_path)
            .to_ascii_lowercase();
        fname.ends_with("tests.cs") || fname.ends_with("test.cs")
    }

    fn parse_to_uast(
        &self,
        ctx: &ParseContext<'_>,
    ) -> Option<(ce_uast::UastArena, ce_uast::NodeId)> {
        let tree = parse_tree(&CSHARP_LANGUAGE, ctx.source, self.name()).ok()?;
        let mut arena = ce_uast::UastArena::with_capacity(256);
        let root = uast::convert_csharp_file_to_uast(&mut arena, tree.root_node(), ctx.source);
        Some((arena, root))
    }

    fn scope_profile(&self) -> ce_uast::enricher::ScopeAnalysisProfile<'static> {
        CSHARP_SCOPE_PROFILE
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::CSHARP_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        4
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let tree = parse_tree(&CSHARP_LANGUAGE, ctx.source, self.name())?;
        let mut pf =
            ParsedFile::new(ctx.file_path, self.name()).with_semantic_profile(self.semantic_profile());
        let is_test_file = ctx.is_test_project || self.is_test_file(ctx.file_path);
        let file_node = extract_file_node(ctx, self.name()).with_prop("is_test", is_test_file);
        pf.add_node(file_node);

        let project_key = ctx.project_name.unwrap_or("default");
        let (file_namespace, imports, semantics) = {
            let mut walker = CSharpWalker {
                ctx,
                file_id: ctx.file_id(),
                file_namespace: None,
                pf: &mut pf,
                namespace_stack: Vec::new(),
                imports: Vec::new(),
                semantics: FileSemantics::default(),
                seen_fn_ids: FxHashSet::default(),
                seen_table_ids: FxHashSet::default(),
                seen_scope_ids: FxHashSet::default(),
                seen_lit_ids: FxHashSet::default(),
                query_counter: 0,
                first_global_stmt_line: None,
                uast_arena: UastArena::with_capacity(64),
            };

            let root = tree.root_node();
            let file_id = walker.file_id.clone();
            walker.visit_children(root, &file_id, None, is_test_file);
            if !is_test_file
                && let Some(gline) = walker.first_global_stmt_line
            {
                let fname = ctx.file_name();
                let ep_id = ids::entrypoint_id(project_key, "top-level", fname);
                walker.pf.add_node(
                    ExtractedNode::new(&ep_id, NodeKind::EntryPoint, fname)
                        .with_path(ctx.file_path)
                        .with_file_path(ctx.file_path)
                        .with_language("csharp")
                        .with_line_range(gline, gline)
                        .with_prop("entrypoint_kind", "top-level"),
                );
                walker.pf.add_edge(ExtractedEdge::new(
                    &file_id,
                    &ep_id,
                    RelationshipKind::HasEntrypoint,
                ));
                ce_parsers_shared::promote_file_calls_to_module_init(
                    walker.pf,
                    ctx.file_path,
                    &file_id,
                    "csharp",
                    is_test_file,
                    true,
                );
            }
            (walker.file_namespace, walker.imports, walker.semantics)
        };

        if let Some(ns) = file_namespace
            && let Some(file_node) = pf.nodes.first_mut()
        {
            file_node.set_prop("namespace", ns);
        }

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &imports,
            is_test: is_test_file,
        };
        libraries::csharp_extension_registry().apply(&semantics, &sem_ctx, &mut pf);

        Ok(pf)
    }
}

struct CSharpWalker<'a, 'b> {
    ctx: &'a ParseContext<'a>,
    file_id: String,
    file_namespace: Option<String>,
    pf: &'b mut ParsedFile,
    namespace_stack: Vec<String>,
    imports: Vec<String>,
    semantics: FileSemantics<'a>,
    seen_fn_ids: FxHashSet<String>,
    seen_table_ids: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    seen_lit_ids: FxHashSet<String>,
    query_counter: u32,
    first_global_stmt_line: Option<u32>,
    uast_arena: UastArena,
}

impl<'a, 'b> CSharpWalker<'a, 'b> {
    fn current_namespace(&self) -> Option<String> {
        if self.namespace_stack.is_empty() {
            None
        } else {
            Some(self.namespace_stack.join("."))
        }
    }

    fn visit_children(
        &mut self,
        parent: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_is_test: bool,
    ) {
        let mut cursor = parent.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            self.visit_node(
                cursor.node(),
                parent_id,
                enclosing_type,
                enclosing_is_test,
            );
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn visit_node(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        enclosing_is_test: bool,
    ) {
        let k = kinds();
        let kid = node.kind_id();
        if kid == k.using_directive {
            self.handle_using(node);
        } else if kid == k.namespace_declaration {
            self.handle_namespace(node, parent_id, false, enclosing_is_test);
        } else if kid == k.file_scoped_namespace_declaration {
            self.handle_namespace(node, parent_id, true, enclosing_is_test);
        } else if kid == k.class_declaration {
            self.handle_type_decl(node, parent_id, enclosing_type, "class", enclosing_is_test);
        } else if kid == k.interface_declaration {
            self.handle_type_decl(
                node,
                parent_id,
                enclosing_type,
                "interface",
                enclosing_is_test,
            );
        } else if kid == k.struct_declaration {
            self.handle_type_decl(node, parent_id, enclosing_type, "struct", enclosing_is_test);
        } else if kid == k.record_declaration {
            self.handle_type_decl(node, parent_id, enclosing_type, "record", enclosing_is_test);
        } else if kid == k.enum_declaration {
            // C# `CSharpFileVisitor` does not materialize `enum` declarations as `Type` nodes.
        } else if kid == k.method_declaration {
            self.handle_callable(
                node,
                parent_id,
                enclosing_type,
                "method",
                enclosing_is_test,
            );
        } else if kid == k.constructor_declaration {
            self.handle_callable(
                node,
                parent_id,
                enclosing_type,
                "constructor",
                enclosing_is_test,
            );
        } else if kid == k.property_declaration {
            self.handle_property(node, parent_id, enclosing_type, enclosing_is_test);
        } else if kid == k.field_declaration {
            self.handle_field(node, parent_id, enclosing_type, false, enclosing_is_test);
        } else if kid == k.event_field_declaration || kid == k.event_declaration {
            self.handle_field(node, parent_id, enclosing_type, true, enclosing_is_test);
        } else if kid == k.global_statement {
            // Top-level statements in Program.cs (e.g. Minimal APIs, SQL, calls)
            if self.first_global_stmt_line.is_none() {
                self.first_global_stmt_line = Some(line_range(node).0);
            }
            let file_id = self.file_id.clone();
            self.scan_body_semantics(node, &file_id, enclosing_type, enclosing_is_test, &[], None);
        } else if kid == k.declaration_list
            || kid == k.compilation_unit
            || kid == k.preproc_if
            || kid == k.preproc_region
        {
            self.visit_children(
                node,
                parent_id,
                enclosing_type,
                enclosing_is_test,
            );
        }
    }

    fn handle_using(&mut self, node: Node<'_>) {
        let src = self.ctx.source;
        let k = kinds();
        // Extract the imported namespace / type name
        let target = node
            .child_by_field_name("name")
            .map(|n| node_text_trimmed(n, src))
            .or_else(|| {
                let mut cursor = node.walk();
                let mut found = None;
                if cursor.goto_first_child() {
                    loop {
                        let c = cursor.node();
                        let cid = c.kind_id();
                        if cid == k.qualified_name
                            || cid == k.identifier
                            || cid == k.generic_name
                            || cid == k.alias_qualified_name
                        {
                            found = Some(node_text_trimmed(c, src));
                        }
                        if !cursor.goto_next_sibling() {
                            break;
                        }
                    }
                }
                found
            });

        if let Some(target) = target
            && !target.is_empty()
        {
            self.imports.push(target.to_owned());
            let (line, _) = start_position_1based(node);
            self.pf.add_unresolved(
                UnresolvedRef::new(&self.file_id, target, RelationshipKind::DependsOn)
                    .with_line(line)
                    .with_prop("import_kind", "using"),
            );
        }
    }

    fn handle_namespace(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        file_scoped: bool,
        enclosing_is_test: bool,
    ) {
        let src = self.ctx.source;
        let k = kinds();
        let ns_name = child_by_field_text(node, "name", src)
            .or_else(|| {
                first_child_of_kind_id(node, k.qualified_name)
                    .or_else(|| first_child_of_kind_id(node, k.identifier))
                    .map(|n| node_text_trimmed(n, src))
            })
            .unwrap_or("");

        if ns_name.is_empty() {
            self.visit_children(node, parent_id, None, enclosing_is_test);
            return;
        }

        // Do NOT emit C# namespaces as NodeKind::Package (Package is strictly external NuGet/npm).
        // Track namespace in namespace_stack and record it as a property on File, Type, and Function.
        self.namespace_stack.push(ns_name.to_owned());
        if self.file_namespace.is_none() {
            self.file_namespace = self.current_namespace();
        }
        if file_scoped {
            // In tree-sitter-c-sharp, file-scoped namespace siblings live on the parent
            // `compilation_unit` or inside the `file_scoped_namespace_declaration` itself.
            self.visit_children(node, parent_id, None, enclosing_is_test);
        } else {
            if let Some(body) = node.child_by_field_name("body") {
                self.visit_children(body, parent_id, None, enclosing_is_test);
            } else {
                self.visit_children(node, parent_id, None, enclosing_is_test);
            }
            self.namespace_stack.pop();
        }
    }

    fn handle_type_decl(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        type_kind: &'static str,
        enclosing_is_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };

        let qualified_name = match enclosing_type {
            Some(enc) => {
                let mut s = String::with_capacity(enc.len() + 1 + name.len());
                s.push_str(enc);
                s.push('.');
                s.push_str(name);
                s
            }
            None => name.to_owned(),
        };

        let type_id = ids::type_id(self.ctx.file_path, &qualified_name);
        let (start_line, end_line) = line_range(node);
        let (_, start_col) = start_position_1based(node);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);
        let mods = collect_modifiers(node, src);
        let attrs = collect_attributes(node, src);
        let ns = self.current_namespace();
        let type_is_test = enclosing_is_test || has_test_attribute(&attrs);

        let full_symbol = match &ns {
            Some(ns_str) => {
                let mut s = String::with_capacity(ns_str.len() + 1 + qualified_name.len());
                s.push_str(ns_str);
                s.push('.');
                s.push_str(&qualified_name);
                s
            }
            None => qualified_name.clone(),
        };

        let mut extracted = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("csharp")
            .with_symbol(&full_symbol)
            .with_visibility(mods.visibility)
            .with_line_range(start_line, end_line)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", loc)
            .with_prop("type_kind", type_kind)
            .with_prop("is_test", type_is_test)
            .with_prop("is_static", mods.is_static)
            .with_prop("is_abstract", mods.is_abstract)
            .with_prop("is_sealed", mods.is_sealed)
            .with_prop("is_partial", mods.is_partial);

        if !attrs.is_empty() {
            extracted = extracted.with_prop("attributes", Value::from(attrs.clone()));
        }
        if let Some(ref ns_str) = ns {
            extracted = extracted.with_prop("namespace", ns_str.as_str());
        }

        // Check base_list for inheritance, interfaces, and DbContext
        let mut is_db_context = false;
        if let Some(base_list) = first_child_of_kind_id(node, kinds().base_list) {
            let bases = extract_base_types(base_list, src);
            for base_raw in &bases {
                let base_clean = strip_generic_args(base_raw);
                if base_clean.is_empty() {
                    continue;
                }
                let simple = last_segment(base_clean);
                if matches!(simple, "DbContext" | "IdentityDbContext") {
                    is_db_context = true;
                }
                // Record BaseTypeSite for declarative framework/library extensions
                // (MassTransit, MediatR, NServiceBus, Rebus, Quartz, etc.).
                self.semantics.base_types.push(BaseTypeSite {
                    type_id: type_id.clone(),
                    type_name: name,
                    base_raw,
                    base_simple: simple,
                    line: start_line,
                    is_test: type_is_test,
                });

                let rel_kind = if is_likely_interface_name(simple) {
                    RelationshipKind::Implements
                } else {
                    RelationshipKind::InheritsFrom
                };
                self.pf.add_unresolved(
                    UnresolvedRef::new(&type_id, base_clean, rel_kind).with_line(start_line),
                );
            }
        }

        if is_db_context {
            extracted = extracted.with_prop("is_db_context", true);
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &type_id, RelationshipKind::Contains));

        // Emit properties/fields for C# record & C# 12 class/struct primary constructor parameters
        // (`record Foo(Guid OrderId, ...)`, `sealed class Scope(WorkspaceDirectoryIndex previous)`).
        if matches!(type_kind, "record" | "class" | "struct") {
            let member_kind = if type_kind == "record" { "property" } else { "field" };
            for param in extract_parameters(node, src) {
                let mut m_qual = String::with_capacity(qualified_name.len() + 1 + param.name.len());
                m_qual.push_str(&qualified_name);
                m_qual.push('.');
                m_qual.push_str(param.name);
                let mem_id = ids::member_id(self.ctx.file_path, &m_qual);
                let mut m_node = ExtractedNode::new(&mem_id, NodeKind::Member, param.name)
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("csharp")
                    .with_symbol(&m_qual)
                    .with_visibility(if type_kind == "record" { "public" } else { "private" })
                    .with_line_range(param.line, param.line)
                    .with_prop("member_kind", member_kind)
                    .with_prop("is_test", type_is_test);
                if !param.data_type.is_empty() {
                    m_node = m_node.with_prop("data_type", param.data_type);
                }
                self.pf.add_node(m_node);
                self.pf
                    .add_edge(ExtractedEdge::new(&type_id, &mem_id, RelationshipKind::Contains));
            }
        }

        // Collect type-level attributes for declarative framework extensions (e.g. ASP.NET [Route])
        collect_decorator_sites(
            node,
            &type_id,
            &type_id,
            name,
            true,
            src,
            &mut self.semantics.decorators,
        );

        // Visit body declarations
        if let Some(body) = node.child_by_field_name("body") {
            self.visit_children(
                body,
                &type_id,
                Some(&qualified_name),
                type_is_test,
            );
        }
    }

    fn handle_callable(
        &mut self,
        node: Node<'_>,
        parent_id: &str,
        enclosing_type: Option<&str>,
        member_kind: &'static str,
        enclosing_is_test: bool,
    ) {
        let src = self.ctx.source;
        let Some(name) = child_by_field_text(node, "name", src) else {
            return;
        };

        let qualified_name = match enclosing_type {
            Some(enc) => {
                let mut s = String::with_capacity(enc.len() + 1 + name.len());
                s.push_str(enc);
                s.push('.');
                s.push_str(name);
                s
            }
            None => name.to_owned(),
        };

        let (start_line, end_line) = line_range(node);
        let (_, start_col) = start_position_1based(node);
        let end_col = (node.end_position().column as u32).saturating_add(1);
        let loc = end_line.saturating_sub(start_line).saturating_add(1);

        let base_fn_id = ids::function_id(self.ctx.file_path, &qualified_name);
        let fn_id = if self.seen_fn_ids.insert(base_fn_id.clone()) {
            base_fn_id
        } else {
            let disambiguated =
                ids::function_id_with_line(self.ctx.file_path, &qualified_name, start_line);
            self.seen_fn_ids.insert(disambiguated.clone());
            disambiguated
        };

        let mods = collect_modifiers(node, src);
        let attrs = collect_attributes(node, src);
        let fn_is_test = enclosing_is_test || has_test_attribute(&attrs);
        let params = extract_parameters(node, src);
        let param_count = params.len() as u32;
        let body_opt = node
            .child_by_field_name("body")
            .or_else(|| first_child_of_kind_id(node, kinds().arrow_expression_clause));
        let uast_scope_res = body_opt.map(|body| {
            self.uast_arena.clear();
            let uast_root = uast::convert_csharp_body_to_uast(&mut self.uast_arena, body, src);
            ce_uast::enricher::analyze_function_body_scopes_with_profile(
                &self.uast_arena,
                uast_root,
                src,
                CSHARP_SCOPE_PROFILE,
            )
        });
        let metrics = uast_scope_res
            .as_ref()
            .map(|r| r.metrics)
            .unwrap_or(ce_uast::enricher::FunctionScopeMetrics {
                cyclomatic_complexity: 1,
                ..Default::default()
            });
        let complexity = metrics.cyclomatic_complexity;
        let has_empty_catch = metrics.has_empty_catch;
        let magic_number_count = metrics.magic_number_count;
        let ns = self.current_namespace();

        let full_symbol = match &ns {
            Some(ns_str) => {
                let mut s = String::with_capacity(ns_str.len() + 1 + qualified_name.len());
                s.push_str(ns_str);
                s.push('.');
                s.push_str(&qualified_name);
                s
            }
            None => qualified_name.clone(),
        };

        let is_extension = mods.is_static && params.first().is_some_and(|p| p.is_this);
        let mut extracted = ExtractedNode::new(&fn_id, NodeKind::Function, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("csharp")
            .with_symbol(&full_symbol)
            .with_visibility(mods.visibility)
            .with_line_range(start_line, end_line)
            .with_complexity(complexity)
            .with_prop("cognitive_complexity", metrics.cognitive_complexity)
            .with_prop("max_nesting_depth", metrics.max_nesting_depth)
            .with_prop("max_loop_depth", metrics.max_loop_depth)
            .with_prop("effective_loop_depth", metrics.max_loop_depth)
            .with_prop("loop_linear_scan_count", metrics.loop_linear_scan_count)
            .with_prop("start_col", start_col)
            .with_prop("end_col", end_col)
            .with_prop("line_start", start_line)
            .with_prop("line_end", end_line)
            .with_prop("loc", loc)
            .with_prop("member_kind", member_kind)
            .with_prop("is_test", fn_is_test)
            .with_prop("is_async", mods.is_async)
            .with_prop("is_static", mods.is_static)
            .with_prop("is_extension", is_extension)
            .with_prop("has_empty_catch", has_empty_catch)
            .with_prop("magic_number_count", magic_number_count)
            .with_prop("parameter_count", param_count);

        if !attrs.is_empty() {
            extracted = extracted.with_prop("attributes", Value::from(attrs));
        }
        if let Some(ref ns_str) = ns {
            extracted = extracted.with_prop("namespace", ns_str.as_str());
        }

        self.pf.add_node(extracted);
        self.pf
            .add_edge(ExtractedEdge::new(parent_id, &fn_id, RelationshipKind::Contains));

        if member_kind == "method" && mods.is_static && name == "Main" && !fn_is_test {
            let proj_key = self.ctx.project_id.unwrap_or("default");
            let ep_id = ids::entrypoint_id(proj_key, "main-method", "Main");
            self.pf.add_node(
                ExtractedNode::new(&ep_id, NodeKind::EntryPoint, "Main")
                    .with_path(self.ctx.file_path)
                    .with_file_path(self.ctx.file_path)
                    .with_language("csharp")
                    .with_line_range(start_line, end_line)
                    .with_prop("entrypoint_kind", "main-method"),
            );
            self.pf.add_edge(ExtractedEdge::new(
                &self.file_id,
                &ep_id,
                RelationshipKind::HasEntrypoint,
            ));
            self.pf.add_edge(ExtractedEdge::new(
                &ep_id,
                &fn_id,
                RelationshipKind::ImplementedBy,
            ));
        }

        // Collect method-level attributes & method sites for declarative framework extensions
        // (ASP.NET Core, Refit, Azure Functions, HotChocolate, etc.).
        if member_kind == "method" {
            collect_decorator_sites(
                node,
                parent_id,
                &fn_id,
                name,
                false,
                src,
                &mut self.semantics.decorators,
            );
            if let Some(enc) = enclosing_type {
                self.semantics.methods.push(MethodSite {
                    owner_id: parent_id.to_owned(),
                    owner_type_name: enc.to_owned(),
                    method_id: fn_id.clone(),
                    method_name: name,
                    visibility: mods.visibility,
                    line: start_line,
                    is_test: fn_is_test,
                });
            }
        }

        // Emit UAST-computed Scopes and scan method body for CallLiterals, CallArguments, CALLS, Minimal API endpoints, SQL queries, EF Core reads/writes
        if let Some(ref scope_res) = uast_scope_res {
            emit_uast_scopes(
                self.pf,
                self.ctx.file_path,
                &fn_id,
                &scope_res.scopes,
                fn_is_test,
                &mut self.seen_scope_ids,
            );
        }
        let mut sink_arg_idents: FxHashSet<&'a str> = FxHashSet::default();
        if let Some(body) = body_opt {
            self.scan_body_semantics(
                body,
                &fn_id,
                enclosing_type,
                fn_is_test,
                &params,
                Some(&mut sink_arg_idents),
            );
        }

        // Record parameter type bindings (for receiver-typed CALLS resolution), emit
        // `Function -[:USES_TYPE]-> Type`, and record Layer 3 `FnParamSignal`s for Layer 5
        // interprocedural `SemanticArgumentPropagator`.
        for (idx, param) in params.iter().enumerate() {
            if !param.data_type.is_empty() {
                self.pf.add_var_binding(param.name, param.data_type);
                emit_csharp_param_type_uses(self.pf, &fn_id, param.data_type, param.line);
            }
            if !fn_is_test {
                let _ = &sink_arg_idents;
                self.pf.fn_params.push(ce_parsers_shared::FnParamSignal {
                    fn_id: fn_id.clone(),
                    file_path: self.ctx.file_path.to_owned(),
                    language: "csharp".to_owned(),
                    index: idx,
                    name: param.name.to_owned(),
                    data_type: param.data_type.to_owned(),
                    line: param.line,
                    is_test: fn_is_test,
                    nature: None,
                    sink_callee: None,
                });
            }
        }
    }

}

/// Emits `Function -[:USES_TYPE]-> Type` unresolved references for every non-built-in
/// type identifier in a C# parameter type annotation (mirroring `CSharpFileVisitor.AddParameterTypeReferences`).
fn emit_csharp_param_type_uses(
    pf: &mut ParsedFile,
    fn_id: &str,
    raw_type_text: &str,
    line: u32,
) {
    let bytes = raw_type_text.as_bytes();
    let mut i = 0usize;
    let mut seen_local: Vec<&str> = Vec::new();
    while i < bytes.len() {
        while i < bytes.len() && !(bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
        {
            i += 1;
        }
        let token = raw_type_text[start..i].trim_end_matches('.');
        if token.len() <= 1 || is_csharp_builtin_type_keyword(token) {
            continue;
        }
        if !seen_local.contains(&token) {
            seen_local.push(token);
            pf.add_unresolved(
                UnresolvedRef::new(fn_id, token, RelationshipKind::UsesType).with_line(line),
            );
        }
    }
}

#[inline]
fn is_csharp_builtin_type_keyword(tok: &str) -> bool {
    matches!(
        tok,
        "bool"
            | "byte"
            | "sbyte"
            | "char"
            | "decimal"
            | "double"
            | "float"
            | "int"
            | "uint"
            | "nint"
            | "nuint"
            | "long"
            | "ulong"
            | "short"
            | "ushort"
            | "object"
            | "string"
            | "dynamic"
            | "void"
            | "var"
            | "in"
            | "out"
            | "ref"
            | "params"
            | "this"
            | "scoped"
            | "readonly"
            | "notnull"
    )
}

mod attributes;
mod helpers;
mod kinds;
pub(crate) mod uast;
mod walker;
#[cfg(test)]
mod tests;

use attributes::*;
use helpers::*;
use kinds::kinds;
