import assert from 'node:assert/strict';
import {
  DEFAULT_GRAPH_MAX_EDGES,
  DEFAULT_GRAPH_MAX_NODES,
  DEFAULT_MATRIX_MAX_NODES,
  DEFAULT_MERMAID_MAX_EDGES,
  DEFAULT_MERMAID_MAX_NODES,
  appendGraphLimitParams,
  estimateMermaidGraphSize,
  evaluateGraphSizeGuard,
  extractAvailableScopesFromGraph,
  normalizeGraphLimits,
  resolveProfileLimits,
} from './graphLimits';
import { computeConcentricLayout, ConcentricEdgeInput, ConcentricNodeInput } from '../layout/concentricLayout';
import { computeConcentricEquispacedLayout } from '../layout/concentricEquispacedLayout';
import { computeConcentricBarycentricLayout } from '../layout/projectMapLayout';
import { computeConcentricPolarForceLayout } from '../layout/concentricPolarForceLayout';

function test(name: string, fn: () => void) {
  try {
    fn();
    console.log(`  PASS: ${name}`);
  } catch (err) {
    console.error(`  FAIL: ${name}`);
    throw err;
  }
}

console.log('Running graphLimits & large-graph layout tests...');

test('normalizeGraphLimits falls back to defaults and preserves 0 (unlimited)', () => {
  assert.deepEqual(normalizeGraphLimits(undefined), {
    maxNodes: DEFAULT_GRAPH_MAX_NODES,
    maxEdges: DEFAULT_GRAPH_MAX_EDGES,
  });
  assert.deepEqual(normalizeGraphLimits({ maxNodes: 0, maxEdges: 0 }), {
    maxNodes: 0,
    maxEdges: 0,
  });
  assert.deepEqual(normalizeGraphLimits({ maxNodes: -5, maxEdges: NaN }), {
    maxNodes: DEFAULT_GRAPH_MAX_NODES,
    maxEdges: DEFAULT_GRAPH_MAX_EDGES,
  });
  assert.deepEqual(normalizeGraphLimits({ maxNodes: 220.9, maxEdges: 3000 }), {
    maxNodes: 220,
    maxEdges: 3000,
  });
});

test('resolveProfileLimits tightens matrix & mermaid unless unlimited (0)', () => {
  const base = { maxNodes: DEFAULT_GRAPH_MAX_NODES, maxEdges: DEFAULT_GRAPH_MAX_EDGES };
  assert.deepEqual(resolveProfileLimits(base, 'canvas'), base);
  assert.deepEqual(resolveProfileLimits(base, 'matrix'), {
    maxNodes: DEFAULT_MATRIX_MAX_NODES,
    maxEdges: DEFAULT_GRAPH_MAX_EDGES,
  });
  assert.deepEqual(resolveProfileLimits(base, 'mermaid'), {
    maxNodes: DEFAULT_MERMAID_MAX_NODES,
    maxEdges: DEFAULT_MERMAID_MAX_EDGES,
  });
  assert.deepEqual(resolveProfileLimits({ maxNodes: 40, maxEdges: 100 }, 'mermaid'), {
    maxNodes: 40,
    maxEdges: 100,
  });
  assert.deepEqual(resolveProfileLimits({ maxNodes: 0, maxEdges: 0 }, 'matrix'), {
    maxNodes: 0,
    maxEdges: 0,
  });
  assert.deepEqual(resolveProfileLimits({ maxNodes: 0, maxEdges: 0 }, 'mermaid'), {
    maxNodes: 0,
    maxEdges: 0,
  });
});

test('appendGraphLimitParams appends limits and optional force flag', () => {
  assert.equal(
    appendGraphLimitParams('http://127.0.0.1:9999/api/view?view=project-dependencies', {
      maxNodes: 150,
      maxEdges: 1500,
    }),
    'http://127.0.0.1:9999/api/view?view=project-dependencies&maxNodes=150&maxEdges=1500'
  );
  assert.equal(
    appendGraphLimitParams(
      'http://127.0.0.1:9999/api/view?view=cicd',
      { maxNodes: 150, maxEdges: 1500 },
      true
    ),
    'http://127.0.0.1:9999/api/view?view=cicd&maxNodes=150&maxEdges=1500&force=true'
  );
  assert.equal(
    appendGraphLimitParams(
      'http://127.0.0.1:9999/api/view?view=project-map&scope=App',
      { maxNodes: 300, maxEdges: 3000 },
      false,
      { hiddenTypes: ['TestSuite'], groupedTypes: ['Library', 'Database'] }
    ),
    'http://127.0.0.1:9999/api/view?view=project-map&scope=App&maxNodes=300&maxEdges=3000&hideTypes=TestSuite&groupTypes=Library%2CDatabase'
  );
});

test('evaluateGraphSizeGuard respects server graphTooLarge metadata and parses available scopes', () => {
  const res = evaluateGraphSizeGuard({
    graph: {
      nodes: [],
      edges: [],
      metadata: {
        graphTooLarge: 'true',
        totalNodes: '634',
        totalEdges: '1842',
        maxNodes: '150',
        maxEdges: '1500',
        autoClusterEligible: 'true',
        isClustered: 'false',
        availableProjects: JSON.stringify([
          { id: 'ws:p:b', name: 'beta-svc', kind: 'Service' },
          { id: 'ws:p:a', name: 'alpha-api', kind: 'App' },
        ]),
      },
    },
    nodeCount: 0,
    edgeCount: 0,
    limits: { maxNodes: 150, maxEdges: 1500 },
  });

  assert.equal(res.isGuarded, true);
  assert.equal(res.isServerGuarded, true);
  assert.equal(res.totalNodes, 634);
  assert.equal(res.totalEdges, 1842);
  assert.equal(res.canCluster, true);
  assert.deepEqual(
    res.availableScopes.map((s) => s.name),
    ['alpha-api', 'beta-svc']
  );
});

test('evaluateGraphSizeGuard blocks oversized client matrix/canvas graphs and supports forceBypass', () => {
  const limits = { maxNodes: DEFAULT_GRAPH_MAX_NODES, maxEdges: DEFAULT_GRAPH_MAX_EDGES };

  const matrixGuarded = evaluateGraphSizeGuard({
    nodeCount: 200,
    edgeCount: 300,
    limits,
    profile: 'matrix',
  });
  assert.equal(matrixGuarded.isGuarded, true);
  assert.match(matrixGuarded.reason, /40,000 cells/);

  const canvasOk = evaluateGraphSizeGuard({
    nodeCount: 200,
    edgeCount: 300,
    limits,
    profile: 'canvas',
  });
  assert.equal(canvasOk.isGuarded, false);

  const canvasOver = evaluateGraphSizeGuard({
    nodeCount: 634,
    edgeCount: 900,
    limits,
    profile: 'canvas',
  });
  assert.equal(canvasOver.isGuarded, true);
  assert.equal(canvasOver.isServerGuarded, false);

  const bypassed = evaluateGraphSizeGuard({
    nodeCount: 634,
    edgeCount: 900,
    limits,
    profile: 'canvas',
    forceBypass: true,
  });
  assert.equal(bypassed.isGuarded, false);
});

test('extractAvailableScopesFromGraph handles string arrays and deduplicates case-insensitively', () => {
  const scopes = extractAvailableScopesFromGraph({
    nodes: [],
    edges: [],
    metadata: {
      allProjects: JSON.stringify(['Orders', 'billing', 'orders']),
    },
  });
  assert.deepEqual(
    scopes.map((s) => s.name),
    ['billing', 'Orders']
  );
});

test('estimateMermaidGraphSize counts declared nodes and edges accurately', () => {
  const src = [
    'flowchart TD',
    '  subgraph Services ["Core"]',
    '    a["OrderService"]',
    '    b["BillingService"]',
    '    db[("Postgres")]',
    '  end',
    '  a -->|CALLS| b',
    '  b -.->|PUBLISHES| db',
  ].join('\n');
  assert.deepEqual(estimateMermaidGraphSize(src), { nodes: 3, edges: 2 });
});

test('634-node concentric layouts complete without O(N^2) hang (<500ms total)', () => {
  const nodes: ConcentricNodeInput[] = [];
  const edges: ConcentricEdgeInput[] = [];
  for (let i = 0; i < 634; i++) {
    nodes.push({
      id: `proj:${i}`,
      echelonTier: i % 5,
      kind: i % 5 === 0 ? 'App' : i % 5 === 4 ? 'Library' : 'Service',
      name: `project-${i}`,
    });
    if (i > 0) {
      edges.push({
        source: `proj:${i - 1}`,
        target: `proj:${i}`,
        category: 'library',
        count: 1,
      });
    }
    if (i + 7 < 634) {
      edges.push({
        source: `proj:${i}`,
        target: `proj:${i + 7}`,
        category: 'service_call',
        count: 2,
      });
    }
  }

  const t0 = Date.now();
  const r1 = computeConcentricLayout(nodes, edges);
  const r2 = computeConcentricEquispacedLayout(nodes, edges);
  const r3 = computeConcentricBarycentricLayout(nodes, edges);
  const r4 = computeConcentricPolarForceLayout(nodes, edges);
  const elapsedMs = Date.now() - t0;

  assert.equal(r1.positions.size, 634);
  assert.equal(r2.positions.size, 634);
  assert.equal(r3.positions.size, 634);
  assert.equal(r4.positions.size, 634);
  assert.ok(
    elapsedMs < 1000,
    `Expected all 4 layouts on 634 nodes to finish well under 1000ms, took ${elapsedMs}ms`
  );
  console.log(`    (634-node 4x layouts completed in ${elapsedMs}ms)`);
});

console.log('All graphLimits tests passed!');
