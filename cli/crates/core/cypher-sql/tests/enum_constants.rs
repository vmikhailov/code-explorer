use std::borrow::Cow;
use std::collections::BTreeMap;

use cypher_sql::{compile_with_schema, default_schema_config, CypherError, EnumSchema, SchemaConfig};

fn make_enum_schema() -> SchemaConfig {
    let mut cfg = default_schema_config();

    let mut lit_variants = BTreeMap::new();
    lit_variants.insert("Logging".to_string(), 0);
    lit_variants.insert("Numeric".to_string(), 8);
    lit_variants.insert("Business".to_string(), 9);
    let mut lit_aliases = BTreeMap::new();
    lit_aliases.insert("logging".to_string(), 0);
    lit_aliases.insert("numeric".to_string(), 8);
    lit_aliases.insert("business".to_string(), 9);
    let mut lit_canonical = BTreeMap::new();
    lit_canonical.insert(0, "Logging".to_string());
    lit_canonical.insert(8, "Numeric".to_string());
    lit_canonical.insert(9, "Business".to_string());

    let mut scope_variants = BTreeMap::new();
    scope_variants.insert("Catch".to_string(), 5);
    scope_variants.insert("Using".to_string(), 8);
    scope_variants.insert("Resource".to_string(), 8);
    let mut scope_aliases = BTreeMap::new();
    scope_aliases.insert("catch".to_string(), 5);
    scope_aliases.insert("using".to_string(), 8);
    scope_aliases.insert("resource".to_string(), 8);
    let mut scope_canonical = BTreeMap::new();
    scope_canonical.insert(5, "catch".to_string());
    scope_canonical.insert(8, "using".to_string());

    cfg.enum_schemas = vec![
        EnumSchema {
            name: Cow::Borrowed("LiteralRole"),
            aliases: vec![Cow::Borrowed("CallLiteralRole")],
            variants: lit_variants,
            string_aliases: lit_aliases,
            canonical_names: lit_canonical,
        },
        EnumSchema {
            name: Cow::Borrowed("ScopeKind"),
            aliases: vec![],
            variants: scope_variants,
            string_aliases: scope_aliases,
            canonical_names: scope_canonical,
        },
    ];
    cfg.property_enums.insert(
        (Some("CallLiteral".to_string()), "role".to_string()),
        "LiteralRole".to_string(),
    );
    cfg.property_enums.insert(
        (Some("Scope".to_string()), "kind".to_string()),
        "ScopeKind".to_string(),
    );
    cfg.enum_decode_fn = Some(Cow::Borrowed("ce_enum_decode"));
    cfg.node_props_decode_fn = Some(Cow::Borrowed("ce_decode_node_props"));
    cfg
}

#[test]
fn compiles_enum_constants_and_rejects_typos() {
    let cfg = make_enum_schema();

    let ok = compile_with_schema(
        "MATCH (l:CallLiteral) WHERE l.role = LiteralRole.Business RETURN l.role",
        cfg.clone(),
    )
    .expect("valid enum constant compiles");
    assert!(
        ok.sql.contains("IN (9, 'Business')"),
        "expected numeric IN predicate, got: {}",
        ok.sql
    );
    assert!(
        ok.sql.contains("ce_enum_decode('LiteralRole'"),
        "expected RETURN enum decode, got: {}",
        ok.sql
    );

    // Alias `CallLiteralRole` resolves identically
    let ok_alias = compile_with_schema(
        "MATCH (l:CallLiteral) WHERE l.role = CallLiteralRole.Logging RETURN l.id",
        cfg.clone(),
    )
    .expect("enum alias compiles");
    assert!(ok_alias.sql.contains("IN (0, 'Logging')"));

    // Typo in variant name fails at compile time
    let err = compile_with_schema(
        "MATCH (l:CallLiteral) WHERE l.role = LiteralRole.Buisness RETURN l.id",
        cfg.clone(),
    )
    .expect_err("typo variant must fail");
    assert!(
        matches!(err, CypherError::Compile(ref msg) if msg.contains("Unknown variant 'Buisness' for enum 'LiteralRole'")),
        "unexpected error: {err:?}"
    );

    // Cross-enum mismatch fails at compile time
    let mismatch = compile_with_schema(
        "MATCH (l:CallLiteral) WHERE l.role = ScopeKind.Catch RETURN l.id",
        cfg,
    )
    .expect_err("enum mismatch must fail");
    assert!(matches!(mismatch, CypherError::Compile(_)));
}

#[test]
fn coerces_legacy_strings_coalesce_tolower_and_inline_filters() {
    let cfg = make_enum_schema();

    let q1 = compile_with_schema(
        "MATCH (l:CallLiteral) WHERE NOT (coalesce(l.role, 'Business') IN ['Logging', 'Numeric']) RETURN l.id",
        cfg.clone(),
    )
    .expect("coalesce + IN compiles");
    assert!(
        q1.sql.contains("COALESCE(json_extract(l.properties, '$.role'), 9)"),
        "expected coerced coalesce fallback, got: {}",
        q1.sql
    );
    assert!(
        q1.sql.contains("IN (0, 8, 'Logging', 'Numeric')"),
        "expected numeric+string IN list, got: {}",
        q1.sql
    );

    let q2 = compile_with_schema(
        "MATCH (s:Scope) WHERE toLower(coalesce(s.kind, s.scope_kind, '')) = 'resource' RETURN s.kind",
        cfg.clone(),
    )
    .expect("toLower + alias compiles");
    assert!(
        q2.sql.contains("LOWER(") && q2.sql.contains("IN ('8', 'resource', 'using')"),
        "expected single-eval LOWER(...) IN ('8', 'resource', 'using'), got: {}",
        q2.sql
    );
    assert!(
        q2.sql.contains("ce_enum_decode('ScopeKind'"),
        "expected Scope.kind decode on RETURN, got: {}",
        q2.sql
    );

    let q3 = compile_with_schema(
        "MATCH (l:CallLiteral {role: LiteralRole.Business}) RETURN l",
        cfg.clone(),
    )
    .expect("inline enum constant compiles");
    assert!(q3.sql.contains("IN (9, 'Business')"));
    assert!(q3.sql.contains("ce_decode_node_props("));

    let err_inline = compile_with_schema(
        "MATCH (l:CallLiteral {role: LiteralRole.NoSuchRole}) RETURN l.id",
        cfg.clone(),
    )
    .expect_err("inline typo must fail");
    assert!(matches!(err_inline, CypherError::Compile(_)));

    // Variable-length path targets must rewrite enum predicates even during early CTE seed pushdown
    let q_varlen = compile_with_schema(
        "MATCH (fn:Function)-[:CONTAINS*1..4]->(s:Scope) WHERE s.kind IN ['resource', 'unknown_legacy'] AND s.loop_depth > 0 RETURN s.kind",
        cfg.clone(),
    )
    .expect("varlen mixed IN compiles");
    assert!(
        q_varlen.sql.contains("IN (8, 'resource', 'using', 'unknown_legacy')"),
        "expected varlen target seed to include integer code 8 + strings, got: {}",
        q_varlen.sql
    );

    let q_varlen_const = compile_with_schema(
        "MATCH (fn:Function)-[:CONTAINS*1..4]->(s:Scope) WHERE s.kind = ScopeKind.Catch AND s.is_empty = true RETURN s.id",
        cfg.clone(),
    )
    .expect("varlen enum constant compiles");
    assert!(
        q_varlen_const.sql.contains("IN (5, 'catch')"),
        "expected varlen target seed to resolve ScopeKind.Catch to code 5, got: {}",
        q_varlen_const.sql
    );

    // GROUP BY an aliased enum property must group by raw json_extract rather than the decoded alias
    let q_group = compile_with_schema(
        "MATCH (l:CallLiteral) RETURN l.role AS role, count(l) AS cnt ORDER BY cnt DESC",
        cfg,
    )
    .expect("enum GROUP BY compiles");
    assert!(
        q_group.sql.contains("GROUP BY json_extract(l.properties, '$.role')"),
        "expected raw GROUP BY key to avoid per-row ce_enum_decode, got: {}",
        q_group.sql
    );
}
