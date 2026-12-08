use std::sync::Arc;

use ce_parser_common::CommonPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_sdk::ParserRegistry as SdkParserRegistry;
use ce_parsers_functional::register_functional_parsers;
use ce_parsers_infra::register_infra_parsers;
use ce_parsers_oop::register_oop_parsers;
use ce_parsers_procedural::register_procedural_parsers;
use ce_parsers_shared::{ParseContext, ParserRegistry};
use ce_semantics::SemanticsRegistry;
use ce_semantics::dotnet::DotnetSemantics;

#[test]
fn every_registered_language_parser_emits_populated_uast() {
    let mut sdk = SdkParserRegistry::new();
    sdk.register_platform(&CommonPlatform);
    sdk.register_platform(&DotnetPlatform);
    let sdk = Arc::new(sdk);
    let mut semantics = SemanticsRegistry::new();
    semantics.register_platform(&DotnetSemantics);

    let mut reg = ParserRegistry::new();
    reg.register_uast_parsers(&sdk, &semantics, ce_parser_dotnet::FILE_PARSER_IDS);
    register_oop_parsers(&mut reg);
    register_procedural_parsers(&mut reg);
    register_functional_parsers(&mut reg);
    register_infra_parsers(&mut reg);

    let samples: &[(&str, &str)] = &[
        // OOP
        ("src/App.cs", "namespace Demo; public class App { public void Run() {} }"),
        ("src/App.java", "package demo; public class App { public void run() {} }"),
        ("src/App.kt", "package demo\nclass App { fun run() {} }"),
        ("src/app.ts", "export class App { run(): void {} }"),
        ("src/app.py", "class App:\n    def run(self):\n        pass\n"),
        ("src/App.php", "<?php\nclass App { public function run() {} }\n"),
        ("app/models/user.rb", "class User < ApplicationRecord\n  def greet\n    puts 'hi'\n  end\nend\n"),
        ("Sources/App.swift", "import Foundation\nclass App { func run() {} }\n"),
        // Procedural
        ("src/main.c", "#include <stdio.h>\nint add(int a, int b) { return a + b; }\n"),
        ("src/main.cpp", "#include <string>\nnamespace demo { class Engine { public: void start() {} }; }\n"),
        ("src/main.go", "package main\nfunc main() {}\n"),
        ("src/lib.rs", "pub struct Engine; impl Engine { pub fn start(&self) {} }\n"),
        ("scripts/tool.pl", "package Tool;\nsub run { return 1; }\n"),
        ("web/app.cfc", "component { public function run() { return true; } }\n"),
        // Functional
        ("src/Main.scala", "package demo\ncase class User(id: Int)\nobject Main { def run(): Unit = () }\n"),
        // Infrastructure & Data
        ("infra/main.tf", "resource \"aws_s3_bucket\" \"data\" {\n  bucket = \"my-bucket\"\n}\n"),
        ("infra/main.bicep", "param location string = 'eastus'\nresource stg 'Microsoft.Storage/storageAccounts@2023-01-01' = { name: 'stg' }\n"),
        ("proto/service.proto", "syntax = \"proto3\";\nservice Greeter { rpc SayHello (Req) returns (Resp); }\nmessage Req { string name = 1; }\n"),
        ("schema/api.graphql", "type Query { user(id: ID!): User }\ntype User { id: ID! }\n"),
        ("flake.nix", "{ pkgs }: { build = pkgs.mkShell {}; }\n"),
        ("CMakeLists.txt", "cmake_minimum_required(VERSION 3.20)\nproject(demo)\nadd_executable(app main.c)\n"),
        ("Makefile", "all: build\nbuild:\n\techo ok\n"),
        ("BUILD.bazel", "cc_binary(name = \"app\", srcs = [\"main.cc\"])\n"),
        ("policy/authz.rego", "package authz\ndefault allow = false\nallow { input.role == \"admin\" }\n"),
        ("db/schema.sql", "CREATE TABLE users (id INT PRIMARY KEY);\nSELECT id FROM users;\n"),
        ("scripts/deploy.sh", "#!/usr/bin/env bash\ndeploy() { echo ok; }\ndeploy\n"),
        ("AndroidManifest.xml", "<manifest package=\"com.demo\"><application><activity android:name=\".MainActivity\"/></application></manifest>\n"),
    ];

    for (path, source) in samples {
        let parser = reg
            .get_for_path(path)
            .unwrap_or_else(|| panic!("no parser registered for {path}"));
        let ctx = ParseContext::new(path, source);
        let uast = parser.parse_to_uast(&ctx);
        assert!(
            uast.is_some(),
            "parser '{}' failed to emit UAST for {path}",
            parser.name()
        );
        if let Some((arena, root)) = uast {
            let line = ce_uast::dump::serialize_document_line(
                &arena,
                root,
                path,
                parser.name(),
                source,
            );
            assert!(
                !line.is_empty(),
                "serialized UAST line was empty for {path}"
            );
        }
    }
}
