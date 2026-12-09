//! Architectural invariant: language CST walkers must remain pure syntax extractors
//! and MUST NOT hardcode library/framework names (EF Core, ADO.NET, ASP.NET, MassTransit,
//! MediatR, Refit, Azure Functions, HotChocolate, etc.). All framework/library semantics
//! must be expressed declaratively through `ce_semantics::ExtensionRegistry`.

use std::path::Path;

#[test]
fn csharp_language_walker_contains_no_hardcoded_framework_shortcuts() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("workspace root");

    let csharp_core_files = [
        "crates/parsers/dotnet/src/files/csharp.rs",
        "crates/parsers/dotnet/src/files/csharp/uast.rs",
        "crates/parsers/dotnet/src/files/csharp/kinds.rs",
    ];

    let forbidden_literals = [
        "\"DbSet\"",
        "\"IDbSet\"",
        "\"SqlCommand\"",
        "\"NpgsqlCommand\"",
        "\"MySqlCommand\"",
        "\"SqliteCommand\"",
        "\"OracleCommand\"",
        "\"IConsumer\"",
        "\"IRequestHandler\"",
        "\"IHandleMessages\"",
        "\"HttpGet\"",
        "\"MapGet\"",
        "\"FunctionName\"",
        "\"HotChocolate\"",
        "\"Refit\"",
        "\"RestEase\"",
    ];

    let mut violations = Vec::new();
    for rel in csharp_core_files {
        let full = workspace_root.join(rel);
        let content = std::fs::read_to_string(&full)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            for pat in forbidden_literals {
                if line.contains(pat) {
                    violations.push(format!("{rel}:{} contains forbidden framework literal {pat}", idx + 1));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Framework/library semantics leaked into C# language walker (move to csharp/libraries/):\n{}",
        violations.join("\n")
    );
}

#[test]
fn java_language_walker_contains_no_hardcoded_framework_shortcuts() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("workspace root");

    let java_core_files = [
        "crates/parsers/jvm/src/files/java.rs",
        "crates/parsers/jvm/src/files/java/uast.rs",
        "crates/parsers/jvm/src/files/java/kinds.rs",
    ];

    let forbidden_literals = [
        "\"JpaRepository\"",
        "\"CrudRepository\"",
        "\"GetMapping\"",
        "\"PostMapping\"",
        "\"RequestMapping\"",
        "\"KafkaListener\"",
        "\"RabbitListener\"",
        "\"JmsListener\"",
        "\"SqsListener\"",
        "\"FeignClient\"",
        "\"QueryMapping\"",
        "\"DgsQuery\"",
        "\"Scheduled\"",
    ];

    let mut violations = Vec::new();
    for rel in java_core_files {
        let full = workspace_root.join(rel);
        let content = std::fs::read_to_string(&full)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            for pat in forbidden_literals {
                if line.contains(pat) {
                    violations.push(format!("{rel}:{} contains forbidden framework literal {pat}", idx + 1));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Framework/library semantics leaked into Java language walker (move to java/libraries/):\n{}",
        violations.join("\n")
    );
}

#[test]
fn kotlin_language_walker_contains_no_migrated_framework_shortcuts() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("workspace root");

    let kotlin_core_files = [
        "crates/parsers/jvm/src/files/kotlin.rs",
        "crates/parsers/jvm/src/files/kotlin/uast.rs",
        "crates/parsers/jvm/src/files/kotlin/kinds.rs",
    ];

    let forbidden_literals = [
        "\"GetMapping\"",
        "\"PostMapping\"",
        "\"KafkaListener\"",
        "\"RabbitListener\"",
        "\"JmsListener\"",
        "\"SqsListener\"",
        "\"DgsQuery\"",
        "\"QueryMapping\"",
        "\"RealmObject\"",
        "\"CoroutineImplBase\"",
        "\"FeignClient\"",
    ];

    let mut violations = Vec::new();
    for rel in kotlin_core_files {
        let full = workspace_root.join(rel);
        let content = std::fs::read_to_string(&full)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            for pat in forbidden_literals {
                if line.contains(pat) {
                    violations.push(format!("{rel}:{} contains forbidden framework literal {pat}", idx + 1));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Framework/library semantics leaked into Kotlin language walker (move to kotlin/libraries_structural.rs):\n{}",
        violations.join("\n")
    );
}

#[test]
fn python_language_walker_contains_no_migrated_framework_shortcuts() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("workspace root");

    let py_core_files = [
        "crates/parsers/python/src/files/python.rs",
        "crates/parsers/python/src/files/python/uast.rs",
        "crates/parsers/python/src/files/python/kinds.rs",
    ];

    let forbidden_literals = [
        "\"shared_task\"",
        "\"dramatiq\"",
        "\"faststream\"",
        "\"temporal-workflow\"",
        "\"strawberry\"",
        "\"Servicer\"",
    ];

    let mut violations = Vec::new();
    for rel in py_core_files {
        let full = workspace_root.join(rel);
        let content = std::fs::read_to_string(&full)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            for pat in forbidden_literals {
                if line.contains(pat) {
                    violations.push(format!("{rel}:{} contains forbidden framework literal {pat}", idx + 1));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Framework/library semantics leaked into Python language walker (move to python/libraries/structural.rs):\n{}",
        violations.join("\n")
    );
}

#[test]
fn rust_language_walker_contains_no_migrated_framework_shortcuts() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let workspace_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .expect("workspace root");

    let rust_core_files = [
        "crates/parsers/rust/src/files/rust.rs",
        "crates/parsers/rust/src/files/rust/uast.rs",
        "crates/parsers/rust/src/files/rust/kinds.rs",
    ];

    let forbidden_literals = [
        "\"DeriveEntityModel\"",
        "\"sea_orm\"",
        "\"Subcommand\"",
        "\"actix-rocket\"",
        "\"poem-salvo\"",
    ];

    let mut violations = Vec::new();
    for rel in rust_core_files {
        let full = workspace_root.join(rel);
        let content = std::fs::read_to_string(&full)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", full.display()));
        for (idx, line) in content.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            for pat in forbidden_literals {
                if line.contains(pat) {
                    violations.push(format!("{rel}:{} contains forbidden framework literal {pat}", idx + 1));
                }
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Framework/library semantics leaked into Rust language walker (move to rust_lang/libraries/structural.rs):\n{}",
        violations.join("\n")
    );
}

