//! Pure in-memory `&str -> (UastArena, NodeId)` fixture tests for `ce-parser-jvm` (zero `std::fs`).

use ce_parser_common::CommonPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_jvm::files::{android, clojure, groovy, java, jvm_views, kotlin, scala};
use ce_parser_jvm::projects::{clojure_proj, gradle, maven, sbt};
use ce_parser_sdk::{FileParser, ParseContext, ParserRegistry, ProjectParser};
use ce_uast::{NodePayload, ProjectRefKind, ProjectRoleHint};

#[test]
fn java_emits_typed_uast_nodes() {
    let src = r#"
package com.acme.orders;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api/orders")
public class OrderController extends BaseController implements OrderApi {
    private final OrderService orderService;

    @GetMapping("/{id}")
    public Order getOrder(long id) {
        try {
            return orderService.findById(id);
        } catch (RuntimeException ex) {
            /* ignored */
        }
        return null;
    }
}
"#;
    let ctx = ParseContext::new("src/main/java/com/acme/orders/OrderController.java", src);
    let (arena, root) = java::JavaParser.parse_to_uast(&ctx).expect("parse Java");
    assert_eq!(arena.all_types.len(), 1);
    assert_eq!(arena.all_functions.len(), 1);
    assert_eq!(arena.all_imports.len(), 1);

    let mut has_commented_block = false;
    let mut has_annotation = false;
    let mut has_base = false;
    arena.walk_preorder_pruning(root, |id| {
        if let Some(n) = arena.get(id) {
            match &n.payload {
                NodePayload::BlockStatement { has_comment, .. } if *has_comment => {
                    has_commented_block = true;
                }
                NodePayload::Annotation { name, .. }
                    if arena.slice_trimmed(*name, src) == "GetMapping" =>
                {
                    has_annotation = true;
                }
                NodePayload::BaseTypeClause { .. } => {
                    has_base = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(has_commented_block, "BlockStatement.has_comment must be preserved");
    assert!(has_annotation, "Java annotations must be lowered into Annotation nodes");
    assert!(has_base, "Java superclass/interfaces must be lowered into BaseTypeClause nodes");
}

#[test]
fn kotlin_groovy_scala_clojure_emit_pure_uast() {
    let kt_src = r#"
package com.acme.users
import io.ktor.server.routing.*

@RestController
class UserController(val repo: UserRepository) : BaseController() {
    @GetMapping("/users")
    suspend fun listUsers(): List<String> {
        return repo.findAll()
    }
}
"#;
    let (ka, _) = kotlin::KotlinParser
        .parse_to_uast(&ParseContext::new("src/UserController.kt", kt_src))
        .expect("kotlin");
    assert!(!ka.all_types.is_empty());
    assert!(!ka.all_functions.is_empty());
    assert!(!ka.all_imports.is_empty());

    let gv_src = r#"
package com.acme.billing
import com.acme.common.BaseController
class InvoiceController extends BaseController {
    @GetMapping("/api/invoices")
    def listInvoices() {
        fetchRemote("https://ledger.internal/invoices")
    }
}
"#;
    let (ga, _) = groovy::GroovyParser
        .parse_to_uast(&ParseContext::new("InvoiceController.groovy", gv_src))
        .expect("groovy");
    assert!(!ga.all_types.is_empty());
    assert!(!ga.all_functions.is_empty());
    assert!(!ga.all_imports.is_empty());
    assert!(groovy::GroovyParser.matches_path("build.gradle"));
    assert!(!groovy::GroovyParser.matches_path("Jenkinsfile"));

    let sc_src = r#"
package com.acme.shop
import akka.http.scaladsl.server.Directives._
case class Order(id: Long) extends Entity
object Routes {
  def routes = path("orders") { complete("ok") }
}
"#;
    let (sa, _) = scala::ScalaParser
        .parse_to_uast(&ParseContext::new("Routes.scala", sc_src))
        .expect("scala");
    assert!(sa.all_types.len() >= 2);
    assert!(!sa.all_functions.is_empty());
    assert!(!sa.all_imports.is_empty());

    let clj_src = r#"
(ns acme.orders
  (:require [compojure.core :refer [defroutes GET]]))
(defrecord Order [id total])
(defn -main [& args]
  (GET "/api/orders" [] "ok"))
"#;
    let (ca, _) = clojure::ClojureParser
        .parse_to_uast(&ParseContext::new("src/acme/orders.clj", clj_src))
        .expect("clojure");
    assert!(!ca.all_types.is_empty());
    assert!(!ca.all_functions.is_empty());
    assert!(!ca.all_imports.is_empty());
}

#[test]
fn jvm_views_and_android_emit_pure_uast() {
    let view_src = r##"
<%@ page import="com.acme.OrderService" %>
<ui:composition template="/WEB-INF/layout.xhtml">
  <h:commandButton action="#{orderBean.submitOrder}" />
</ui:composition>
<#include "header.ftl">
<#macro renderCard title></#macro>
"##;
    let (va, _) = jvm_views::JvmViewsParser
        .parse_to_uast(&ParseContext::new("webapp/orders.jsp", view_src))
        .expect("jvm_views");
    assert!(va.all_imports.len() >= 3);
    assert!(!va.all_functions.is_empty());

    let manifest = r#"
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.acme.app">
  <uses-permission android:name="android.permission.INTERNET" />
  <application>
    <activity android:name=".MainActivity" android:exported="true">
      <intent-filter>
        <action android:name="android.intent.action.MAIN" />
        <category android:name="android.intent.category.LAUNCHER" />
      </intent-filter>
    </activity>
  </application>
</manifest>
"#;
    let (aa, aroot) = android::AndroidParser
        .parse_to_uast(&ParseContext::new("app/src/main/AndroidManifest.xml", manifest))
        .expect("android");
    let mut found_ns = false;
    let mut found_activity = false;
    let mut found_perm = false;
    aa.walk_preorder_pruning(aroot, |id| {
        if let Some(n) = aa.get(id) {
            match &n.payload {
                NodePayload::NamespaceDeclaration { name, .. }
                    if aa.slice_trimmed(*name, manifest) == "com.acme.app" =>
                {
                    found_ns = true;
                }
                NodePayload::UiElement { tag_name, .. }
                    if aa.slice_trimmed(*tag_name, manifest) == "activity" =>
                {
                    found_activity = true;
                }
                NodePayload::Annotation { name, .. }
                    if aa.slice_trimmed(*name, manifest) == "uses-permission" =>
                {
                    found_perm = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_ns && found_activity && found_perm);
}

#[test]
fn maven_gradle_sbt_clojure_manifests_emit_project_and_workspace_uast() {
    let pom_src = r#"
<project>
  <groupId>com.acme</groupId>
  <artifactId>order-service</artifactId>
  <version>1.0.0</version>
  <dependencies>
    <dependency>
      <groupId>org.springframework.boot</groupId>
      <artifactId>spring-boot-starter-web</artifactId>
      <version>3.3.0</version>
    </dependency>
  </dependencies>
</project>
"#;
    let (ma, mroot) = maven::MavenProjectParser
        .parse_manifest_to_uast(&ParseContext::new("services/orders/pom.xml", pom_src))
        .expect("pom.xml");
    let mut found_maven = false;
    ma.walk_preorder_pruning(mroot, |id| {
        if let Some(n) = ma.get(id)
            && let NodePayload::ProjectDeclaration {
                name, role_hint, ..
            } = &n.payload
        {
            assert_eq!(ma.slice_trimmed(*name, pom_src), "order-service");
            assert_eq!(*role_hint, ProjectRoleHint::Service);
            found_maven = true;
        }
        true
    });
    assert!(found_maven);

    let settings_src = "rootProject.name = \"acme-platform\"\ninclude(\":api\", \":core\")\n";
    let (gsa, gsroot) = gradle::GradleProjectParser
        .parse_manifest_to_uast(&ParseContext::new("settings.gradle.kts", settings_src))
        .expect("settings.gradle.kts");
    let mut found_ws = false;
    let mut member_count = 0usize;
    gsa.walk_preorder_pruning(gsroot, |id| {
        if let Some(n) = gsa.get(id) {
            match &n.payload {
                NodePayload::WorkspaceDeclaration { name, .. } => {
                    assert_eq!(gsa.slice_trimmed(*name, settings_src), "acme-platform");
                    found_ws = true;
                }
                NodePayload::ProjectReference { kind, .. }
                    if *kind == ProjectRefKind::SolutionMember =>
                {
                    member_count += 1;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_ws && member_count == 2);

    let sbt_src = "name := \"shop-api\"\norganization := \"com.acme\"\nlibraryDependencies += \"com.typesafe.akka\" %% \"akka-http\" % \"10.5.0\"\n";
    let (sbta, sbtroot) = sbt::SbtProjectParser
        .parse_manifest_to_uast(&ParseContext::new("shop/build.sbt", sbt_src))
        .expect("build.sbt");
    let mut found_sbt = false;
    sbta.walk_preorder_pruning(sbtroot, |id| {
        if let Some(n) = sbta.get(id)
            && let NodePayload::ProjectDeclaration {
                name, role_hint, ..
            } = &n.payload
        {
            assert_eq!(sbta.slice_trimmed(*name, sbt_src), "shop-api");
            assert_eq!(*role_hint, ProjectRoleHint::Service);
            found_sbt = true;
        }
        true
    });
    assert!(found_sbt);

    let edn_src = "{:deps {org.clojure/clojure {:mvn/version \"1.11.1\"}\n        acme/common {:local/root \"../common\"}}}\n";
    let (ca, croot) = clojure_proj::ClojureProjectParser
        .parse_manifest_to_uast(&ParseContext::new("app/deps.edn", edn_src))
        .expect("deps.edn");
    let mut found_dep = false;
    let mut found_ref = false;
    ca.walk_preorder_pruning(croot, |id| {
        if let Some(n) = ca.get(id) {
            match &n.payload {
                NodePayload::PackageDependency { .. } => found_dep = true,
                NodePayload::ProjectReference { .. } => found_ref = true,
                _ => {}
            }
        }
        true
    });
    assert!(found_dep && found_ref);
}

#[test]
fn kotlin_and_java_pkg2_grammar_constructs_parse_without_syntax_errors() {
    let kt_src = r#"
package com.acme.pkg2

import com.acme.common.BaseService
import com.acme.common.Repo

annotation class Run(val onlyIf: Array<String> = [])

@RestController
open class OrderController(val repo: Repo) :
    BaseService(),
    AutoCloseable {

    val schema = $$"""{"$schema": "draft-07"}"""

    context(logger: Logger)
    @GetMapping("/orders/{id}")
    suspend fun getOrder(@PathVariable id: Long, ex: Exception): String {
        val label = when (ex) {
            is IllegalStateException if ex.message != null -> "bad"
            else -> "ok"
        }
        return repo?.findById(id) ?: label
    }

    override fun close() {}
}
"#;
    let (kt_arena, kt_root) = kotlin::KotlinParser
        .parse_to_uast(&ParseContext::new("src/OrderController.kt", kt_src))
        .expect("parse modern Kotlin");
    assert!(
        kt_arena.syntax_errors.is_empty(),
        "unexpected Kotlin syntax errors: {:?}",
        kt_arena.syntax_errors
    );
    assert_eq!(kt_arena.all_imports.len(), 2);
    assert!(kt_arena.all_types.len() >= 2);
    assert!(kt_arena.all_functions.len() >= 2);

    let mut found_clean_method = false;
    let mut found_path_var = false;
    kt_arena.walk_preorder_pruning(kt_root, |id| {
        if let Some(n) = kt_arena.get(id) {
            match &n.payload {
                NodePayload::CallExpression { method, .. }
                    if kt_arena.slice_trimmed(*method, kt_src) == "findById" =>
                {
                    found_clean_method = true;
                }
                NodePayload::Annotation { name, .. }
                    if kt_arena.slice_trimmed(*name, kt_src) == "PathVariable" =>
                {
                    found_path_var = true;
                }
                _ => {}
            }
        }
        true
    });
    assert!(found_clean_method, "safe-call repo?.findById must extract clean method name 'findById'");
    assert!(found_path_var, "Kotlin @PathVariable parameter annotation must be extracted");

    let java_src = r#"
package com.acme.redis;

import org.jspecify.annotations.NonNull;

public class RedisOps {
    RedisOps(int raw) {
        int normalized = Math.max(raw, 0);
        super();
        System.out.println(normalized);
    }

    public void geoHash(byte @NonNull [] key, byte @NonNull [] @NonNull... members) {}

    public void addSlots(int @NonNull... slots) {}

    public int unwrap(Object msg) {
        return switch (msg) {
            case FetchResult.Value(int code) -> code;
            default -> 0;
        };
    }
}
"#;
    let (java_arena, _java_root) = java::JavaParser
        .parse_to_uast(&ParseContext::new("src/RedisOps.java", java_src))
        .expect("parse modern Java");
    assert!(
        java_arena.syntax_errors.is_empty(),
        "unexpected Java syntax errors: {:?}",
        java_arena.syntax_errors
    );
    assert_eq!(java_arena.all_types.len(), 1);
    assert!(java_arena.all_functions.len() >= 4);
}

#[test]
fn preferred_parsers_all_resolve_in_registry() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&JvmPlatform);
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
