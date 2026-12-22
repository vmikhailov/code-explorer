import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  ENTITY_BADGES,
  getEntityBadgeMeta,
  getNodeBadgeSvgDataUri,
  NodeShape,
  resolveEntityKind,
} from './entityBadges';
import { BUNDLED_ONTOLOGY_SCHEMA } from './ontologyModel';
import { deriveVisibilityEntityTypes } from './components/DomainVisibilityPanel';
import { EntityKind, SelectedNodeDetail } from './types';

test('entityBadges: getEntityBadgeMeta maps all standard, L1-L5, and alias kinds with 3-shape grammar', () => {
  const cases: Array<{ kind: string; expectedCode: string; expectedBgColor: string; expectedShape: NodeShape }> = [
    { kind: 'Service', expectedCode: 'SVC', expectedBgColor: '#e53935', expectedShape: 'ellipse' },
    { kind: 'App', expectedCode: 'APP', expectedBgColor: '#0288d1', expectedShape: 'ellipse' },
    { kind: 'Ingress', expectedCode: 'APP', expectedBgColor: '#0288d1', expectedShape: 'ellipse' },
    { kind: 'FrontendApp', expectedCode: 'APP', expectedBgColor: '#0288d1', expectedShape: 'ellipse' },
    { kind: 'Worker', expectedCode: 'WRK', expectedBgColor: '#c026d3', expectedShape: 'ellipse' },
    { kind: 'CliTool', expectedCode: 'CLI', expectedBgColor: '#d97706', expectedShape: 'ellipse' },
    { kind: 'Type', expectedCode: 'CLS', expectedBgColor: '#6366f1', expectedShape: 'ellipse' },
    { kind: 'Class', expectedCode: 'CLS', expectedBgColor: '#6366f1', expectedShape: 'ellipse' },
    { kind: 'Interface', expectedCode: 'INT', expectedBgColor: '#818cf8', expectedShape: 'ellipse' },
    { kind: 'Function', expectedCode: 'FN', expectedBgColor: '#3b82f6', expectedShape: 'ellipse' },
    { kind: 'Database', expectedCode: 'DB', expectedBgColor: '#7b1fa2', expectedShape: 'round-rectangle' },
    { kind: 'Table', expectedCode: 'TBL', expectedBgColor: '#9333ea', expectedShape: 'round-rectangle' },
    { kind: 'Procedure', expectedCode: 'PRC', expectedBgColor: '#6d28d9', expectedShape: 'round-rectangle' },
    { kind: 'Module', expectedCode: 'MOD', expectedBgColor: '#2563eb', expectedShape: 'ellipse' },
    { kind: 'ProjectModule', expectedCode: 'MOD', expectedBgColor: '#2563eb', expectedShape: 'ellipse' },
    { kind: 'Folder', expectedCode: 'DIR', expectedBgColor: '#475569', expectedShape: 'round-rectangle' },
    { kind: 'File', expectedCode: 'FIL', expectedBgColor: '#64748b', expectedShape: 'round-rectangle' },
    { kind: 'Topic', expectedCode: 'MSG', expectedBgColor: '#f59e0b', expectedShape: 'round-rectangle' },
    { kind: 'ExternalService', expectedCode: 'EXT', expectedBgColor: '#0d9488', expectedShape: 'round-rectangle' },
    { kind: 'Cloud', expectedCode: 'CLD', expectedBgColor: '#0284c7', expectedShape: 'round-rectangle' },
    { kind: 'CloudService', expectedCode: 'CLD', expectedBgColor: '#0284c7', expectedShape: 'round-rectangle' },
    { kind: 'CloudResource', expectedCode: 'RES', expectedBgColor: '#0369a1', expectedShape: 'round-rectangle' },
    { kind: 'Library', expectedCode: 'LIB', expectedBgColor: '#4b5563', expectedShape: 'ellipse' },
    { kind: 'TestSuite', expectedCode: 'TST', expectedBgColor: '#059669', expectedShape: 'ellipse' },
    { kind: 'Group', expectedCode: 'GRP', expectedBgColor: '#4f46e5', expectedShape: 'round-hexagon' },
    { kind: 'group', expectedCode: 'GRP', expectedBgColor: '#4f46e5', expectedShape: 'round-hexagon' },
  ];

  for (const c of cases) {
    const meta = getEntityBadgeMeta(c.kind);
    assert.equal(meta.code, c.expectedCode, `kind ${c.kind} should have code ${c.expectedCode}`);
    assert.equal(meta.bgColor, c.expectedBgColor, `kind ${c.kind} should have bgColor ${c.expectedBgColor}`);
    assert.equal(meta.shape, c.expectedShape, `kind ${c.kind} should have shape ${c.expectedShape}`);
    assert.ok(meta.rawIconSvg.length > 0, `kind ${c.kind} should have non-empty rawIconSvg`);
  }
});

test('entityBadges: zero SVG glyph collisions across all canonical registry kinds and 100% ontology coverage', () => {
  const seenSvg = new Map<string, string>();
  for (const [kind, spec] of Object.entries(ENTITY_BADGES)) {
    const normalized = spec.rawIconSvg.replace(/\s+/g, ' ').trim();
    assert.ok(
      !seenSvg.has(normalized),
      `Kind "${kind}" shares identical SVG glyph with "${seenSvg.get(normalized)}"`
    );
    seenSvg.set(normalized, kind);
  }

  // Class/Type must never collide visually with red Service
  assert.notEqual(ENTITY_BADGES.Type.bgColor, ENTITY_BADGES.Service.bgColor);
  assert.notEqual(ENTITY_BADGES.Type.rawIconSvg.trim(), ENTITY_BADGES.Service.rawIconSvg.trim());

  // Unknown kind must never silently fall back to Service
  const unknown = getEntityBadgeMeta('SomeBrandNewUnregisteredKind');
  assert.equal(unknown.kind, 'Unknown');
  assert.equal(unknown.code, 'UNK');
  assert.notEqual(unknown.bgColor, ENTITY_BADGES.Service.bgColor);

  // Every canonical ontology node kind must have an explicit non-Unknown icon spec
  for (const nodeDef of BUNDLED_ONTOLOGY_SCHEMA.nodes) {
    const spec = getEntityBadgeMeta(nodeDef.kind);
    assert.notEqual(
      spec.kind,
      'Unknown',
      `Ontology node kind "${nodeDef.kind}" must have a dedicated icon spec in iconRegistry`
    );
  }
});

test('entityBadges: resolveEntityKind refines Type sub-kinds and preserves Folder and File', () => {
  assert.equal(resolveEntityKind('Type', { sub_kind: 'interface' }), 'Interface');
  assert.equal(resolveEntityKind('Type', { sub_kind: 'trait' }), 'Interface');
  assert.equal(resolveEntityKind('Type', { type_kind: 'enum' }), 'Enum');
  assert.equal(resolveEntityKind('Type', { sub_kind: 'struct' }), 'Struct');
  assert.equal(resolveEntityKind('Type', { sub_kind: 'class' }), 'Type');
  assert.equal(resolveEntityKind('Folder'), 'Folder');
  assert.equal(resolveEntityKind('File'), 'File');
  assert.equal(resolveEntityKind('Project', { role: 'CliTool' }), 'CliTool');
  assert.equal(resolveEntityKind('Project', { entity_kind: 'ScriptProject' }), 'CliTool');
  assert.equal(resolveEntityKind('CLI Tool'), 'CliTool');
  assert.equal(resolveEntityKind('Workload', { primary_role: 'Worker' }), 'Worker');
});

test('DomainVisibilityPanel: deriveVisibilityEntityTypes includes CliTool, server-grouped categories, and server clusters without double-counting client groups', () => {
  const mk = (id: string, kind: EntityKind, extra?: Partial<SelectedNodeDetail>): SelectedNodeDetail => ({
    id,
    name: id,
    displayName: id,
    kind,
    displayTag: kind,
    bgColor: '#334155',
    borderColor: '#1e293b',
    projects: [],
    inboundCallsCount: 0,
    outboundCallsCount: 0,
    dbCount: 0,
    messagingCount: 0,
    ...extra,
  });

  const detailMap = new Map<string, SelectedNodeDetail>([
    ['cli:1', mk('cli:1', 'CliTool')],
    ['cli:2', mk('cli:2', 'CliTool')],
    ['group:kind:CliTool', mk('group:kind:CliTool', 'CliTool', { isGroup: true, groupType: 'category' })],
    ['srv-grp:worker', mk('srv-grp:worker', 'Worker', { isGroup: true, groupType: 'category', properties: { is_group: 'true', member_count: '4' } })],
    ['cluster:domain:core', mk('cluster:domain:core', 'Group', { isGroup: true, groupType: 'cluster', properties: { is_cluster: 'true', member_count: '12' } })],
    ['cluster:shared:dbs', mk('cluster:shared:dbs', 'Database', { isGroup: true, groupType: 'cluster', properties: { is_cluster: 'true', clusterKind: 'SharedInfra', member_count: '3' } })],
  ]);

  const items = deriveVisibilityEntityTypes(detailMap, new Set<EntityKind>(['CliTool', 'Topic']));
  const byKind = new Map(items.map((it) => [it.kind, it]));

  assert.equal(byKind.get('CliTool')?.count, 2, 'Client-synthesized group:kind:CliTool must not double-count raw CliTool nodes');
  assert.equal(byKind.get('Worker')?.count, 4, 'Server-grouped category must surface with its member_count');
  assert.equal(byKind.get('Group')?.count, 1, 'Server domain cluster must appear in Entity Types');
  assert.equal(byKind.get('Database')?.count, 1, 'Server shared infra cluster must appear in Entity Types');
  assert.equal(byKind.get('Topic')?.count, 0, 'Active groupedType missing from detailMap must stay visible to allow ungrouping');
});

test('entityBadges: getNodeBadgeSvgDataUri defaults to icon-only without 3-letter acronym and supports icon-code and metric modes', () => {
  const iconOnlyUri = getNodeBadgeSvgDataUri('Service');
  assert.ok(iconOnlyUri.startsWith('data:image/svg+xml;utf8,'), 'Should start with SVG data URI prefix');
  const decodedIcon = decodeURIComponent(iconOnlyUri.replace('data:image/svg+xml;utf8,', ''));
  assert.ok(decodedIcon.includes('<svg'), 'Should contain svg tag');
  assert.ok(!decodedIcon.includes('SVC'), 'Default icon mode should NOT contain mandatory 3-letter code');
  assert.ok(decodedIcon.includes('viewBox="0 0 64 64"'), 'Should have standard 64x64 viewBox');

  const iconCodeUri = getNodeBadgeSvgDataUri('Service', { contentMode: 'icon-code' });
  const decodedCode = decodeURIComponent(iconCodeUri.replace('data:image/svg+xml;utf8,', ''));
  assert.ok(decodedCode.includes('SVC'), 'icon-code mode should contain 3-letter code SVC');

  const metricUri = getNodeBadgeSvgDataUri('Service', { contentMode: 'metric', metricText: '42f' });
  const decodedMetric = decodeURIComponent(metricUri.replace('data:image/svg+xml;utf8,', ''));
  assert.ok(decodedMetric.includes('42f'), 'metric mode should contain metric text');
});

test('entityBadges: getNodeBadgeSvgDataUri with isGroup renders pure icon in icon-only mode and count pill in metric/icon-code modes', () => {
  const uriIcon = getNodeBadgeSvgDataUri('Topic', { isGroup: true, count: 14, contentMode: 'icon' });
  const decodedIcon = decodeURIComponent(uriIcon.replace('data:image/svg+xml;utf8,', ''));
  assert.ok(decodedIcon.includes('viewBox="0 0 74 64"'), 'Group badge should use hexagonal viewBox');
  assert.ok(!decodedIcon.includes('stroke-dasharray'), 'Group badge should not include inner dashed contour noise');
  assert.ok(!decodedIcon.includes('×14'), 'Icon Only mode must NOT render ×14 metric badge');
  assert.ok(!decodedIcon.includes('rgba(9, 13, 22, 0.56)'), 'Icon Only mode must NOT render count pill backdrop');
  assert.ok(!decodedIcon.includes('<text'), 'Icon Only mode must NOT render text inside icon');

  const uriMetric = getNodeBadgeSvgDataUri('Topic', { isGroup: true, count: 14, contentMode: 'metric' });
  const decodedMetric = decodeURIComponent(uriMetric.replace('data:image/svg+xml;utf8,', ''));
  assert.ok(decodedMetric.includes('rgba(9, 13, 22, 0.56)'), 'Metric mode group badge should include clean frosted count pill');
  assert.ok(decodedMetric.includes('×14'), 'Metric mode should contain count indicator ×14');

  const uriCode = getNodeBadgeSvgDataUri('Topic', { isGroup: true, count: 14, contentMode: 'icon-code' });
  const decodedCode = decodeURIComponent(uriCode.replace('data:image/svg+xml;utf8,', ''));
  assert.ok(decodedCode.includes('MSG ×14'), 'icon-code group should contain MSG ×14');

  const uriCodeOnlySingle = getNodeBadgeSvgDataUri('Service', { contentMode: 'code' });
  const decodedCodeOnlySingle = decodeURIComponent(uriCodeOnlySingle.replace('data:image/svg+xml;utf8,', ''));
  assert.ok(decodedCodeOnlySingle.includes('>SVC</text>'), 'code mode single node should render centered SVC text');
  assert.ok(!decodedCodeOnlySingle.includes('<g'), 'code mode single node should NOT render vector icon glyph');

  const uriCodeOnlyGroup = getNodeBadgeSvgDataUri('Topic', { isGroup: true, count: 14, contentMode: 'code' });
  const decodedCodeOnlyGroup = decodeURIComponent(uriCodeOnlyGroup.replace('data:image/svg+xml;utf8,', ''));
  assert.ok(decodedCodeOnlyGroup.includes('>×14</text>'), 'code mode group should render centered ×14 text');
  assert.ok(!decodedCodeOnlyGroup.includes('<g'), 'code mode group should NOT render vector icon glyph');
  assert.ok(!decodedCodeOnlyGroup.includes('rgba(9, 13, 22, 0.56)'), 'code mode group should NOT render bottom frosted pill');
});
