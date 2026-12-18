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

## 2. The "No-Grep / No-LLM-Guess" Finding Bar (Core Filter)

An Architecture X-Ray must **never** read like a README summary, a `wc -l` directory count, or a list of `TODO` comments that any coding agent could grep in 10 seconds.

**Every headline finding must pass the "No-Grep / No-LLM-Guess" test**: ask *"Could an engineer with an LLM + `ripgrep` discover this reliably without reading hundreds of files?"* If the answer is yes, demote it to background context and keep digging.

### What qualifies as a true X-Ray finding (prioritize these)
1. **Undeclared layer inversions hidden from manifests**: `pyproject.toml`, `package.json`, `go.mod`, or `.csproj` looks strictly acyclic, yet production `CALLS` / `INHERITS_FROM` edges pierce upward across layers via lazy inline imports, `sys.modules` probes, or `try/except ImportError` (e.g., `core -> proxy`, `partner -> top-level`, `domain -> infrastructure`).
2. **Cross-package coupling to private internals**: Sibling packages inheriting monolithic base classes and calling private `_*` methods or working around private validator names across independent package boundaries.
3. **Direct bidirectional module cycles (`A <-> B`)**: Mutual cross-file `CALLS` loops inside core packages (`f1.file_path < f2.file_path`) masked by deferred local imports (`# avoid circular import`).
4. **Multi-hop transitive blast radius & inheritance depth**: Exact `INHERITS_FROM*4..9` chains across packages and how many production subclasses/packages break if one base class or file changes.
5. **AST-level defects blind to regex/grep**: Multi-line `has_empty_catch = true` in security/auth/guardrail/policy paths (especially with comments sitting between `except:` and `pass`), duplicated implementations living on opposite sides of a package boundary, or unexpected fan-in gravity centers (e.g., a compatibility shim called from >50% of all files).
6. **Layer 4 runtime & data-lineage surprises**: Direct SQL sprawling across dozens of non-repository files, hidden HTTP servers, unexpected `ExternalService` calls (e.g., an unofficial OAuth flow with a hardcoded client ID and local HTTP callback server inside an SDK), or a CLI editing an external app's SQLite database.

### Mandatory investigation & proof steps
1. **Complete Inventory (Zero Missing Cells)**:
   - Count `Files`, `Total LOC`, `Prod Files`, and `Prod LOC` per top-level subsystem or package (`NOT f.path CONTAINS '/tests/' AND NOT f.path STARTS WITH 'tests/'`).
   - Verify arithmetic sums match repository totals to the exact file and line. **Never leave `—` dashes in inventory tables.**
2. **Built-in Anomaly Scan**:
   - Run `ce gate anomalies --project <name> --limit 30` to surface god files/classes, dead code candidates, and empty catches.
3. **Read Every Single Claim on Disk (Zero Blind Graph Citations)**:
   - Open and inspect the exact source lines for every call site, inheritance edge, empty catch, and external endpoint cited in the article.
   - Separate benign fail-closed guards (e.g., `except ValueError: pass` before a hostname validator) from genuine fail-open bugs. **Never sensationalize a safe guard or invent a CVE** — honest architectural precision earns trust on HN/Reddit; inflated security drama destroys it.
   - Pre-empt skeptical parser questions explicitly in prose (e.g., show that a call targets `ModelRequest.override(...)`, not `typing_extensions.override`).
4. **Prove Why `rg` + LLMs Miss It (Mandatory Comparison)**:
   - Include at least one concrete `ripgrep` (`rg`) vs `ce query` measurement with exact command, noisy match count, file count (showing how text search mixes tests, docstrings, fixtures, and comments), and the exact production count returned by one Cypher query.
   - Where relevant, contrast diff-only LLM code review (blind to multi-hop transitive edges outside the diff and non-deterministic) against deterministic graph gates (`SIG-*` + ratchet baseline).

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
  scan_commit: <short-sha>
  scan_loc: <N> LOC
  scan_files: <N> files
  scan_projects: <N> projects
  scan_time: <N.NN>s
  scan_graph: <N> nodes · <N> edges
  findings: <Short label>: <concrete fact with number> | <Short label>: <concrete fact with number> | <Short label>: <concrete fact with number>
  ---
  ```
- **Structured Scan Summary instead of AI-style lead paragraph**: `BlogPostPage.tsx` and `BlogIndexPage.tsx` automatically render `scan_*` + `findings` as a compact `ce scan summary` micro-table (technical telemetry strip + 2-column findings table) instead of displaying the long prose `description` block on the page (`description` is reserved for `<meta>` / OG / RSS). Always populate `scan_commit`, `scan_loc`, `scan_files`, `scan_projects`, `scan_time`, `scan_graph`, and 3–4 concise `findings` items separated by `|`.
- **URL routing**: `site/scripts/sync-blog.mjs` automatically publishes `section: architecture-x-ray` at `/blog/x-ray/<name>` (and adds it to `/blog`, `/blog/x-ray`, `rss.xml`, and `sitemap.xml`).
- **Human Voice & Anti-Slop Editorial Rules (Mandatory)**:
  - **Peer-to-peer senior engineer posture**: Write plain, concrete technical prose from one practitioner to another. Never sound like a Product Hunt pitch, a vendor press release, or an AI essay.
  - **Myth vs graph reality up front**: Open with what developers assume about the repo, then immediately contrast it with verified graph numbers. Put the sharpest, most surprising findings in the **first half** of the article — never bury the best hook at the bottom.
  - **Cut AI-prose tells**:
    - No staged `not just X, but Y` / `less X, more Y` / `rather than simply` contrasts (keep a contrast only when correcting a real misconception where both halves carry concrete facts).
    - No dramatic one-line closers, verdicts, or generic morals (`"That is the real win."`, `"Let that sink in."`, `"Ultimately, this proves..."`, `"This matters because..."`). When a code snippet and a count make the point, stop there.
    - No forced triads, em-dash spam, bold lead-in labels on every paragraph, or inflated adjectives (`"ultrafast"`, `"groundbreaking"`, `"seamless"`, `"nice looking visuals"`).
    - No spec-sheet plumbing or README inventories (`"41 node kinds, 51 edge kinds"`, `"CTE pushdown"`, `"empirical data"`).
  - **Conversational engineering vocabulary**: Write `Cypher` (never `OpenCypher`). Avoid ecosystem-bubble jargon (like `Roslyn-style`) when writing about non-.NET repositories.
  - **CodeExplorer stays in the background**: Never pitch CodeExplorer features mid-article. Let `ce scan`, `ce query`, `ce gate anomalies`, and `ce gate check` prove their value strictly through the findings they uncover.
  - **Accompanying HN / LinkedIn notes (if requested)**: Keep them to 2–3 dry engineering paragraphs (what assumption we checked, the 1–2 concrete graph findings, and where the tool/approach has limits). Never dump feature bullet lists, never use sales clichés, and prefer a single root link (`https://code-explorer.app`) or the direct article URL.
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
     - **Seamless background & continuous radar grid**: One uniform deep obsidian-navy (`#070B14`) canvas across the ENTIRE image — both outside AND inside the hexagon. Thin concentric radar rings, subtle radial tick marks, and crosshairs MUST continue uninterrupted right through the interior of the transparent hexagon behind the X-ray subject (never fill the inside of the hexagon with a solid opaque black box).
     - **Colored brand frame**: Bold equilateral hexagon outline with a glowing cyan-to-amber gradient border (`#38BDF8` left → `#F59E0B` right), clean cyan `X-RAY` pill badge centered above, and bold white project name centered below (e.g., `LiteLLM`, `Ollama`, `LangChain`, `LLVM`). No small subtitles or paragraphs.
     - **Strictly black-and-white monochrome X-ray radiograph inside the hexagon**: Take the recognizable mascot or signature symbol of the audited project (e.g., llama for Ollama, lobster claw for OpenClaw, bullet train for LiteLLM, parrot on chain links for LangChain, twin-reel cinema projector for GStreamer, winged dragon for LLVM) and render it as an authentic **strictly monochrome black-and-white X-ray radiograph** (ONLY crisp radiographic white, translucent silver-gray, and bone-white highlights — **zero cyan/amber/red color inside the subject**; stylized editorial interpretation, never a raw modified trademark SVG). Inside the semi-transparent X-ray body (through which the faint radar grid subtly shows), fuse realistic radiographic anatomy with a bright white "architectural skeleton" representing the article's headline finding (nodes, directed passes, central monolith/IR hub, DB cylinder), readable even at `64×64` thumbnail size.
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
