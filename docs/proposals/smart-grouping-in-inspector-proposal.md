# Smart Grouping in Inspector — Design & Phased Rollout Proposal

**Status:** Phase 1 Implemented · Phases 2 & 3 Planned  
**Scope:** VS Code Extension Webview Inspector (`DomainVisibilityPanel`, `DomainArchitectureView`, `UniversalGraphMap`) & HTTP Topology DTO (`ce-http-server`)

---

## 1. Motivation & Problem Statement

Before this proposal, client-side grouping in **Inspector → Visibility → Node Groups** offered only two extremes:

| Mode | Mechanism | Limitation |
|---|---|---|
| **Category (`⊞` in Entity Types)** | Collapses **all** entities of one `EntityKind` into a single disc (`group:kind:<Kind>`) | Too coarse: collapsing 25 services or 15 databases into one node erases internal structure |
| **Manual (`+ Manual` / `Shift+Click`)** | Static `nodeIds[]` snapshot (`group:custom:<id>`) | Tedious to curate, brittle across rescans, cannot partition nodes by an attribute |

Meanwhile, the toolbar's macro projection (`Off | By Role | By Domain`) switches the **entire** canvas to a server-side L5 view. Architects need a composable middle layer in the Inspector: **scoped, dynamic smart grouping** that works on top of any view (`Off`, inside a drilled-down L5 domain, `Project Map`, `Deployment Map`, `Project Dependencies`).

---

## 2. Two Core Grouping Patterns

1. **Key-Based Partitioning (`Group By Key`: `1 → N` buckets)**  
   Splits either all visible nodes or a single scoped `EntityKind` into buckets by an attribute or structural property:
   - *Databases by Engine* → `PostgreSQL (8)`, `Redis (3)`, `ClickHouse (2)`
   - *Services & Libraries by Name Prefix (depth 3)* → `Lightning.Services.Customer (3)`, `Lightning.Services.Identity (2)`
   - *Projects by Directory / Repository* → `services/ (12)`, `packages/ (6)`, `infra/ (1)`
   - *Identical Neighbors (Power Graph Twins)* → lossless compression of same-kind nodes sharing the exact same incident neighborhood (e.g., `Services → IEvent (10)`)

2. **Dynamic Query Rule (`N → 1` live group)**  
   A single summary group backed by a live search/wildcard/regex predicate (e.g., `*.Contracts`, `*.Data`, `/Service$/`) rather than a frozen `nodeIds[]` array, automatically tracking graph updates after rescans or filter changes.

---

## 3. Grouping Keys Taxonomy

### Tier A — Client-Side Keys (Shipped in Phase 1)

Computed purely from `SelectedNodeDetail` and `rawEdges` in `<1 ms` with zero server changes:

| Key | Source | Practical Value |
|---|---|---|
| `prefix` (**Name Prefix / Namespace**, depth `1..3`) | Dominant delimiter tokenization (`.`, `/`, `-`, `_`) on `displayName` / `name` | Collapses .NET/Java vertical slices and hyphenated microservice families (`genai-orch-*`) |
| `folder` (**Directory / Repository**, depth `1..2`) | `primaryFilePath` / `projects[0].filePath` | Groups monorepo subdirectories or multi-repo workspace folders |
| `framework` (**Engine / Broker / Framework**) | `framework` (`db_type`, `broker_type`, service framework) | Splits `PostgreSQL` vs `Redis` vs `Kafka` vs `NATS` instead of flat category clumps |
| `language` (**Language / Ecosystem**) | `language` / `ecosystem` | Separates polyglot boundaries (`C#`, `TypeScript`, `Python`, `Go`, `Rust`, `Terraform`) |
| `domain` (**Domain / Cluster**) | `domainDisplayName` / `domain` | Allows partial domain grouping (e.g., libraries only) without switching the entire canvas |
| `tier` (**Orbit / Tier**) | `tier` / `echelonMap` | Collapses an entire concentric orbit into a single node |
| `connectivity` (**Connectivity Role**) | Incident edge degrees (`rawEdges` or counters) | Partitions into `Isolated`, `Entry / Sources`, `Sinks / Leaves`, `Hubs (≥4 links)`, `Relays` |
| `twins` (**Identical Neighbors / Power Graph**) | Exact match of `(kind, sorted(inNeighbors), sorted(outNeighbors))` for non-isolated nodes | Lossless topological compression of fan-out/fan-in stars |
| `component` (**Connected Subsystem**) | Weakly connected components (BFS, size ≥ 2) | Separates independent sub-applications in a shared workspace |

### Tier B — Server-Enriched Metadata Keys (Planned for Phase 2)

Already stored in the SQLite graph; requires forwarding a few properties into `DomainEntity.props` in `cli/crates/apps/ce-http-server/src/topology.rs`:

| Key | Graph Source | Practical Value |
|---|---|---|
| `git_repo` (**Git Repository**) | Layer 1/2 `GitSettings` / `repo_root` | Exact repository grouping in multi-repo workspaces regardless of directory layout |
| `target_framework` (**Target Runtime / SDK**) | `ProjectProps.target_framework` (`net8.0`, `net6.0`, `python3.12`) | Migration audits (legacy runtime vs modern runtime) |
| `cloud_provider` (**Hosting / Cloud Zone**) | L4 `HOSTED_IN` → `Cloud` / `Container` | Group services on `Architecture Map` by deployment target (`AWS`, `GCP`, `K8s`, `Docker`) |
| `secondary_role` (**Secondary Capability**) | `secondaryRoles` (already in DTO) | Isolate services that also host background `Job` / `Worker` or `UI` workloads |

### Tier C — Future / Exploratory

- **Team / Ownership (`CODEOWNERS`)** — Conway's Law architectural overlays.
- **Change Churn (Git History)** — grouping hot vs stable modules.

---

## 4. Data Model & Resolution Semantics

`CustomNodeGroup` in `vscode-extension/src/webview/domain/types.ts` is extended backwards-compatibly:

```ts
export type SmartGroupKey =
  | 'prefix'
  | 'folder'
  | 'language'
  | 'framework'
  | 'domain'
  | 'tier'
  | 'connectivity'
  | 'twins'
  | 'component';

export interface SmartGroupRule {
  scopeKinds?: EntityKind[];
  key?: SmartGroupKey;
  keyValue?: string;
  depth?: number;
  query?: string;
}

export interface CustomNodeGroup {
  id: string;
  name: string;
  nodeIds: string[];
  collapsed: boolean;
  rule?: SmartGroupRule;
  batchId?: string;
  batchLabel?: string;
}
```

### Precedence & Composability
1. **Synthesis order:** `Manual & Smart Groups` → `Category (kind) Groups` → `Raw Nodes`. A node belongs to at most one synthesized group.
2. **Singleton suppression:** Partition previews default to `minSize = 2` so single-node outliers remain ungrouped.
3. **Batch management:** Groups created from a single `⚡ Smart` partition share a `batchId` and render under a compact batch header (`⚡ By Engine · Databases (2)`) with a one-click **`Ungroup All`** action, while each individual bucket still supports `Expand / Collapse`, selection, `Hide`, and removal.
4. **Live resolution:** `resolveGroupMemberIds()` evaluates `group.rule` dynamically against currently visible raw nodes and edges so smart groups stay accurate across rescans and filter toggles.

---

## 5. UX Design in Inspector (320px Docked Panel)

To avoid visual clutter and multi-level visual query builders inside the narrow Inspector panel:

- **Header actions in `Node Groups`:** `⚡ Smart` and `+ Manual`.
- **`⚡ Smart` drawer:**
  1. **Scope chips:** `All (N)` plus only entity kinds with `count >= 2`.
  2. **Group by dropdown:** Automatically evaluates all keys against the active graph + scope, displays bucket & node counts (`Name Prefix / Namespace — 4 groups (16)`), disables keys with 0 buckets, and auto-selects the first productive key and its optimal depth (`1..3` for `prefix`, `1..2` for `folder`).
  3. **Live Preview list:** Checkboxes for every resulting bucket (all selected by default) with member count and sample node names, plus `Apply (N groups)`.
- **`+ Manual` form:** Retains wildcard/regex search and manual checkboxes, plus a **`Save filter as live dynamic rule`** toggle when a search query is entered.

---

## 6. Phased Rollout Plan

### Phase 1 — Client-Side Smart Grouping MVP *(Completed)*
- [x] `SmartGroupKey`, `SmartGroupRule`, `CustomNodeGroupInput`, `batchId`/`batchLabel` in `vscode-extension/src/webview/domain/types.ts`
- [x] Pure grouping engine `vscode-extension/src/webview/domain/smartGrouping.ts` (all 9 Tier A keys, auto-depth probing, `resolveGroupMemberIds`)
- [x] Inspector UI (`⚡ Smart` drawer, batch cards with `Ungroup All`, `Save filter as live dynamic rule`) in `DomainVisibilityPanel.tsx`
- [x] Bridge actions (`CREATE_CUSTOM_GROUPS`, `DELETE_CUSTOM_GROUP_BATCH`, `rule` on `CREATE_CUSTOM_GROUP`) wired through `InspectorSidebarView.tsx`, `ArchitectureInspectorContext.tsx`, `DomainArchitectureView.tsx`, and `UniversalGraphMap.tsx`
- [x] Unit tests in `vscode-extension/src/webview/domain/smartGrouping.test.ts`

### Phase 2 — Backend Metadata Enrichment *(Planned)*
- [ ] Forward `git_repo`, `target_framework`, and `cloud_provider` onto `DomainEntity.props` in `cli/crates/apps/ce-http-server/src/topology.rs` (and `cluster_l5_query.rs` where applicable)
- [ ] Add Tier B key extractors (`git_repo`, `target_framework`, `cloud_provider`, `secondary_role`) to `smartGrouping.ts`
- [ ] Add unit & contract tests covering multi-repo and mixed-runtime partitioning

### Phase 3 — Smart Group Drill-Down & Breadcrumbs *(Planned)*
- [ ] Add **`Open Group`** to the context menu and Inspector header of any client custom/smart group (`group:custom:*`)
- [ ] Integrate smart-group drill-down with the existing Breadcrumbs bar (`All > PostgreSQL (8)`) and **`Show Externals`** toggle (mirroring L5 cluster drill-down semantics)
- [ ] Persist active smart-group rules cleanly in saved View Presets so teams can share portable architectural lenses
