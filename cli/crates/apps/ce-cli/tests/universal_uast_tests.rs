use ce_parser_abap::AbapPlatform;
use ce_parser_apple::ApplePlatform;
use ce_parser_beam::BeamPlatform;
use ce_parser_cobol::CobolPlatform;
use ce_parser_coldfusion::ColdfusionPlatform;
use ce_parser_common::CommonPlatform;
use ce_parser_cpp::CppPlatform;
use ce_parser_dart::DartPlatform;
use ce_parser_dotnet::DotnetPlatform;
use ce_parser_go::GoPlatform;
use ce_parser_haskell::HaskellPlatform;
use ce_parser_infra::InfraPlatform;
use ce_parser_js::JsPlatform;
use ce_parser_jvm::JvmPlatform;
use ce_parser_lua::LuaPlatform;
use ce_parser_ocaml::OcamlPlatform;
use ce_parser_perl::PerlPlatform;
use ce_parser_php::PhpPlatform;
use ce_parser_python::PythonPlatform;
use ce_parser_ruby::RubyPlatform;
use ce_parser_rust::RustPlatform;
use ce_parser_sdk::{ParseContext, ParserRegistry};
use ce_parser_zig::ZigPlatform;

#[test]
fn every_registered_language_parser_emits_populated_uast() {
    let mut reg = ParserRegistry::new();
    reg.register_platform(&CommonPlatform);
    reg.register_platform(&InfraPlatform);
    reg.register_platform(&DotnetPlatform);
    reg.register_platform(&JvmPlatform);
    reg.register_platform(&JsPlatform);
    reg.register_platform(&PythonPlatform);
    reg.register_platform(&GoPlatform);
    reg.register_platform(&RustPlatform);
    reg.register_platform(&ZigPlatform);
    reg.register_platform(&CppPlatform);
    reg.register_platform(&ApplePlatform);
    reg.register_platform(&BeamPlatform);
    reg.register_platform(&PhpPlatform);
    reg.register_platform(&RubyPlatform);
    reg.register_platform(&DartPlatform);
    reg.register_platform(&LuaPlatform);
    reg.register_platform(&PerlPlatform);
    reg.register_platform(&HaskellPlatform);
    reg.register_platform(&OcamlPlatform);
    reg.register_platform(&AbapPlatform);
    reg.register_platform(&CobolPlatform);
    reg.register_platform(&ColdfusionPlatform);

    let samples: &[(&str, &str)] = &[
        // .NET
        ("src/App.cs", "namespace Demo; public class App { public void Run() {} }"),
        ("src/App.fs", "module Demo\nlet greet name = name\n"),
        ("src/App.vb", "Public Class App\n    Public Sub Run()\n    End Sub\nEnd Class\n"),
        ("infra/main.bicep", "param location string = 'eastus'\nresource stg 'Microsoft.Storage/storageAccounts@2023-01-01' = { name: 'stg' }\n"),
        // JVM
        ("src/App.java", "package demo; public class App { public void run() {} }"),
        ("src/App.kt", "package demo\nclass App { fun run() {} }"),
        ("src/Main.scala", "package demo\ncase class User(id: Int)\nobject Main { def run(): Unit = () }\n"),
        ("src/App.groovy", "class App { def run() { 1 } }\n"),
        ("src/app.clj", "(ns demo.app)\n(defn run [] 1)\n"),
        ("AndroidManifest.xml", "<manifest package=\"com.demo\"><application><activity android:name=\".MainActivity\"/></application></manifest>\n"),
        // JS / Python
        ("src/app.ts", "export class App { run(): void {} }"),
        ("src/app.py", "class App:\n    def run(self):\n        pass\n"),
        // Go / Rust / Zig
        ("src/main.go", "package main\nfunc main() {}\n"),
        ("src/lib.rs", "pub struct Engine; impl Engine { pub fn start(&self) {} }\n"),
        ("src/main.zig", "pub fn main() void {}\n"),
        // Systems / Apple / BEAM
        ("src/main.c", "#include <stdio.h>\nint add(int a, int b) { return a + b; }\n"),
        ("src/main.cpp", "#include <string>\nnamespace demo { class Engine { public: void start() {} }; }\n"),
        ("CMakeLists.txt", "cmake_minimum_required(VERSION 3.20)\nproject(demo)\nadd_executable(app main.c)\n"),
        ("Sources/App.swift", "import Foundation\nclass App { func run() {} }\n"),
        ("lib/app.ex", "defmodule App do\n  def run, do: :ok\nend\n"),
        ("src/app.erl", "-module(app).\n-export([run/0]).\nrun() -> ok.\n"),
        // Web & Scripting
        ("src/App.php", "<?php\nclass App { public function run() {} }\n"),
        ("app/models/user.rb", "class User < ApplicationRecord\n  def greet\n    puts 'hi'\n  end\nend\n"),
        ("lib/app.dart", "class App { void run() {} }\n"),
        ("scripts/app.lua", "local function run() return 1 end\n"),
        ("scripts/tool.pl", "package Tool;\nsub run { return 1; }\n"),
        // FP & Enterprise
        ("src/Main.hs", "module Main where\nmain :: IO ()\nmain = putStrLn \"hi\"\n"),
        ("src/main.ml", "let run x = x + 1\n"),
        ("src/zdemo.abap", "CLASS zcl_demo DEFINITION.\nENDCLASS.\n"),
        ("src/prog.cbl", "       IDENTIFICATION DIVISION.\n       PROGRAM-ID. DEMO.\n       PROCEDURE DIVISION.\n           STOP RUN.\n"),
        ("web/app.cfc", "component { public function run() { return true; } }\n"),
        // Common & Infrastructure
        ("infra/main.tf", "resource \"aws_s3_bucket\" \"data\" {\n  bucket = \"my-bucket\"\n}\n"),
        ("proto/service.proto", "syntax = \"proto3\";\nservice Greeter { rpc SayHello (Req) returns (Resp); }\nmessage Req { string name = 1; }\n"),
        ("schema/api.graphql", "type Query { user(id: ID!): User }\ntype User { id: ID! }\n"),
        ("flake.nix", "{ pkgs }: { build = pkgs.mkShell {}; }\n"),
        ("Makefile", "all: build\nbuild:\n\techo ok\n"),
        ("BUILD.bazel", "cc_binary(name = \"app\", srcs = [\"main.cc\"])\n"),
        ("policy/authz.rego", "package authz\ndefault allow = false\nallow { input.role == \"admin\" }\n"),
        ("db/schema.sql", "CREATE TABLE users (id INT PRIMARY KEY);\nSELECT id FROM users;\n"),
        ("scripts/deploy.sh", "#!/usr/bin/env bash\ndeploy() { echo ok; }\ndeploy\n"),
    ];

    for (path, source) in samples {
        let parser = reg
            .get_for_path(path)
            .unwrap_or_else(|| panic!("no parser registered for {path}"));
        let ctx = ParseContext::new(path, source).with_registry(&reg);
        let (arena, root) = parser
            .parse_to_uast(&ctx)
            .unwrap_or_else(|e| panic!("parser '{}' failed to emit UAST for {path}: {e}", parser.id()));
        let line = ce_uast::dump::serialize_document_line(
            &arena,
            root,
            path,
            parser.id().as_str(),
            source,
        );
        assert!(
            !line.is_empty(),
            "serialized UAST line was empty for {path}"
        );
    }
}
