//! Tree-sitter Kotlin language parser (`.kt`, `.kts`) and Kotlin library semantic extensions.
//!
//! Ports all 27 files from `CodeExplorer.Parsers.Kotlin` into a single-pass Tree-sitter AST
//! walker paired with a `LazyLock`-cached declarative [`ExtensionRegistry`]:
//! - `File` (with `package`, `is_test`), `Type` (`class`, `data_class`, `interface`, `enum`,
//!   `object`, `companion_object`), `Member` (properties & primary-constructor `val`/`var`),
//!   `Function` (with cyclomatic complexity, `is_test`, `composable`), `Parameter`, `EntryPoint`
//!   (`main`, `@Scheduled`, `MethodChannel`).
//! - `Scope` (`try`, `catch` with `is_empty`/`has_comment`/`exception_type`, `branch`/`if`,
//!   `loop`/`for`/`while`/`do_while`, `switch`/`when`), `CallLiteral`, and `CallSite` collection.
//! - Framework & ORM extractors: Ktor routing DSL (`routing { route(...) { get/post/webSocket } }`),
//!   Spring Boot / WebFlux / Micronaut annotations, Exposed `Table`/`IntIdTable`/`LongIdTable`/
//!   `UUIDTable` + CRUD ops, Room `@Entity`/`@Dao`/`@Query`/`@Database`, JPA/Hibernate/Spring Data
//!   repositories, MyBatis `@Select`/`@Insert`/`@Update`/`@Delete`/`*Provider`, Retrofit/Ktorfit
//!   client interfaces, Koin/Dagger/Hilt/Kodein DI, Kafka/RabbitMQ/JMS/SQS listeners, gRPC-Kotlin,
//!   GraphQL-Kotlin / Netflix DGS, http4k, Ktorm/Komapper, SQLDelight, Realm, KMongo/MongoDB.
//! - Dispatches collected `CallSite`s to [`libraries::kotlin_extension_registry()`].

pub mod libraries;
mod libraries_structural;

pub use libraries::kotlin_extension_registry;

use std::sync::LazyLock;

use ce_parsers_shared::{
    BaseTypeSite, CallArg, CallSite, DecoratorSite, ExtractedEdge, ExtractedNode, FileSemantics,
    LanguageParser, MethodSite, NodeKind, ParseContext, ParseResult, ParsedFile, RelationshipKind,
    SemanticContext, UnresolvedRef, emit_call_literal_node, emit_external_service_call,
    emit_parameter_node, emit_uast_scopes, extract_file_node, extract_sql_table_ops,
    first_child_of_kind_id, ids, is_generic_test_dir, line_range, node_text_trimmed,
    normalize_http_route, parse_tree, start_position_1based,
};
use ce_uast::UastArena;
use regex::Regex;
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::json;
use tree_sitter::{Language, Node};

static KOTLIN_LANGUAGE: LazyLock<Language> =
    LazyLock::new(|| tree_sitter_kotlin_ng::LANGUAGE.into());

static HTTP4K_BIND_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"["'](/[^"']*)["']\s+bind\s+(?:Method\.)?(GET|POST|PUT|DELETE|PATCH|OPTIONS|HEAD)"#)
        .expect("valid regex")
});

static AWS_CLIENT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(S3Client|DynamoDbClient|SqsClient|SnsClient|EventBridgeClient|LambdaClient|SecretsManagerClient|KmsClient)\b")
        .expect("valid regex")
});

static ROOM_DB_BUILDER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"databaseBuilder\s*\([^,]+,[^,]+,\s*["']([^"']+)["']"#).expect("valid regex")
});

const MAX_CALL_SITE_ARGS: usize = 6;

/// Tree-sitter Kotlin parser (`.kt`, `.kts`).
#[derive(Debug, Default, Clone, Copy)]
pub struct KotlinParser;

impl KotlinParser {
    #[inline]
    pub const fn new() -> Self {
        Self
    }
}

impl LanguageParser for KotlinParser {
    #[inline]
    fn name(&self) -> &'static str {
        "kotlin"
    }

    #[inline]
    fn extensions(&self) -> &'static [&'static str] {
        &["kt", "kts"]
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
        fname.ends_with("tests.kt") || fname.ends_with("test.kt")
    }

    fn semantic_profile(&self) -> &'static ce_parsers_shared::LanguageSemanticProfile {
        &crate::profiles::KOTLIN_SEMANTIC_PROFILE
    }

    fn runtime_family(&self) -> u8 {
        5
    }

    fn parse(&self, ctx: &ParseContext<'_>) -> ParseResult<ParsedFile> {
        let tree = parse_tree(&KOTLIN_LANGUAGE, ctx.source, self.name())?;
        let is_test = ctx.is_test_project || self.is_test_file(ctx.file_path);
        let project_key = ctx.project_name.or(ctx.project_id).unwrap_or("default");

        let mut pf =
            ParsedFile::new(ctx.file_path, self.name()).with_semantic_profile(self.semantic_profile());
        let file_id = ctx.file_id();
        let mut file_node = extract_file_node(ctx, self.name()).with_prop("is_test", is_test);

        let k = kinds();
        let root = tree.root_node();
        let mut package_name: Option<String> = None;

        if let Some(pkg_header) = first_child_of_kind_id(root, k.package_header) {
            let pkg = extract_package_name(pkg_header, ctx.source);
            if !pkg.is_empty() {
                file_node.set_prop("package", pkg);
                package_name = Some(pkg.to_owned());
            }
        }
        pf.add_node(file_node);

        let mut imports: Vec<String> = Vec::new();
        let mut semantics = FileSemantics::default();
        let mut string_vars: FxHashMap<String, String> = FxHashMap::default();

        // Pre-scan top-level imports so Koin/Kodein DI resolution can see imports.
        collect_top_level_imports(root, ctx.source, &file_id, &mut imports, &mut pf);

        let has_koin_import = imports.iter().any(|i| i.starts_with("org.koin"));
        let has_kodein_import = imports.iter().any(|i| i.starts_with("org.kodein"));

        {
            let mut state = KotlinWalkState {
                ctx,
                pf: &mut pf,
                file_id: &file_id,
                project_key,
                package_name: package_name.as_deref(),
                has_koin_import,
                has_kodein_import,
                seen_lit_ids: FxHashSet::default(),
                seen_scope_ids: FxHashSet::default(),
                uast_arena: UastArena::with_capacity(128),
                query_seq: 0,
                semantics: &mut semantics,
                string_vars: &mut string_vars,
            };
            let init_ctx = WalkCtx {
                parent_id: &file_id,
                type_ctx: None,
                enclosing_fn: None,
                ktor_prefix: None,
                in_ktor_routing: false,
                in_test: is_test,
            };
            state.visit_children(root, &init_ctx);
        }

        // File-level database configuration detection & supplemental Kotlin DSL patterns.
        detect_database_configuration(ctx.source, ctx.file_path, &file_id, &mut pf);
        extract_supplemental_kotlin_patterns(
            ctx.source,
            ctx.file_path,
            project_key,
            &file_id,
            &imports,
            is_test,
            &mut pf,
        );

        let sem_ctx = SemanticContext {
            file_path: ctx.file_path,
            project_name: project_key,
            imports: &imports,
            project_packages: ctx.project_packages,
            is_test,
        };
        libraries::kotlin_extension_registry().apply(&semantics, &sem_ctx, &mut pf);

        Ok(pf)
    }
}

#[derive(Clone, Copy)]
struct TypeCtx<'a> {
    id: &'a str,
    name: &'a str,
    repository_entity: Option<&'a str>,
}

#[derive(Clone, Copy)]
struct WalkCtx<'a> {
    parent_id: &'a str,
    type_ctx: Option<TypeCtx<'a>>,
    enclosing_fn: Option<&'a str>,
    ktor_prefix: Option<&'a str>,
    in_ktor_routing: bool,
    in_test: bool,
}

#[derive(Debug, Clone)]
struct AnnotationInfo {
    name: String,
    args_text: String,
    string_args: Vec<String>,
}

struct KotlinWalkState<'a, 'pf> {
    ctx: &'a ParseContext<'a>,
    pf: &'pf mut ParsedFile,
    file_id: &'a str,
    project_key: &'a str,
    package_name: Option<&'a str>,
    has_koin_import: bool,
    has_kodein_import: bool,
    seen_lit_ids: FxHashSet<String>,
    seen_scope_ids: FxHashSet<String>,
    uast_arena: UastArena,
    query_seq: u32,
    semantics: &'pf mut FileSemantics<'a>,
    string_vars: &'pf mut FxHashMap<String, String>,
}

impl<'a, 'pf> KotlinWalkState<'a, 'pf> {
    fn visit_children(&mut self, node: Node<'_>, wctx: &WalkCtx<'_>) {
        let mut cursor = node.walk();
        if !cursor.goto_first_child() {
            return;
        }
        loop {
            self.visit_node(cursor.node(), wctx);
            if !cursor.goto_next_sibling() {
                break;
            }
        }
    }

    fn visit_node(&mut self, node: Node<'_>, wctx: &WalkCtx<'_>) {
        let k = kinds();
        let kid = node.kind_id();
        if kid == k.package_header || kid == k.import {
            return;
        } else if kid == k.class_declaration
            || kid == k.object_declaration
            || kid == k.companion_object
        {
            self.visit_type_decl(node, wctx);
            return;
        } else if kid == k.function_declaration {
            self.visit_function_decl(node, wctx);
            return;
        } else if kid == k.property_declaration {
            self.visit_property_decl(node, wctx);
            // Fall through so initializer call expressions are also walked.
        } else if kid == k.call_expression && self.visit_call_expression(node, wctx) {
            return;
        }

        self.visit_children(node, wctx);
    }

    fn visit_type_decl(&mut self, node: Node<'_>, wctx: &WalkCtx<'_>) {
        let src = self.ctx.source;
        let k = kinds();
        let name = if node.kind_id() == k.companion_object {
            let explicit = extract_kotlin_ident(node, src);
            if explicit.is_empty() {
                "Companion"
            } else {
                explicit
            }
        } else {
            extract_kotlin_ident(node, src)
        };
        if name.is_empty() {
            self.visit_children(node, wctx);
            return;
        }

        let qualified = qualify_name(self.package_name, name);
        let type_id = ids::type_id(self.ctx.file_path, &qualified);
        let (start_line, end_line) = line_range(node);
        let kind_detail = kotlin_type_detail(node, src);
        let annotations = extract_annotations(node, src);

        let mut type_node = ExtractedNode::new(&type_id, NodeKind::Type, name)
            .with_path(self.ctx.file_path)
            .with_file_path(self.ctx.file_path)
            .with_language("kotlin")
            .with_symbol(&qualified)
            .with_line_range(start_line, end_line)
            .with_prop("type_kind", json!(kind_detail))
            .with_prop("is_test", json!(wctx.in_test));

        // Role annotations
        let is_controller = annotations.iter().any(|a| {
            a.name.eq_ignore_ascii_case("RestController")
                || a.name.eq_ignore_ascii_case("Controller")
        });
        if is_controller {
            type_node.set_prop("role", "Controller");
        }

        let is_mapper = annotations.iter().any(|a| {
            a.name.eq_ignore_ascii_case("Mapper")
                || a.name.to_ascii_lowercase().ends_with("mapper")
                || (a.name.eq_ignore_ascii_case("Repository")
                    && name.to_ascii_lowercase().ends_with("mapper"))
        });
        if is_mapper {
            type_node.set_prop("is_mapper", true);
            type_node.set_prop("role", "DataMapper");
        }

        if annotations.iter().any(|a| {
            matches!(
                a.name.as_str(),
                "HiltViewModel" | "AndroidEntryPoint" | "Module" | "InstallIn" | "Singleton"
            )
        }) {
            type_node.set_prop("di_managed", true);
        }

        if annotations.iter().any(|a| a.name.eq_ignore_ascii_case("Dao")) {
            type_node.set_prop("is_dao", true);
        }

        self.pf.add_node(type_node);
        let owner_id = wctx.type_ctx.map(|t| t.id).unwrap_or(self.file_id);
        self.pf.add_edge(ExtractedEdge::new(
            owner_id,
            &type_id,
            RelationshipKind::Contains,
        ));

        // Supertypes (`delegation_specifier` / `delegation_specifiers`) + BaseTypeSites
        let supertypes = extract_kotlin_supertypes(
            node,
            &type_id,
            name,
            src,
            wctx.in_test,
            self.pf,
            &mut self.semantics.base_types,
        );

        // Collect type-level annotations as DecoratorSites for declarative framework extensions
        collect_kotlin_decorator_sites(
            node,
            src,
            owner_id,
            &type_id,
            name,
            true,
            &mut self.semantics.decorators,
        );

        // Primary constructor `val`/`var` properties as `Member` nodes
        if let Some(ctor) = first_child_of_kind_id(node, k.primary_constructor) {
            let mut cursor = ctor.walk();
            for child in ctor.children(&mut cursor) {
                if child.kind_id() == k.class_parameter {
                    let param_text = node_text_trimmed(child, src);
                    if param_text.contains("val ") || param_text.contains("var ") {
                        let pname = extract_kotlin_ident(child, src);
                        if !pname.is_empty() {
                            let mem_id = ids::member_id(self.ctx.file_path, pname);
                            let (pline, p_end) = line_range(child);
                            self.pf.add_node(
                                ExtractedNode::new(&mem_id, NodeKind::Member, pname)
                                    .with_path(self.ctx.file_path)
                                    .with_file_path(self.ctx.file_path)
                                    .with_language("kotlin")
                                    .with_line_range(pline, p_end),
                            );
                            self.pf.add_edge(ExtractedEdge::new(
                                &type_id,
                                &mem_id,
                                RelationshipKind::HasMember,
                            ));
                        }
                    }
                }
            }
        }

        // Room @Database(entities = [User::class, ...])
        let db_ann = annotations
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("Database"));
        let is_room_db = db_ann.is_some()
            || supertypes
                .iter()
                .any(|s| s.clean_name.eq_ignore_ascii_case("RoomDatabase"));
        if is_room_db
            && let Some(ann) = db_ann {
                for ent in extract_kotlin_class_refs(&ann.args_text) {
                    if !matches!(
                        ent.as_str(),
                        "AutoMigration" | "Database" | "TypeConverters"
                    ) {
                        let tid = ids::table_id(&ent);
                        self.pf.add_node(
                            ExtractedNode::new(&tid, NodeKind::Table, &ent)
                                .with_path(self.ctx.file_path)
                                .with_file_path(self.ctx.file_path),
                        );
                        self.pf.add_edge(ExtractedEdge::new(
                            &type_id,
                            &tid,
                            RelationshipKind::PersistedIn,
                        ));
                    }
                }
            }

        let repository_entity: Option<String> = supertypes
            .iter()
            .find_map(|s| extract_repository_entity(&s.raw_text));

        let next_type = TypeCtx {
            id: &type_id,
            name,
            repository_entity: repository_entity.as_deref(),
        };
        let next_ctx = WalkCtx {
            parent_id: &type_id,
            type_ctx: Some(next_type),
            enclosing_fn: None,
            ..*wctx
        };
        self.visit_children(node, &next_ctx);
    }

}

mod helpers;
mod kinds;
mod uast;
mod walker;
#[cfg(test)]
mod tests;

use helpers::*;
use kinds::kinds;
