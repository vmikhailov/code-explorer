# Proposal: Numeric Enum Storage in `properties` & Typed Enum Constants in Cypher (`graph.db` v8)

**Status:** ✅ **Completed** (`graph.db` v8, `PRAGMA user_version = 8`).

> **Implementation Summary (`graph.db` v8):**
> - **12 closed ontology enums** persisted as append-only `#[repr(u8)]` integers in `nodes.properties` and `edges.properties` (`ce-ontology/src/codec.rs`, `v8_enum_serde` / `v8_opt_enum_serde`): `LiteralRole` (`CallLiteralRole`), `ParameterNature`, `ScopeKind`, `Visibility`, `TypeKind`, `FunctionKind`, `MemberKind`, `LiteralKind`, `ArtifactRole`, `IssueSeverity`, `DataSensitivity`, and `EndpointProtocol`.
> - **`language` intentionally kept open-ended** as a free-form string to preserve pure-ontology isolation (`SIG-RS-B-008`) across 90 pluggable file parsers; project role already uses concrete `NodeKind` codes in `nodes.kind`.
> - **`cypher-sql`** resolves typed constants (`LiteralRole.Business`, `ScopeKind.Catch`, `Visibility.Public`, etc.) with compile-time typo and enum-mismatch errors, coerces legacy string predicates (`=`, `!=`, `IN`, `coalesce(...)`, `toLower(...)`, inline `{prop: val}`, and variable-length CTE seed pushdowns), and decodes integer codes back to canonical strings on `RETURN` projections and full node/edge JSON via SQLite UDFs (`ce_enum_decode`, `ce_node_prop_decode`, `ce_decode_node_props`, `ce_decode_edge_props`).
> - Verified end-to-end in [`ce-storage/tests/v8_numeric_enums.rs`](../../cli/crates/core/ce-storage/tests/v8_numeric_enums.rs) and [`cypher-sql/tests/enum_constants.rs`](../../cli/crates/core/cypher-sql/tests/enum_constants.rs).

## Problem

`NodeKind` and `RelationshipKind` are already stored as compact `u8` (`INTEGER`) codes in `nodes.kind` and `edges.kind`, with `cypher-sql-rs` translating labels (`:Function`, `[:CALLS]`) at compile time.

However, high-cardinality enum properties inside `nodes.properties` and `edges.properties` JSON are still persisted as repeated strings on tens of thousands of rows:

| Property | Target Enum | Current JSON Value | Proposed Stored Value |
|---|---|---|---|
| `CallLiteral.role` | `LiteralRole` | `"Business"`, `"Logging"`, `"Routing"`, ... | `u8` (`0..=9`) |
| `CallLiteral.nature`, `CallArgument.nature`, `Parameter.nature` | `ParameterNature` | `"SqlQuery"`, `"UrlOrRoute"`, `"FilePath"`, ... | `u8` |
| `Scope.kind` | `ScopeKind` | `"try"`, `"catch"`, `"branch"`, `"loop"`, `"switch"`, ... | `u8` |
| `*.project_kind` | `ProjectKind` | `"App"`, `"Library"`, `"Service"`, `"Worker"`, `"TestSuite"` | `u8` (or reuse `NodeKind` discriminant) |
| `*.language` | `Language` | `"typescript"`, `"csharp"`, `"rust"`, `"go"`, `"python"`, ... | `u8` |
| `*.visibility` | `Visibility` | `"public"`, `"private"`, `"internal"`, `"protected"` | `u8` |

On a 75K–150K node monorepo, repeating `"project_kind":"App","language":"typescript","role":"Business"` across every `Function`/`Member`/`CallLiteral`/`Scope` adds several megabytes of redundant JSON text and forces string comparisons in SQLite `json_extract` predicates.

Additionally, string literals in Cypher gates (`WHERE lit.role = 'Buisness'`) fail silently with `0` rows on typos.

---

## Design

### 1. Canonical Numeric Enums in `ce-ontology`
Define stable `#[repr(u8)]` enums in `ce-ontology` (matching `NodeKind` / `RelationshipKind` conventions):
- `LiteralRole`
- `ParameterNature`
- `ScopeKind`
- `Language`
- `Visibility`
- (`ProjectKind` reuses existing `NodeKind` codes or a dedicated `#[repr(u8)]` subset)

Discriminant values are append-only (never renumbered once published in `graph.db` v8).

### 2. Typed Enum Constants in `cypher-sql-rs`
No parser changes are required: `LiteralRole.Business` already parses as `Expr::Property { expr: Variable("LiteralRole"), prop: "Business" }`.

Extend `GraphSchema` in `cypher-sql-rs` with two lightweight metadata tables:
1. **`enum_constants: HashMap<(&'static str, &'static str), i64>`** — maps `(EnumName, VariantName) -> code` (e.g. `("LiteralRole", "Business") -> 9`).
2. **`property_enums: HashMap<(Option<u8>, &'static str), &'static str>`** — maps `(optional node_kind, prop_name) -> EnumName` (e.g. `(Some(CallLiteral), "role") -> "LiteralRole"`, `(None, "project_kind") -> "ProjectKind"`).

Compiler behavior in `cypher-sql-rs/src/compiler/expr.rs`:
- **Enum constant resolution**: When compiling `Property(Variable(name), variant)` where `name` is **not** a bound variable in the current `MATCH`/`WITH` scope:
  - If `name` is a registered enum:
    - If `(name, variant)` exists → emit integer literal (`9`).
    - Otherwise → return a compile-time error (`Unknown variant 'Buisness' for enum 'LiteralRole'`).
- **Backwards-compatible string coercion** (for existing gates during migration):
  - When compiling `lhs = 'Business'` or `lhs IN ['Business', 'Config']` or `coalesce(lhs, 'Business') = 'Business'` where `lhs` is a property registered in `property_enums`:
    - Resolve `'Business'` through the same enum table into `9` (or emit `IN (9, 'Business')` if mixed v7/v8 DB compatibility is desired during transition).
- **Human-readable `RETURN` projection**:
  - Optionally decode integer enum values back to their canonical string names when projecting `RETURN lit.role` / `RETURN f.language` in CLI/MCP/HTTP output (or expose raw integers when requested), while keeping SQLite storage and `WHERE`/`GROUP BY` comparisons 100% integer-based.

### 3. Example Queries After Migration
```cypher
MATCH (caller:Function)-[:PASSES_LITERAL]->(lit:CallLiteral)
WHERE lit.role = LiteralRole.Business
  AND caller.project_kind = ProjectKind.App
  AND caller.language = Language.TypeScript
RETURN caller.name, lit.value
```
```cypher
MATCH (f:Function)-[:CONTAINS]->(s:Scope)
WHERE s.kind = ScopeKind.Catch
  AND s.stmt_count = 0
RETURN f.name, s.line_start
```

---

## Rollout Plan (`graph.db` v8)

1. ✅ **Phase 1 (`ce-ontology`)**: Added stable append-only `#[repr(u8)]` discriminants (`code()`, `from_code()`, `as_str()`, `from_label()`) and backwards-compatible `v8_enum_serde` / `v8_opt_enum_serde` codecs across all 12 closed ontology enums (`language` intentionally kept open-ended for pure-ontology pluggability).
2. ✅ **Phase 2 (`cypher-sql`)**: Added `EnumSchema` / `property_enums` / decode UDF hooks to `SchemaConfig`; resolved `EnumName.Variant` in `compiler/expr.rs` + `varlen.rs` with compile-time typo & mismatch diagnostics, legacy string coercion, and automatic `RETURN` string decoding.
3. ✅ **Phase 3 (`ce-indexing` + `ce-storage` + `ce-http-server`)**: Bumped `graph.db` schema version `7 -> 8`, persisted enum properties as compact `u8` integers, registered all 4 deterministic SQLite decode UDFs, and updated raw SQL readers.
4. ✅ **Phase 4 (Verification & Compatibility)**: All 14 self-hosting SIG gates and full workspace + E2E test suites pass with zero regressions on both typed enum constants and legacy string queries.
