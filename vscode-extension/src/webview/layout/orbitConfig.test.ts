import test from 'node:test';
import assert from 'node:assert/strict';
import {
  DEFAULT_ORBIT_CONFIG,
  effectiveOrbitTier,
  mergeOrbits,
  moveKindToOrbit,
  moveOrbit,
  orbitOrder,
  orbitRepresentative,
  orbitTitle,
  sanitizeOrbitConfig,
  splitOrbit,
  compactSparseOrbits,
  DEFAULT_SPARSE_ORBIT_MERGE_THRESHOLD,
} from './orbitConfig';
import { computeConcentricLayout } from './concentricLayout';

test('default order is Entry points, First, Messaging, Second, Databases, External & Libraries', () => {
  assert.deepEqual(DEFAULT_ORBIT_CONFIG.orbits, [[0], [1], [2], [3], [4], [5]]);
  assert.deepEqual(orbitOrder(DEFAULT_ORBIT_CONFIG), [0, 1, 2, 3, 4, 5]);
  assert.equal(orbitRepresentative(DEFAULT_ORBIT_CONFIG, 4), 4);
  assert.equal(orbitRepresentative(DEFAULT_ORBIT_CONFIG, 5), 5);
});

test('merging adjacent orbits produces one entry and one title', () => {
  const merged = mergeOrbits(DEFAULT_ORBIT_CONFIG, 1, 3);
  assert.deepEqual(merged.orbits, [[0], [1, 2, 3], [4], [5]]);
  assert.equal(effectiveOrbitTier(merged, 'Topic', 2), 1);
  assert.equal(orbitTitle([1, 2]).includes(' + '), true);
  assert.equal(orbitTitle([4, 5]), 'External Services & Libraries + Databases & Storage');
});

test('split restores single orbits and merge does not mutate its input', () => {
  const merged = mergeOrbits(DEFAULT_ORBIT_CONFIG, 1, 2);
  assert.deepEqual(DEFAULT_ORBIT_CONFIG.orbits, [[0], [1], [2], [3], [4], [5]]);
  assert.deepEqual(splitOrbit(merged, 1).orbits, [[0], [1], [2], [3], [4], [5]]);
});

test('manual reordering moves a merged orbit as a unit', () => {
  const merged = mergeOrbits(DEFAULT_ORBIT_CONFIG, 1, 2);
  const moved = moveOrbit(merged, 1, 3);
  assert.deepEqual(moved.orbits, [[0], [3], [4], [1, 2], [5]]);
  assert.deepEqual(orbitOrder(moved), [0, 3, 4, 1, 5]);
});

test('moving an entity kind overrides its tier and can be removed', () => {
  const moved = moveKindToOrbit(DEFAULT_ORBIT_CONFIG, 'Database', 3);
  assert.equal(effectiveOrbitTier(moved, 'Database', 4), 3);
  assert.equal(effectiveOrbitTier(moved, 'Service', 1), 1);
  assert.equal(effectiveOrbitTier(moveKindToOrbit(moved, 'Database', null), 'Database', 4), 4);
});

test('sanitize repairs invalid, duplicated and missing data', () => {
  assert.deepEqual(sanitizeOrbitConfig(null), DEFAULT_ORBIT_CONFIG);
  const repaired = sanitizeOrbitConfig({ orbits: [[2, 2, 12], 'x', [0]], kindTiers: { Topic: 'a', Queue: 1 } });
  assert.deepEqual(repaired.orbits, [[2], [0], [1], [3], [4], [5]]);
  assert.deepEqual(repaired.kindTiers, { Queue: 1 });
});

test('layout places merged tiers on a single shared ring', () => {
  const cfg = mergeOrbits(DEFAULT_ORBIT_CONFIG, 1, 2);
  const nodes = [
    { id: 'app', kind: 'App', echelonTier: 0 },
    { id: 'svc', kind: 'Service', echelonTier: 1 },
    { id: 'topic', kind: 'Topic', echelonTier: 2 },
    { id: 'db', kind: 'Database', echelonTier: 5 },
  ].map((n) => ({ ...n, echelonTier: effectiveOrbitTier(cfg, n.kind, n.echelonTier) }));
  const edges = [
    { source: 'app', target: 'svc', category: 'service_call' },
    { source: 'svc', target: 'topic', category: 'messaging' },
    { source: 'svc', target: 'db', category: 'database' },
  ];

  const result = computeConcentricLayout(nodes, edges, 1, orbitOrder(cfg));

  assert.equal(result.nodeRadii.get('svc'), result.nodeRadii.get('topic'));
  assert.deepEqual(
    result.populatedOrbits.map((o) => o.levelIndex),
    [0, 1, 5]
  );
});

test('without a custom order the layout keeps the fixed default order', () => {
  const nodes = [
    { id: 'app', kind: 'App', echelonTier: 0 },
    { id: 'svc', kind: 'Service', echelonTier: 1 },
    { id: 'topic', kind: 'Topic', echelonTier: 2 },
    { id: 'svc2', kind: 'Service', echelonTier: 3 },
    { id: 'db', kind: 'Database', echelonTier: 4 },
  ];
  const edges = [
    { source: 'app', target: 'svc2', category: 'service_call' },
    { source: 'svc2', target: 'db', category: 'database' },
    { source: 'svc', target: 'topic', category: 'messaging' },
  ];

  const result = computeConcentricLayout(nodes, edges, 1, orbitOrder(DEFAULT_ORBIT_CONFIG));

  assert.deepEqual(
    result.populatedOrbits.map((o) => o.levelIndex),
    [0, 1, 2, 3, 4]
  );
});

test('compactSparseOrbits: merges sparse outer infra rings without swallowing dense domain ring or empty tiers', () => {
  // Mirrors ATS domain overview: 8 domains on tier 0, 1 shared topic on tier 2, 1 external group on tier 4, 1 shared DB group on tier 5
  const nodes = [
    ...Array.from({ length: 8 }, () => ({ kind: 'Group', echelonTier: 0 })),
    { kind: 'Topic', echelonTier: 2 },
    { kind: 'ExternalService', echelonTier: 4 },
    { kind: 'Database', echelonTier: 5 },
  ];

  const compacted = compactSparseOrbits(DEFAULT_ORBIT_CONFIG, nodes, DEFAULT_SPARSE_ORBIT_MERGE_THRESHOLD);
  const populatedGroups = compacted.orbits
    .map((tiers) => ({
      tiers,
      count: nodes.filter((n) => tiers.includes(n.echelonTier)).length,
    }))
    .filter((g) => g.count > 0);

  assert.deepEqual(populatedGroups, [
    { tiers: [0], count: 8 },
    { tiers: [2, 4, 5], count: 3 },
  ]);
  assert.equal(
    orbitTitle(populatedGroups[1].tiers),
    'Message Topics & Queues (Pub/Sub & RabbitMQ) + External Services & Libraries + Databases & Storage'
  );
});

test('compactSparseOrbits: preserves single-node center hub and merges sparse outer rings without fusing healthy rings', () => {
  // Mirrors Molnia root: 1 Gateway at center (tier 0), 5 domains (tier 1), 1 Core Platform (tier 2),
  // 2 outer nodes (Shared Topics + Cloud Infra on tier 3), 1 Shared Databases (tier 4).
  const nodes = [
    { kind: 'Group', echelonTier: 0 },
    ...Array.from({ length: 5 }, () => ({ kind: 'Group', echelonTier: 1 })),
    { kind: 'Group', echelonTier: 2 },
    { kind: 'Topic', echelonTier: 3 },
    { kind: 'Group', echelonTier: 3 },
    { kind: 'Database', echelonTier: 4 },
  ];

  const compacted = compactSparseOrbits(DEFAULT_ORBIT_CONFIG, nodes, 10);
  const populatedGroups = compacted.orbits
    .map((tiers) => ({
      tiers,
      count: nodes.filter((n) => tiers.includes(n.echelonTier)).length,
    }))
    .filter((g) => g.count > 0);

  assert.deepEqual(populatedGroups, [
    { tiers: [0], count: 1 },
    { tiers: [1], count: 5 },
    { tiers: [2, 3, 4], count: 4 },
  ]);
});

test('compactSparseOrbits: greedily merges sparsest adjacent pairs while keeping center hub intact', () => {
  const nodes = [
    { echelonTier: 0 },
    { echelonTier: 1 },
    { echelonTier: 1 },
    { echelonTier: 2 },
    { echelonTier: 2 },
    { echelonTier: 2 },
    { echelonTier: 3 },
    { echelonTier: 3 },
    { echelonTier: 4 },
    { echelonTier: 4 },
    { echelonTier: 4 },
    { echelonTier: 4 },
  ];

  const compacted = compactSparseOrbits(DEFAULT_ORBIT_CONFIG, nodes, 10);
  const populatedGroups = compacted.orbits
    .map((tiers) => ({
      tiers,
      count: nodes.filter((n) => tiers.includes(n.echelonTier)).length,
    }))
    .filter((g) => g.count > 0);

  assert.deepEqual(populatedGroups, [
    { tiers: [0], count: 1 },
    { tiers: [1, 2, 3], count: 7 },
    { tiers: [4], count: 4 },
  ]);
});

test('compactSparseOrbits: leaves dense orbits untouched when every adjacent pair exceeds 10 nodes', () => {
  const nodes = [
    ...Array.from({ length: 6 }, () => ({ echelonTier: 0 })),
    ...Array.from({ length: 6 }, () => ({ echelonTier: 1 })),
    ...Array.from({ length: 6 }, () => ({ echelonTier: 2 })),
  ];

  const compacted = compactSparseOrbits(DEFAULT_ORBIT_CONFIG, nodes, 10);
  const populatedTiers = compacted.orbits.filter((tiers) =>
    nodes.some((n) => tiers.includes(n.echelonTier))
  );
  assert.deepEqual(populatedTiers, [[0], [1], [2]]);
});

test('compactSparseOrbits: keeps dynamically appended high tiers (>5) sorted ascending regardless of node order', () => {
  // Database (tier 7) appears BEFORE Library (tier 6) in input; Databases must stay strictly outer.
  const nodes = [
    ...Array.from({ length: 6 }, () => ({ kind: 'Service', echelonTier: 0 })),
    ...Array.from({ length: 6 }, () => ({ kind: 'Database', echelonTier: 7 })),
    ...Array.from({ length: 6 }, () => ({ kind: 'Library', echelonTier: 6 })),
  ];

  const compacted = compactSparseOrbits(DEFAULT_ORBIT_CONFIG, nodes, 10);
  const populatedTiers = compacted.orbits.filter((tiers) =>
    nodes.some((n) => tiers.includes(n.echelonTier))
  );
  assert.deepEqual(populatedTiers, [[0], [6], [7]]);
});
