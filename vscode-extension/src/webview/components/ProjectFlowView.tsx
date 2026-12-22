import React, { useState, useEffect, useMemo, useCallback, useRef } from 'react';
import dagre from 'dagre';
import {
  ReactFlow,
  Background,
  Controls,
  MiniMap,
  useNodesState,
  useEdgesState,
  useReactFlow,
  ReactFlowProvider,
  Node,
  Edge,
  MarkerType,
} from '@xyflow/react';
import { GraphData, GraphNode, GraphEdge } from '../../../../proto/types';
import { ProjectCardNode, NodeCommsSummary } from './ProjectCardNode';
import { EdgeVisuals, EdgeCategory, getEdgeCategory, getEdgeVisuals } from './flowEdgeRenderer';
import { GitBranchIcon } from './Icons';
export type { EdgeCategory };

export interface ProjectFlowViewProps {
  graph: GraphData | null;
  fullGraph?: GraphData | null;
  onSelectProject: (name: string) => void;
  onOpenFile: (filePath: string, lineStart?: number) => void;
  expandedCategories?: Map<string, Set<string>>;
  onToggleCategory?: (projectName: string, category: string, projectId?: string, currentlyActive?: boolean) => void;
  expandedCards?: Set<string>;
  onToggleCardExpand?: (projectName: string, projectId?: string) => void;
  visibleEdgeTypes?: Record<EdgeCategory, boolean>;
  onToggleEdgeType?: (cat: EdgeCategory) => void;
  onResetLevels?: () => void;
  onSelectNode?: (node: GraphNode | null) => void;
  selectedNodeId?: string;
  onRegisterFitView?: (fitViewFn: () => void) => void;
}

const nodeTypes = {
  projectCard: ProjectCardNode as any,
};

const FlowInner: React.FC<ProjectFlowViewProps> = ({
  graph,
  fullGraph,
  onSelectProject,
  onOpenFile,
  expandedCategories: expandedCategoriesProp,
  onToggleCategory: onToggleCategoryProp,
  expandedCards: expandedCardsProp,
  onToggleCardExpand: onToggleCardExpandProp,
  visibleEdgeTypes: visibleEdgeTypesProp,
  onToggleEdgeType: onToggleEdgeTypeProp,
  onResetLevels: onResetLevelsProp,
  onSelectNode,
  selectedNodeId,
  onRegisterFitView,
}) => {
  const [nodes, setNodes, onNodesChange] = useNodesState<Node>([]);
  const [edges, setEdges, onEdgesChange] = useEdgesState<Edge>([]);
  const { fitView } = useReactFlow();
  const lastFittedProjectRef = useRef<string | null>(null);

  useEffect(() => {
    if (onRegisterFitView) {
      onRegisterFitView(() => {
        fitView({ padding: 0.25, duration: 300 });
      });
    }
  }, [onRegisterFitView, fitView]);

  // Root project under inspection (Level 0)
  const rootProjectName = useMemo(() => {
    return (
      graph?.metadata?.selectedProject ||
      graph?.nodes?.find((n) => n.properties?.column === 'center')?.name ||
      ''
    );
  }, [graph]);

  // Track granular expanded categories for each project:
  // Key: project id or name. Value: Set of category strings:
  // 'callsOut' | 'acceptsIn' | 'dbOut' | 'messagesOut' | 'messagesIn' | 'libsOut'
  const [localExpandedCategories, setLocalExpandedCategories] = useState<Map<string, Set<string>>>(new Map());
  const expandedCategories = expandedCategoriesProp !== undefined ? expandedCategoriesProp : localExpandedCategories;

  // Connection types visibility toggle (Library, Service Call, Database, Event/Queue)
  const [localVisibleEdgeTypes, setLocalVisibleEdgeTypes] = useState<Record<EdgeCategory, boolean>>({
    library: true,
    service_call: true,
    database: true,
    messaging: true,
  });
  const visibleEdgeTypes = visibleEdgeTypesProp !== undefined ? visibleEdgeTypesProp : localVisibleEdgeTypes;
  const [sharedDbsOnly, setSharedDbsOnly] = useState<boolean>(false);

  // Legend collapse/expand state (positioned in top-left panel)
  const [isLegendOpen, setIsLegendOpen] = useState(true);

  const localToggleEdgeType = useCallback((cat: EdgeCategory) => {
    setLocalVisibleEdgeTypes((prev) => ({
      ...prev,
      [cat]: !prev[cat],
    }));
  }, []);
  const handleToggleEdgeType = onToggleEdgeTypeProp || localToggleEdgeType;

  // Build comprehensive graph lookup and communications breakdown from fullGraph (fallback to graph)
  const { nodeMap, outboundMap, inboundMap, inCountMap, outCountMap, edgeLookup, commsMap, dbUsageCounts } = useMemo(() => {
    const dataSource = fullGraph && fullGraph.nodes && fullGraph.nodes.length > 0 ? fullGraph : graph;

    const nMap = new Map<string, GraphNode>();
    const outMap = new Map<string, GraphNode[]>();
    const inMap = new Map<string, GraphNode[]>();
    const inc: Record<string, number> = {};
    const outc: Record<string, number> = {};
    const cMap = new Map<string, NodeCommsSummary>();

    const registerNode = (n: GraphNode) => {
      nMap.set(n.id, n);
      nMap.set(n.id.toLowerCase(), n);
      if (n.name) {
        nMap.set(n.name, n);
        nMap.set(n.name.toLowerCase(), n);
      }
      if (!outMap.has(n.id)) outMap.set(n.id, []);
      if (!outMap.has(n.id.toLowerCase())) outMap.set(n.id.toLowerCase(), []);
      if (n.name && !outMap.has(n.name)) outMap.set(n.name, []);
      if (n.name && !outMap.has(n.name.toLowerCase())) outMap.set(n.name.toLowerCase(), []);
      if (!inMap.has(n.id)) inMap.set(n.id, []);
      if (!inMap.has(n.id.toLowerCase())) inMap.set(n.id.toLowerCase(), []);
      if (n.name && !inMap.has(n.name)) inMap.set(n.name, []);
      if (n.name && !inMap.has(n.name.toLowerCase())) inMap.set(n.name.toLowerCase(), []);
    };

    const getOrCreateComms = (node: GraphNode): NodeCommsSummary => {
      let c =
        cMap.get(node.id) ||
        cMap.get(node.name) ||
        cMap.get(node.id.toLowerCase()) ||
        cMap.get(node.name.toLowerCase());
      if (!c) {
        c = { callsOut: [], acceptsIn: [], libsOut: [], libsIn: [], dbOut: [], dbIn: [], messagesOut: [], messagesIn: [] };
        cMap.set(node.id, c);
        cMap.set(node.name, c);
        cMap.set(node.id.toLowerCase(), c);
        cMap.set(node.name.toLowerCase(), c);
      }
      return c;
    };

    for (const n of dataSource?.nodes || []) {
      registerNode(n);
    }

    // Also include any nodes from graph (if neighborhood had extra info)
    for (const n of graph?.nodes || []) {
      registerNode(n);
    }

    // Combine all edges from dataSource and graph
    const allEdges = [...(dataSource?.edges || [])];
    if (graph?.edges && graph !== dataSource) {
      for (const ge of graph.edges) {
        if (!allEdges.some((e) => e.source === ge.source && e.target === ge.target)) {
          allEdges.push(ge);
        }
      }
    }

    const edgeMap = new Map<string, GraphEdge>();

    for (const e of allEdges) {
      if (!e?.source || !e?.target) continue;
      const srcNode = nMap.get(e.source) || nMap.get(e.source.toLowerCase());
      const tgtNode = nMap.get(e.target) || nMap.get(e.target.toLowerCase());
      if (!srcNode || !tgtNode) continue;

      edgeMap.set(`${e.source}->${e.target}`, e);
      edgeMap.set(`${srcNode.id}->${tgtNode.id}`, e);

      // Outbound (srcNode is using tgtNode)
      const curOut = outMap.get(srcNode.id) || [];
      if (!curOut.some((x) => x.id === tgtNode.id)) {
        curOut.push(tgtNode);
        outMap.set(srcNode.id, curOut);
        outMap.set(srcNode.name, curOut);
      }

      // Inbound (tgtNode is used by srcNode)
      const curIn = inMap.get(tgtNode.id) || [];
      if (!curIn.some((x) => x.id === srcNode.id)) {
        curIn.push(srcNode);
        inMap.set(tgtNode.id, curIn);
        inMap.set(tgtNode.name, curIn);
      }

      // Communications breakdown
      const srcComms = getOrCreateComms(srcNode);
      const tgtComms = getOrCreateComms(tgtNode);
      const category = getEdgeCategory(e);

      if (category === 'service_call') {
        if (!srcComms.callsOut.some((x) => x.id.toLowerCase() === tgtNode.id.toLowerCase())) {
          srcComms.callsOut.push({ id: tgtNode.id, name: tgtNode.name, type: tgtNode.properties?.service_type, filePath: tgtNode.filePath });
        }
        if (!tgtComms.acceptsIn.some((x) => x.id.toLowerCase() === srcNode.id.toLowerCase())) {
          tgtComms.acceptsIn.push({ id: srcNode.id, name: srcNode.name, type: srcNode.properties?.service_type, filePath: srcNode.filePath });
        }
      } else if (category === 'database') {
        if (!srcComms.dbOut.some((x) => x.id.toLowerCase() === tgtNode.id.toLowerCase() || x.name.toLowerCase() === tgtNode.name.toLowerCase())) {
          srcComms.dbOut.push({ id: tgtNode.id, name: tgtNode.name, dbType: tgtNode.properties?.db_type });
        }
        if (!tgtComms.acceptsIn.some((x) => x.id.toLowerCase() === srcNode.id.toLowerCase() || x.name.toLowerCase() === srcNode.name.toLowerCase())) {
          tgtComms.acceptsIn.push({ id: srcNode.id, name: srcNode.name, type: 'database', filePath: srcNode.filePath });
        }
        if (!tgtComms.dbIn) tgtComms.dbIn = [];
        if (!tgtComms.dbIn.some((x) => x.id.toLowerCase() === srcNode.id.toLowerCase() || x.name.toLowerCase() === srcNode.name.toLowerCase())) {
          tgtComms.dbIn.push({ id: srcNode.id, name: srcNode.name, type: 'database', filePath: srcNode.filePath });
        }
      } else if (category === 'messaging') {
        const k = (e.kind || '').toUpperCase();
        const isSub = k === 'SUBSCRIBES_TO' || k === 'SUBSCRIBED_BY' || k === 'SUBSCRIBES' || k === 'CONSUMES' || k === 'CONSUMES_FROM';
        const isPub = k === 'PUBLISHES_TO' || k === 'PUBLISHED_BY' || k === 'PUBLISHES' || k === 'PRODUCES';
        const isTargetTopic = tgtNode.kind === 'Topic';
        const isSourceTopic = srcNode.kind === 'Topic';

        let senderComms = srcComms;
        let senderNode = srcNode;
        let receiverComms = tgtComms;
        let receiverNode = tgtNode;

        if (isSub) {
          if (isTargetTopic) {
            senderComms = tgtComms;
            senderNode = tgtNode;
            receiverComms = srcComms;
            receiverNode = srcNode;
          } else {
            senderComms = srcComms;
            senderNode = srcNode;
            receiverComms = tgtComms;
            receiverNode = tgtNode;
          }
        } else if (isPub) {
          if (isSourceTopic) {
            senderComms = tgtComms;
            senderNode = tgtNode;
            receiverComms = srcComms;
            receiverNode = srcNode;
          } else {
            senderComms = srcComms;
            senderNode = srcNode;
            receiverComms = tgtComms;
            receiverNode = tgtNode;
          }
        }

        if (!senderComms.messagesOut.some((x) => x.id.toLowerCase() === receiverNode.id.toLowerCase())) {
          senderComms.messagesOut.push({ id: receiverNode.id, name: receiverNode.name });
        }
        if (!receiverComms.messagesIn.some((x) => x.id.toLowerCase() === senderNode.id.toLowerCase())) {
          receiverComms.messagesIn.push({ id: senderNode.id, name: senderNode.name });
        }
      } else if (category === 'library') {
        if (!srcComms.libsOut.some((x) => x.id.toLowerCase() === tgtNode.id.toLowerCase() || x.name.toLowerCase() === tgtNode.name.toLowerCase())) {
          srcComms.libsOut.push({ id: tgtNode.id, name: tgtNode.name });
        }
        if (!tgtComms.libsIn) tgtComms.libsIn = [];
        if (!tgtComms.libsIn.some((x) => x.id.toLowerCase() === srcNode.id.toLowerCase() || x.name.toLowerCase() === srcNode.name.toLowerCase())) {
          tgtComms.libsIn.push({ id: srcNode.id, name: srcNode.name, filePath: srcNode.filePath });
        }
      }
    }

    for (const n of nMap.values()) {
      const outList = outMap.get(n.id) || [];
      const inList = inMap.get(n.id) || [];
      outc[n.id] = outList.length;
      inc[n.id] = inList.length;
      outc[n.name] = outList.length;
      inc[n.name] = inList.length;
    }

    const dbUsageMap = new Map<string, Set<string>>();
    for (const e of allEdges) {
      if (e.category === 'database' || e.kind === 'USES_DB') {
        const tgt = e.target.toLowerCase();
        let set = dbUsageMap.get(tgt);
        if (!set) {
          set = new Set<string>();
          dbUsageMap.set(tgt, set);
        }
        set.add(e.source.toLowerCase());
      }
    }
    const dbUsageCounts = new Map<string, number>();
    for (const [k, v] of dbUsageMap.entries()) {
      dbUsageCounts.set(k, v.size);
    }

    return {
      nodeMap: nMap,
      outboundMap: outMap,
      inboundMap: inMap,
      inCountMap: inc,
      outCountMap: outc,
      edgeLookup: edgeMap,
      commsMap: cMap,
      dbUsageCounts,
    };
  }, [fullGraph, graph]);

  // Root project node lookup
  const rootNode = useMemo(() => {
    const centerFromGraph = graph?.nodes?.find((n) => n.properties?.column === 'center');
    if (centerFromGraph) {
      return nodeMap.get(centerFromGraph.id) || centerFromGraph;
    }
    if (!rootProjectName) return undefined;
    let node = nodeMap.get(rootProjectName) || nodeMap.get(rootProjectName.toLowerCase());
    if (!node) {
      const lower = rootProjectName.toLowerCase();
      for (const [key, n] of nodeMap.entries()) {
        if (key.toLowerCase() === lower || n.name.toLowerCase() === lower) {
          node = n;
          break;
        }
      }
    }
    return node;
  }, [graph, rootProjectName, nodeMap]);

  const DEFAULT_ROOT_CATEGORIES = useMemo(
    () => new Set<string>(['callsOut', 'acceptsIn', 'libsOut', 'libsIn', 'dbOut', 'messagesOut', 'messagesIn']),
    []
  );

  const EMPTY_CATEGORIES = useMemo(() => new Set<string>(), []);

  const isRootNode = useCallback(
    (id: string, name?: string): boolean => {
      if (!rootProjectName && !rootNode) return false;
      const lowerRootName = rootProjectName.toLowerCase();
      const lowerRootId = rootNode?.id.toLowerCase();

      if (name && name.toLowerCase() === lowerRootName) return true;
      if (id && id.toLowerCase() === lowerRootName) return true;
      if (lowerRootId && id && id.toLowerCase() === lowerRootId) return true;
      if (lowerRootId && name && name.toLowerCase() === lowerRootId) return true;
      return false;
    },
    [rootProjectName, rootNode]
  );

  const getActiveCategories = useCallback(
    (id: string, name?: string): Set<string> => {
      if (id && expandedCategories.has(id)) return expandedCategories.get(id)!;
      if (name && expandedCategories.has(name)) return expandedCategories.get(name)!;
      if (id && expandedCategories.has(id.toLowerCase())) return expandedCategories.get(id.toLowerCase())!;
      if (name && expandedCategories.has(name.toLowerCase())) return expandedCategories.get(name.toLowerCase())!;

      if (isRootNode(id, name)) {
        return DEFAULT_ROOT_CATEGORIES;
      }

      return EMPTY_CATEGORIES;
    },
    [expandedCategories, isRootNode, DEFAULT_ROOT_CATEGORIES, EMPTY_CATEGORIES]
  );

  // Whenever the root target project changes, initialize its direct categories as expanded
  const lastRootRef = useRef<string>('');
  useEffect(() => {
    if (rootProjectName && rootProjectName !== lastRootRef.current) {
      lastRootRef.current = rootProjectName;
      const allCats = new Set<string>([
        'callsOut',
        'acceptsIn',
        'libsOut',
        'libsIn',
        'dbOut',
        'messagesOut',
        'messagesIn',
      ]);
      const nextMap = new Map<string, Set<string>>();
      nextMap.set(rootProjectName, allCats);
      nextMap.set(rootProjectName.toLowerCase(), allCats);
      if (rootNode) {
        nextMap.set(rootNode.id, allCats);
        nextMap.set(rootNode.id.toLowerCase(), allCats);
      }
      if (expandedCategoriesProp === undefined) {
        setLocalExpandedCategories(nextMap);
      }
    }
  }, [rootProjectName, rootNode, expandedCategoriesProp]);

  // Toggle specific communication category for a project
  const localToggleCategory = useCallback(
    (projectName: string, category: string, projectId?: string, currentlyActive?: boolean) => {
      setLocalExpandedCategories((prev) => {
        const next = new Map(prev);
        const current = getActiveCategories(projectId || '', projectName);
        const updated = new Set(current);

        const isExpanding = currentlyActive !== undefined ? !currentlyActive : !updated.has(category);
        if (isExpanding) {
          updated.add(category);
        } else {
          updated.delete(category);
        }

        next.set(projectName, updated);
        next.set(projectName.toLowerCase(), updated);
        if (projectId) {
          next.set(projectId, updated);
          next.set(projectId.toLowerCase(), updated);
        }
        return next;
      });

      // Keep this card in expandedCards so its protocol matrix remains open
      setLocalExpandedCards((prev) => {
        const next = new Set(prev);
        next.add(projectName);
        if (projectId) next.add(projectId);
        return next;
      });
    },
    [getActiveCategories]
  );
  const handleToggleCategory = onToggleCategoryProp || localToggleCategory;

  // Set of project IDs/names whose cards are in expanded mode (showing typed connector dots)
  const [localExpandedCards, setLocalExpandedCards] = useState<Set<string>>(new Set());
  const expandedCards = expandedCardsProp !== undefined ? expandedCardsProp : localExpandedCards;

  // Initialize root project card as expanded
  useEffect(() => {
    if (rootProjectName && expandedCardsProp === undefined) {
      const set = new Set<string>([rootProjectName]);
      if (rootNode) set.add(rootNode.id);
      setLocalExpandedCards(set);
    }
  }, [rootProjectName, rootNode, expandedCardsProp]);

  const localToggleCardExpand = useCallback((projectName: string, projectId?: string) => {
    setLocalExpandedCards((prev) => {
      const next = new Set(prev);
      const isExp = next.has(projectName) || (projectId && next.has(projectId));
      if (isExp) {
        next.delete(projectName);
        if (projectId) next.delete(projectId);
      } else {
        next.add(projectName);
        if (projectId) next.add(projectId);
      }
      return next;
    });
  }, []);
  const handleToggleCardExpand = onToggleCardExpandProp || localToggleCardExpand;

  const localResetLevels = useCallback(() => {
    if (rootProjectName) {
      const allCats = new Set<string>([
        'callsOut',
        'acceptsIn',
        'libsOut',
        'libsIn',
        'dbOut',
        'messagesOut',
        'messagesIn',
      ]);
      const nextMap = new Map<string, Set<string>>();
      nextMap.set(rootProjectName, allCats);
      nextMap.set(rootProjectName.toLowerCase(), allCats);
      if (rootNode) {
        nextMap.set(rootNode.id, allCats);
        nextMap.set(rootNode.id.toLowerCase(), allCats);
      }
      setLocalExpandedCategories(nextMap);
      const set = new Set<string>([rootProjectName]);
      if (rootNode) set.add(rootNode.id);
      setLocalExpandedCards(set);
    }
  }, [rootProjectName, rootNode]);
  const handleResetLevels = onResetLevelsProp || localResetLevels;

  // Multi-Level Progressive Layout Construction (Bidirectional)
  useEffect(() => {
    if (!rootNode) {
      setNodes([]);
      setEdges([]);
      return;
    }

    // ----------------------------------------------------
    // Phase 1: Progressive Expansion of Visible Nodes by Category
    // ----------------------------------------------------
    const visibleNodesMap = new Map<string, GraphNode>();
    visibleNodesMap.set(rootNode.id, rootNode);

    // Iterative expansion for any visible node whose categories are toggled on
    const processedNodes = new Set<string>();

    const isAlreadyVisible = (n: GraphNode) =>
      visibleNodesMap.has(n.id) ||
      visibleNodesMap.has(n.name) ||
      Array.from(visibleNodesMap.values()).some(
        (v) => v.id.toLowerCase() === n.id.toLowerCase() || v.name.toLowerCase() === n.name.toLowerCase()
      );

    const findTargetNode = (id: string, name: string): GraphNode | undefined =>
      nodeMap.get(id) ||
      nodeMap.get(name) ||
      nodeMap.get(id.toLowerCase()) ||
      nodeMap.get(name.toLowerCase());

    for (let round = 0; round < 10; round++) {
      let newlyAdded = false;
      const currentNodes = Array.from(visibleNodesMap.values());

      for (const curr of currentNodes) {
        const activeCats = getActiveCategories(curr.id, curr.name);

        const cacheKey = `${curr.id}:${Array.from(activeCats).sort().join(',')}`;
        if (processedNodes.has(cacheKey)) continue;
        processedNodes.add(cacheKey);

        const comms =
          commsMap.get(curr.id) ||
          commsMap.get(curr.name) ||
          commsMap.get(curr.id.toLowerCase()) ||
          commsMap.get(curr.name.toLowerCase());

        // Outbound calls
        if (visibleEdgeTypes.service_call && activeCats.has('callsOut') && comms?.callsOut) {
          for (const item of comms.callsOut) {
            const targetNode = findTargetNode(item.id, item.name);
            if (targetNode && !isAlreadyVisible(targetNode)) {
              visibleNodesMap.set(targetNode.id, targetNode);
              newlyAdded = true;
            }
          }
        }

        // Databases out
        if (visibleEdgeTypes.database && activeCats.has('dbOut') && comms?.dbOut) {
          for (const item of comms.dbOut) {
            if (sharedDbsOnly) {
              const count = dbUsageCounts.get(item.id.toLowerCase()) || (item.name ? dbUsageCounts.get(item.name.toLowerCase()) : 0) || 0;
              if (count <= 1) continue;
            }
            const targetNode = findTargetNode(item.id, item.name);
            if (targetNode && !isAlreadyVisible(targetNode)) {
              visibleNodesMap.set(targetNode.id, targetNode);
              newlyAdded = true;
            }
          }
        }

        // Messages out
        if (visibleEdgeTypes.messaging && activeCats.has('messagesOut') && comms?.messagesOut) {
          for (const item of comms.messagesOut) {
            const targetNode = findTargetNode(item.id, item.name);
            if (targetNode && !isAlreadyVisible(targetNode)) {
              visibleNodesMap.set(targetNode.id, targetNode);
              newlyAdded = true;
            }
          }
        }

        // Libraries out
        if (visibleEdgeTypes.library && activeCats.has('libsOut') && comms?.libsOut) {
          const extPkgs: Array<{ id?: string; name: string; version?: string; type?: string }> = [];

          for (const item of comms.libsOut) {
            const targetNode = findTargetNode(item.id, item.name);
            if (!targetNode) continue;

            const isExternal =
              targetNode.kind === 'Package' ||
              targetNode.properties?.is_external === 'true' ||
              (targetNode.properties as any)?.is_external === true;

            if (isExternal) {
              if (!extPkgs.some((p) => p.name.toLowerCase() === targetNode.name.toLowerCase())) {
                extPkgs.push({
                  id: targetNode.id,
                  name: targetNode.name,
                  version: targetNode.properties?.version,
                  type: targetNode.properties?.package_type || targetNode.properties?.type,
                });
              }
            } else if (!isAlreadyVisible(targetNode)) {
              visibleNodesMap.set(targetNode.id, targetNode);
              newlyAdded = true;
            }
          }

          if (extPkgs.length > 0) {
            const bundleId = `${curr.id}__ext_refs`;
            if (!visibleNodesMap.has(bundleId)) {
              visibleNodesMap.set(bundleId, {
                id: bundleId,
                name: 'External References',
                displayName: `External References (${extPkgs.length})`,
                kind: 'ExternalReferences',
                properties: {
                  column: 'right',
                  role: 'outbound',
                  parent_project_id: curr.id,
                  parent_project_name: curr.name,
                  package_count: String(extPkgs.length),
                  packages: JSON.stringify(extPkgs),
                },
              });
              newlyAdded = true;
            }
          }
        }

        // Inbound accepts calls & connected database callers
        if ((visibleEdgeTypes.service_call || visibleEdgeTypes.database) && activeCats.has('acceptsIn') && comms?.acceptsIn) {
          for (const item of comms.acceptsIn) {
            const srcNode = findTargetNode(item.id, item.name);
            if (srcNode && !isAlreadyVisible(srcNode)) {
              visibleNodesMap.set(srcNode.id, srcNode);
              newlyAdded = true;
            }
          }
        }

        if (visibleEdgeTypes.database && activeCats.has('dbIn') && comms?.dbIn) {
          for (const item of comms.dbIn) {
            const srcNode = findTargetNode(item.id, item.name);
            if (srcNode && !isAlreadyVisible(srcNode)) {
              visibleNodesMap.set(srcNode.id, srcNode);
              newlyAdded = true;
            }
          }
        }

        // Inbound messages
        if (visibleEdgeTypes.messaging && activeCats.has('messagesIn') && comms?.messagesIn) {
          for (const item of comms.messagesIn) {
            const srcNode = findTargetNode(item.id, item.name);
            if (srcNode && !isAlreadyVisible(srcNode)) {
              visibleNodesMap.set(srcNode.id, srcNode);
              newlyAdded = true;
            }
          }
        }

        // Inbound libraries (used by)
        if (visibleEdgeTypes.library && activeCats.has('libsIn') && comms?.libsIn) {
          for (const item of comms.libsIn) {
            const srcNode = findTargetNode(item.id, item.name);
            if (srcNode && !isAlreadyVisible(srcNode)) {
              visibleNodesMap.set(srcNode.id, srcNode);
              newlyAdded = true;
            }
          }
        }
      }

      if (!newlyAdded) break;
    }

    const uniqueVisible = Array.from(visibleNodesMap.values());
    const visibleIdSet = new Set<string>();
    for (const n of uniqueVisible) {
      visibleIdSet.add(n.id);
    }

    // ----------------------------------------------------
    // Phase 2: Collect All Directed Edges between Visible Nodes
    // ----------------------------------------------------
    const generatedEdges: Edge[] = [];
    const edgeKeySet = new Set<string>();

    const addEdge = (sourceId: string, targetId: string) => {
      let finalSourceId = sourceId;
      let finalTargetId = targetId;

      let srcNode = nodeMap.get(finalSourceId) || nodeMap.get(finalSourceId.toLowerCase());
      let tgtNode =
        nodeMap.get(finalTargetId) ||
        nodeMap.get(finalTargetId.toLowerCase()) ||
        visibleNodesMap.get(finalTargetId);

      const edgeObj =
        edgeLookup.get(`${finalSourceId}->${finalTargetId}`) ||
        (srcNode && tgtNode ? edgeLookup.get(`${srcNode.id}->${tgtNode.id}`) : undefined) ||
        edgeLookup.get(`${finalTargetId}->${finalSourceId}`) ||
        (srcNode && tgtNode ? edgeLookup.get(`${tgtNode.id}->${srcNode.id}`) : undefined);

      const category = getEdgeCategory(edgeObj);
      if (!visibleEdgeTypes[category]) {
        return;
      }

      if (category === 'messaging') {
        const k = (edgeObj?.kind || '').toUpperCase();
        const isSub = k === 'SUBSCRIBES_TO' || k === 'SUBSCRIBED_BY' || k === 'SUBSCRIBES' || k === 'CONSUMES' || k === 'CONSUMES_FROM';
        const isPub = k === 'PUBLISHES_TO' || k === 'PUBLISHED_BY' || k === 'PUBLISHES' || k === 'PRODUCES';

        // Canonical direction in messaging data flow:
        // - Subscriptions: Topic -> Service (Service receives from Topic)
        // - Publications: Service -> Topic (Service sends to Topic)
        if (isSub && tgtNode?.kind === 'Topic' && srcNode?.kind !== 'Topic') {
          finalSourceId = targetId;
          finalTargetId = sourceId;
          const tmp = srcNode;
          srcNode = tgtNode;
          tgtNode = tmp;
        } else if (isPub && srcNode?.kind === 'Topic' && tgtNode?.kind !== 'Topic') {
          finalSourceId = targetId;
          finalTargetId = sourceId;
          const tmp = srcNode;
          srcNode = tgtNode;
          tgtNode = tmp;
        }
      }

      const key = `${finalSourceId}->${finalTargetId}`;
      if (edgeKeySet.has(key)) {
        return;
      }
      edgeKeySet.add(key);

      // Check if communication category is active on source/target cards
      const srcCats = getActiveCategories(finalSourceId, srcNode?.name);
      const tgtCats = getActiveCategories(finalTargetId, tgtNode?.name);

      let outCat = 'callsOut';
      let inCat: string | null = 'acceptsIn';
      if (category === 'database') {
        if (sharedDbsOnly && !tgtCats.has('acceptsIn') && !tgtCats.has('dbIn')) {
          const count = dbUsageCounts.get(finalTargetId.toLowerCase()) || (tgtNode?.name ? dbUsageCounts.get(tgtNode.name.toLowerCase()) : 0) || 0;
          if (count <= 1) return;
        }
        outCat = 'dbOut';
        inCat = 'acceptsIn';
      } else if (category === 'messaging') {
        outCat = 'messagesOut';
        inCat = 'messagesIn';
      } else if (category === 'library') {
        outCat = 'libsOut';
        inCat = 'libsIn';
      }

      const isOutActive = srcCats.has(outCat);
      const isInActive = inCat ? (tgtCats.has(inCat) || (inCat === 'acceptsIn' && tgtCats.has('dbIn'))) : false;

      // An edge is visible if the source actively requests outbound OR target actively requests inbound
      if (!isOutActive && !isInActive) {
        return;
      }

      const visuals = getEdgeVisuals(edgeObj);

      const isSourceExpanded =
        expandedCards.has(finalSourceId) || (srcNode && (expandedCards.has(srcNode.id) || expandedCards.has(srcNode.name)));
      const isTargetExpanded =
        expandedCards.has(finalTargetId) || (tgtNode && (expandedCards.has(tgtNode.id) || expandedCards.has(tgtNode.name)));

      let sourceHandle = 'source-default';
      let targetHandle = 'target-default';

      if (isSourceExpanded) {
        if (category === 'service_call') sourceHandle = 'source-calls';
        else if (category === 'database') sourceHandle = 'source-db';
        else if (category === 'messaging') sourceHandle = 'source-events';
        else if (category === 'library') sourceHandle = 'source-libs';
      }

      if (isTargetExpanded) {
        if (category === 'service_call') targetHandle = 'target-calls';
        else if (category === 'library') targetHandle = 'target-libs';
        else if (category === 'messaging') targetHandle = 'target-events';
        else if (category === 'database') targetHandle = tgtNode?.kind === 'Database' ? 'target-calls' : 'target-default';
      }

      generatedEdges.push({
        id: `edge-${key}`,
        source: finalSourceId,
        target: finalTargetId,
        sourceHandle,
        targetHandle,
        type: 'bezier',
        animated: visuals.animated,
        className: visuals.className,
        style: {
          stroke: visuals.stroke,
          strokeWidth: visuals.strokeWidth,
          strokeDasharray: visuals.strokeDasharray,
        },
        markerEnd: {
          type: visuals.markerType,
          color: visuals.markerColor,
          width: visuals.markerWidth,
          height: visuals.markerHeight,
          strokeWidth: visuals.markerStrokeWidth,
        },
      });
    };

    // Any edge between two visible nodes in the solution graph is an active visible edge
    for (const u of uniqueVisible) {
      const children =
        outboundMap.get(u.id) ||
        outboundMap.get(u.name) ||
        outboundMap.get(u.id.toLowerCase()) ||
        (u.name ? outboundMap.get(u.name.toLowerCase()) : undefined) ||
        [];
      for (const child of children) {
        if (
          visibleIdSet.has(child.id) ||
          visibleIdSet.has(child.name) ||
          visibleIdSet.has(child.id.toLowerCase()) ||
          (child.name && visibleIdSet.has(child.name.toLowerCase()))
        ) {
          addEdge(u.id, child.id);
        }
      }
      const bundleId = `${u.id}__ext_refs`;
      if (visibleIdSet.has(bundleId)) {
        addEdge(u.id, bundleId);
      }
    }

    // ----------------------------------------------------
    // Phase 3: DAG Topological Rank & Longest-Path Layering
    // Pushes dependencies to the right (level(target) >= level(source) + 1)
    // so no connections ever exist on the same level!
    // ----------------------------------------------------
    const activeNodeIds = new Set<string>();
    activeNodeIds.add(rootNode.id);
    activeNodeIds.add(rootNode.name);
    for (const edge of generatedEdges) {
      activeNodeIds.add(edge.source);
      activeNodeIds.add(edge.target);
    }

    const finalVisibleNodes = uniqueVisible.filter(
      (n) => activeNodeIds.has(n.id) || activeNodeIds.has(n.name)
    );

    // Build local adjacency for visible nodes and generated edges
    const adjOut = new Map<string, string[]>();
    const adjIn = new Map<string, string[]>();
    for (const n of finalVisibleNodes) {
      adjOut.set(n.id, []);
      adjOut.set(n.name, []);
      adjIn.set(n.id, []);
      adjIn.set(n.name, []);
    }

    const seenOutEdges = new Set<string>();
    const seenInEdges = new Set<string>();
    for (const edge of generatedEdges) {
      const sOut = adjOut.get(edge.source);
      const outKey = `${edge.source}->${edge.target}`;
      if (sOut && !seenOutEdges.has(outKey)) {
        seenOutEdges.add(outKey);
        sOut.push(edge.target);
      }
      const tIn = adjIn.get(edge.target);
      const inKey = `${edge.target}<-${edge.source}`;
      if (tIn && !seenInEdges.has(inKey)) {
        seenInEdges.add(inKey);
        tIn.push(edge.source);
      }
    }

    // Step 1: Cycle Detection via DFS (Feedback Arc Set)
    // Any edge targeting an ancestor in the active DFS stack is marked as a back-edge.
    const backEdges = new Set<string>();
    const dfsState = new Map<string, number>(); // 0: unvisited, 1: visiting, 2: visited

    const dfs = (uId: string) => {
      dfsState.set(uId, 1);
      const targets = adjOut.get(uId) || [];
      for (const vId of targets) {
        const st = dfsState.get(vId) || 0;
        if (st === 1) {
          backEdges.add(`${uId}->${vId}`);
        } else if (st === 0) {
          dfs(vId);
        }
      }
      dfsState.set(uId, 2);
    };

    // Prioritize DFS starting points:
    // 1. In-degree 0 nodes in visible graph (top-level callers / entry points)
    for (const n of finalVisibleNodes) {
      const inDeg = (adjIn.get(n.id) || []).length;
      if (inDeg === 0 && (dfsState.get(n.id) || 0) === 0) {
        dfs(n.id);
      }
    }
    // 2. rootNode (if not already visited)
    if ((dfsState.get(rootNode.id) || 0) === 0) {
      dfs(rootNode.id);
    }
    // 3. Any remaining nodes
    for (const n of finalVisibleNodes) {
      if ((dfsState.get(n.id) || 0) === 0) {
        dfs(n.id);
      }
    }

    // Step 2: Longest-Path Layering on the forward DAG
    // For every forward edge u -> v: rank(v) >= rank(u) + 1
    // Number of columns naturally equals the topological depth of the visible graph!
    const nodeRankMap = new Map<string, number>();
    for (const n of finalVisibleNodes) {
      nodeRankMap.set(n.id, 0);
      nodeRankMap.set(n.name, 0);
    }

    const maxPasses = Math.max(1, finalVisibleNodes.length);
    for (let pass = 0; pass < maxPasses; pass++) {
      let changed = false;
      for (const edge of generatedEdges) {
        if (backEdges.has(`${edge.source}->${edge.target}`)) continue;

        const uRank = nodeRankMap.get(edge.source) ?? 0;
        const vRank = nodeRankMap.get(edge.target) ?? 0;
        if (vRank < uRank + 1) {
          const nextRank = uRank + 1;
          nodeRankMap.set(edge.target, nextRank);
          const tgtNode = nodeMap.get(edge.target);
          if (tgtNode) {
            nodeRankMap.set(tgtNode.name, nextRank);
          }
          changed = true;
        }
      }
      if (!changed) break;
    }

    // Step 3: Dense Rank Normalization
    // Eliminate any empty column gaps so columns form a contiguous 0 .. (K - 1) sequence
    const uniqueRanks = Array.from(
      new Set(finalVisibleNodes.map((n) => nodeRankMap.get(n.id) ?? 0))
    ).sort((a, b) => a - b);

    const denseMap = new Map<number, number>();
    uniqueRanks.forEach((r, idx) => {
      denseMap.set(r, idx);
    });

    for (const n of finalVisibleNodes) {
      const oldRank = nodeRankMap.get(n.id) ?? 0;
      const dense = denseMap.get(oldRank) ?? 0;
      nodeRankMap.set(n.id, dense);
      nodeRankMap.set(n.name, dense);
    }

    // Step 4: Group unique nodes by column rank
    const levelNodesMap = new Map<number, GraphNode[]>();
    for (const node of finalVisibleNodes) {
      const lvl = nodeRankMap.get(node.id) ?? 0;
      const list = levelNodesMap.get(lvl) || [];
      list.push(node);
      levelNodesMap.set(lvl, list);
    }

    // ----------------------------------------------------
    // Phase 4: Category-Based Vertical Sorting & Centering
    // Orders nodes by category priority to eliminate edge crossings:
    // 1: Service Calls -> 2: Messages -> 3: Databases -> 4: Libraries
    // ----------------------------------------------------
    const sortedLevels = Array.from(levelNodesMap.keys()).sort((a, b) => a - b);

    const getNodeCategoryPriority = (node: GraphNode): number => {
      // 1. Check generated edges targeting this node:
      const inEdges = generatedEdges.filter((e) => e.target === node.id || e.target === node.name);
      if (inEdges.some((e) => e.className === 'edge-service-call')) return 1;
      if (inEdges.some((e) => e.className === 'edge-messaging')) return 2;
      if (inEdges.some((e) => e.className === 'edge-database')) return 3;
      if (inEdges.some((e) => e.className === 'edge-library')) return 4;

      // 2. Check node kind and properties:
      if (node.kind === 'ExternalReferences' || node.kind === 'Package' || node.properties?.is_library === 'true' || node.properties?.project_type === 'library') {
        return 4;
      }
      if (node.kind === 'Database' || node.properties?.role === 'database') {
        return 3;
      }
      if (node.kind === 'Topic' || node.properties?.role === 'topic') {
        return 2;
      }
      return 1;
    };

    // Forward sweep: order nodes in each column primarily by category priority, then by incoming barycenter
    for (let c = 1; c < sortedLevels.length; c++) {
      const lvl = sortedLevels[c];
      const list = levelNodesMap.get(lvl) || [];
      if (list.length <= 1) continue;

      const prevLvl = sortedLevels[c - 1];
      const prevList = levelNodesMap.get(prevLvl) || [];
      const prevPos = new Map<string, number>();
      prevList.forEach((n, idx) => {
        prevPos.set(n.id, idx);
        prevPos.set(n.name, idx);
      });

      const bary = new Map<string, number>();
      for (const node of list) {
        const inNeighbors = adjIn.get(node.id) || [];
        let sum = 0;
        let count = 0;
        for (const inId of inNeighbors) {
          if (prevPos.has(inId)) {
            sum += prevPos.get(inId)!;
            count++;
          }
        }
        bary.set(node.id, count > 0 ? sum / count : 999);
      }

      list.sort((a, b) => {
        const catA = getNodeCategoryPriority(a);
        const catB = getNodeCategoryPriority(b);
        if (catA !== catB) return catA - catB;

        const bA = bary.get(a.id) ?? 999;
        const bB = bary.get(b.id) ?? 999;
        if (bA !== bB) return bA - bB;
        return (a?.displayName || a?.name || '').localeCompare(b?.displayName || b?.name || '');
      });
      levelNodesMap.set(lvl, list);
    }

    // Backward sweep: order nodes in each column primarily by category priority, then by outgoing barycenter
    for (let c = sortedLevels.length - 2; c >= 0; c--) {
      const lvl = sortedLevels[c];
      const list = levelNodesMap.get(lvl) || [];
      if (list.length <= 1) continue;

      const nextLvl = sortedLevels[c + 1];
      const nextList = levelNodesMap.get(nextLvl) || [];
      const nextPos = new Map<string, number>();
      nextList.forEach((n, idx) => {
        nextPos.set(n.id, idx);
        nextPos.set(n.name, idx);
      });

      const bary = new Map<string, number>();
      for (const node of list) {
        const outNeighbors = adjOut.get(node.id) || [];
        let sum = 0;
        let count = 0;
        for (const outId of outNeighbors) {
          if (nextPos.has(outId)) {
            sum += nextPos.get(outId)!;
            count++;
          }
        }
        bary.set(node.id, count > 0 ? sum / count : 999);
      }

      list.sort((a, b) => {
        const catA = getNodeCategoryPriority(a);
        const catB = getNodeCategoryPriority(b);
        if (catA !== catB) return catA - catB;

        const bA = bary.get(a.id) ?? 999;
        const bB = bary.get(b.id) ?? 999;
        if (bA !== bB) return bA - bB;
        return (a?.displayName || a?.name || '').localeCompare(b?.displayName || b?.name || '');
      });
      levelNodesMap.set(lvl, list);
    }

    // If rootNode shares a column with other nodes, place it in the center of that column
    for (const [lvl, list] of levelNodesMap.entries()) {
      if (list.length <= 1) continue;
      let hasRoot = false;
      const others: GraphNode[] = [];
      for (const n of list) {
        if (n.id === rootNode!.id || n.name === rootNode!.name) {
          hasRoot = true;
        } else {
          others.push(n);
        }
      }
      if (hasRoot) {
        const mid = Math.floor(others.length / 2);
        levelNodesMap.set(lvl, [
          ...others.slice(0, mid),
          rootNode!,
          ...others.slice(mid),
        ]);
      }
    }

    // ----------------------------------------------------
    // Phase 5: Coordinates Calculation & Dynamic Columns Placement
    // ----------------------------------------------------
    const activeLevels = Array.from(levelNodesMap.keys()).sort((a, b) => a - b);
    const colStep = 340;
    const colGap = 24;

    const visibleCategoryCount = Object.values(visibleEdgeTypes).filter(Boolean).length;
    const getNodeHeight = (node: GraphNode) => {
      if (node.kind === 'ExternalReferences') {
        const isExp = expandedCards.has(node.id) || expandedCards.has(node.name);
        return isExp ? 240 : 76;
      }
      const isExp = expandedCards.has(node.id) || expandedCards.has(node.name);
      if (!isExp || visibleCategoryCount === 0) return 62;
      return 62 + 14 + visibleCategoryCount * 24;
    };

    let maxColHeight = 60;
    for (const list of levelNodesMap.values()) {
      const h = list.reduce((sum, n) => sum + getNodeHeight(n), 0) + Math.max(0, list.length - 1) * colGap;
      if (h > maxColHeight) maxColHeight = h;
    }
    const maxCenterY = Math.max(60, maxColHeight / 2);

    const generatedNodes: Node[] = [];

    for (let colIdx = 0; colIdx < activeLevels.length; colIdx++) {
      const lvl = activeLevels[colIdx];
      const list = levelNodesMap.get(lvl) || [];
      const colX = 60 + colIdx * colStep;

      const nodeHeights = list.map((n) => getNodeHeight(n));
      const colTotalHeight = nodeHeights.reduce((sum, h) => sum + h, 0) + Math.max(0, list.length - 1) * colGap;
      const startY = Math.max(60, maxCenterY - colTotalHeight / 2);

      let currentY = startY;

      list.forEach((node, i) => {
        const isCenter = node.id === rootNode!.id;
        const inCount = inCountMap[node.id] || inCountMap[node.name] || 0;
        const outCount = outCountMap[node.id] || outCountMap[node.name] || 0;
        const h = nodeHeights[i];

        generatedNodes.push({
          id: node.id,
          type: 'projectCard',
          position: { x: colX, y: currentY },
          data: {
            graphNode: node,
            level: lvl,
            isCenter,
            inCount,
            outCount,
            isExpanded: expandedCards.has(node.id) || expandedCards.has(node.name),
            onToggleExpand: handleToggleCardExpand,
            comms: commsMap.get(node.id) || commsMap.get(node.id.toLowerCase()) || commsMap.get(node.name),
            activeCategories: Array.from(getActiveCategories(node.id, node.name)),
            onToggleCategory: handleToggleCategory,
            onFocusProject: onSelectProject,
            onSelectNode,
            isSelected: selectedNodeId ? (node.id === selectedNodeId || node.name === selectedNodeId) : false,
            onOpenFile,
            visibleEdgeTypes,
          },
        });

        currentY += h + colGap;
      });
    }

    setNodes(generatedNodes);
    setEdges(generatedEdges);

    // Only auto-fit when switching root projects or on initial project load.
    // Expanding a box, category, or connection keeps the current zoom and viewport intact.
    if (rootProjectName && lastFittedProjectRef.current !== rootProjectName) {
      lastFittedProjectRef.current = rootProjectName;
      setTimeout(() => {
        fitView({ padding: 0.25, duration: 300 });
      }, 50);
    }
  }, [
    rootProjectName,
    rootNode,
    expandedCards,
    expandedCategories,
    visibleEdgeTypes,
    nodeMap,
    outboundMap,
    inboundMap,
    inCountMap,
    outCountMap,
    edgeLookup,
    commsMap,
    getActiveCategories,
    handleToggleCategory,
    handleToggleCardExpand,
    onSelectProject,
    onOpenFile,
    fitView,
  ]);

  return (
    <div className="flow-canvas-container">
      {!rootProjectName ? (
        <div className="flow-empty-state">
          <div className="empty-state-icon"><GitBranchIcon size={28} /></div>
          <h3 className="empty-state-title">Select a Project to Inspect</h3>
          <p className="empty-state-desc">
            Choose a project from the top toolbar selector or click <strong>Flow</strong> on any service card in System Layers to explore its topological dependency graph.
          </p>
        </div>
      ) : (
        <>
          {/* Top-Left Floating Legend Panel */}
          <div className="flow-top-left-panel">
            {/* Floating Connection Types Legend */}
            <div className="flow-edge-legend">
              <div
                className="edge-legend-header"
                onClick={() => setIsLegendOpen((prev) => !prev)}
                title={isLegendOpen ? 'Collapse Legend' : 'Expand Legend'}
              >
                <span className="edge-legend-title">Connection Types</span>
                <span className="edge-legend-toggle">{isLegendOpen ? '▾' : '▸'}</span>
              </div>
              {isLegendOpen && (
                <div className="edge-legend-items">
                  <label className={`edge-legend-item ${!visibleEdgeTypes.service_call ? 'is-dimmed' : ''}`} title="Toggle Service Call connections">
                    <input
                      type="checkbox"
                      className="edge-legend-checkbox"
                      checked={visibleEdgeTypes.service_call}
                      onChange={() => handleToggleEdgeType('service_call')}
                    />
                    <svg width="34" height="12" viewBox="0 0 34 12" style={{ flexShrink: 0 }}>
                      <line x1="0" y1="6" x2="22" y2="6" stroke="#38bdf8" strokeWidth="1.2" />
                      <polygon points="21 2, 32 6, 21 10" fill="#38bdf8" />
                    </svg>
                    <span className="edge-legend-label">Service Call</span>
                  </label>
                  <label className={`edge-legend-item ${!visibleEdgeTypes.messaging ? 'is-dimmed' : ''}`} title="Toggle Event/Queue connections">
                    <input
                      type="checkbox"
                      className="edge-legend-checkbox"
                      checked={visibleEdgeTypes.messaging}
                      onChange={() => handleToggleEdgeType('messaging')}
                    />
                    <svg width="34" height="12" viewBox="0 0 34 12" style={{ flexShrink: 0 }}>
                      <line x1="0" y1="6" x2="22" y2="6" stroke="#fbbf24" strokeWidth="1.2" />
                      <polygon points="21 2, 32 6, 21 10" fill="#fbbf24" />
                    </svg>
                    <span className="edge-legend-label">Event / Queue</span>
                  </label>
                  <label className={`edge-legend-item ${!visibleEdgeTypes.database ? 'is-dimmed' : ''}`} title="Toggle Database connections">
                    <input
                      type="checkbox"
                      className="edge-legend-checkbox"
                      checked={visibleEdgeTypes.database}
                      onChange={() => handleToggleEdgeType('database')}
                    />
                    <svg width="34" height="12" viewBox="0 0 34 12" style={{ flexShrink: 0 }}>
                      <line x1="0" y1="6" x2="22" y2="6" stroke="#c084fc" strokeWidth="1.2" />
                      <polygon points="21 2, 32 6, 21 10" fill="#c084fc" />
                    </svg>
                    <span className="edge-legend-label">Database</span>
                  </label>
                  <label
                    className={`edge-legend-item ${sharedDbsOnly ? 'is-active' : 'is-dimmed'}`}
                    title="Hide databases with only 1 connection (show shared databases only)"
                    style={{ marginLeft: 6, fontSize: '0.82em', cursor: 'pointer' }}
                  >
                    <input
                      type="checkbox"
                      className="edge-legend-checkbox"
                      checked={sharedDbsOnly}
                      onChange={() => setSharedDbsOnly(!sharedDbsOnly)}
                    />
                    <span className="edge-legend-label" style={{ color: sharedDbsOnly ? '#c084fc' : undefined }}>
                      Shared only
                    </span>
                  </label>
                  <label className={`edge-legend-item ${!visibleEdgeTypes.library ? 'is-dimmed' : ''}`} title="Toggle Library connections">
                    <input
                      type="checkbox"
                      className="edge-legend-checkbox"
                      checked={visibleEdgeTypes.library}
                      onChange={() => handleToggleEdgeType('library')}
                    />
                    <svg width="34" height="12" viewBox="0 0 34 12" style={{ flexShrink: 0 }}>
                      <line x1="0" y1="6" x2="22" y2="6" stroke="#34d399" strokeWidth="1.2" />
                      <polygon points="21 2, 32 6, 21 10" fill="#34d399" />
                    </svg>
                    <span className="edge-legend-label">Library</span>
                  </label>
                </div>
              )}
            </div>
          </div>

      <ReactFlow
        nodes={nodes}
        edges={edges}
        onNodesChange={onNodesChange}
        onEdgesChange={onEdgesChange}
        nodeTypes={nodeTypes}
        nodesConnectable={false}
        autoPanOnConnect={false}
        connectOnClick={false}
        onNodeClick={(_, rfNode) => {
          const n = (rfNode.data as any)?.graphNode || (rfNode.data as any);
          if (n) onSelectNode?.(n);
        }}
        onPaneClick={() => onSelectNode?.(null)}
        fitViewOptions={{ padding: 0.25 }}
        minZoom={0.2}
        maxZoom={2}
      >
        <Background color="rgba(255,255,255,0.06)" gap={20} />
        <Controls />
        <MiniMap
          nodeColor={(n) => {
            const isCenter = (n.data as any)?.isCenter;
            const lvl = (n.data as any)?.level;
            return isCenter ? '#c084fc' : lvl < 0 ? '#38bdf8' : '#34d399';
          }}
          maskColor="rgba(0, 0, 0, 0.6)"
          style={{ background: '#1e1e1e', border: '1px solid #333' }}
        />
      </ReactFlow>
      </>
    )}
  </div>
);
};

export const ProjectFlowView: React.FC<ProjectFlowViewProps> = (props) => {
  return (
    <ReactFlowProvider>
      <FlowInner {...props} />
    </ReactFlowProvider>
  );
};
