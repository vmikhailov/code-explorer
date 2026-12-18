---
name: architecture-xray
description: End-to-end playbook for conducting, verifying, illustrating, and publishing CodeExplorer Architecture X-Ray teardowns of real open-source repositories on code-explorer.app/blog/x-ray/. Use whenever the user asks to dissect, X-Ray, or write an architecture breakdown of a repository.
---

# Architecture X-Ray Research & Publishing Playbook

This skill defines the repeatable workflow for producing high-signal **Architecture X-Ray** teardowns powered by `ce` (`CodeExplorer`) and publishing them under `site/content/blog/<slug>-architecture-xray.md` (`/blog/x-ray/<slug>`).

Every X-Ray article must uncover structural truths that **grep, IDE navigation, and thin Tree-sitter call-graph wrappers miss** — verified line-by-line against the cloned source tree and locked with executable Semantic Invariant Gates (`SIG-*`).

---

## 1. Clone, Scan, and Dogfood CE First

1. **Shallow-clone the target repository** into `C:\Work\CodeExplorer\Benchmark\Repos\<repo>` (or a clean scratch directory outside the `code-explorer` repo):
   ```powershell
   git clone --depth 1 https://github.com/<org>/<repo>.git <name>
   cd <name>
   git rev-parse --short HEAD
   git rev-parse HEAD
   ce scan . --init
   ce doctor
   ```
2. **Record baseline telemetry**:
   - Exact short + full commit SHA and date.
   - Scan duration, total nodes, total edges, `.ce/graph.db` size in MB.
   - `ce doctor` output (`scan_issues_count` must be `0`).
3. **Mandatory CE Hygiene Audit (Dogfooding Rule)**:
   - Before writing a single paragraph, inspect all Layer 4 nodes (`Service`, `CliTool`, `App`, `Worker`, `Library`, `Database`, `Cache`, `Table`, `ExternalService`, `Job`).
   - If the target repo exposes systemic false positives in `ce` (e.g., dev dependencies promoting a library to `Service`, test decorators creating `Job`, non-SQL keywords becoming `Table`, greedy cache/HTTP heuristics), **fix the root cause cleanly in `ce` first** (zero hacks, zero hardcoding, all 14 `ce gate check` architectural gates green), rebuild `ce`, and rescan cleanly.

---

## 2. Find What Other Tools Cannot See (Cypher Investigation)

Always start with built-in detectors, then pivot to cross-layer Cypher queries (`ce query`):

1. **Complete Inventory (No Missing Cells)**:
   - Count `Files`, `Total LOC`, `Prod Files`, and `Prod LOC` per top-level subsystem or package (`NOT f.path CONTAINS '/tests/' AND NOT f.path STARTS WITH 'tests/'`).
   - Verify arithmetic sums match repository totals to the exact file and line. **Never leave `—` dashes in inventory tables.**
2. **Built-in Anomaly Scan**:
   - Run `ce gate anomalies --project <name> --limit 30` to surface god files/classes, dead code candidates, and empty catches.
3. **High-Signal Graph Queries**:
   - **Undeclared layer inversions**: Compare declared manifest dependencies (`pyproject.toml`, `package.json`, `go.mod`, `.csproj`) against actual production `CALLS` and `INHERITS_FROM` edges (`core -> proxy`, `partner -> top-level`, `domain -> infrastructure`).
   - **Cross-package private coupling**: Look for sibling packages calling private (`_*`) methods or shadowing internal validators across package boundaries.
   - **Direct bidirectional module cycles (`A <-> B`)**: Find mutual cross-file `CALLS` loops inside core packages (`f1.file_path < f2.file_path`) and check for inline `# avoid circular import` workarounds.
   - **Transitive blast radius & inheritance depth**: Measure exact `INHERITS_FROM*4..9` hop chains and how many production subclasses/packages depend transitively on a single monolithic base class.
   - **Fail-open empty catches in security/auth/guardrail paths**: Query `Function.has_empty_catch = true` in auth, guardrail, policy, and payment modules. **Read every hit on disk** — separate benign fail-closed guards (e.g., `except ValueError: pass` before a hostname check) from genuine fail-open bugs. Never sensationalize a safe guard.
   - **Layer 4 runtime surprises**: Inspect `ExternalService`, `Database`, `Table`, and `Endpoint` nodes for unexpected outbound endpoints (e.g., unofficial OAuth flows, embedded local HTTP servers, raw SQL sprawling outside repositories, or tools editing external app databases).
   - **Dead weight / compatibility shims**: Rank functions by distinct callers (`count(DISTINCT caller)`) to spot unexpected gravity centers (e.g., proxy importers or giant utility buckets).
4. **Mandatory Verification & `rg` Benchmark**:
   - Open and read the exact source lines for every claim, snippet, and file:line coordinate cited in the article.
   - Measure `ripgrep` (`rg`) noise vs a single `ce query` on at least one major finding (exact match counts and file counts) so readers can verify why a graph beats text search.

---

## 3. Execute Real Semantic Invariant Gates (`SIG-*`)

Never publish untested YAML gates. Inside the cloned repository:
1. Create 2–3 focused gate manifests under `.ce/gates/architectural/sig-*.yaml` covering the top architectural findings.
2. Run:
   ```powershell
   ce gate ratchet --update
   ce gate check
   ```
3. Verify the exact `[TOLERATED]` violation counts match the numbers stated in the article, and paste the verbatim `ce gate check` summary table in the reproducibility section.

---

## 4. Article Structure, Voice, and Interactive Graphs

- **File path**: `site/content/blog/<name>-architecture-xray.md`
- **Frontmatter**:
  ```yaml
  ---
  slug: <name>-architecture-xray
  section: architecture-x-ray
  repo: <org>/<repo>
  stack: <Primary, Languages, Frameworks>
  title: "Inside <Project>: <Fact 1>, <Fact 2>, and <Fact 3>"
  description: We indexed <org>/<repo> (<LOC> across <files> files at commit <sha>) in <seconds> seconds with CodeExplorer. The graph shows ...
  date: YYYY-MM-DD
  author: Viacheslav Mikhailov
  tags: architecture-x-ray, <project>, <lang1>, <lang2>
  og_image: https://code-explorer.app/og/<name>-512.png
  cover_image: /og/<name>-cover.jpg
  ---
  ```
- **URL routing**: `site/scripts/sync-blog.mjs` automatically publishes `section: architecture-x-ray` at `/blog/x-ray/<name>` (and adds it to `/blog`, `/blog/x-ray`, `rss.xml`, and `sitemap.xml`).
- **Editorial tone (Anti-Slop / HN-Ready)**:
  - Lead with **myth vs graph reality** in plain, verifiable engineering prose.
  - Put the most surprising / shareable findings in the **first half** of the article — never bury the best hook at the bottom.
  - Avoid AI-prose tells (`not just X, but Y`, dramatic one-line morals, hype adjectives, sales language). Let file paths, line numbers, code snippets, and counts speak for themselves.
  - Clarify subtle Python/TS symbol resolutions explicitly (e.g., distinguish `ModelRequest.override(...)` from `typing_extensions.override`) so skeptical HN/Reddit readers cannot dismiss a finding as a parser mistake.
- **Interactive ` ```ce-graph ` blocks (1–2 per article)**:
  - Include switchable `views`, clear `legend`, `groups`, `nodes`, and `edges` (`status: ok | violation | tolerated | default`) with exact file:line citations in `note`.
- **Closing footer**:
  ```markdown
  > Indexed on [`<org>/<repo>`](https://github.com/<org>/<repo>) at commit `<short>` (`<full>`, <Month DD, YYYY>) using [CodeExplorer](/) (`ce <version>`, MIT, single local Rust binary + SQLite). Every file path, line number, `rg` comparison, Cypher query, and `SIG-*` baseline count above was verified directly against the cloned source tree.
  ```

---

## 5. Generate Visual Assets (512×512 Preview Icon + 16:9 Article Cover)

Every X-Ray article pairs two complementary dark-mode visuals in CodeExplorer's Console palette (`#090D18` obsidian-navy background, `#1E293B` blueprint grid/rings, `#38BDF8` cyan core layers, `#F6AD55` amber monoliths/databases/badges, `#F87171` coral-red architectural violations; **strictly forbidden**: sci-fi robots, glowing brains, human hands, cyberpunk clutter, or illegible micro-text):

1. **Square `512×512` social preview icon (`site/og/<name>-512.png`)** — used for `og_image` (`og:image:width/height="512"`, `twitter:card="summary"`):
   - Invoke `image-generator` for a crisp `1:1` square hexagonal X-Ray emblem matching `site/icon-512.png`:
     - Centered cyan-to-amber hexagonal frame on `#090D18` concentric rings.
     - Minimal geometric metaphor of the repo's main finding inside (e.g., core cluster vs monolith bridged by coral-red arcs), readable even at `64×64` thumbnail size.
     - Top clean pill `X-RAY`, bold white project name below (e.g., `LiteLLM`, `Ollama`, `LangChain`). No small subtitles or paragraphs.
   - Proofread via `read_file`, then resize/convert to an exact `512×512` PNG at `site/og/<name>-512.png`.

2. **Widescreen `16:9` article cover (`site/og/<name>-cover.jpg`)** — used for `cover_image` at the top of the article (`BlogPostPage.tsx`):
   - Invoke `image-generator` for a clean Swiss-editorial `16:9` cover (Stripe Press / Cloudflare Blog / Linear style):
     - **Left ~52% (Typography)**: amber pill `ARCHITECTURE X-RAY`, bold white `Inside <Project>`, crisp 2-line subtitle with 3 concrete numbers from the article, subtle monospace footer `<org>/<repo> · <LOC> · code-explorer.app`.
     - **Right ~48% (Abstract X-Ray Diagram)**: geometric dark-glass architectural graph showing the headline structural finding (dashed boundary, monolith, database cylinders, coral-red violation arcs; purely geometric, no unreadable micro-text).
   - Proofread **every single letter, digit, and comma** via `read_file` before copying to `site/og/<name>-cover.jpg`.

Set both in the article frontmatter:
```yaml
og_image: https://code-explorer.app/og/<name>-512.png
cover_image: /og/<name>-cover.jpg
```

---

## 6. Build, Verify, and Publish

1. Build and typecheck the website:
   ```powershell
   cd site
   npm run build
   npm run typecheck
   cd ..
   node scripts/sync-benchmarks.mjs --check
   ```
2. Verify the prerendered HTML at `site/blog/x-ray/<name>/index.html`:
   - `<title>`, `<link rel="canonical" href="https://code-explorer.app/blog/x-ray/<name>">`
   - `<meta property="og:image" content="https://code-explorer.app/og/<name>-512.png">` (`512×512`) and `<meta name="twitter:card" content="summary">`
   - `<figure class="blog-cover"><img src="/og/<name>-cover.jpg" ...>` rendered in article body
   - All `ce-graph` JSON blocks parsed cleanly into `site/src/generated/blogData.ts`.
3. **Commit & push (No CLI Version Bump)**:
   - Per `.agents/skills/versioning/SKILL.md` §1.0, blog posts and `site/` changes never bump the CLI version or create a release tag.
   - Check `git status --short` carefully and stage **only** the blog/site/skill files (`site/`, `.agents/skills/architecture-xray/`) before committing and pushing to `origin/main`.
