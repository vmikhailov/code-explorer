import { EntityKind, SelectedNodeDetail, CustomNodeGroup, SmartGroupKey } from './types';
import { matchesSearchPattern } from './searchUtils';

export interface SmartEdgeLike {
  source: string;
  target: string;
}

export interface SmartGroupKeyMeta {
  key: SmartGroupKey;
  label: string;
  shortLabel: string;
  description: string;
  supportsDepth: boolean;
  maxDepth?: number;
  defaultDepth: number;
}

export interface SmartGroupBucket {
  keyValue: string;
  label: string;
  nodeIds: string[];
  sampleNames: string[];
  dominantKind?: EntityKind;
}

export interface AvailableSmartKeyOption extends SmartGroupKeyMeta {
  bucketCount: number;
  matchedNodeCount: number;
  recommendedDepth: number;
}

export const SMART_GROUP_KEY_DEFS: SmartGroupKeyMeta[] = [
  {
    key: 'prefix',
    label: 'Name Prefix / Namespace',
    shortLabel: 'Prefix',
    description: 'Group entities sharing a leading namespace or hyphenated prefix',
    supportsDepth: true,
    maxDepth: 3,
    defaultDepth: 2,
  },
  {
    key: 'folder',
    label: 'Directory / Repository',
    shortLabel: 'Folder',
    description: 'Group entities by top-level directory or repository path',
    supportsDepth: true,
    maxDepth: 2,
    defaultDepth: 1,
  },
  {
    key: 'framework',
    label: 'Engine / Broker / Framework',
    shortLabel: 'Engine',
    description: 'Split databases by engine, topics by broker, or services by framework',
    supportsDepth: false,
    defaultDepth: 1,
  },
  {
    key: 'language',
    label: 'Language / Ecosystem',
    shortLabel: 'Language',
    description: 'Group projects by primary programming language or ecosystem',
    supportsDepth: false,
    defaultDepth: 1,
  },
  {
    key: 'domain',
    label: 'Domain / Cluster',
    shortLabel: 'Domain',
    description: 'Group entities by their inferred L5 architectural domain',
    supportsDepth: false,
    defaultDepth: 1,
  },
  {
    key: 'tier',
    label: 'Orbit / Tier',
    shortLabel: 'Tier',
    description: 'Group entities located on the same concentric orbit tier',
    supportsDepth: false,
    defaultDepth: 1,
  },
  {
    key: 'connectivity',
    label: 'Connectivity Role',
    shortLabel: 'Connectivity',
    description: 'Partition into Isolated, Entry/Source, Sink/Leaf, Hub, and Relay nodes',
    supportsDepth: false,
    defaultDepth: 1,
  },
  {
    key: 'twins',
    label: 'Identical Neighbors (Twins)',
    shortLabel: 'Twins',
    description: 'Lossless Power-Graph compression of same-kind nodes with identical links',
    supportsDepth: false,
    defaultDepth: 1,
  },
  {
    key: 'component',
    label: 'Connected Subsystem',
    shortLabel: 'Subsystem',
    description: 'Group nodes belonging to the same weakly connected subgraph',
    supportsDepth: false,
    defaultDepth: 1,
  },
];

export function getSmartGroupKeyMeta(key: SmartGroupKey): SmartGroupKeyMeta {
  return SMART_GROUP_KEY_DEFS.find((d) => d.key === key) || SMART_GROUP_KEY_DEFS[0];
}

function normalizeDisplayLanguage(raw: string): string {
  const low = raw.trim().toLowerCase();
  if (!low) return '';
  if (low === 'csharp' || low === 'c#' || low === 'dotnet') return 'C#';
  if (low === 'typescript' || low === 'ts') return 'TypeScript';
  if (low === 'javascript' || low === 'js') return 'JavaScript';
  if (low === 'python' || low === 'py') return 'Python';
  if (low === 'golang' || low === 'go') return 'Go';
  if (low === 'rust' || low === 'rs') return 'Rust';
  if (low === 'java') return 'Java';
  if (low === 'kotlin' || low === 'kt') return 'Kotlin';
  if (low === 'terraform' || low === 'hcl' || low === 'terragrunt') return 'Terraform';
  if (low === 'php') return 'PHP';
  if (low === 'ruby' || low === 'rb') return 'Ruby';
  if (low === 'cpp' || low === 'c++') return 'C++';
  return raw.trim().charAt(0).toUpperCase() + raw.trim().slice(1);
}

function cleanNodeBaseName(node: SelectedNodeDetail): string {
  const raw = (node.displayName || node.name || '').trim();
  // Strip trailing bracketed qualifiers like " [Topic]" or " [eventbus]"
  return raw.replace(/\s*\[[^\]]+\]\s*$/, '').trim();
}

/**
 * Extracts a leading prefix of `depth` segments from a node name using its dominant delimiter
 * (`.`, `/`, `-`, `_`). Returns null if the name cannot be split into more than `depth` segments
 * (unless it has at least `depth` segments and a delimiter).
 */
export function extractNamePrefix(rawName: string, depth: number): string | null {
  const cleaned = rawName.trim();
  if (!cleaned) return null;
  const clampedDepth = Math.max(1, Math.min(3, Math.floor(depth || 1)));

  // Pick the most frequent structural delimiter in the name so dotted .NET namespaces
  // (`Lightning.Services.Customer.Data`) split on `.` while kebab microservices
  // (`genai-orch-agent-skills`) split on `-`.
  const delimiters = ['.', '/', '-', '_'] as const;
  let bestDelim: string | null = null;
  let bestCount = 0;
  for (const d of delimiters) {
    const count = cleaned.split(d).length - 1;
    if (count > bestCount) {
      bestCount = count;
      bestDelim = d;
    }
  }
  if (!bestDelim || bestCount === 0) return null;

  const parts = cleaned.split(bestDelim).filter((p) => p.length > 0);
  if (parts.length < 2) return null;

  // Use at most `parts.length - 1` segments so a leaf doesn't trivially group only with itself
  // unless `parts.length === clampedDepth` (e.g. `Lightning.Services.Customer` alongside
  // `Lightning.Services.Customer.Data` both yield `Lightning.Services.Customer` at depth 3!).
  const take = Math.min(clampedDepth, parts.length);
  return parts.slice(0, take).join(bestDelim);
}

export function extractFolderKey(node: SelectedNodeDetail, depth: number): string | null {
  const rawPath =
    node.primaryFilePath ||
    node.properties?.file_path ||
    node.properties?.path ||
    node.projects?.[0]?.filePath ||
    '';
  const normalized = rawPath.replace(/\\/g, '/').replace(/^\/+/, '').trim();
  if (!normalized) return null;
  const segments = normalized.split('/').filter(Boolean);
  if (segments.length === 0) return null;
  // Drop trailing file segment if it looks like a filename with extension
  const last = segments[segments.length - 1];
  const dirSegments =
    segments.length > 1 && /\.[a-z0-9]{1,8}$/i.test(last)
      ? segments.slice(0, -1)
      : segments;
  if (dirSegments.length === 0) return null;
  const take = Math.max(1, Math.min(2, Math.floor(depth || 1)));
  return dirSegments.slice(0, Math.min(take, dirSegments.length)).join('/');
}

function extractFrameworkKey(node: SelectedNodeDetail): string | null {
  const raw =
    node.framework ||
    node.properties?.db_type ||
    node.properties?.engine ||
    node.properties?.broker_type ||
    node.properties?.framework ||
    '';
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const low = trimmed.toLowerCase();
  if (low === 'unknown' || low === 'default' || low === 'topic' || low === 'relational') {
    return null;
  }
  return trimmed;
}

function extractLanguageKey(node: SelectedNodeDetail): string | null {
  const raw =
    node.language ||
    node.properties?.language ||
    node.properties?.ecosystem ||
    '';
  const first = raw.split(',')[0]?.trim() || '';
  if (!first) return null;
  return normalizeDisplayLanguage(first);
}

function extractDomainKey(node: SelectedNodeDetail): string | null {
  const raw =
    node.properties?.domainDisplayName ||
    node.domain ||
    node.properties?.domain ||
    '';
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (trimmed.toLowerCase().startsWith('domain:')) {
    const rest = trimmed.slice('domain:'.length).trim();
    return rest || null;
  }
  return trimmed;
}

function extractTierKey(
  node: SelectedNodeDetail,
  echelonMap?: Map<string, number>
): { keyValue: string; label: string } | null {
  const tier = node.tier ?? echelonMap?.get(node.id);
  if (tier === undefined || tier === null || !Number.isFinite(tier)) return null;
  const label = node.tierLabel?.trim() || `Orbit ${tier}`;
  return { keyValue: `tier:${tier}`, label };
}

interface AdjacencyStats {
  inMap: Map<string, Set<string>>;
  outMap: Map<string, Set<string>>;
}

function buildAdjacency(
  visibleIds: Set<string>,
  rawEdges: SmartEdgeLike[]
): AdjacencyStats {
  const inMap = new Map<string, Set<string>>();
  const outMap = new Map<string, Set<string>>();
  for (const id of visibleIds) {
    inMap.set(id, new Set());
    outMap.set(id, new Set());
  }
  for (const e of rawEdges) {
    if (!e || e.source === e.target) continue;
    if (!visibleIds.has(e.source) || !visibleIds.has(e.target)) continue;
    outMap.get(e.source)!.add(e.target);
    inMap.get(e.target)!.add(e.source);
  }
  return { inMap, outMap };
}

function classifyConnectivity(
  node: SelectedNodeDetail,
  adj: AdjacencyStats,
  hasEdges: boolean
): { keyValue: string; label: string } {
  const inCount = hasEdges ? (adj.inMap.get(node.id)?.size ?? 0) : node.inboundCallsCount;
  const outCount = hasEdges
    ? (adj.outMap.get(node.id)?.size ?? 0)
    : node.outboundCallsCount + node.dbCount + node.messagingCount;
  const total = inCount + outCount;
  if (total === 0) return { keyValue: 'isolated', label: 'Isolated (0 links)' };
  if (total >= 4) return { keyValue: 'hub', label: 'Hubs (≥4 links)' };
  if (inCount === 0 && outCount > 0) return { keyValue: 'source', label: 'Entry / Sources' };
  if (outCount === 0 && inCount > 0) return { keyValue: 'sink', label: 'Sinks / Leaves' };
  return { keyValue: 'relay', label: 'Relays (in & out)' };
}

function buildTwinKey(
  node: SelectedNodeDetail,
  adj: AdjacencyStats,
  nodeById: Map<string, SelectedNodeDetail>
): { keyValue: string; label: string } | null {
  const ins = Array.from(adj.inMap.get(node.id) ?? []).sort();
  const outs = Array.from(adj.outMap.get(node.id) ?? []).sort();
  const total = ins.length + outs.length;
  // Isolated nodes are handled by Connectivity, not Structural Twins
  if (total === 0) return null;

  const keyValue = `${node.kind}|in:${ins.join(',')}|out:${outs.join(',')}`;
  const kindPlural = node.kind.endsWith('y')
    ? `${node.kind.slice(0, -1)}ies`
    : `${node.kind}s`;

  if (ins.length === 0 && outs.length === 1) {
    const targetName = cleanNodeBaseName(nodeById.get(outs[0]) || { id: outs[0], name: outs[0], displayName: outs[0] } as SelectedNodeDetail);
    return { keyValue, label: `${kindPlural} → ${targetName}` };
  }
  if (outs.length === 0 && ins.length === 1) {
    const srcName = cleanNodeBaseName(nodeById.get(ins[0]) || { id: ins[0], name: ins[0], displayName: ins[0] } as SelectedNodeDetail);
    return { keyValue, label: `${srcName} → ${kindPlural}` };
  }
  if (ins.length === 1 && outs.length === 1 && ins[0] === outs[0]) {
    const peerName = cleanNodeBaseName(nodeById.get(ins[0]) || { id: ins[0], name: ins[0], displayName: ins[0] } as SelectedNodeDetail);
    return { keyValue, label: `${kindPlural} ↔ ${peerName}` };
  }
  const firstPeerId = outs[0] || ins[0];
  const firstPeerName = cleanNodeBaseName(nodeById.get(firstPeerId) || { id: firstPeerId, name: firstPeerId, displayName: firstPeerId } as SelectedNodeDetail);
  return { keyValue, label: `${kindPlural} (${firstPeerName} +${total - 1})` };
}

function computeConnectedComponents(
  scopedNodes: SelectedNodeDetail[],
  adj: AdjacencyStats
): Map<string, { keyValue: string; label: string }> {
  const scopedIds = new Set(scopedNodes.map((n) => n.id));
  const nodeById = new Map(scopedNodes.map((n) => [n.id, n]));
  const visited = new Set<string>();
  const result = new Map<string, { keyValue: string; label: string }>();

  const sortedNodes = [...scopedNodes].sort((a, b) => a.id.localeCompare(b.id));
  for (const start of sortedNodes) {
    if (visited.has(start.id)) continue;
    const comp: SelectedNodeDetail[] = [];
    const queue: string[] = [start.id];
    visited.add(start.id);
    while (queue.length > 0) {
      const curr = queue.shift()!;
      const detail = nodeById.get(curr);
      if (detail) comp.push(detail);
      const neighbors = new Set<string>([
        ...(adj.inMap.get(curr) ?? []),
        ...(adj.outMap.get(curr) ?? []),
      ]);
      for (const next of neighbors) {
        if (scopedIds.has(next) && !visited.has(next)) {
          visited.add(next);
          queue.push(next);
        }
      }
    }
    if (comp.length < 2) continue;
    // Name the component after its highest-degree member (tie-broken lexicographically)
    comp.sort((a, b) => {
      const degA = (adj.inMap.get(a.id)?.size ?? 0) + (adj.outMap.get(a.id)?.size ?? 0);
      const degB = (adj.inMap.get(b.id)?.size ?? 0) + (adj.outMap.get(b.id)?.size ?? 0);
      return degB - degA || a.id.localeCompare(b.id);
    });
    const anchor = comp[0];
    const anchorName = cleanNodeBaseName(anchor);
    const keyValue = `comp:${anchor.id}`;
    const label = `${anchorName} Subsystem`;
    for (const member of comp) {
      result.set(member.id, { keyValue, label });
    }
  }
  return result;
}

export interface ComputeSmartPartitionsOptions {
  scopeKinds?: EntityKind[];
  key: SmartGroupKey;
  depth?: number;
  minSize?: number;
  echelonMap?: Map<string, number>;
}

/**
 * Partitions visible raw nodes into smart buckets for the selected key & scope.
 * Returns only buckets with size >= `minSize` (default: 2), sorted by descending size.
 */
export function computeSmartPartitions(
  allVisibleNodes: SelectedNodeDetail[],
  rawEdges: SmartEdgeLike[],
  options: ComputeSmartPartitionsOptions
): SmartGroupBucket[] {
  const { scopeKinds, key, depth, minSize = 2, echelonMap } = options;
  const scopeSet = scopeKinds && scopeKinds.length > 0 ? new Set(scopeKinds) : null;

  const rawNodes = allVisibleNodes.filter((n) => !n.isGroup);
  const scopedNodes = scopeSet ? rawNodes.filter((n) => scopeSet.has(n.kind)) : rawNodes;
  if (scopedNodes.length < minSize) return [];

  const allVisibleIds = new Set(rawNodes.map((n) => n.id));
  const nodeById = new Map(rawNodes.map((n) => [n.id, n]));
  const adj = buildAdjacency(allVisibleIds, rawEdges);
  const hasEdges = rawEdges.length > 0;

  const componentMap =
    key === 'component' ? computeConnectedComponents(scopedNodes, adj) : null;

  const buckets = new Map<
    string,
    { label: string; nodes: SelectedNodeDetail[] }
  >();

  for (const node of scopedNodes) {
    let keyValue: string | null = null;
    let label: string | null = null;

    switch (key) {
      case 'prefix': {
        const p = extractNamePrefix(cleanNodeBaseName(node), depth ?? 2);
        if (p) {
          keyValue = p.toLowerCase();
          label = p;
        }
        break;
      }
      case 'folder': {
        const f = extractFolderKey(node, depth ?? 1);
        if (f) {
          keyValue = f.toLowerCase();
          label = f;
        }
        break;
      }
      case 'language': {
        const l = extractLanguageKey(node);
        if (l) {
          keyValue = l.toLowerCase();
          label = l;
        }
        break;
      }
      case 'framework': {
        const fw = extractFrameworkKey(node);
        if (fw) {
          keyValue = fw.toLowerCase();
          label = fw;
        }
        break;
      }
      case 'domain': {
        const d = extractDomainKey(node);
        if (d) {
          keyValue = d.toLowerCase();
          label = d;
        }
        break;
      }
      case 'tier': {
        const t = extractTierKey(node, echelonMap);
        if (t) {
          keyValue = t.keyValue;
          label = t.label;
        }
        break;
      }
      case 'connectivity': {
        const c = classifyConnectivity(node, adj, hasEdges);
        keyValue = c.keyValue;
        label = c.label;
        break;
      }
      case 'twins': {
        const tw = buildTwinKey(node, adj, nodeById);
        if (tw) {
          keyValue = tw.keyValue;
          label = tw.label;
        }
        break;
      }
      case 'component': {
        const comp = componentMap?.get(node.id);
        if (comp) {
          keyValue = comp.keyValue;
          label = comp.label;
        }
        break;
      }
    }

    if (!keyValue || !label) continue;
    let entry = buckets.get(keyValue);
    if (!entry) {
      entry = { label, nodes: [] };
      buckets.set(keyValue, entry);
    }
    entry.nodes.push(node);
  }

  const out: SmartGroupBucket[] = [];
  for (const [keyValue, entry] of buckets.entries()) {
    if (entry.nodes.length < minSize) continue;
    const sorted = [...entry.nodes].sort((a, b) =>
      (a.displayName || a.name).localeCompare(b.displayName || b.name)
    );
    const kindCounts = new Map<EntityKind, number>();
    for (const n of sorted) {
      kindCounts.set(n.kind, (kindCounts.get(n.kind) ?? 0) + 1);
    }
    let dominantKind: EntityKind | undefined;
    let maxKindCount = 0;
    for (const [k, c] of kindCounts.entries()) {
      if (c > maxKindCount) {
        maxKindCount = c;
        dominantKind = k;
      }
    }
    out.push({
      keyValue,
      label: entry.label,
      nodeIds: sorted.map((n) => n.id),
      sampleNames: sorted.slice(0, 3).map((n) => n.displayName || n.name),
      dominantKind: kindCounts.size === 1 ? dominantKind : undefined,
    });
  }

  out.sort((a, b) => b.nodeIds.length - a.nodeIds.length || a.label.localeCompare(b.label));
  return out;
}

/**
 * Evaluates all smart grouping keys against the current graph + scope and returns
 * only keys that produce meaningful buckets, with bucket counts and recommended depth.
 */
export function getAvailableSmartKeys(
  allVisibleNodes: SelectedNodeDetail[],
  rawEdges: SmartEdgeLike[],
  scopeKinds?: EntityKind[],
  echelonMap?: Map<string, number>
): AvailableSmartKeyOption[] {
  const results: AvailableSmartKeyOption[] = [];
  for (const meta of SMART_GROUP_KEY_DEFS) {
    let bestDepth = meta.defaultDepth;
    let bestBuckets = computeSmartPartitions(allVisibleNodes, rawEdges, {
      scopeKinds,
      key: meta.key,
      depth: bestDepth,
      minSize: 2,
      echelonMap,
    });

    // For depth-based keys (prefix, folder), if the default depth produces 0 or 1 monolithic
    // bucket covering almost everything, probe other depths (1..maxDepth) to find the cleanest split.
    if (meta.supportsDepth && bestBuckets.length <= 1) {
      const maxD = meta.maxDepth ?? 2;
      for (let d = 1; d <= maxD; d++) {
        if (d === bestDepth) continue;
        const cand = computeSmartPartitions(allVisibleNodes, rawEdges, {
          scopeKinds,
          key: meta.key,
          depth: d,
          minSize: 2,
          echelonMap,
        });
        if (cand.length > bestBuckets.length) {
          bestBuckets = cand;
          bestDepth = d;
        }
      }
    }

    const matchedNodeCount = bestBuckets.reduce((sum, b) => sum + b.nodeIds.length, 0);
    results.push({
      ...meta,
      bucketCount: bestBuckets.length,
      matchedNodeCount,
      recommendedDepth: bestDepth,
    });
  }
  return results;
}

/**
 * Resolves the effective member node IDs for a `CustomNodeGroup` (manual, live query rule,
 * or live smart partition rule) against the currently visible raw candidate nodes.
 */
export function resolveGroupMemberIds(
  group: CustomNodeGroup,
  candidateNodes: SelectedNodeDetail[],
  rawEdges: SmartEdgeLike[],
  echelonMap?: Map<string, number>
): string[] {
  const candidateIdSet = new Set(candidateNodes.map((n) => n.id));
  const rule = group.rule;
  if (!rule) {
    return group.nodeIds.filter((id) => candidateIdSet.has(id));
  }

  // Live query rule (wildcard / regex / tokenized search)
  if (rule.query && rule.query.trim()) {
    const scopeSet = rule.scopeKinds && rule.scopeKinds.length > 0 ? new Set(rule.scopeKinds) : null;
    const matched: string[] = [];
    for (const node of candidateNodes) {
      if (node.isGroup) continue;
      if (scopeSet && !scopeSet.has(node.kind)) continue;
      const fields = [
        node.displayName,
        node.name,
        node.kind,
        node.displayTag,
        node.language,
        node.framework,
        node.domain,
        node.primaryFilePath,
        node.id,
      ];
      if (matchesSearchPattern(fields, rule.query)) {
        matched.push(node.id);
      }
    }
    return matched;
  }

  // Live partition rule (key + keyValue)
  if (rule.key && rule.keyValue) {
    const buckets = computeSmartPartitions(candidateNodes, rawEdges, {
      scopeKinds: rule.scopeKinds,
      key: rule.key,
      depth: rule.depth,
      minSize: 1,
      echelonMap,
    });
    const hit = buckets.find((b) => b.keyValue === rule.keyValue);
    return hit ? hit.nodeIds : [];
  }

  return group.nodeIds.filter((id) => candidateIdSet.has(id));
}
