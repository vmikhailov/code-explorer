# Strict Architectural Neutrality & No Hardcoding Rule

## 1. Absolute Ban on Project-Specific Knowledge in Engine Code
- **NEVER** embed, hardcode, or reference specific repository names, microservice names, table names, feature names, or custom internal functions in `cli/src/` (e.g. `ats`, `tbmap`, `domvain`, `approval`, `calc`, `settler`, `adhub`, `codeexplorer`, `getServiceDomainByRoute`, BigQuery dataset quirks).
- Any attempt to "fix" an analysis, categorization, or classification by adding keywords, prefixes, string patterns, or branches targeting a specific codebase directly into C# engine code is a **CRITICAL ARCHITECTURAL VIOLATION**.

## 2. Configuration-Driven Ingestion Only
- **ALL** repository-specific routing functions, custom prefixes, service-to-domain mappings, path globs/patterns, database aliases, and domain keyword dictionaries **MUST** be loaded dynamically from `.codeexplorer/conventions.json` or `.codeexplorer/domains.json` in the target workspace.
- If configuration files are missing, the engine **MUST** fall back to:
  1. Pure graph-topological clustering (Disjoint Set Union on shared database tables, event streams/topics, and direct service calls).
  2. Directory namespaces (e.g. `services/billing/*` -> `Billing`).
  3. Universal software engineering categories only: `UserInterface`, `SharedKernel`, `DeveloperTooling`, `TestingInfrastructure`.

## 3. Separation of Solution Space vs. Problem Space
- **Bounded Contexts (Solution Space):** Microservices, applications, workers, and gateways.
- **Business Domains (Problem Space):** High-level macro-domains configured by the user or synthesized from topological clusters.
- Database tables, message queues, and single microservices must **NEVER** become top-level domains.

## 4. Mandatory Pre-Commit Diff Verification
- Before completing any task, proposing changes, or making a Git commit, the agent **MUST** inspect `git diff` specifically for any domain-specific strings, hardcoded project names, or ad-hoc heuristics.
- If any project-specific string or bookmark was added to `cli/crates/` or `cli/src/`, the edit must be rejected and reworked to use configuration or generic graph algorithms.

## 5. Absolute Ban on Semantic Gate Bypassing & Evasion (Zero Tolerance)
Architectural Semantic Invariant Gates (`.codeexplorer/gates/SIG-*.yaml`) exist to enforce real architectural boundaries, **NOT** to be gamed into turning green. Any attempt to circumvent a gate is a **CRITICAL VIOLATION**:
- **NO Relocating Code into Gate Blind Spots:** NEVER move hardcoded lookup tables, string classifiers, or helper functions into a sibling file or directory outside a gate's `STARTS WITH` filter (e.g. creating `conventions_data.rs`, `*_tables.rs`, or `helpers.rs` outside `scanner/`/`post_index/`/`resolver/`).
- **NO Literal-Count Gaming / Obfuscation:** NEVER split a function solely to stay below `string_literal_count` / `CallLiteral` thresholds, NEVER extract inline strings into `const PROP_*` / `const VAL_*` bags in another file just to drop a method's literal counter, and NEVER pack literals into delimited strings (`"a|b|c".split('|')`) to evade detection.
- **NO Weakening Gate Rules:** NEVER narrow a gate's path scope, raise its thresholds, or add ad-hoc file exclusions in `.codeexplorer/gates/*.yaml` to make violations disappear.
- **Required Remediation:** When a gate fails, fix the underlying architectural problem (typed enums/methods in `ce-ontology`, language-specific traits in `ce-parsers-*`, or external declarative config in `.codeexplorer/`). If a genuine architectural trade-off blocks remediation, **STOP and report the violation to the user** instead of working around the gate.
