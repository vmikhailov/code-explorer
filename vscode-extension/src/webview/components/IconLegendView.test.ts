import test from 'node:test';
import assert from 'node:assert/strict';
import { IconLegendView, ICON_LEGEND_SECTIONS } from './IconLegendView';
import { ENTITY_ICON_SPECS } from '../domain/iconRegistry';

test('IconLegendView: exports component and covers every icon in ENTITY_ICON_SPECS without duplicates', () => {
  assert.equal(typeof IconLegendView, 'function');

  const seen = new Set<string>();
  for (const section of ICON_LEGEND_SECTIONS) {
    for (const kind of section.kinds) {
      assert.ok(!seen.has(kind), `Duplicate kind "${kind}" in ICON_LEGEND_SECTIONS`);
      assert.ok(ENTITY_ICON_SPECS[kind], `Kind "${kind}" in ICON_LEGEND_SECTIONS missing from ENTITY_ICON_SPECS`);
      seen.add(kind);
    }
  }

  for (const kind of Object.keys(ENTITY_ICON_SPECS)) {
    assert.ok(seen.has(kind), `Canonical kind "${kind}" from ENTITY_ICON_SPECS is missing from IconLegendView`);
  }
});
