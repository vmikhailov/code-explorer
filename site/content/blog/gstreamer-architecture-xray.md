---
slug: gstreamer-architecture-xray
section: architecture-x-ray
repo: GStreamer/gstreamer
stack: C, C++, Meson, GObject, C#, Python, Rust
title: 'Inside GStreamer: 25 Years of Zero-Cycle Discipline, and Why "Bad" Outgrew Core, Base, and Good Combined'
description: We indexed the GStreamer monorepo (3.74M LOC across 9,706 files and 651 Meson projects at commit d305ea63) in 36.51 seconds with CodeExplorer. The graph confirms zero upward layer calls and zero project cycles after 25 years, while exposing why gst-plugins-bad now accounts for 43% of the entire codebase and where complexity spikes 59x outside core.
date: 2026-12-18
author: Viacheslav Mikhailov
tags: architecture-x-ray, gstreamer, c, cpp, meson, multimedia
og_image: https://code-explorer.app/og/gstreamer-512.png
cover_image: /og/gstreamer-cover.jpg
scan_commit: d305ea63
scan_loc: 3.74M LOC
scan_files: 9,706 files
scan_projects: 651 Meson projects
scan_time: 36.51s
scan_graph: 938.2K nodes · 2.15M edges
findings: Zero-cycle DAG: 0 upward calls from core into plugins and 0 build-target cycles after 25 years | Bad plugin gravity: gst-plugins-bad holds 43% of LOC — larger than core, base, and good combined | Complexity cliff: Function complexity spikes 18x–59x outside core in demuxers and codecs | Parallel migrations: Unfinished v1/v2 pairs (play/player, adaptivedemux/2, decklink/2) side by side
---

Most repositories we put through Architecture X-Ray are young, fast-moving AI stacks where boundaries eroded over eighteen months. [`GStreamer/gstreamer`](https://github.com/GStreamer/gstreamer) is the opposite experiment: a 25-year-old C multimedia framework that splits its own plugins into explicit quality tiers (`core`, `base`, `good`, `bad`, `ugly`).

We indexed a shallow clone of the GStreamer monorepo at commit `d305ea63` (`3,740,792` lines across `9,706` files and `651` Meson projects) in `36.51` seconds with CodeExplorer. The SQLite graph came out to `938,227` nodes and `2,149,161` relationships (`480.02 MB`, with `148,713` functions and `22,327` types).

The result is a sharp contrast with modern web and AI monorepos. Across `125,753` resolved cross-file function calls and `651` Meson build units, GStreamer holds a strict one-way dependency DAG with zero upward calls from core into plugins and zero cycles between build targets. At the same time, the graph exposes three real structural pressures that accumulated over two decades: `gst-plugins-bad` is now bigger than `core`, `base`, and `good` combined; function complexity jumps `18x` to `59x` the moment you leave core for demuxers and codec tables; and several v1-to-v2 migrations (`play`/`player`, `adaptivedemux`/`adaptivedemux2`, `decklink`/`decklink2`) remain half-finished side by side.

## Where the 3.74 million lines live

Grouping every tracked file under `subprojects/` by top-level subproject shows how unevenly the monorepo has grown:

| Subproject | Files | LOC | Share (LOC) | Role |
| :--- | ---: | ---: | ---: | :--- |
| `gst-plugins-bad` | 3,867 | 1,616,930 | 43.2% | GPU stacks (`d3d12`, `vulkan`, `nvcodec`, `va`, `cuda`), codec parsers, WebRTC, analytics, vendored `usrsctp` |
| `gst-plugins-base` | 1,209 | 632,798 | 16.9% | Foundational media libraries (`video`, `audio`, `rtp`, `gl`, `pbutils`, `tag`) and base plugins |
| `gst-plugins-good` | 1,559 | 621,058 | 16.6% | Production demuxers/muxers (`isomp4`, `matroska`, `rtsp`, `adaptivedemux2`, `v4l2`) |
| `gstreamer` (core) | 610 | 349,100 | 9.3% | Core runtime (`gst/`), base element classes (`libs/gst/base/`), core elements, tracers, CLI tools |
| `gstreamer-sharp` | 1,215 | 170,764 | 4.6% | C# bindings (mostly generated wrappers over GObject introspection) |
| `gst-editing-services` | 264 | 115,333 | 3.1% | Non-linear video editing library (`GES`) and CLI |
| `gst-devtools` | 175 | 61,542 | 1.6% | `gst-validate` integration test harness and scenario runner |
| `gst-rtsp-server` | 109 | 58,793 | 1.6% | RTSP streaming server library built on core and `base` |
| `gst-plugins-ugly` | 66 | 24,184 | 0.6% | Patent-encumbered or license-restricted plugins (`x264`, `dvdread`, `a52dec`) |
| `gst-examples` | 155 | 23,026 | 0.6% | Official desktop, mobile, and WebRTC sample applications |
| `gst-libav` | 41 | 20,271 | 0.5% | FFmpeg/libav wrapper plugin (`gstavcodecmap.c` and codec adapters) |
| `gst-docs` + `gst-python` | 295 | 35,611 | 1.0% | Documentation build targets and Python GI overrides |

By language, C accounts for `2,585,512` LOC (`3,331` `.c` files) plus `452,253` LOC in `.h` headers (`3,216` files), followed by C++ (`403,688` LOC across `.cpp`/`.cc`), C# (`164,129` LOC in `gstreamer-sharp`), Python (`57,938` LOC), Rust (`23,183` LOC in docs/examples/tools), and Objective-C (`22,718` LOC for Apple media targets).

A minor curiosity from the scan: `ce scan` finished with only `3` `ScanIssue` entries across all `9,706` files, and all three were binary MPEG Transport Stream video fixtures (`test.ts`, `test_pcr_rollover.ts`, `623663.mts`) whose extensions collide with TypeScript.

## What 25 years of real layering looks like

In `BerriAI/litellm` and `openclaw/openclaw`, the first Cypher query immediately turned up dozens of upward calls from core packages into server or plugin layers. Running the exact same cross-subproject call-matrix query on GStreamer produced a completely different picture:

```cypher
MATCH (fn1:Function)-[:CALLS]->(fn2:Function)
WHERE fn1.file_path STARTS WITH 'subprojects/'
  AND fn2.file_path STARTS WITH 'subprojects/'
WITH split(fn1.file_path, '/')[1] AS src,
     split(fn2.file_path, '/')[1] AS dst
WHERE src <> dst
RETURN src, dst, count(*) AS calls
ORDER BY calls DESC
```

Every single resolved cross-subproject call flows strictly downward:

| Caller Subproject | Target Subproject | Resolved Calls | Direction |
| :--- | :--- | ---: | :--- |
| `gst-plugins-bad` | `gstreamer` | 4,556 | Downward to core |
| `gst-plugins-good` | `gstreamer` | 4,020 | Downward to core |
| `gst-plugins-base` | `gstreamer` | 2,147 | Downward to core |
| `gst-plugins-good` | `gst-plugins-base` | 1,877 | Downward to base |
| `gst-plugins-bad` | `gst-plugins-base` | 840 | Downward to base |
| `gst-editing-services` | `gstreamer` | 219 | Downward to core |
| `gst-rtsp-server` | `gst-plugins-base` | 158 | Downward to base |
| `gst-examples` | `gst-plugins-bad` | 142 | Unstable `play`/`player`/`webrtc` libs |
| `gst-rtsp-server` | `gstreamer` | 79 | Downward to core |
| `gst-plugins-ugly` | `gstreamer` | 67 | Downward to core |
| `gst-devtools` | `gstreamer` | 66 | Downward to core |
| `gst-libav` | `gstreamer` | 61 | Downward to core |
| `gst-editing-services` | `gst-devtools` + `gst-plugins-base` | 56 | Test/validate + base |
| `gst-plugins-ugly` | `gst-plugins-base` | 12 | Downward to base |
| `gst-python` | `gst-plugins-bad` | 7 | Unstable `analytics` GI override |
| `gst-devtools` | `gst-plugins-bad` | 4 | Unstable `transcoder` CLI tool |

Count the inversions:
- Calls from `gstreamer` (core) into any plugin subproject: **`0`**.
- Calls from `gst-plugins-base` into `good`, `bad`, `ugly`, `libav`, `rtsp-server`, or `ges`: **`0`**.
- Calls from `gst-plugins-good` into `bad` or `ugly`: **`0`**.
- Project-level `DEPENDS_ON` cycles across all `651` Meson units: **`0`**.

```ce-graph
{
  "title": "Cross-Subproject Call Graph Across GStreamer Monorepo (commit d305ea63)",
  "subtitle": "Click any node or edge to inspect resolved call counts; zero upward calls exist into plugins",
  "views": [
    { "id": "all", "label": "All edges" },
    { "id": "strict_dag", "label": "Core & Base DAG" },
    { "id": "unstable_bad", "label": "Consumers of bad" }
  ],
  "legend": [
    { "label": "Strict downward call", "tone": "ok" },
    { "label": "Unstable API consumer (bad)", "tone": "tolerated" }
  ],
  "groups": [
    { "id": "consumers", "label": "Apps, Bindings & Tools", "col": 0, "row": 0, "rowSpan": 2 },
    { "id": "plugins", "label": "Plugin Tiers (good / bad / ugly / libav)", "col": 1, "row": 0, "rowSpan": 3 },
    { "id": "foundation", "label": "Foundation (core + base)", "col": 2, "row": 0, "rowSpan": 2 }
  ],
  "nodes": [
    {
      "id": "examples_py",
      "label": "gst-examples + gst-python",
      "kind": "App",
      "group": "consumers",
      "badge": "149 calls to bad",
      "tone": "warn",
      "meta": "play, player, webrtc, analytics",
      "order": 0
    },
    {
      "id": "devtools_ges",
      "label": "devtools + ges + rtsp",
      "kind": "Service",
      "group": "consumers",
      "badge": "236K LOC",
      "meta": "validate, editing, rtsp-server",
      "order": 1
    },
    {
      "id": "bad",
      "label": "gst-plugins-bad",
      "kind": "Module",
      "group": "plugins",
      "badge": "1.62M LOC (43%)",
      "tone": "warn",
      "meta": "vulkan, d3d12, nvcodec, webrtc",
      "order": 0
    },
    {
      "id": "good",
      "label": "gst-plugins-good",
      "kind": "Module",
      "group": "plugins",
      "badge": "621K LOC",
      "meta": "isomp4, matroska, rtsp, v4l2",
      "order": 1
    },
    {
      "id": "ugly_libav",
      "label": "gst-plugins-ugly + libav",
      "kind": "Module",
      "group": "plugins",
      "badge": "44K LOC",
      "meta": "FFmpeg wrapper, x264, dvdread",
      "order": 2
    },
    {
      "id": "base",
      "label": "gst-plugins-base",
      "kind": "Library",
      "group": "foundation",
      "badge": "633K LOC",
      "meta": "video, audio, rtp, gl, pbutils",
      "order": 0
    },
    {
      "id": "core",
      "label": "gstreamer (core)",
      "kind": "Library",
      "group": "foundation",
      "badge": "349K LOC",
      "meta": "gst/, libs/gst/base, elements",
      "order": 1
    }
  ],
  "edges": [
    {
      "from": "examples_py",
      "to": "bad",
      "label": "149 calls (UNSTABLE)",
      "status": "tolerated",
      "views": ["all", "unstable_bad"],
      "curve": -16,
      "note": "gst-examples (142 calls into play, player, webrtc) + gst-python (7 calls into analytics) compile with GST_USE_UNSTABLE_API"
    },
    {
      "from": "devtools_ges",
      "to": "bad",
      "label": "4 calls (transcoder)",
      "status": "tolerated",
      "views": ["all", "unstable_bad"],
      "curve": -22,
      "note": "gst-validate-transcoding.c calls gsttranscoder.h from gst-plugins-bad"
    },
    {
      "from": "devtools_ges",
      "to": "base",
      "label": "196 calls",
      "status": "ok",
      "views": ["all", "strict_dag"],
      "curve": 12,
      "note": "gst-rtsp-server (158), gst-editing-services (26), gst-devtools (12)"
    },
    {
      "from": "devtools_ges",
      "to": "core",
      "label": "364 calls",
      "status": "ok",
      "views": ["all", "strict_dag"],
      "curve": 165,
      "note": "gst-editing-services (219), gst-rtsp-server (79), gst-devtools (66)"
    },
    {
      "from": "bad",
      "to": "base",
      "label": "840 calls",
      "status": "ok",
      "views": ["all", "strict_dag"],
      "curve": -18,
      "note": "Downward calls into video, audio, gl, rtp, pbutils"
    },
    {
      "from": "bad",
      "to": "core",
      "label": "4,556 calls",
      "status": "ok",
      "views": ["all", "strict_dag"],
      "curve": -34,
      "note": "Largest consumer of core APIs across the monorepo"
    },
    {
      "from": "good",
      "to": "base",
      "label": "1,877 calls",
      "status": "ok",
      "views": ["all", "strict_dag"],
      "curve": 34,
      "note": "Zero calls from good into bad or ugly"
    },
    {
      "from": "good",
      "to": "core",
      "label": "4,020 calls",
      "status": "ok",
      "views": ["all", "strict_dag"],
      "curve": 22,
      "note": "Direct calls into libgstreamer and gstbase"
    },
    {
      "from": "ugly_libav",
      "to": "core",
      "label": "128 calls",
      "status": "ok",
      "views": ["all", "strict_dag"],
      "curve": 24,
      "note": "gst-plugins-ugly (67) + gst-libav (61), plus 18 calls into base"
    },
    {
      "from": "base",
      "to": "core",
      "label": "2,147 calls",
      "status": "ok",
      "views": ["all", "strict_dag"],
      "curve": 0,
      "note": "Zero upward calls from core into base"
    }
  ]
}
```

One important caveat about static analysis in C/GObject: GStreamer pipelines also connect elements dynamically at runtime through `gst_element_factory_make()`, GObject signals, and function-pointer vtables. A static call graph measures C/Meson compile-time and direct-call boundaries rather than runtime media pipelines. Even with that caveat, keeping `3.74M` lines free of compile-time layer leaks is rare.

## Inside core (`subprojects/gstreamer`): strict containment

Zooming into `subprojects/gstreamer/` (`349,100` LOC across `610` files) shows the same discipline at the directory level:

| Core Area | Files (`.c`/`.h`) | LOC | Role |
| :--- | ---: | ---: | :--- |
| `gst/` | 180 | 146,719 | Core runtime: `GstPad`, `GstElement`, `GstBin`, `GstCaps`, `GstStructure`, `GstValue`, `GstRegistry` |
| `tests/` | 167 | 82,587 | Core check suites and unit tests |
| `libs/gst/base/` | 41 | 41,365 | Base element classes (`gstbasesink.c`, `gstbaseparse.c`, `gstaggregator.c`, `gstbasesrc.c`, `gstbasetransform.c`) |
| `plugins/elements/` | 50 | 31,599 | Built-in elements (`queue`, `queue2`, `typefind`, `tee`, `multiqueue`, `filesrc`) |
| `libs/gst/check/` | 43 | 13,235 | Test harness (`GstHarness` and `gstcheck`) used by the entire monorepo |
| `libs/gst/net/` | 19 | 7,507 | PTP clock (`gstptpclock.c`, `3,672` LOC) and network time sync |
| `tools/` | 6 | 5,748 | `gst-launch`, `gst-inspect`, `gst-typefind`, `gst-preregistry-generate` |
| `plugins/tracers/` | 14 | 5,070 | Runtime leak, latency, and stats tracers |
| `libs/gst/controller/` | 16 | 4,293 | Timed parameter interpolation and control sources |

Inside `subprojects/gstreamer/gst/`, the internal call graph centers on a small set of foundational headers and modules: `gstinfo.h` (`38` calling files, `748` calls), `gstobject.h` (`37` files, `739` calls), `gstminiobject.h` (`33` files, `246` calls), `gststructure.c` (`24` files, `308` calls), `gst_private.h` (`19` files, `91` calls), `gstpad.h` (`11` files, `370` calls), and `gstelement.h` (`10` files, `325` calls).

We also checked whether core's private boundary (`gst_private.h` and `_priv_*` symbols) ever leaked out of `subprojects/gstreamer/`. It did not. Across all `9,706` files in the monorepo, **zero plugins outside `subprojects/gstreamer/` include `gst_private.h`**. The only files outside `gst/` that touch it live inside `subprojects/gstreamer/` itself: five base classes (`gstbasesink.c:147`, `gstbasesrc.c:151`, `gstbasetransform.c:143` via `#include "../../../gst/gst_private.h"`, `gstcollectpads.c:71`, `gstadapter.c:127`), three core elements (`gstqueue.c:59`, `gstfdsrc.c:53`, `gsttypefindelement.c:73`), and three core tools (`gst-inspect.c:34`, `gst-preregistry-generate.c:32`, `gst-plugin-scanner.c:29`).

```ce-graph
{
  "title": "Internal Layering of subprojects/gstreamer Core (349K LOC)",
  "subtitle": "Click nodes to inspect LOC and gst_private.h access; gst/ makes zero upward calls",
  "views": [
    { "id": "all", "label": "All internal links" },
    { "id": "private_boundary", "label": "gst_private.h consumers" }
  ],
  "legend": [
    { "label": "Public core API call", "tone": "ok" },
    { "label": "Internal gst_private.h include", "tone": "tolerated" }
  ],
  "groups": [
    { "id": "top", "label": "Core Plugins & CLI Tools (42.4K LOC)", "col": 0, "row": 0, "rowSpan": 2 },
    { "id": "runtime", "label": "libgstreamer Runtime (146.7K LOC)", "col": 1, "row": 0, "rowSpan": 2 },
    { "id": "mid", "label": "Core Support Libraries (53.2K LOC)", "col": 2, "row": 0, "rowSpan": 2 }
  ],
  "nodes": [
    {
      "id": "elements",
      "label": "plugins/elements + tracers",
      "kind": "Module",
      "group": "top",
      "badge": "36.7K LOC",
      "meta": "queue, queue2, typefind, tracers",
      "order": 0
    },
    {
      "id": "tools",
      "label": "tools/ + libs/helpers",
      "kind": "App",
      "group": "top",
      "badge": "6.1K LOC",
      "meta": "gst-inspect, gst-launch, scanner",
      "order": 1
    },
    {
      "id": "gst_public",
      "label": "gst/ Public Runtime",
      "kind": "Library",
      "group": "runtime",
      "badge": "146.7K LOC",
      "meta": "gstpad, gstbin, gstvalue, gstinfo",
      "order": 0
    },
    {
      "id": "gst_private",
      "label": "gst/gst_private.h",
      "kind": "Module",
      "group": "runtime",
      "badge": "0 external leaks",
      "tone": "warn",
      "meta": "11 internal core files only",
      "order": 1
    },
    {
      "id": "lib_base",
      "label": "libs/gst/base",
      "kind": "Library",
      "group": "mid",
      "badge": "41.4K LOC",
      "meta": "basesink, baseparse, aggregator",
      "order": 0
    },
    {
      "id": "lib_net_ctrl",
      "label": "libs/net + libs/controller",
      "kind": "Library",
      "group": "mid",
      "badge": "11.8K LOC",
      "meta": "gstptpclock, control bindings",
      "order": 1
    }
  ],
  "edges": [
    {
      "from": "elements",
      "to": "gst_public",
      "label": "public API",
      "status": "ok",
      "views": ["all"],
      "curve": -16,
      "note": "Core elements and tracers call into libgstreamer public runtime"
    },
    {
      "from": "elements",
      "to": "gst_private",
      "label": "3 files include",
      "status": "tolerated",
      "views": ["all", "private_boundary"],
      "curve": 18,
      "note": "gstqueue.c:59, gstfdsrc.c:53, gsttypefindelement.c:73"
    },
    {
      "from": "tools",
      "to": "gst_private",
      "label": "3 files include",
      "status": "tolerated",
      "views": ["all", "private_boundary"],
      "curve": 18,
      "note": "gst-inspect.c:34, gst-preregistry-generate.c:32 (_priv_gst_registry_create_static_caches), gst-plugin-scanner.c:29"
    },
    {
      "from": "lib_base",
      "to": "gst_public",
      "label": "public API",
      "status": "ok",
      "views": ["all"],
      "curve": -16,
      "note": "Core base classes build directly on GstElement, GstPad, GstBuffer"
    },
    {
      "from": "lib_base",
      "to": "gst_private",
      "label": "5 files include",
      "status": "tolerated",
      "views": ["all", "private_boundary"],
      "curve": -32,
      "note": "gstbasesink.c, gstbasesrc.c, gstbasetransform.c (../../../gst/gst_private.h), gstcollectpads.c, gstadapter.c"
    },
    {
      "from": "lib_net_ctrl",
      "to": "lib_base",
      "label": "15 calls",
      "status": "ok",
      "views": ["all"],
      "curve": 0,
      "note": "libs/net calls down into libs/base"
    },
    {
      "from": "lib_net_ctrl",
      "to": "gst_public",
      "label": "13 calls",
      "status": "ok",
      "views": ["all"],
      "curve": 32,
      "note": "libs/controller (10) and libs/net (3) call into gst/ runtime"
    }
  ]
}
```

Outside `subprojects/gstreamer/`, the monorepo's top non-test fan-in hubs in core are synchronization macros (`GST_OBJECT_UNLOCK` at `242` callers, `GST_OBJECT_LOCK` at `241`), tracing (`GST_DEBUG_OBJECT` at `160`), refcounted mini-objects (`GST_MINI_OBJECT_CAST` at `121`), and binary parsing utilities (`gst_byte_reader_get_remaining` at `120`, `gst_byte_reader_init` at `107`, `gst_bit_reader_init` at `68`). The core surface is genuinely narrow.

## Finding 1: The "Bad" inversion (43% of the entire monorepo)

GStreamer's famous four-tier taxonomy was designed so experimental plugins start in `gst-plugins-bad`, mature, and graduate into `good` or `base`. The graph shows that graduation effectively stalled while modern media hardware exploded.

At `1,616,930` LOC (`3,867` files), `gst-plugins-bad` is now **larger than `gstreamer` core (`349,100`) + `gst-plugins-base` (`632,798`) + `gst-plugins-good` (`621,058`) combined (`1,602,956` LOC)**.

Breaking `gst-plugins-bad` down by top-level directory shows what actually sits inside:

| Area in `gst-plugins-bad` | C/C++/Obj-C Files | LOC | What lives there |
| :--- | ---: | ---: | :--- |
| `sys/` | 1,204 | 567,193 | Modern GPU and OS backends: `d3d12` (`54.0K`), `directshow` (`47.3K`), `nvcodec` (`46.1K`), `va` (`46.1K`), `qsv` (`37.3K`), `decklink` (`37.3K`), `d3d11` (`34.6K`), `amfcodec` (`29.3K`), `androidmedia` (`26.4K`), `decklink2` (`25.7K`), `msdk` (`22.8K`), `v4l2codecs` (`22.0K`) |
| `ext/` | 784 | 352,704 | External wrappers (`webrtc`, `sctp`, `vulkan`, `dtls`, `srt`, `svtav1`), including `93,156` LOC of vendored FreeBSD `usrsctp` (`ext/sctp/usrsctp/`, `61` files) |
| `gst-libs/` | 645 | 274,765 | Shared libraries `6.6x` larger than core's `libs/gst/base`: `codecparsers` (`55.7K`), `vulkan` (`38.4K`), `d3d12` (`21.1K`), `codecs` (`17.3K`), `hip` (`16.4K`), `mpegts` (`14.3K`), `cuda` (`14.1K`), `d3d11` (`13.5K`), `analytics` (`12.1K`), `mse` (`9.8K`), `play` (`9.2K`), `webrtc` (`7.9K`) |
| `gst/` | 611 | 254,839 | Native demuxers, muxers, parsers (`mpegtsmux`, `videoparsers`, `codecalpha`, `bayer`) |
| `tests/` | 287 | 156,118 | Check suites and examples |

Because GStreamer's entire modern GPU decode/encode stack (Direct3D 12, Vulkan Video, NVIDIA NVDEC/NVENC, VA-API, Intel QSV, AMD AMF, CUDA, HIP), its WebRTC stack, its codec parsers (H.266/VVC, AV1, HEVC), and its AI metadata library (`analytics`) live under `gst-plugins-bad/gst-libs/gst/`, downstream subprojects have no choice but to depend on `bad` and opt out of API stability guarantees.

Grepping the monorepo for `GST_USE_UNSTABLE_API` shows `132` files inside `gst-plugins-bad` plus `29` files spread across every other subproject (`gst-plugins-good`, `gst-examples`, `gst-devtools`, `gst-editing-services`, `gst-plugins-base`, `gst-libav`, `gst-plugins-ugly`, `gstreamer-sharp`, and `gstreamer/docs`). In `gst-examples`, `142` direct calls reach into `gst-plugins-bad/gst-libs/gst/{play,player,webrtc}`; in `gst-python`, `gi/overrides/gstanalyticsmodule.c` calls directly into `bad/gst-libs/gst/analytics/`; in `gst-devtools`, `gst-validate-transcoding.c` calls into `bad/gst-libs/gst/transcoder/`.

"Bad" no longer means low quality or abandoned. It has turned into a permanent `unstable-production` tier where almost all new GStreamer architecture accumulates without ever stabilizing its ABI into `base`.

## Finding 2: Clean core, 59x complexity cliff at the edges

One of the sharpest measurements in the graph is the gap in function complexity between `subprojects/gstreamer` core and the demuxer/codec edge plugins.

Inside core (`subprojects/gstreamer/gst/` and `libs/gst/base/`), functions stay compact even in files that are `5,000` to `10,000` lines long (`gstvalue.c` at `10,175` LOC, `gstpad.c` at `7,014` LOC, `gstbasesink.c` at `6,048` LOC). Excluding one vendored `gnulib` file (`subprojects/gstreamer/gst/printf/vasnprintf.c:295`, `760` LOC, CC `189`, Cognitive `926`), the single hardest function in the entire core runtime has cognitive complexity `165`:

| Function | Location | LOC | Cyclomatic (CC) | Cognitive | Layer |
| :--- | :--- | ---: | ---: | ---: | :--- |
| `debug_dump_element` | `gstreamer/gst/gstdebugutils.c:674` | 161 | 46 | 165 | Core runtime |
| `gst_pad_send_event_unchecked` | `gstreamer/gst/gstpad.c:6034` | 303 | 67 | 156 | Core runtime |
| `gst_element_link_pads_full` | `gstreamer/gst/gstutils.c:1843` | 299 | 66 | 151 | Core runtime |
| `gst_base_parse_sink_event_default` | `gstreamer/libs/gst/base/gstbaseparse.c` | 354 | 60 | 133 | Core base lib |
| `gst_bin_change_state_func` | `gstreamer/gst/gstbin.c` | 280 | 53 | 131 | Core runtime |
| `format_info_get_desc` | `gst-plugins-base/gst-libs/gst/pbutils/descriptions.c:468` | 465 | 163 | **2,162** | Base (`pbutils`) |
| `sctp_setopt` | `gst-plugins-bad/ext/sctp/usrsctp/.../sctp_usrreq.c:4504` | **3,313** | **934** | **2,246** | Vendored `usrsctp` in `bad` |
| `qtdemux_parse_trak` | `gst-plugins-good/gst/isomp4/qtdemux.c:15872` | **2,747** | **578** | **2,960** | Good (`isomp4`) |
| `gst_ffmpeg_caps_to_codecid` | `gst-libav/ext/libav/gstavcodecmap.c:4583` | 601 | 269 | **9,218** | `gst-libav` |

The outlier numbers have distinct root causes worth separating:

1. `gst_ffmpeg_caps_to_codecid` (`gst-libav/ext/libav/gstavcodecmap.c:4583-5183`, Cognitive `9,218`): the score comes from a `601`-line chained `if (!strcmp (mimetype, ...)) ... else if (!strcmp (mimetype, ...))` ladder mapping GStreamer MIME caps to FFmpeg `AVCodecID` values. Every nested `else if` compounds cognitive complexity linearly, whereas a static lookup table (or `GHashTable` keyed by interned MIME string) would drop both cognitive score and runtime lookup cost.
2. `qtdemux_parse_trak` (`gst-plugins-good/gst/isomp4/qtdemux.c:15872-18618`, `2,747` LOC, CC `578`, Cognitive `2,960`): `qtdemux.c` is `21,350` lines long, and `qtdemux_parse_trak` parses QuickTime/MP4 `trak` boxes, encryption metadata, codec-specific atoms, edit lists, and stream caps in one `2,747`-line function. That makes MP4 demuxer maintenance and security auditing of untrusted media inputs much harder than anything in core.
3. `sctp_setopt` (`gst-plugins-bad/ext/sctp/usrsctp/usrsctplib/netinet/sctp_usrreq.c:4504-7816`, `3,313` LOC, CC `934`): this comes from `93,156` lines of vendored FreeBSD userland SCTP source checked directly into `gst-plugins-bad/ext/sctp/usrsctp/`, right next to GStreamer's own plugins. Keeping a `93K`-LOC third-party network stack embedded in-tree inflates the attack surface and maintenance load of `bad` compared to GStreamer's Meson `.wrap` subproject mechanism used for `glib`, `FFmpeg`, `dav1d`, and `x264`.

## Finding 3: Half-finished v1-to-v2 migrations sitting side by side

Querying parallel library and subsystem names in the graph surfaces three multi-year migrations where the replacement shipped without retiring the predecessor:

1. `gst-libs/gst/play` vs `gst-libs/gst/player` (both in `gst-plugins-bad`): `play` (`9,171` LOC, `18` files) replaced `player` (`4,813` LOC, `22` files) to fix threading and signal-dispatch design issues. Yet GStreamer's own `subprojects/gst-examples/playback/player/` directory is split down the middle:
   - Desktop CLI and GTK examples (`gst-play/gst-play.c:33`, `gtk/gtk-play.c:43`) include `<gst/play/play.h>` (`110` resolved calls).
   - Qt, Android, and iOS examples (`qt/extension/qgstplayer.h:31`, `android/.../jni/player.c:28`, `ios/GstPlay/VideoViewController.m:2`) still include `<gst/player/player.h>` / `<gst/player/gstplayer.h>` (`17` resolved calls across Android JNI and iOS Objective-C).
2. `adaptivedemux` (`bad`) vs `adaptivedemux2` (`good`): `subprojects/gst-plugins-bad/gst-libs/gst/adaptivedemux/` (`5,282` LOC, `3` files, marked `/* DEPRECATED */` at `gstadaptivedemux.h:87`) still sits in `bad` alongside its full replacement `subprojects/gst-plugins-good/ext/adaptivedemux2/` (`44,484` LOC, `101` files).
3. `decklink` vs `decklink2` (both in `gst-plugins-bad/sys/`): two full Blackmagic DeckLink driver plugins sit side by side (`decklink` at `37,314` LOC across `34` files, and `decklink2` at `25,688` LOC across `107` files), doubling the footprint for one hardware family.

None of these break compilation, which is why they quietly linger for years unless something tracks new references to the deprecated surface.

## Turning these checks into executable CI gates

Both invariants can be enforced on every pull request as deterministic YAML gates under `.ce/gates/architectural/` via `ce gate check`.

First, lock down GStreamer's 25-year layering guarantee so no refactor or AI-assisted PR can introduce an upward call from `gstreamer` core or `gst-plugins-base` into higher plugin tiers:

```yaml
# .ce/gates/architectural/sig-gst-layer-001.yaml
id: SIG-GST-LAYER-001
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "Core and Base Must Never Call Into Higher Plugin Tiers"
severity: Error
description: "gstreamer core and gst-plugins-base must never call upward into plugin tiers (good, bad, ugly, libav)."
remediation: "Move shared interfaces down into gstreamer core or gst-plugins-base instead of calling upward into plugin subprojects."
target: "{callee.file_path}:{callee.name}"
message: "Upward call from '{caller.name}' ({caller.file_path}) into '{callee.name}' ({callee.file_path})"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller:Function)-[r:CALLS]->(callee:Function)
  WHERE (
    caller.file_path STARTS WITH 'subprojects/gstreamer/'
    AND callee.file_path STARTS WITH 'subprojects/gst-'
  ) OR (
    caller.file_path STARTS WITH 'subprojects/gst-plugins-base/'
    AND (
      callee.file_path STARTS WITH 'subprojects/gst-plugins-good/'
      OR callee.file_path STARTS WITH 'subprojects/gst-plugins-bad/'
      OR callee.file_path STARTS WITH 'subprojects/gst-plugins-ugly/'
      OR callee.file_path STARTS WITH 'subprojects/gst-libav/'
    )
  )
  RETURN caller, r, callee
```

On commit `d305ea63`, `SIG-GST-LAYER-001` returns **0 violations**.

Second, freeze deprecated `gst/player` usage with a ratchet baseline so existing Android/iOS/Qt examples keep building while any *new* caller fails CI:

```yaml
# .ce/gates/architectural/sig-gst-migr-001.yaml
id: SIG-GST-MIGR-001
category: Architectural
platform: agnostic
scope: Module
dimension: Boundaries
name: "No New Callers of Deprecated gst/player Library"
severity: Error
description: "Deprecated gst-plugins-bad/gst-libs/gst/player/ must not accumulate new callers outside its own directory."
remediation: "Migrate callers to gst-libs/gst/play instead of adding new references to gst/player."
target: "{callee.file_path}:{callee.name}"
message: "Deprecated gst/player call from '{caller.name}' ({caller.file_path}) to '{callee.name}'"
thresholds:
  warning: 1
  error: 1
query: |
  MATCH (caller:Function)-[r:CALLS]->(callee:Function)
  WHERE callee.file_path STARTS WITH 'subprojects/gst-plugins-bad/gst-libs/gst/player/'
    AND NOT caller.file_path STARTS WITH 'subprojects/gst-plugins-bad/gst-libs/gst/player/'
  RETURN caller, r, callee
ratchet:
  enabled: true
  baseline: baselines/SIG-GST-MIGR-001.json
```

## Reproduce this X-Ray yourself

Every number in this report comes from a single local index and plain Cypher queries:

```bash
git clone --depth 1 https://github.com/GStreamer/gstreamer.git
cd gstreamer
ce scan --init --clear

# 1. Subproject scale (files and LOC)
ce query "MATCH (f:File) WHERE f.path STARTS WITH 'subprojects/' \
  WITH split(f.path, '/')[1] AS sub, f \
  RETURN sub, count(f) AS files, sum(coalesce(f.loc, 0)) AS loc \
  ORDER BY loc DESC"

# 2. Cross-subproject call matrix (verify zero upward calls)
ce query "MATCH (fn1:Function)-[:CALLS]->(fn2:Function) \
  WHERE fn1.file_path STARTS WITH 'subprojects/' AND fn2.file_path STARTS WITH 'subprojects/' \
  WITH split(fn1.file_path, '/')[1] AS src, split(fn2.file_path, '/')[1] AS dst \
  WHERE src <> dst RETURN src, dst, count(*) AS calls ORDER BY calls DESC"

# 3. Complexity cliff: hardest non-test functions across the monorepo
ce query "MATCH (fn:Function) \
  WHERE coalesce(fn.is_test, false) = false \
    AND fn.file_path STARTS WITH 'subprojects/' \
    AND NOT fn.file_path CONTAINS '/tests/' \
  RETURN fn.file_path AS file, fn.name AS fn, fn.loc AS loc, \
         fn.cyclomatic_complexity AS cc, fn.cognitive_complexity AS cog \
  ORDER BY fn.cognitive_complexity DESC LIMIT 15"
```

---

> Indexed on [`GStreamer/gstreamer`](https://github.com/GStreamer/gstreamer) at commit `d305ea63` (December 18, 2026) using [CodeExplorer](/) (MIT, single local Rust binary + SQLite). Every file count, line count, call matrix edge, and complexity score above was verified directly against the cloned source tree.
