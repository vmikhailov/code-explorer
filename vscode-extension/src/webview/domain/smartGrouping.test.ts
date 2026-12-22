import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import type { SelectedNodeDetail, CustomNodeGroup, EntityKind } from './types';
import {
  extractNamePrefix,
  extractFolderKey,
  computeSmartPartitions,
  getAvailableSmartKeys,
  resolveGroupMemberIds,
} from './smartGrouping';

function mkNode(
  id: string,
  name: string,
  kind: EntityKind,
  extra: Partial<SelectedNodeDetail> = {}
): SelectedNodeDetail {
  return {
    id,
    name,
    displayName: name,
    kind,
    displayTag: kind.slice(0, 3).toUpperCase(),
    bgColor: '#3b82f6',
    borderColor: '#1d4ed8',
    projects: [],
    inboundCallsCount: 0,
    outboundCallsCount: 0,
    dbCount: 0,
    messagingCount: 0,
    ...extra,
  };
}

test('smartGrouping: extractNamePrefix splits dotted namespaces and kebab-case services cleanly', () => {
  assert.equal(extractNamePrefix('Lightning.Services.Customer.Data', 2), 'Lightning.Services');
  assert.equal(extractNamePrefix('Lightning.Services.Customer.Data', 3), 'Lightning.Services.Customer');
  assert.equal(extractNamePrefix('Lightning.Services.Customer', 3), 'Lightning.Services.Customer');
  assert.equal(extractNamePrefix('genai-orch-agent-skills', 2), 'genai-orch');
  assert.equal(extractNamePrefix('StandaloneName', 2), null);
});

test('smartGrouping: extractFolderKey extracts repo/directory prefix at depth 1 and 2', () => {
  const n = mkNode('n1', 'Orders', 'Service', {
    primaryFilePath: 'services/orders/Orders.csproj',
  });
  assert.equal(extractFolderKey(n, 1), 'services');
  assert.equal(extractFolderKey(n, 2), 'services/orders');
});

test('smartGrouping: partitions dotted .NET vertical slices at depth 3 and respects scopeKinds', () => {
  const nodes: SelectedNodeDetail[] = [
    mkNode('s1', 'Lightning.Services.Customer', 'Service'),
    mkNode('l1', 'Lightning.Services.Customer.Data', 'Library'),
    mkNode('l2', 'Lightning.Services.Customer.Logic', 'Library'),
    mkNode('s2', 'Lightning.Services.Identity', 'Service'),
    mkNode('l3', 'Lightning.Services.Identity.Contracts', 'Library'),
    mkNode('db1', 'PostgreSQL.customer', 'Database', { framework: 'PostgreSQL' }),
    mkNode('db2', 'PostgreSQL.identity', 'Database', { framework: 'PostgreSQL' }),
    mkNode('db3', 'Redis.sessions', 'Database', { framework: 'Redis' }),
    mkNode('db4', 'Redis.cache', 'Database', { framework: 'Redis' }),
  ];

  const byPrefix = computeSmartPartitions(nodes, [], {
    key: 'prefix',
    depth: 3,
  });
  assert.equal(byPrefix.length, 2);
  assert.equal(byPrefix[0].label, 'Lightning.Services.Customer');
  assert.equal(byPrefix[0].nodeIds.length, 3);
  assert.equal(byPrefix[1].label, 'Lightning.Services.Identity');
  assert.equal(byPrefix[1].nodeIds.length, 2);

  // Scoped to Database by engine/framework
  const dbByEngine = computeSmartPartitions(nodes, [], {
    scopeKinds: ['Database'],
    key: 'framework',
  });
  assert.deepEqual(
    dbByEngine.map((b) => [b.label, b.nodeIds.length]),
    [
      ['PostgreSQL', 2],
      ['Redis', 2],
    ]
  );
});

test('smartGrouping: structural twins (Power Graph) groups same-kind nodes with identical neighbors without mixing isolated nodes', () => {
  const nodes: SelectedNodeDetail[] = [
    mkNode('s1', 'Accounting', 'Service'),
    mkNode('s2', 'Tariff', 'Service'),
    mkNode('s3', 'Notification', 'Service'),
    mkNode('s4', 'Order', 'Service'),
    mkNode('s5', 'Orphan1', 'Service'),
    mkNode('s6', 'Orphan2', 'Service'),
    mkNode('t1', 'IEvent [Topic]', 'Topic'),
    mkNode('t2', 'OrderCreated [Topic]', 'Topic'),
  ];
  const edges = [
    { source: 's1', target: 't1' },
    { source: 's2', target: 't1' },
    { source: 's3', target: 't1' },
    { source: 's4', target: 't1' },
    { source: 's4', target: 't2' },
  ];

  const twins = computeSmartPartitions(nodes, edges, { key: 'twins' });
  assert.equal(twins.length, 1);
  assert.deepEqual(twins[0].nodeIds, ['s1', 's3', 's2']); // sorted by displayName: Accounting, Notification, Tariff
  assert.equal(twins[0].label, 'Services → IEvent');
});

test('smartGrouping: connectivity and connected components partition graph structurally', () => {
  const nodes: SelectedNodeDetail[] = [
    mkNode('a1', 'GatewayA', 'Service'),
    mkNode('a2', 'ApiA', 'Service'),
    mkNode('b1', 'GatewayB', 'Service'),
    mkNode('b2', 'ApiB', 'Service'),
    mkNode('iso1', 'Unused1', 'Service'),
    mkNode('iso2', 'Unused2', 'Service'),
  ];
  const edges = [
    { source: 'a1', target: 'a2' },
    { source: 'b1', target: 'b2' },
  ];

  const conn = computeSmartPartitions(nodes, edges, { key: 'connectivity' });
  const byKey = new Map(conn.map((b) => [b.keyValue, b.nodeIds.length]));
  assert.equal(byKey.get('source'), 2);
  assert.equal(byKey.get('sink'), 2);
  assert.equal(byKey.get('isolated'), 2);

  const comps = computeSmartPartitions(nodes, edges, { key: 'component' });
  assert.equal(comps.length, 2);
  assert.equal(comps[0].nodeIds.length, 2);
  assert.equal(comps[1].nodeIds.length, 2);
});

test('smartGrouping: resolveGroupMemberIds supports manual, live query rules, and live partition rules', () => {
  const nodes: SelectedNodeDetail[] = [
    mkNode('l1', 'Orders.Contracts', 'Library', { language: 'csharp' }),
    mkNode('l2', 'Billing.Contracts', 'Library', { language: 'csharp' }),
    mkNode('l3', 'Billing.Data', 'Library', { language: 'csharp' }),
    mkNode('s1', 'WebApp', 'App', { language: 'typescript' }),
    mkNode('s2', 'AdminApp', 'App', { language: 'typescript' }),
  ];

  // 1. Manual group
  const manual: CustomNodeGroup = {
    id: 'm1',
    name: 'Manual',
    nodeIds: ['l1', 'missing-id'],
    collapsed: true,
  };
  assert.deepEqual(resolveGroupMemberIds(manual, nodes, []), ['l1']);

  // 2. Live query rule (*.Contracts) dynamically picks up all matching nodes
  const queryGroup: CustomNodeGroup = {
    id: 'q1',
    name: 'Contracts',
    nodeIds: ['l1'], // stale snapshot
    collapsed: true,
    rule: { query: '*.Contracts' },
  };
  assert.deepEqual(resolveGroupMemberIds(queryGroup, nodes, []), ['l1', 'l2']);

  // 3. Live partition rule (language = TypeScript)
  const partGroup: CustomNodeGroup = {
    id: 'p1',
    name: 'TypeScript',
    nodeIds: [],
    collapsed: true,
    rule: { key: 'language', keyValue: 'typescript' },
  };
  assert.deepEqual(resolveGroupMemberIds(partGroup, nodes, []), ['s2', 's1']); // AdminApp, WebApp
});

test('smartGrouping: getAvailableSmartKeys recommends deeper prefix when depth 2 collapses everything into 1 bucket', () => {
  const nodes: SelectedNodeDetail[] = [
    mkNode('a', 'Lightning.Services.Customer', 'Service'),
    mkNode('b', 'Lightning.Services.Customer.Data', 'Library'),
    mkNode('c', 'Lightning.Services.Order', 'Service'),
    mkNode('d', 'Lightning.Services.Order.Data', 'Library'),
  ];
  const opts = getAvailableSmartKeys(nodes, []);
  const prefixOpt = opts.find((o) => o.key === 'prefix')!;
  assert.equal(prefixOpt.recommendedDepth, 3);
  assert.equal(prefixOpt.bucketCount, 2);
});
