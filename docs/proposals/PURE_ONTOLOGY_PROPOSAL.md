# Proposal: Pure Ontology (`ce-ontology` Zero Heuristics Invariant)

**Status:** ✅ Completed (`v2.2.0` — `semantic_classifiers.rs` removed, `ce-ontology` holds pure schema/enums only, `SIG-RS-B-008` passes with `0` violations).

## Problem

`crates/ce-ontology` is supposed to be the **pure graph schema** crate: canonical node/edge kinds (`NodeKind`, `RelationshipKind`), typed property enums (`ArchitecturalLayer`, `CallLiteralRole`, `CacheEngineKind`, `DataSensitivity`, ...), binary/SQLite codecs, and schema metadata.

Currently, three files inside `crates/ce-ontology/src/` embed language-, framework-, and domain-specific **heuristic classifiers** and large string lookup tables:

1. **`semantic_classifiers.rs`**:
   - Mixes PHP Laravel (`"Cache::"`), Java Spring (`"redistemplate"`, `"stringredistemplate"`, `"redisson"`), .NET/ASP.NET Core (`"hybridcache"`, `"distributedcache"`, `"aspnetcore-cache"`, `"_cache"`), and Memcached heuristics into `CacheEngineKind::from_receiver_name` / `from_type_name` and `CacheOperationKind::from_method_name`.
   - Embeds CQRS / MediatR / ORM heuristic tables: `IGNORED_CQRS_PARAM_TYPES` (18 literals), `HANDLER_METHOD_NAMES` (12), `IGNORED_FRAMEWORK_HANDLER_SUFFIXES` (9), `from_handler_annotation`, `from_contract_text`, `is_primary_key`, `is_nullable`, `has_fk_attribute`.
2. **`project_taxonomy.rs`**:
   - Embeds `PROJECT_LAYER_RULES` (28), `BUILD_DEV_PACKAGES` (15), `TEST_LIFECYCLE_HOOKS` (15), and `from_ext` (10 file extensions).
3. **`data_sensitivity.rs`**:
   - Embeds heuristic keyword dictionaries `SECRET_WORDS` (21), `COLUMN_PII_WORDS` (17), `PCI_WORDS` (14), `TABLE_PII_WORDS` (11).

This violates Single Owner of Knowledge: changing a framework convention (e.g. a Spring cache type or a JS dev package) forces edits to the core ontology crate and leaks cross-ecosystem heuristics into every consumer.

---

## Target Architecture (Deleting `semantic_classifiers.rs` Completely)

Audit of callers shows `semantic_classifiers.rs` is consumed **exclusively** by 4 Layer 5 post-index guessers in `crates/ce-indexing/src/post_index/`:
- `caches.rs`
- `cqrs.rs`
- `orm_sensitivity.rs`
- `transactions.rs`

Instead of Layer 5 guessing framework semantics from global string tables in `ce-ontology`:

| Responsibility | Target Owner |
|---|---|
| Pure graph schema & `#[repr(u8)]` enums (`NodeKind`, `RelationshipKind`, `CacheEngineKind`, `CqrsMessageKind`, `DataSensitivity`, `ArchitecturalLayer`, `CallLiteralRole`, `EndpointVerb`) — **zero heuristic functions** | **`ce-ontology`** |
| **Cache detection** (IMemoryCache / HybridCache / IDistributedCache → C#; StringRedisTemplate / Redisson → Java; Laravel `Cache::` → PHP; ioredis / node-redis → TS; redis-py → Python) | Per-language library detectors in `ce-parsers-tier1/src/<lang>/libraries/` (driven by actual imports, annotations, and types) |
| **CQRS / Mediator detection** (MediatR `IRequestHandler` / `IPipelineBehavior` → C#; Spring `@EventListener` → Java; NestJS `@CommandHandler` → TS) | Per-language library detectors in `ce-parsers-tier1/src/<lang>/libraries/` |
| **ORM metadata** (`[Key]`/`[ForeignKey]` → C# EF Core; `@Id`/`@Column` → Java JPA; `@PrimaryGeneratedColumn` → TS TypeORM) | Per-language ORM library detectors in `ce-parsers-tier1/src/<lang>/libraries/` |
| **Graph canonicalization & linking** (merging project-level `Cache`/`Database`/`DbSchema` nodes, linking `Message` handlers across files) — **zero string heuristics** | `ce-indexing/src/post_index/` |
| **Project layer / dev-package / test-hook / extension rules** | `ProjectDetector` / `LanguageParser` in `ce-indexing/src/projects/` & `ce-parsers-tier1` |
| **Data sensitivity keyword rules** (`SECRET_WORDS`, `PCI_WORDS`, `PII_WORDS`) | `ce-analysis` / configurable ruleset (not `ce-ontology`) |

`crates/ce-ontology/src/semantic_classifiers.rs` is deleted in full once the 4 `post_index` consumers switch to reading typed nodes/signals emitted by Layer 3 language library detectors.

---

## Enforcement Gate (`SIG-RS-B-008`)

A Semantic Invariant Gate ([`.codeexplorer/gates/SIG-RS-B-008.yaml`](../../.codeexplorer/gates/SIG-RS-B-008.yaml)) enforces this boundary:
- Flags any `const`/`static` `Member` (`string_literal_count >= 5`) or heuristic `Function` (`>= 5` distinct call literals or `string_match_arms >= 6`) inside `crates/ce-ontology/src/` (excluding `schema.rs`, `codec.rs`, `node_kind.rs`, `rel_kind.rs`, `endpoint_verb.rs`, and tests).
- Existing violations are locked in a ratchet baseline so **zero new heuristics** can enter `ce-ontology`, and the baseline ratchets down to `0` as the three modules are extracted.
