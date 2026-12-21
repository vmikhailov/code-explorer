export type ClusterCrumbKind = 'domain' | 'shared' | 'subcluster' | 'cluster';

export type NavBreadcrumbEntry =
  | {
      mode: 'cluster';
      clusterId: string;
      label: string;
      kind: ClusterCrumbKind;
      wasAlreadyExpanded: boolean;
      extraIds: string[];
    }
  | {
      mode: 'ego';
      anchorId: string;
      label: string;
      hops: 1 | 2;
      extraIds: string[];
    };

export interface NavStackTransition {
  nextStack: NavBreadcrumbEntry[];
  poppedClustersToCollapse: string[];
}

export function classifyClusterCrumbKind(
  clusterId: string,
  clusterKindProp?: string
): ClusterCrumbKind {
  const lowId = clusterId.trim().toLowerCase();
  const lowKind = (clusterKindProp || '').trim().toLowerCase();
  if (lowKind === 'sharedinfra' || lowId.startsWith('shared:')) {
    return 'shared';
  }
  if (lowId.startsWith('subcluster:') || lowId.includes('-sub')) {
    return 'subcluster';
  }
  if (lowId.startsWith('domain:') || lowKind === 'domaincluster') {
    return 'domain';
  }
  return 'cluster';
}

function collectCollapsibleClusters(entries: NavBreadcrumbEntry[]): string[] {
  const result: string[] = [];
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i];
    if (entry.mode === 'cluster' && !entry.wasAlreadyExpanded) {
      result.push(entry.clusterId);
    }
  }
  return result;
}

export function pushClusterBreadcrumb(
  stack: NavBreadcrumbEntry[],
  entry: Extract<NavBreadcrumbEntry, { mode: 'cluster' }>
): NavStackTransition {
  const targetLow = entry.clusterId.trim().toLowerCase();
  if (!targetLow) {
    return { nextStack: stack, poppedClustersToCollapse: [] };
  }

  // Already at this exact cluster: no-op
  const top = stack[stack.length - 1];
  if (top?.mode === 'cluster' && top.clusterId.trim().toLowerCase() === targetLow) {
    return { nextStack: stack, poppedClustersToCollapse: [] };
  }

  // Already an ancestor in the stack: jump back to it instead of duplicating
  const existingIdx = stack.findIndex(
    (e) => e.mode === 'cluster' && e.clusterId.trim().toLowerCase() === targetLow
  );
  if (existingIdx >= 0) {
    return jumpToBreadcrumb(stack, existingIdx);
  }

  // Top-level sibling domain / shared infra / top cluster replaces the current branch
  // so breadcrumbs reflect the structural hierarchy (`All › Ad Hub` instead of `All › Billing › Ad Hub`).
  const isTopLevelGroup = entry.kind !== 'subcluster';
  if (isTopLevelGroup) {
    return {
      nextStack: [entry],
      poppedClustersToCollapse: collectCollapsibleClusters(stack),
    };
  }

  // Sub-cluster drills down inside its parent cluster (dropping any trailing ego focus).
  const baseStack =
    stack.length > 0 && stack[stack.length - 1].mode === 'ego' ? stack.slice(0, -1) : stack;
  return {
    nextStack: [...baseStack, entry],
    poppedClustersToCollapse: [],
  };
}

export function pushEgoBreadcrumb(
  stack: NavBreadcrumbEntry[],
  entry: Extract<NavBreadcrumbEntry, { mode: 'ego' }>
): NavBreadcrumbEntry[] {
  if (stack.length > 0 && stack[stack.length - 1].mode === 'ego') {
    return [...stack.slice(0, -1), entry];
  }
  return [...stack, entry];
}

export function setTopEgoHops(
  stack: NavBreadcrumbEntry[],
  hops: 1 | 2
): NavBreadcrumbEntry[] {
  if (stack.length === 0) return stack;
  const top = stack[stack.length - 1];
  if (top.mode !== 'ego' || top.hops === hops) return stack;
  return [...stack.slice(0, -1), { ...top, hops }];
}

export function appendExtraIdToTop(
  stack: NavBreadcrumbEntry[],
  nodeId: string
): NavBreadcrumbEntry[] {
  if (stack.length === 0) return stack;
  const top = stack[stack.length - 1];
  if (top.extraIds.includes(nodeId)) return stack;
  return [...stack.slice(0, -1), { ...top, extraIds: [...top.extraIds, nodeId] }];
}

/**
 * Jumps to breadcrumb index `targetIndex` (`-1` = root `All`).
 * Returns the trimmed stack and all popped cluster IDs that were not pre-expanded.
 */
export function jumpToBreadcrumb(
  stack: NavBreadcrumbEntry[],
  targetIndex: number
): NavStackTransition {
  if (stack.length === 0) {
    return { nextStack: stack, poppedClustersToCollapse: [] };
  }
  if (targetIndex < 0) {
    return {
      nextStack: [],
      poppedClustersToCollapse: collectCollapsibleClusters(stack),
    };
  }
  if (targetIndex >= stack.length - 1) {
    return { nextStack: stack, poppedClustersToCollapse: [] };
  }
  const nextStack = stack.slice(0, targetIndex + 1);
  const popped = stack.slice(targetIndex + 1);
  return {
    nextStack,
    poppedClustersToCollapse: collectCollapsibleClusters(popped),
  };
}

export function popBreadcrumb(stack: NavBreadcrumbEntry[]): NavStackTransition {
  return jumpToBreadcrumb(stack, stack.length - 2);
}

export interface NavVisibilityInput {
  entry: NavBreadcrumbEntry;
  nodeIds: string[];
  nodeParentClusterMap: Map<string, string>;
  nodeSelfClusterMap: Map<string, string>;
  adjacency: Map<string, Set<string>>;
  showExternals: boolean;
}

export interface NavVisibilityResult {
  allowedIds: Set<string>;
  internalMemberIds: Set<string>;
  externalPortalIds: Set<string>;
  externalPortalCount: number;
}

export function computeNavVisibility(input: NavVisibilityInput): NavVisibilityResult {
  const { entry, nodeIds, nodeParentClusterMap, nodeSelfClusterMap, adjacency, showExternals } =
    input;
  const allowedIds = new Set<string>();
  const internalMemberIds = new Set<string>();
  const externalPortalIds = new Set<string>();

  const addOneHop = (seedId: string) => {
    allowedIds.add(seedId);
    const neigh = adjacency.get(seedId);
    if (neigh) {
      for (const nb of neigh) allowedIds.add(nb);
    }
  };

  if (entry.mode === 'ego') {
    let frontier = new Set<string>([entry.anchorId]);
    allowedIds.add(entry.anchorId);
    internalMemberIds.add(entry.anchorId);
    for (let step = 0; step < entry.hops; step++) {
      const next = new Set<string>();
      for (const id of frontier) {
        const neigh = adjacency.get(id);
        if (!neigh) continue;
        for (const nb of neigh) {
          if (!allowedIds.has(nb)) {
            allowedIds.add(nb);
            next.add(nb);
          }
        }
      }
      frontier = next;
    }
    for (const extra of entry.extraIds) {
      addOneHop(extra);
    }
    return {
      allowedIds,
      internalMemberIds,
      externalPortalIds,
      externalPortalCount: 0,
    };
  }

  const targetCid = entry.clusterId.trim().toLowerCase();
  for (const nid of nodeIds) {
    const parentCid = (nodeParentClusterMap.get(nid) || '').trim().toLowerCase();
    if (parentCid && parentCid === targetCid) {
      internalMemberIds.add(nid);
      allowedIds.add(nid);
    }
  }

  // Always compute 1-hop external neighbors for the live `(+N ext)` badge count,
  // but include them in `allowedIds` only when `showExternals` is enabled.
  for (const mid of internalMemberIds) {
    const neigh = adjacency.get(mid);
    if (!neigh) continue;
    for (const nb of neigh) {
      if (!internalMemberIds.has(nb)) {
        externalPortalIds.add(nb);
      }
    }
  }

  if (showExternals) {
    for (const extId of externalPortalIds) {
      allowedIds.add(extId);
    }
  }

  for (const extra of entry.extraIds) {
    addOneHop(extra);
  }

  // While the server is still fetching the expanded cluster, keep the cluster node itself visible
  // instead of momentarily flashing an empty canvas.
  if (internalMemberIds.size === 0) {
    for (const nid of nodeIds) {
      const selfCid = (nodeSelfClusterMap.get(nid) || '').trim().toLowerCase();
      if (selfCid === targetCid || nid.toLowerCase() === `cluster:${targetCid}`) {
        allowedIds.add(nid);
        if (showExternals) {
          addOneHop(nid);
        }
      }
    }
  }

  return {
    allowedIds,
    internalMemberIds,
    externalPortalIds: showExternals ? externalPortalIds : new Set<string>(),
    externalPortalCount: externalPortalIds.size,
  };
}
