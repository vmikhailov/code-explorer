import assert from 'node:assert/strict';
import {
  classifyClusterCrumbKind,
  computeNavVisibility,
  jumpToBreadcrumb,
  popBreadcrumb,
  pushClusterBreadcrumb,
  pushEgoBreadcrumb,
  setTopEgoHops,
  type NavBreadcrumbEntry,
} from './navBreadcrumbs';

function testBreadcrumbStackTransitions() {
  assert.equal(classifyClusterCrumbKind('domain:billing', 'DomainCluster'), 'domain');
  assert.equal(classifyClusterCrumbKind('shared:databases', 'SharedInfra'), 'shared');
  assert.equal(classifyClusterCrumbKind('c0-sub1'), 'subcluster');

  // 1. Push domain -> subcluster -> ego
  const t1 = pushClusterBreadcrumb([], {
    mode: 'cluster',
    clusterId: 'domain:billing',
    label: 'Billing',
    kind: 'domain',
    wasAlreadyExpanded: false,
    extraIds: [],
  });
  assert.equal(t1.nextStack.length, 1);
  assert.deepEqual(t1.poppedClustersToCollapse, []);

  const t2 = pushClusterBreadcrumb(t1.nextStack, {
    mode: 'cluster',
    clusterId: 'domain:billing-sub0',
    label: 'Billing Workers',
    kind: 'subcluster',
    wasAlreadyExpanded: false,
    extraIds: [],
  });
  assert.equal(t2.nextStack.length, 2);

  const s3 = pushEgoBreadcrumb(t2.nextStack, {
    mode: 'ego',
    anchorId: 'svc:invoice-worker',
    label: 'invoice-worker',
    hops: 1,
    extraIds: [],
  });
  assert.equal(s3.length, 3);

  // Focusing another service replaces top ego instead of nesting endlessly
  const s3b = pushEgoBreadcrumb(s3, {
    mode: 'ego',
    anchorId: 'svc:tax-worker',
    label: 'tax-worker',
    hops: 1,
    extraIds: [],
  });
  assert.equal(s3b.length, 3);
  assert.equal(s3b[2].mode === 'ego' ? s3b[2].anchorId : '', 'svc:tax-worker');

  const s3c = setTopEgoHops(s3b, 2);
  assert.equal(s3c[2].mode === 'ego' ? s3c[2].hops : 0, 2);

  // 2. Pop one level (Esc) returns to subcluster without collapsing parent clusters
  const popped1 = popBreadcrumb(s3c);
  assert.equal(popped1.nextStack.length, 2);
  assert.deepEqual(popped1.poppedClustersToCollapse, []);

  // 3. Jump directly to root (`All`, index -1) collapses both non-pre-expanded clusters in reverse order
  const toRoot = jumpToBreadcrumb(popped1.nextStack, -1);
  assert.equal(toRoot.nextStack.length, 0);
  assert.deepEqual(toRoot.poppedClustersToCollapse, ['domain:billing-sub0', 'domain:billing']);

  // 4. Switching to a sibling top-level domain collapses the previous domain cleanly
  const sibling = pushClusterBreadcrumb(t1.nextStack, {
    mode: 'cluster',
    clusterId: 'domain:ad-hub',
    label: 'Ad Hub',
    kind: 'domain',
    wasAlreadyExpanded: false,
    extraIds: [],
  });
  assert.equal(sibling.nextStack.length, 1);
  assert.equal(sibling.nextStack[0].mode === 'cluster' ? sibling.nextStack[0].clusterId : '', 'domain:ad-hub');
  assert.deepEqual(sibling.poppedClustersToCollapse, ['domain:billing']);
}

function testClusterVisibilityAndShowExternals() {
  const entry: NavBreadcrumbEntry = {
    mode: 'cluster',
    clusterId: 'domain:billing',
    label: 'Billing',
    kind: 'domain',
    wasAlreadyExpanded: false,
    extraIds: [],
  };
  const nodeIds = [
    'svc:bill-api',
    'db:bill-private',
    'db:pg-shared',
    'cluster:domain:ad-hub',
    'cluster:domain:unrelated',
  ];
  const nodeParentClusterMap = new Map<string, string>([
    ['svc:bill-api', 'domain:billing'],
    ['db:bill-private', 'domain:billing'],
  ]);
  const nodeSelfClusterMap = new Map<string, string>([
    ['cluster:domain:ad-hub', 'domain:ad-hub'],
    ['cluster:domain:unrelated', 'domain:unrelated'],
  ]);
  const adjacency = new Map<string, Set<string>>([
    ['svc:bill-api', new Set(['db:bill-private', 'db:pg-shared', 'cluster:domain:ad-hub'])],
    ['db:bill-private', new Set(['svc:bill-api'])],
    ['db:pg-shared', new Set(['svc:bill-api'])],
    ['cluster:domain:ad-hub', new Set(['svc:bill-api'])],
  ]);

  // Show Externals = OFF: only internal members visible, yet externalPortalCount = 2
  const hiddenExt = computeNavVisibility({
    entry,
    nodeIds,
    nodeParentClusterMap,
    nodeSelfClusterMap,
    adjacency,
    showExternals: false,
  });
  assert.deepEqual([...hiddenExt.allowedIds].sort(), ['db:bill-private', 'svc:bill-api']);
  assert.equal(hiddenExt.externalPortalCount, 2);
  assert.equal(hiddenExt.externalPortalIds.size, 0);

  // Show Externals = ON: internal + 1-hop external portals visible & tagged as externalPortalIds
  const shownExt = computeNavVisibility({
    entry,
    nodeIds,
    nodeParentClusterMap,
    nodeSelfClusterMap,
    adjacency,
    showExternals: true,
  });
  assert.deepEqual([...shownExt.allowedIds].sort(), [
    'cluster:domain:ad-hub',
    'db:bill-private',
    'db:pg-shared',
    'svc:bill-api',
  ]);
  assert.deepEqual([...shownExt.externalPortalIds].sort(), [
    'cluster:domain:ad-hub',
    'db:pg-shared',
  ]);
  assert.equal(shownExt.externalPortalCount, 2);
}

testBreadcrumbStackTransitions();
testClusterVisibilityAndShowExternals();
console.log('navBreadcrumbs.test.ts passed');
