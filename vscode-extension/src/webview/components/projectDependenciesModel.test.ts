import test from 'node:test';
import assert from 'node:assert/strict';
import { GraphData } from '../../../../proto/types';
import { buildProjectDependenciesDisplayGraph } from './projectDependenciesModel';

function makeFixtureGraph(): GraphData {
  return {
    nodes: [
      { id: 'proj:vscode', kind: 'App', name: 'code-explorer-vscode', properties: { entity_kind: 'App' } },
      { id: 'proj:ce-cli', kind: 'CliTool', name: 'ce-cli', properties: { entity_kind: 'CliTool' } },
      { id: 'proj:ce-server', kind: 'Library', name: 'ce-server', properties: { entity_kind: 'Library' } },
      { id: 'proj:ce-indexing', kind: 'Library', name: 'ce-indexing', properties: { entity_kind: 'Library' } },
      { id: 'proj:ce-intent', kind: 'Library', name: 'ce-intent', properties: { entity_kind: 'Library' } },
      { id: 'proj:ce-ontology', kind: 'Library', name: 'ce-ontology', properties: { entity_kind: 'Library' } },
      { id: 'proj:ce-parser-rust', kind: 'Library', name: 'ce-parser-rust', properties: { entity_kind: 'Library' } },
    ],
    edges: [
      {
        id: 'e1',
        source: 'proj:ce-cli',
        target: 'proj:ce-server',
        kind: 'DEPENDS_ON',
        category: 'library',
        properties: { direct_call_count: '19', type_ref_count: '3' },
      },
      {
        id: 'e2',
        source: 'proj:ce-cli',
        target: 'proj:ce-indexing',
        kind: 'DEPENDS_ON',
        category: 'library',
        properties: { direct_call_count: '12', type_ref_count: '2' },
      },
      {
        id: 'e3',
        source: 'proj:ce-cli',
        target: 'proj:ce-intent',
        kind: 'DEPENDS_ON',
        category: 'library',
        properties: { direct_call_count: '2', type_ref_count: '0' },
      },
      {
        id: 'e4',
        source: 'proj:ce-cli',
        target: 'proj:ce-parser-rust',
        kind: 'DEPENDS_ON',
        category: 'library',
        properties: { direct_call_count: '0', type_ref_count: '0' },
      },
      {
        id: 'e5',
        source: 'proj:ce-indexing',
        target: 'proj:ce-ontology',
        kind: 'DEPENDS_ON',
        category: 'library',
        properties: { direct_call_count: '0', type_ref_count: '24' },
      },
    ],
    metadata: {
      view: 'project-dependencies',
      call_edges_json: JSON.stringify([
        { source: 'proj:ce-cli', target: 'proj:ce-server', callCount: 19, typeRefCount: 3 },
        { source: 'proj:ce-cli', target: 'proj:ce-indexing', callCount: 12, typeRefCount: 2 },
        { source: 'proj:ce-cli', target: 'proj:ce-intent', callCount: 2, typeRefCount: 0 },
        { source: 'proj:ce-indexing', target: 'proj:ce-ontology', callCount: 0, typeRefCount: 24 },
      ]),
    },
  };
}

test('Calls mode places CliTool on Orbit 0, excludes 0-call parser wiring, and respects minCalls tolerance', () => {
  const base = makeFixtureGraph();
  const res = buildProjectDependenciesDisplayGraph(base, {
    edgeMode: 'calls',
    minCalls: 5,
    includeTypeRefs: false,
    hideIsolated: true,
    hideWiringOnly: false,
    hideTests: false,
    cyclesOnly: false,
  });

  const nodes = res.graph?.nodes ?? [];
  const edges = res.graph?.edges ?? [];
  const byName = new Map(nodes.map((n) => [n.name, n]));

  assert.equal(byName.get('ce-cli')?.properties?.tier, '0', 'ce-cli must be on Orbit 0');
  assert.equal(byName.get('ce-server')?.properties?.tier, '1', 'ce-server (19 calls) must be on Orbit 1');
  assert.equal(byName.get('ce-indexing')?.properties?.tier, '1', 'ce-indexing (12 calls) must be on Orbit 1');
  assert.equal(byName.has('ce-intent'), false, 'ce-intent (2 calls < 5) must be filtered out when hideIsolated=true');
  assert.equal(byName.has('ce-parser-rust'), false, '0-call wiring parser must be excluded in Calls mode');
  assert.equal(byName.has('ce-ontology'), false, '0-call type-only crate excluded unless includeTypeRefs=true');
  assert.equal(edges.length, 2);
  assert.equal(res.totalCallsSum, 31);
});

test('Calls mode with includeTypeRefs adds USES_TYPE weight and places 2-hop target on Orbit 2', () => {
  const base = makeFixtureGraph();
  const res = buildProjectDependenciesDisplayGraph(base, {
    edgeMode: 'calls',
    minCalls: 5,
    includeTypeRefs: true,
    hideIsolated: true,
    hideWiringOnly: false,
    hideTests: false,
    cyclesOnly: false,
  });

  const nodes = res.graph?.nodes ?? [];
  const byName = new Map(nodes.map((n) => [n.name, n]));
  assert.equal(byName.get('ce-ontology')?.properties?.tier, '2', '2-hop type target ce-ontology must be on Orbit 2');
});

test('Manifest mode marks 0-call edges as wiring_only and optionally hides them', () => {
  const base = makeFixtureGraph();
  const shown = buildProjectDependenciesDisplayGraph(base, {
    edgeMode: 'manifest',
    minCalls: 1,
    includeTypeRefs: false,
    hideIsolated: false,
    hideWiringOnly: false,
    hideTests: false,
    cyclesOnly: false,
  });
  assert.equal(shown.wiringOnlyCount, 1);
  const parserEdge = shown.graph?.edges?.find((e) => e.target === 'proj:ce-parser-rust');
  assert.equal(parserEdge?.properties?.wiring_only, 'true');

  const hidden = buildProjectDependenciesDisplayGraph(base, {
    edgeMode: 'manifest',
    minCalls: 1,
    includeTypeRefs: false,
    hideIsolated: false,
    hideWiringOnly: true,
    hideTests: false,
    cyclesOnly: false,
  });
  assert.equal(
    hidden.graph?.edges?.some((e) => e.target === 'proj:ce-parser-rust'),
    false,
    'hideWiringOnly must omit 0-call manifest edges'
  );
});
