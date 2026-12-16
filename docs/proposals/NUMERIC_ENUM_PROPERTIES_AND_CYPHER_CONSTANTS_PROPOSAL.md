# Proposal: Numeric Enum Storage in `properties` & Typed Enum Constants in Cypher (`graph.db` v8)

**Status:** ⚪ Proposed (Open — `graph.db` currently on `v7`).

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

1. **Phase 1 (`ce-ontology`)**: Add `#[repr(u8)]` enums (`LiteralRole`, `ParameterNature`, `ScopeKind`, `Language`, `Visibility`) with stable codes and `from_str`/`as_str` helpers.
2. **Phase 2 (`cypher-sql-rs`)**: Add `enum_constants` and `property_enums` to `GraphSchema`; resolve `EnumName.Variant` in `compiler/expr.rs` with compile-time typo diagnostics and string-literal compatibility for migrated properties.
3. **Phase 3 (`ce-indexing` + `ce-storage`)**: Bump `graph.db` schema version `7 -> 8`, persist enum properties as `u8` integers in `nodes.properties`, and wire `ce-storage` to register ontology enums in `GraphSchema` and decode them on `RETURN` where appropriate.
4. **Phase 4 (Gates & Tests)**: Migrate built-in SIG gates to `LiteralRole.*` / `ScopeKind.*` / `ProjectKind.*`, keeping compatibility tests verifying legacy string predicates still resolve cleanly.
