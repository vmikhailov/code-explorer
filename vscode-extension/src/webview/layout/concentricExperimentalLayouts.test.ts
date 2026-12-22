import test from 'node:test';
import assert from 'node:assert/strict';
import {
  computeConcentricGravityLayout,
  computeConcentricOnionLayout,
  computeConcentricCentralityLayout,
  computeConcentricBackboneLayout,
} from './concentricExperimentalLayouts';
import type { ConcentricNodeInput, ConcentricEdgeInput } from './concentricLayout';

const BLUEYONDER_BY_ROLE_NODES: ConcentricNodeInput[] = [
  { id: 'svc', echelonTier: 1, kind: 'Cluster', name: 'Services' },
  { id: 'app', echelonTier: 0, kind: 'Cluster', name: 'Apps' },
  { id: 'cli', echelonTier: 0, kind: 'Cluster', name: 'CLI Tools' },
  { id: 'wrk', echelonTier: 0, kind: 'Cluster', name: 'Workers' },
  { id: 'db', echelonTier: 1, kind: 'Cluster', name: 'Shared Databases' },
  { id: 'msg', echelonTier: 1, kind: 'Cluster', name: 'Shared Topics' },
  { id: 'iac', echelonTier: 1, kind: 'Cluster', name: 'Infrastructure / IaC' },
];

const BLUEYONDER_BY_ROLE_EDGES: ConcentricEdgeInput[] = [
  { source: 'app', target: 'svc', category: 'service_call', count: 12 },
  { source: 'cli', target: 'app', category: 'service_call', count: 4 },
  { source: 'cli', target: 'svc', category: 'service_call', count: 10 },
  { source: 'wrk', target: 'svc', category: 'service_call', count: 8 },
  { source: 'svc', target: 'db', category: 'database', count: 45 },
  { source: 'wrk', target: 'db', category: 'database', count: 14 },
  { source: 'cli', target: 'db', category: 'database', count: 9 },
  { source: 'svc', target: 'msg', category: 'messaging', count: 5 },
  { source: 'wrk', target: 'msg', category: 'messaging', count: 4 },
];

test('Gravity Core places Shared Databases dead-center (r=0) on BlueYonder By Role', () => {
  const res = computeConcentricGravityLayout(BLUEYONDER_BY_ROLE_NODES, BLUEYONDER_BY_ROLE_EDGES);

  // Core at (0, 0) is Shared Databases
  assert.deepEqual(res.positions.get('db'), { x: 0, y: 0 });
  assert.equal(res.nodeRadii.get('db'), 0);

  // Ring 1 contains all 4 compute clusters (Services, Workers, CLI Tools + bridged Apps)
  const ring1Radius = res.nodeRadii.get('svc') ?? 0;
  assert.ok(ring1Radius > 0, 'Services should sit on Ring 1');
  assert.equal(res.nodeRadii.get('wrk'), ring1Radius);
  assert.equal(res.nodeRadii.get('cli'), ring1Radius);
  assert.equal(res.nodeRadii.get('app'), ring1Radius);

  // Shared Topics (peripheral satellite) and IaC (isolated) sit strictly outside Ring 1
  assert.ok((res.nodeRadii.get('msg') ?? 0) > ring1Radius, 'Shared Topics should sit outside Ring 1');
  assert.ok((res.nodeRadii.get('iac') ?? 0) > ring1Radius, 'IaC should sit outside Ring 1');
});

test('Gravity Core places Event Bus at center on an Event-Driven architecture', () => {
  const nodes: ConcentricNodeInput[] = [
    { id: 'bus', echelonTier: 2, kind: 'Topic', name: 'Event Bus' },
    { id: 'orders', echelonTier: 1, kind: 'Service', name: 'Orders' },
    { id: 'billing', echelonTier: 1, kind: 'Service', name: 'Billing' },
    { id: 'shipping', echelonTier: 1, kind: 'Service', name: 'Shipping' },
    { id: 'notify', echelonTier: 1, kind: 'Worker', name: 'Notifier' },
    { id: 'web', echelonTier: 0, kind: 'App', name: 'Web App' },
  ];
  const edges: ConcentricEdgeInput[] = [
    { source: 'web', target: 'orders', count: 5 },
    { source: 'orders', target: 'bus', count: 20 },
    { source: 'billing', target: 'bus', count: 15 },
    { source: 'shipping', target: 'bus', count: 12 },
    { source: 'notify', target: 'bus', count: 10 },
  ];

  const res = computeConcentricGravityLayout(nodes, edges);
  assert.deepEqual(res.positions.get('bus'), { x: 0, y: 0 });
});

test('Onion places pure sinks in the inner ring and entrypoints on outer active ring, isolated outermost', () => {
  const res = computeConcentricOnionLayout(BLUEYONDER_BY_ROLE_NODES, BLUEYONDER_BY_ROLE_EDGES);

  const dbR = res.nodeRadii.get('db') ?? -1;
  const msgR = res.nodeRadii.get('msg') ?? -1;
  const svcR = res.nodeRadii.get('svc') ?? -1;
  const cliR = res.nodeRadii.get('cli') ?? -1;
  const iacR = res.nodeRadii.get('iac') ?? -1;

  assert.equal(dbR, msgR, 'Pure sinks (db, msg) share innermost Onion core');
  assert.ok(svcR > dbR, 'Services wrap around sinks');
  assert.ok(cliR > svcR, 'CLI Tools sit outward from Services');
  assert.ok(iacR > cliR, 'Isolated IaC sits on the outermost ring, never in Core');
});

test('Centrality Rings and Radial Backbone assign finite positions to every node without NaN', () => {
  for (const fn of [computeConcentricCentralityLayout, computeConcentricBackboneLayout]) {
    const res = fn(BLUEYONDER_BY_ROLE_NODES, BLUEYONDER_BY_ROLE_EDGES);
    assert.equal(res.positions.size, BLUEYONDER_BY_ROLE_NODES.length);
    for (const n of BLUEYONDER_BY_ROLE_NODES) {
      const p = res.positions.get(n.id);
      assert.ok(p && Number.isFinite(p.x) && Number.isFinite(p.y), `Valid coords for ${n.id}`);
    }
    assert.ok(res.guides.length >= 1, 'Produces at least one orbit guide');
  }
});
