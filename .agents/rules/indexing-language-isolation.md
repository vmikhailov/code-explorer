# Language & Framework Isolation Rule (Parsers -> Semantics -> Indexing)

## 1. Strict Layer Boundary
Language-specific syntax, runtime primitives, ecosystem conventions, and framework identifiers MUST stop at the parser and semantics layers:
- **`cli/crates/parsers/*`** (`ce-parser-*`): AST parsing, manifest parsing, UAST emission, language syntax quirks.
- **`cli/crates/indexing/ce-semantics`** (`ce-semantics`): Language profiles (`LanguageProfile`), framework catalogs, vocabulary tables (`default_vocab`), and semantic capability predicates (`typed_bridge`).
- **`cli/crates/indexing/ce-indexing/src/passes/*`**: **Strictly language- and framework-agnostic.** Shared passes operate ONLY on typed graph ontology (`NodeKind`, `TypeKind`, `RelationshipKind`, `is_abstract`, `has_exec_entrypoint`, etc.) and declarative hooks exposed by `ce_semantics` / `LanguageSemanticProfile`.

## 2. Forbidden Patterns in `ce-indexing/src/passes/*.rs` (Production Code)
NEVER write any of the following in non-test code inside `ce-indexing/src/passes/`:
- Direct language or ecosystem string checks (`"csharp"`, `"dotnet"`, `"go"`, `"python"`, `"typescript"`, `"javascript"`, `"rust"`, `"cargo"`, `"java"`, `"kotlin"`, `"php"`, `"ruby"`, `"swift"`).
- Hardcoded framework/library names or attributes (`"MediatR"`, `"INotification"`, `"IRequest"`, `"authorize"`, `"Controller"`, `"MassTransit"`, `"Marten"`, etc.).
- Language-specific reflection or syntax checks (`.__name__`, `.name`, package-dir scoping, etc.) — expose them as declarative capability methods/fields on `ce_semantics::typed_bridge` or `LanguageSemanticProfile`.

## 3. Structural Ontology First
Before adding a new vocabulary entry even in `ce-semantics`, prefer a universal graph-ontology rule when one exists:
- Example: instead of listing marker event interfaces (`IEvent`, `IDomainEvent`, `EventBase`), check whether the `Type` is an abstract contract (`TypeKind::Interface | TypeKind::Trait` or `is_abstract`) with concrete `IMPLEMENTS` / `INHERITS_FROM` implementors in the graph.
- Never emit an invoked method name (`c.method`, e.g. `Append`, `StartStream`, `Publish`) as a `Topic` or `Database` entity name.

## 4. Enforcement
This boundary is enforced automatically by `passes::architectural_isolation_tests::shared_indexing_passes_contain_no_language_or_framework_leaks` in `ce-indexing`. Do NOT weaken or bypass the test — move any needed language capability into `ce-semantics` or the corresponding `ce-parser-*` crate.
