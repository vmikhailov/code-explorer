use super::*;

#[test]
fn matches_real_csharp_baseline_fingerprint() {
    // From real .codeexplorer/baselines/SIG-M-I-001.json entry #1:
    // fingerprint: "97ff1f858fa37697be23ae0b30f720fe8e0941172d7d379caf7879f33caa1159"
    let fp = GateFingerprintGenerator::generate(
        "SIG-M-I-001",
        Some("cli/src/Cypher/CodeExplorer.Cypher/Compiler/SqliteCompiler.Decomposition.cs"),
        Some("TryCompileDecomposedAggregation"),
        Some("BuildSubqueryPath"),
        1,
    );
    assert_eq!(
        fp,
        "97ff1f858fa37697be23ae0b30f720fe8e0941172d7d379caf7879f33caa1159"
    );

    // From real .codeexplorer/baselines/SIG-M-I-002.json entry #1:
    // fingerprint: "cc8d42d4eb9a860913a507c1186f28b8756edcae893e2c146297bb406504885d"
    let fp2 = GateFingerprintGenerator::generate(
        "SIG-M-I-002",
        Some("cli/src/Core/CodeExplorer.Core/Analysis/ArchitectureViewEngine.cs"),
        Some("GetSystemContextViewAsync"),
        Some("831 lines"),
        1,
    );
    assert_eq!(
        fp2,
        "cc8d42d4eb9a860913a507c1186f28b8756edcae893e2c146297bb406504885d"
    );
}

#[test]
fn normalizes_windows_and_relative_paths() {
    assert_eq!(
        GateFingerprintGenerator::normalize_file_path(Some(r".\src\Core\Foo.cs")),
        "src/Core/Foo.cs"
    );
    assert_eq!(
        GateFingerprintGenerator::normalize_file_path(Some("././foo/bar.rs")),
        "foo/bar.rs"
    );
    assert_eq!(
        GateFingerprintGenerator::normalize_file_path(Some("/abs/path.rs")),
        "abs/path.rs"
    );
    assert_eq!(GateFingerprintGenerator::normalize_file_path(None), "");
}

#[test]
fn occurrence_index_changes_hash_only_above_one() {
    let fp1 = GateFingerprintGenerator::generate("G1", Some("a.cs"), Some("M"), Some("T"), 1);
    let fp0 = GateFingerprintGenerator::generate("G1", Some("a.cs"), Some("M"), Some("T"), 0);
    let fp2 = GateFingerprintGenerator::generate("G1", Some("a.cs"), Some("M"), Some("T"), 2);
    assert_eq!(fp1, fp0);
    assert_ne!(fp1, fp2);
}
