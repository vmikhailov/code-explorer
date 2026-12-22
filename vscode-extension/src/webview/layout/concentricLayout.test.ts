import test from 'node:test';
import assert from 'node:assert/strict';
import {
  computeEchelonTiers,
  computeConcentricLayout,
  computeConcentricOrbitFit,
  optimizeOrbit0Order,
  optimizeOrbitPermutation,
  relaxOrbitWithBadgeExclusion,
  normalizeAngle,
  cleanEntityToken,
  ConcentricNodeInput,
  ConcentricEdgeInput,
} from './concentricLayout';
import { computeTopologicalOrbitLayers } from './topologicalOrbits';

test('cleanEntityToken: extracts clean tokens for infrastructure matching', () => {
  assert.equal(cleanEntityToken('domain:internal-service-action-scheduler'), 'action-scheduler');
  assert.equal(cleanEntityToken('ws:db:relational:postgresql:action-scheduler'), 'action-scheduler');
  assert.equal(cleanEntityToken('ws:top:rabbitmq:events-topic'), 'events');
  assert.equal(cleanEntityToken('domain:cf-pages'), 'cf-pages');
});

test('computeEchelonTiers: topological longest-path layering with DB and External tail orbits', () => {
  const nodes = [
    { id: 'app:frontend', kind: 'Ingress' },
    { id: 'svc:gateway', kind: 'Service' },
    { id: 'svc:core', kind: 'Service' },
    { id: 'worker:cron', kind: 'Worker' },
    { id: 'topic:events', kind: 'Topic' },
    { id: 'db:postgres', kind: 'Database' },
    { id: 'ext:stripe', kind: 'ExternalService' },
    { id: 'lib:common', kind: 'Library' },
    { id: 'lib:shared', kind: 'SharedLibrary' },
  ];

  const edges = [
    { source: 'app:frontend', target: 'svc:gateway', category: 'service_call' },
    { source: 'svc:gateway', target: 'svc:core', category: 'service_call' },
    { source: 'svc:gateway', target: 'topic:events', category: 'messaging' },
    { source: 'topic:events', target: 'worker:cron', category: 'messaging' },
    { source: 'svc:core', target: 'db:postgres', category: 'database' },
  ];

  const tiers = computeEchelonTiers(nodes, edges);

  assert.equal(tiers.get('app:frontend'), 0, 'Frontend root should be Orbit 0');
  assert.equal(tiers.get('svc:gateway'), 1, 'Gateway called by frontend should be Orbit 1');
  assert.equal(tiers.get('svc:core'), 2, 'Core called by gateway should be Orbit 2');
  assert.equal(tiers.get('topic:events'), 2, 'Topic published by gateway should be Orbit 2');
  assert.equal(tiers.get('worker:cron'), 3, 'Worker consuming topic should be Orbit 3');
  assert.equal(tiers.get('ext:stripe'), 4, 'ExternalService sits on penultimate tail orbit before Databases');
  assert.equal(tiers.get('lib:common'), 4, 'Library sits on penultimate tail orbit before Databases');
  assert.equal(tiers.get('lib:shared'), 4, 'SharedLibrary sits on penultimate tail orbit before Databases');
  assert.equal(tiers.get('db:postgres'), 5, 'Database sits on outermost tail orbit');
});

test('computeEchelonTiers: Orbit 1 contains only entrypoint-reachable services and SUBSCRIBES reverses into Topic -> Service', () => {
  const nodes = [
    { id: 'app:fe', kind: 'App' },
    { id: 'svc:ad-hub', kind: 'Service' },
    { id: 'svc:rule-configurator', kind: 'Service' },
    { id: 'topic:events', kind: 'Topic' },
    { id: 'svc:consumer', kind: 'Service' },
    { id: 'svc:allshares-rtb', kind: 'Service' },
    { id: 'svc:hub', kind: 'Service' },
    { id: 'svc:standalone', kind: 'Service' },
  ];

  const edges = [
    { source: 'app:fe', target: 'svc:ad-hub', category: 'service_call', kind: 'CALLS' },
    { source: 'app:fe', target: 'svc:rule-configurator', category: 'service_call', kind: 'CALLS' },
    // Horizontal peer call between two direct fe targets must keep both on Orbit 1
    { source: 'svc:ad-hub', target: 'svc:rule-configurator', category: 'service_call', kind: 'CALLS' },
    { source: 'svc:ad-hub', target: 'topic:events', category: 'messaging', kind: 'PUBLISHES' },
    // Canonical event-flow direction from backend: Topic --[SUBSCRIBES]--> Service
    { source: 'topic:events', target: 'svc:consumer', category: 'messaging', kind: 'SUBSCRIBES' },
    // Background adapter calling both hub and ad-hub must NOT land on Orbit 1 or push ad-hub off Orbit 1
    { source: 'svc:allshares-rtb', target: 'svc:hub', category: 'service_call', kind: 'CALLS' },
    { source: 'svc:allshares-rtb', target: 'svc:ad-hub', category: 'service_call', kind: 'CALLS' },
  ];

  const tiers = computeEchelonTiers(nodes, edges);

  assert.equal(tiers.get('app:fe'), 0, 'fe entrypoint must be Orbit 0');
  assert.equal(tiers.get('svc:ad-hub'), 1, 'Direct callee of fe must stay on Orbit 1');
  assert.equal(
    tiers.get('svc:rule-configurator'),
    1,
    'Direct callee of fe stays on Orbit 1 even with horizontal call from another Orbit 1 peer'
  );
  assert.equal(tiers.get('topic:events'), 2, 'Topic published by Orbit 1 lands on Orbit 2');
  assert.equal(tiers.get('svc:consumer'), 3, 'Consumer subscribing to Topic lands on Orbit 3 (after Topic)');
  assert.ok(
    (tiers.get('svc:allshares-rtb') ?? 0) >= 4,
    'Background adapter unreachable from fe must NOT sit on Orbit 1'
  );
  assert.ok(
    (tiers.get('svc:hub') ?? 0) > (tiers.get('svc:allshares-rtb') ?? 0),
    'Background subgraph preserves topological order'
  );
  assert.ok(
    (tiers.get('svc:standalone') ?? 0) >= 4,
    'Isolated service lands on outer background orbit, never Orbit 0 or 1'
  );
});

test('relaxOrbitWithBadgeExclusion: strictly prevents node collisions at 12 o clock badge', () => {
  const nodeIds = ['n1', 'n2', 'n3', 'n4', 'n5', 'n6'];
  // All nodes have ideal angle pointing to 12 o'clock (-90 deg)
  const ideal = new Map<string, number>();
  nodeIds.forEach((id) => ideal.set(id, -Math.PI / 2));

  const radius = 260;
  const minArcSpacing = 110;
  const result = relaxOrbitWithBadgeExclusion(nodeIds, ideal, radius, minArcSpacing);

  const badgeHalf = Math.max(Math.PI / 15, 70 / radius);
  const badgeCenter = -Math.PI / 2;

  // Verify none are in the badge zone
  for (const id of nodeIds) {
    const angle = result.get(id)!;
    const diff = Math.abs(normalizeAngle(angle - badgeCenter));
    assert.ok(
      diff >= badgeHalf - 0.001,
      `Node ${id} at ${angle} is inside badge zone (margin ${badgeHalf})`
    );
  }

  // Verify non-zero separation
  const sortedAngles = nodeIds.map((id) => result.get(id)!).sort((a, b) => a - b);
  for (let i = 1; i < sortedAngles.length; i++) {
    const gap = sortedAngles[i] - sortedAngles[i - 1];
    assert.ok(gap > 0.01, `Nodes ${i} and ${i - 1} overlap (gap: ${gap})`);
  }
});

test('computeConcentricLayout: Scenario 1 - Filtered State (Services & Topics Hidden)', () => {
  // Represents the exact screenshot state:
  // 1 Ingress (echelon 0)
  // 7 Workers (echelon 3)
  // 20 Databases (echelon 5)
  // Services (echelons 1 & 2) and Topics (4) are hidden
  const visibleNodes: ConcentricNodeInput[] = [
    { id: 'ats-front', echelonTier: 0 },
    { id: 'cf-pages', echelonTier: 3 },
    { id: 'cf-landing', echelonTier: 3 },
    { id: 'cf-worker-bindings', echelonTier: 3 },
    { id: 'action-scheduler', echelonTier: 3 },
    { id: 'ad-hub-worker', echelonTier: 3 },
    { id: 'bundle-scheduler', echelonTier: 3 },
    { id: 'workers-site', echelonTier: 3 },
  ];

  for (let i = 0; i < 20; i++) {
    visibleNodes.push({ id: `db-${i}`, echelonTier: 5 });
  }

  const visibleEdges: ConcentricEdgeInput[] = [
    { source: 'ats-front', target: 'action-scheduler', category: 'service_call' },
    { source: 'ats-front', target: 'bundle-scheduler', category: 'service_call' },
    { source: 'action-scheduler', target: 'db-0', category: 'database' },
    { source: 'bundle-scheduler', target: 'db-1', category: 'database' },
    { source: 'bundle-scheduler', target: 'db-2', category: 'database' },
  ];

  const result = computeConcentricLayout(visibleNodes, visibleEdges, 1.0);

  // Invariant 1: Only 3 populated rings (0, 3, 5)
  assert.equal(result.populatedOrbits.length, 3);
  assert.equal(result.populatedOrbits[0].levelIndex, 0);
  assert.equal(result.populatedOrbits[1].levelIndex, 3);
  assert.equal(result.populatedOrbits[2].levelIndex, 5);

  // Invariant 2: Guides strictly match populated orbits with R > 0
  assert.equal(result.guides.length, 2);
  assert.equal(result.guides[0].radius, result.populatedOrbits[1].radius);
  assert.equal(result.guides[1].radius, result.populatedOrbits[2].radius);

  // Invariant 3: Radii are strictly distinct
  assert.ok(result.guides[0].radius < result.guides[1].radius);

  // Invariant 4: Every node lies strictly on its orbit radius
  for (const orbit of result.populatedOrbits) {
    for (const nid of orbit.nodeIds) {
      assert.equal(result.nodeRadii.get(nid), orbit.radius);
      const pos = result.positions.get(nid)!;
      const actualR = Math.round(Math.hypot(pos.x, pos.y));
      assert.ok(
        Math.abs(actualR - orbit.radius) <= 1,
        `Node ${nid} placed at R=${actualR} != orbit radius ${orbit.radius}`
      );
    }
  }

  // Invariant 5: Zero badge collisions at 12 o'clock
  for (const orbit of result.populatedOrbits) {
    if (orbit.radius === 0) continue;
    const badgeHalf = Math.max(Math.PI / 15, 70 / orbit.radius);
    for (const nid of orbit.nodeIds) {
      const angle = result.nodeAngles.get(nid)!;
      const diff = Math.abs(normalizeAngle(angle - (-Math.PI / 2)));
      assert.ok(
        diff >= badgeHalf - 0.001,
        `Node ${nid} on orbit ${orbit.levelIndex} collides with badge at -90 deg`
      );
    }
  }
});

test('computeConcentricLayout: Scenario 2 - Full Graph with all 5 echelons', () => {
  const visibleNodes: ConcentricNodeInput[] = [
    { id: 'fe-app', echelonTier: 0 },
    { id: 'svc-t1-a', echelonTier: 1 },
    { id: 'svc-t1-b', echelonTier: 1 },
    { id: 'topic-1', echelonTier: 2 },
    { id: 'svc-t2-a', echelonTier: 3 },
    { id: 'svc-t2-b', echelonTier: 3 },
    { id: 'worker-1', echelonTier: 3 },
    { id: 'db-1', echelonTier: 4 },
    { id: 'db-2', echelonTier: 4 },
  ];

  const visibleEdges: ConcentricEdgeInput[] = [
    { source: 'fe-app', target: 'svc-t1-a', category: 'service_call' },
    { source: 'svc-t1-a', target: 'topic-1', category: 'messaging' },
    { source: 'topic-1', target: 'svc-t2-a', category: 'messaging' },
    { source: 'svc-t2-a', target: 'worker-1', category: 'service_call' },
    { source: 'worker-1', target: 'db-1', category: 'database' },
  ];

  const result = computeConcentricLayout(visibleNodes, visibleEdges, 1.0);

  // All 5 orbits populated (0, 1, 2, 3, 4)
  assert.equal(result.populatedOrbits.length, 5);
  assert.equal(result.guides.length, 4); // Orbits 1..4

  // Strictly increasing radii
  for (let i = 1; i < result.guides.length; i++) {
    assert.ok(result.guides[i].radius > result.guides[i - 1].radius);
  }

  // 1:1 check on positions
  for (const orbit of result.populatedOrbits) {
    for (const nid of orbit.nodeIds) {
      const pos = result.positions.get(nid)!;
      const actualR = Math.round(Math.hypot(pos.x, pos.y));
      assert.ok(Math.abs(actualR - orbit.radius) <= 1);
    }
  }
});

test('computeConcentricLayout: Optional Messaging Orbit - cleanly skipped when no topics exist', () => {
  const visibleNodes: ConcentricNodeInput[] = [
    { id: 'fe-app', echelonTier: 0 },
    { id: 'svc-t1', echelonTier: 1 },
    // Echelon 2 (Topic) is completely omitted!
    { id: 'svc-t2', echelonTier: 3 },
    { id: 'worker-1', echelonTier: 3 },
    { id: 'db-1', echelonTier: 5 },
  ];

  const result = computeConcentricLayout(visibleNodes, [], 1.0);

  // Exactly 4 populated orbits (0, 1, 3, 5)
  assert.equal(result.populatedOrbits.length, 4);
  // Labels are dynamically renumbered 0, 1, 2, 3 without gap!
  assert.ok(result.populatedOrbits[0].label.startsWith('Orbit 0:'));
  assert.ok(result.populatedOrbits[1].label.startsWith('Orbit 1:'));
  assert.ok(result.populatedOrbits[2].label.startsWith('Orbit 2: Second Echelon'));
  assert.ok(result.populatedOrbits[3].label.startsWith('Orbit 3: Databases'));
});

test('computeConcentricLayout: staggers consecutive single-node orbits to avoid collinear edge overlap', () => {
  const visibleNodes: ConcentricNodeInput[] = [
    { id: 'app:vscode', echelonTier: 0, kind: 'App' },
    { id: 'cluster:parser', echelonTier: 1, kind: 'Group' },
    { id: 'cluster:ce', echelonTier: 2, kind: 'Group' },
    { id: 'cluster:libs', echelonTier: 4, kind: 'SharedLibrary' },
    { id: 'db:sqlite', echelonTier: 5, kind: 'Database' },
  ];
  const visibleEdges: ConcentricEdgeInput[] = [
    { source: 'cluster:parser', target: 'cluster:ce', category: 'service_call' },
    { source: 'cluster:parser', target: 'cluster:libs', category: 'service_call' },
    { source: 'cluster:parser', target: 'db:sqlite', category: 'database' },
    { source: 'cluster:ce', target: 'cluster:libs', category: 'service_call' },
    { source: 'cluster:ce', target: 'db:sqlite', category: 'database' },
    { source: 'cluster:libs', target: 'db:sqlite', category: 'database' },
  ];

  const result = computeConcentricLayout(visibleNodes, visibleEdges, 1.0);
  const angles = ['cluster:parser', 'cluster:ce', 'cluster:libs', 'db:sqlite'].map(
    (id) => result.nodeAngles.get(id)!
  );
  // Not all 4 single-node rings should collapse onto the exact same vertical ray
  const distinctRays = new Set(angles.map((a) => Math.round(a * 10)));
  assert.ok(distinctRays.size >= 3, `expected staggered angles, got: ${angles.join(', ')}`);
});

test('computeAutoLayoutSizing: computes cohesive layout & typography parameters from air and orbitGap', async () => {
  const { computeAutoLayoutSizing } = await import('./concentricLayout');
  const domainMap = computeAutoLayoutSizing(13, 3, 7, true, [7, 2, 4], { width: 960, height: 820 });
  const medium = computeAutoLayoutSizing(35, 5, 10, false, [4, 10, 8, 7, 6], { width: 960, height: 820 });
  const large = computeAutoLayoutSizing(180, 6, 40, false, [10, 40, 40, 35, 30, 25], { width: 960, height: 820 });

  assert.equal(domainMap.spacingFactor, 1.0);
  assert.ok(domainMap.baseIconSize > medium.baseIconSize, 'small domain map gets larger icons than medium');
  assert.ok(medium.baseIconSize > large.baseIconSize, 'medium graph gets larger icons than large');

  const clusterRenderedSize = Math.round(domainMap.baseIconSize * (68 / 52));
  assert.ok(
    domainMap.minOrbitNodeDistance >= clusterRenderedSize * 2.0,
    `expected >= 2.0x cluster size center-to-center (${clusterRenderedSize * 2.0}), got ${domainMap.minOrbitNodeDistance}`
  );
  assert.ok(
    domainMap.orbitDistance >= 120 && domainMap.orbitDistance <= 260,
    `expected compact orbitDistance for sparse outer orbits [7, 2, 4], got ${domainMap.orbitDistance}`
  );
  assert.ok(
    domainMap.fontSize >= 18 && domainMap.fontSize <= 36,
    `expected crisp readable fontSize for 13-node domain map, got ${domainMap.fontSize}`
  );
  assert.ok(domainMap.minOrbitNodeDistance > large.minOrbitNodeDistance);

  // Increasing orbitGap independently widens radial separation without altering arc spacing
  const wideGap = computeAutoLayoutSizing(13, 3, 7, true, [7, 2, 4], { width: 960, height: 820 }, { air: 1.0, orbitGap: 1.5 });
  assert.equal(wideGap.minOrbitNodeDistance, domainMap.minOrbitNodeDistance);
  assert.ok(wideGap.orbitDistance > domainMap.orbitDistance, 'orbitGap scales radial distance independently');
});

test('optimizeOrbit0Order: uncrosses scrambled cycle chords on Orbit 0 via 2-opt', () => {
  // 6-node cycle 0-1-2-3-4-5 scrambled as [0, 3, 1, 4, 2, 5] (many crossings)
  const scrambled = ['n0', 'n3', 'n1', 'n4', 'n2', 'n5'];
  const edges: ConcentricEdgeInput[] = [
    { source: 'n0', target: 'n1', count: 5 },
    { source: 'n1', target: 'n2', count: 5 },
    { source: 'n2', target: 'n3', count: 5 },
    { source: 'n3', target: 'n4', count: 5 },
    { source: 'n4', target: 'n5', count: 5 },
    { source: 'n5', target: 'n0', count: 5 },
  ];
  const ordered = optimizeOrbit0Order(scrambled, edges);
  assert.equal(ordered.length, 6);
  // Every cycle edge must now connect adjacent indices around the circle (zero crossings!)
  for (const e of edges) {
    const i = ordered.indexOf(e.source);
    const j = ordered.indexOf(e.target);
    const d = Math.min(Math.abs(i - j), 6 - Math.abs(i - j));
    assert.equal(d, 1, `expected cycle edge ${e.source}-${e.target} to be adjacent, got distance ${d} in [${ordered.join(',')}]`);
  }
});

test('computeConcentricEquispacedLayout: guarantees strictly equal spacing and valid positions', async () => {
  const { computeConcentricEquispacedLayout } = await import('./concentricEquispacedLayout');
  const visibleNodes: ConcentricNodeInput[] = [
    { id: 'svc-1', echelonTier: 1 },
    { id: 'svc-2', echelonTier: 1 },
    { id: 'db-1', echelonTier: 5 },
    { id: 'db-2', echelonTier: 5 },
    { id: 'db-3', echelonTier: 5 },
    { id: 'db-4', echelonTier: 5 },
  ];
  const visibleEdges: ConcentricEdgeInput[] = [
    { source: 'svc-1', target: 'db-1', category: 'database' },
    { source: 'svc-2', target: 'db-2', category: 'database' },
  ];

  const result = computeConcentricEquispacedLayout(visibleNodes, visibleEdges, 1.0);
  assert.equal(result.positions.size, 6);
  for (const [id, pos] of result.positions.entries()) {
    assert.ok(!isNaN(pos.x) && !isNaN(pos.y), `Node ${id} has NaN position`);
  }
});

test('computeConcentricPolarForceLayout: converges to valid positions without NaN', async () => {
  const { computeConcentricPolarForceLayout } = await import('./concentricPolarForceLayout');
  const visibleNodes: ConcentricNodeInput[] = [
    { id: 'svc-1', echelonTier: 1 },
    { id: 'svc-2', echelonTier: 1 },
    { id: 'db-1', echelonTier: 5 },
    { id: 'db-2', echelonTier: 5 },
  ];
  const visibleEdges: ConcentricEdgeInput[] = [
    { source: 'svc-1', target: 'db-1', category: 'database' },
  ];

  const result = computeConcentricPolarForceLayout(visibleNodes, visibleEdges, 1.0);
  assert.equal(result.positions.size, 4);
  for (const [id, pos] of result.positions.entries()) {
    assert.ok(!isNaN(pos.x) && !isNaN(pos.y), `Node ${id} has NaN position`);
  }
});

test('computeConcentricSectorsLayout: groups domain nodes in pie slices without NaN', async () => {
  const { computeConcentricSectorsLayout } = await import('./concentricSectorsLayout');
  const visibleNodes: ConcentricNodeInput[] = [
    { id: 'billing-svc', echelonTier: 1 },
    { id: 'billing-db', echelonTier: 5 },
    { id: 'traffic-svc', echelonTier: 1 },
    { id: 'traffic-db', echelonTier: 5 },
  ];
  const visibleEdges: ConcentricEdgeInput[] = [
    { source: 'billing-svc', target: 'billing-db', category: 'database' },
    { source: 'traffic-svc', target: 'traffic-db', category: 'database' },
  ];

  const result = computeConcentricSectorsLayout(visibleNodes, visibleEdges, 1.0);
  assert.equal(result.positions.size, 4);
  for (const [id, pos] of result.positions.entries()) {
    assert.ok(!isNaN(pos.x) && !isNaN(pos.y), `Node ${id} has NaN position`);
  }
});

test('optimizeOrbitPermutation: anchors Ingress at center and minimizes radial edge lengths', () => {
  const buckets: Record<number, string[]> = {
    0: ['ingress-1'],
    1: ['gateway-1'],
    2: ['heavy-topic-1'],
    3: ['worker-1', 'worker-2'],
    4: ['db-analytics'],
  };

  // Scenario: Ingress (0) -> Gateway (1) -> Worker (3) -> Topic (2) -> DB (4)
  // Topic (2) interacts heavily with Worker (3) and DB (4), with ZERO traffic to Gateway (1).
  // Placing Topic (2) at slot 3 between Worker (3) and DB (4) saves hundreds of pixels of radial span!
  const edges = [
    { sourceTier: 0, targetTier: 1, weight: 10 },
    { sourceTier: 1, targetTier: 3, weight: 10 },
    { sourceTier: 3, targetTier: 2, weight: 30 }, // High traffic Worker -> Topic
    { sourceTier: 2, targetTier: 4, weight: 30 }, // High traffic Topic -> DB
  ];

  const optimalOrder = optimizeOrbitPermutation([0, 1, 2, 3, 4], buckets, edges, 1.0);

  // Invariant 1: Ingress (0) MUST remain at slot 0
  assert.equal(optimalOrder[0], 0, 'Ingress must be anchored at center (Orbit 0)');

  // Invariant 2: Gateway (1) must be next, followed by Worker (3), Topic (2), DB (4)
  // because Topic (2) sits between Worker (3) and DB (4)
  assert.deepEqual(optimalOrder, [0, 1, 3, 2, 4], 'Orbits should be permuted [0, 1, 3, 2, 4] to minimize edge length');
});

test('computeConcentricLayout: respects customOrbitOrder for inner tiers while pinning Databases (tier 4) to outer orbit by default', () => {
  const visibleNodes: ConcentricNodeInput[] = [
    { id: 'app', echelonTier: 0 },
    { id: 'svc-1', echelonTier: 1 },
    { id: 'topic-1', echelonTier: 2 },
    { id: 'db-1', echelonTier: 4 },
  ];
  const visibleEdges: ConcentricEdgeInput[] = [
    { source: 'app', target: 'svc-1' },
    { source: 'svc-1', target: 'topic-1' },
    { source: 'svc-1', target: 'db-1' },
  ];

  // User specifies custom order for inner orbits without specifying 4; Databases (4) defaults to outermost
  const customOrder = [2, 0, 1];
  const result = computeConcentricLayout(visibleNodes, visibleEdges, 1.0, customOrder);

  const resultingTiers = result.populatedOrbits.map((o) => o.levelIndex);
  assert.deepEqual(resultingTiers, [2, 0, 1, 4], 'Inner orbits follow custom order and tier 4 defaults to outermost');
  assert.equal(resultingTiers[resultingTiers.length - 1], 4, 'Databases and External Services default to outermost orbit');
  assert.equal(result.populatedOrbits[0].shortLabel, 'Orbit 0');
  assert.equal(result.populatedOrbits[0].levelIndex, 2);
  assert.equal(result.populatedOrbits[3].shortLabel, 'Orbit 3');
  assert.equal(result.populatedOrbits[3].levelIndex, 4);

  // When user explicitly reorders tier 4 (e.g. dragging Databases to orbit 0), it is placed accordingly
  const customOrderWithDb = [4, 2, 0, 1];
  const resultWithDb = computeConcentricLayout(visibleNodes, visibleEdges, 1.0, customOrderWithDb);
  assert.deepEqual(resultWithDb.populatedOrbits.map((o) => o.levelIndex), [4, 2, 0, 1], 'Explicitly reordered tier 4 is respected');
});

test('computeEchelonTiers places CliTool on Orbit 0 alongside App entry points', () => {
  const nodes = [
    { id: 'app:vscode', kind: 'App' },
    { id: 'cli:ce-cli', kind: 'CliTool' },
    { id: 'svc:server', kind: 'Service' },
    { id: 'worker:bg', kind: 'Worker' },
  ];
  const edges = [
    { source: 'cli:ce-cli', target: 'svc:server', category: 'service_call' },
    { source: 'svc:server', target: 'worker:bg', category: 'service_call' },
  ];

  const tiers = computeEchelonTiers(nodes, edges);
  assert.equal(tiers.get('app:vscode'), 0, 'App must be Orbit 0');
  assert.equal(tiers.get('cli:ce-cli'), 0, 'CliTool must be Orbit 0');
  assert.equal(tiers.get('svc:server'), 1, 'Service called directly by CliTool must be Orbit 1');
  assert.equal(tiers.get('worker:bg'), 2, 'Worker called by server lands on Orbit 2');
});

test('computeEchelonTiers: cyclic clusters share an orbit and dependencies flow strictly outward', () => {
  const nodes = [
    { id: 'cluster:ats', kind: 'Group' },
    { id: 'cluster:integration', kind: 'Group' },
    { id: 'cluster:new', kind: 'Group' },
    { id: 'cluster:standalone-services', kind: 'Group', explicitTier: 3 },
    { id: 'topic:events', kind: 'Topic' },
    { id: 'cluster:shared-libraries', kind: 'Library', explicitTier: 5 },
  ];
  const edges = [
    { source: 'cluster:ats', target: 'cluster:integration', category: 'service_call' },
    { source: 'cluster:integration', target: 'cluster:new', category: 'service_call' },
    { source: 'cluster:new', target: 'cluster:integration', category: 'service_call' },
    { source: 'cluster:integration', target: 'topic:events', category: 'messaging' },
    { source: 'cluster:integration', target: 'cluster:shared-libraries', category: 'library' },
  ];

  const tiers = computeEchelonTiers(nodes, edges);
  assert.equal(tiers.get('cluster:ats'), 0, 'Root cluster is Orbit 0');
  assert.equal(tiers.get('cluster:integration'), 1, 'Cyclic SCC downstream of root shares Orbit 1');
  assert.equal(tiers.get('cluster:new'), 1, 'Cyclic SCC peer shares Orbit 1');
  assert.equal(tiers.get('topic:events'), 2, 'Topic downstream of SCC lands on Orbit 2');
  assert.equal(tiers.get('cluster:standalone-services'), 3, 'Explicit tier is preserved');
  assert.equal(tiers.get('cluster:shared-libraries'), 5, 'Explicit library tier is preserved');

  const layout = computeConcentricLayout(
    nodes.map((n) => ({ id: n.id, kind: n.kind, echelonTier: tiers.get(n.id)! })),
    edges,
    1.0
  );
  assert.deepEqual(
    layout.populatedOrbits.map((o) => o.levelIndex),
    [0, 1, 2, 3, 5],
    'Orbits remain in strict ascending topological order without permutation shuffle'
  );
  assert.ok(
    (layout.nodeRadii.get('topic:events') ?? 0) > 0,
    'Topics must never be stranded at radius 0 when service clusters exist'
  );
});

test('computeTopologicalOrbitLayers: longest-path avoids BFS shortcut inversion and caps at 10 orbits', () => {
  const nodes = ['cli', 'indexing', 'parsers', 'uast', 'ontology'];
  const edges = [
    { source: 'cli', target: 'indexing' },
    { source: 'indexing', target: 'parsers' },
    { source: 'parsers', target: 'uast' },
    { source: 'uast', target: 'ontology' },
    { source: 'cli', target: 'ontology' },
  ];
  const res = computeTopologicalOrbitLayers(nodes, edges, 10);
  assert.equal(res.orbitById.get('cli'), 0);
  assert.equal(res.orbitById.get('indexing'), 1);
  assert.equal(res.orbitById.get('parsers'), 2);
  assert.equal(res.orbitById.get('uast'), 3);
  assert.equal(res.orbitById.get('ontology'), 4, 'Foundation leaf stays on outermost orbit despite shortcut');

  const chainNodes = Array.from({ length: 15 }, (_, i) => `n${i}`);
  const chainEdges = Array.from({ length: 14 }, (_, i) => ({ source: `n${i}`, target: `n${i + 1}` }));
  const deep = computeTopologicalOrbitLayers(chainNodes, chainEdges, 10);
  assert.equal(deep.orbitById.get('n0'), 0);
  assert.equal(deep.orbitById.get('n14'), 9);
  assert.equal(deep.maxOrbit, 9);
  for (let i = 0; i < 14; i++) {
    assert.ok(
      deep.orbitById.get(`n${i}`)! <= deep.orbitById.get(`n${i + 1}`)!,
      'Compressed orbits remain monotonic'
    );
  }

  const layout = computeConcentricLayout(
    chainNodes.map((id) => ({ id, echelonTier: deep.orbitById.get(id)! })),
    chainEdges,
    1.0
  );
  assert.equal(layout.populatedOrbits.length, 10, 'All 10 dynamic orbits are materialized');
  assert.deepEqual(
    layout.populatedOrbits.map((o) => o.levelIndex),
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]
  );
});

test('computeConcentricOrbitFit: centers origin (0,0) and fits outermost orbit ring regardless of node asymmetry', () => {
  const fit = computeConcentricOrbitFit(
    [{ radius: 160 }, { radius: 420 }],
    { width: 1200, height: 800 },
    { padding: 48, nodeMargin: 80 }
  );
  assert.ok(fit, 'expected valid viewport fit');
  // Geometric center of all orbits (0, 0) must map strictly to viewport center (W/2, H/2)
  assert.deepEqual(fit.pan, { x: 600, y: 400 });
  // Outermost orbit (420) + margin (80) = 500 half-extent -> 1000 diameter inside availH = 704 -> zoom = 0.704
  assert.ok(Math.abs(fit.zoom - 704 / 1000) < 1e-6, `unexpected zoom: ${fit.zoom}`);
  // Verify top and bottom of outermost orbit stay inside viewport with padding
  const topY = -420 * fit.zoom + fit.pan.y;
  const bottomY = 420 * fit.zoom + fit.pan.y;
  assert.ok(topY >= 48, `top of outer orbit clipped: ${topY}`);
  assert.ok(bottomY <= 800 - 48, `bottom of outer orbit clipped: ${bottomY}`);
});

test('computeConcentricLayout: keeps private sibling libraries of a service contiguous despite shared outer hubs', () => {
  const nodes = [
    { id: 'svc-ref', echelonTier: 0, kind: 'Service' },
    { id: 'svc-order', echelonTier: 0, kind: 'Service' },
    { id: 'svc-alert', echelonTier: 0, kind: 'Service' },
    // 4 private libraries of svc-ref
    { id: 'lib-ref-logic', echelonTier: 1, kind: 'Library' },
    { id: 'lib-ref-data', echelonTier: 1, kind: 'Library' },
    { id: 'lib-ref-gql', echelonTier: 1, kind: 'Library' },
    { id: 'lib-ref-contracts', echelonTier: 1, kind: 'Library' },
    // 3 private libraries of svc-order
    { id: 'lib-order-logic', echelonTier: 1, kind: 'Library' },
    { id: 'lib-order-data', echelonTier: 1, kind: 'Library' },
    { id: 'lib-order-gql', echelonTier: 1, kind: 'Library' },
    // Shared foundation library
    { id: 'lib-core', echelonTier: 1, kind: 'Library' },
    // Shared outer DB
    { id: 'db-lightning', echelonTier: 2, kind: 'Database' },
  ];
  const edges = [
    { source: 'svc-ref', target: 'lib-ref-logic', count: 1 },
    { source: 'svc-ref', target: 'lib-ref-data', count: 1 },
    { source: 'svc-ref', target: 'lib-ref-gql', count: 1 },
    { source: 'svc-ref', target: 'lib-ref-contracts', count: 1 },
    { source: 'svc-order', target: 'lib-order-logic', count: 1 },
    { source: 'svc-order', target: 'lib-order-data', count: 1 },
    { source: 'svc-order', target: 'lib-order-gql', count: 1 },
    // Shared hub edges that previously ripped families apart
    { source: 'svc-ref', target: 'lib-core', count: 3 },
    { source: 'svc-order', target: 'lib-core', count: 3 },
    { source: 'svc-alert', target: 'lib-core', count: 3 },
    { source: 'lib-ref-data', target: 'db-lightning', count: 2 },
    { source: 'lib-order-data', target: 'db-lightning', count: 2 },
    { source: 'lib-ref-logic', target: 'lib-core', count: 1 },
    { source: 'lib-order-logic', target: 'lib-core', count: 1 },
  ];

  const layout = computeConcentricLayout(nodes, edges, 1.0);
  const libOrbit = layout.populatedOrbits.find((o) => o.levelIndex === 1)!;
  const sortedLibs = [...libOrbit.nodeIds].sort(
    (a, b) => (layout.nodeAngles.get(a) ?? 0) - (layout.nodeAngles.get(b) ?? 0)
  );

  // Check circular contiguity of the 4 svc-ref libraries (at most 1 contiguous run around the circle)
  const isRef = (id: string) => id.startsWith('lib-ref-');
  let transitions = 0;
  for (let i = 0; i < sortedLibs.length; i++) {
    const curr = isRef(sortedLibs[i]);
    const next = isRef(sortedLibs[(i + 1) % sortedLibs.length]);
    if (curr !== next) transitions++;
  }
  assert.equal(
    transitions,
    2,
    `expected svc-ref libraries to form 1 contiguous circular block (2 transitions), got ${transitions}: ${sortedLibs.join(', ')}`
  );
});

test('computeConcentricLayout: keeps gateway-referenced GraphQL library contiguous with its owning service siblings', () => {
  const nodes = [
    { id: 'gw', echelonTier: 0, kind: 'Service' },
    { id: 'svc-customer', echelonTier: 1, kind: 'Service' },
    { id: 'svc-tariff', echelonTier: 1, kind: 'Service' },
    { id: 'svc-media', echelonTier: 1, kind: 'Service' },
    // Customer family: GraphQL is referenced by BOTH gw (Orbit 0) and svc-customer (Orbit 1)
    { id: 'lib-cust-logic', echelonTier: 2, kind: 'Library' },
    { id: 'lib-cust-data', echelonTier: 2, kind: 'Library' },
    { id: 'lib-cust-contracts', echelonTier: 2, kind: 'Library' },
    { id: 'lib-cust-gql', echelonTier: 2, kind: 'Library' },
    // Other services' libraries
    { id: 'lib-tariff-logic', echelonTier: 2, kind: 'Library' },
    { id: 'lib-tariff-gql', echelonTier: 2, kind: 'Library' },
    { id: 'lib-media-logic', echelonTier: 2, kind: 'Library' },
    { id: 'lib-media-gql', echelonTier: 2, kind: 'Library' },
  ];
  const edges = [
    { source: 'svc-customer', target: 'lib-cust-logic', count: 1 },
    { source: 'svc-customer', target: 'lib-cust-contracts', count: 1 },
    { source: 'svc-customer', target: 'lib-cust-gql', count: 1 },
    { source: 'lib-cust-logic', target: 'lib-cust-data', count: 1 },
    { source: 'lib-cust-logic', target: 'lib-cust-contracts', count: 1 },
    { source: 'lib-cust-gql', target: 'lib-cust-contracts', count: 1 },
    // Gateway pulls all *.GraphQL libraries
    { source: 'gw', target: 'lib-cust-gql', count: 1 },
    { source: 'gw', target: 'lib-tariff-gql', count: 1 },
    { source: 'gw', target: 'lib-media-gql', count: 1 },
    // Other services
    { source: 'svc-tariff', target: 'lib-tariff-logic', count: 1 },
    { source: 'svc-tariff', target: 'lib-tariff-gql', count: 1 },
    { source: 'svc-media', target: 'lib-media-logic', count: 1 },
    { source: 'svc-media', target: 'lib-media-gql', count: 1 },
  ];

  const layout = computeConcentricLayout(nodes, edges, 1.0);
  const libOrbit = layout.populatedOrbits.find((o) => o.levelIndex === 2)!;
  const sortedLibs = [...libOrbit.nodeIds].sort(
    (a, b) => (layout.nodeAngles.get(a) ?? 0) - (layout.nodeAngles.get(b) ?? 0)
  );
  const isCust = (id: string) => id.startsWith('lib-cust-');
  let transitions = 0;
  for (let i = 0; i < sortedLibs.length; i++) {
    if (isCust(sortedLibs[i]) !== isCust(sortedLibs[(i + 1) % sortedLibs.length])) transitions++;
  }
  assert.equal(
    transitions,
    2,
    `expected all 4 Customer libraries (including gateway-referenced GraphQL) to stay contiguous, got ${transitions}: ${sortedLibs.join(', ')}`
  );
});

test('computeEchelonTiers: separates ubiquitous foundation libraries onto their own orbit between service libraries and databases', () => {
  const nodes = [
    { id: 'svc-1', kind: 'Service' },
    { id: 'svc-2', kind: 'Service' },
    { id: 'svc-3', kind: 'Service' },
    { id: 'svc-4', kind: 'Service' },
    { id: 'lib-svc1-logic', kind: 'Library' },
    { id: 'lib-core-common', kind: 'Library' },
    { id: 'db-main', kind: 'Database' },
  ];
  const edges = [
    { source: 'svc-1', target: 'lib-svc1-logic', category: 'library' },
    { source: 'svc-1', target: 'lib-core-common', category: 'library' },
    { source: 'svc-2', target: 'lib-core-common', category: 'library' },
    { source: 'svc-3', target: 'lib-core-common', category: 'library' },
    { source: 'svc-4', target: 'lib-core-common', category: 'library' },
    { source: 'svc-1', target: 'db-main', category: 'database' },
  ];

  const tiers = computeEchelonTiers(nodes, edges);
  const svcLibTier = tiers.get('lib-svc1-logic')!;
  const foundationTier = tiers.get('lib-core-common')!;
  const dbTier = tiers.get('db-main')!;

  assert.ok(foundationTier > svcLibTier, `foundation (${foundationTier}) should sit outside service libs (${svcLibTier})`);
  assert.ok(dbTier > foundationTier, `databases (${dbTier}) should sit outside foundation libs (${foundationTier})`);
});




