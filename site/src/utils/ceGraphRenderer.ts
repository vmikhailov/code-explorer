/**
 * Native CodeExplorer JSON graph renderer for ```ce-graph blocks in blog articles.
 * Renders crisp vector SVG in CodeExplorer's own star-chart / ontology visual style
 * (dot-grid canvas, module capsules, typed node glyphs, Bezier edges, interactive view pills,
 * hover highlighting, and inspector footer bar) with zero external runtime dependencies.
 */

export interface CeGraphGroup {
  id: string;
  label: string;
  subtitle?: string;
  col: number;
  row: number;
  colSpan?: number;
  rowSpan?: number;
}

export interface CeGraphNode {
  id: string;
  label: string;
  kind: 'Service' | 'Table' | 'Database' | 'Endpoint' | 'Topic' | 'Function' | 'ExternalService';
  group: string;
  meta?: string;
  badge?: string;
  tone?: 'default' | 'ok' | 'bad' | 'warn';
  order?: number;
}

export interface CeGraphEdge {
  id?: string;
  from: string;
  to: string;
  label: string;
  status?: 'default' | 'ok' | 'violation' | 'tolerated';
  note?: string;
  views?: string[];
  curve?: number;
}

export interface CeGraphView {
  id: string;
  label: string;
}

export interface CeGraphSpec {
  title?: string;
  subtitle?: string;
  views?: CeGraphView[];
  groups: CeGraphGroup[];
  nodes: CeGraphNode[];
  edges: CeGraphEdge[];
}

const SVG_NS = 'http://www.w3.org/2000/svg';

function el<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attrs: Record<string, string | number> = {},
): SVGElementTagNameMap[K] {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    node.setAttribute(k, String(v));
  }
  return node;
}

function kindColor(kind: CeGraphNode['kind']): string {
  switch (kind) {
    case 'Table':
    case 'Database':
      return 'var(--db)';
    case 'Topic':
      return 'var(--queue)';
    case 'Endpoint':
      return 'var(--signal)';
    case 'Function':
      return 'var(--edge)';
    case 'ExternalService':
      return 'var(--ont-c-cloud)';
    case 'Service':
    default:
      return 'var(--svc)';
  }
}

function edgeColor(status: CeGraphEdge['status']): string {
  switch (status) {
    case 'ok':
      return 'var(--ok)';
    case 'violation':
      return 'var(--bad)';
    case 'tolerated':
      return 'var(--signal)';
    default:
      return 'var(--ink-3)';
  }
}

function appendKindGlyph(parent: SVGGElement, kind: CeGraphNode['kind'], cx: number, cy: number): void {
  const g = el('g', {
    transform: `translate(${cx - 8}, ${cy - 8})`,
    fill: 'none',
    stroke: 'currentColor',
    'stroke-width': '1.6',
    'stroke-linecap': 'round',
    'stroke-linejoin': 'round',
  });

  if (kind === 'Table' || kind === 'Database') {
    g.append(
      el('ellipse', { cx: 8, cy: 4, rx: 5.5, ry: 2.2 }),
      el('path', { d: 'M2.5 4v8c0 1.2 2.5 2.2 5.5 2.2s5.5-1 5.5-2.2V4' }),
      el('path', { d: 'M2.5 8c0 1.2 2.5 2.2 5.5 2.2s5.5-1 5.5-2.2' }),
    );
  } else if (kind === 'Topic') {
    g.append(
      el('path', { d: 'M3 5h10M3 8h7M3 11h10' }),
      el('circle', { cx: 12.5, cy: 8, r: 1.5, fill: 'currentColor', stroke: 'none' }),
    );
  } else if (kind === 'Endpoint') {
    g.append(
      el('circle', { cx: 4, cy: 8, r: 2 }),
      el('path', { d: 'M6 8h7M10.5 5.5L13 8l-2.5 2.5' }),
    );
  } else {
    // Service / Function / default: hexagonal / server module glyph
    g.append(
      el('rect', { x: 2.5, y: 3, width: 11, height: 4.2, rx: 1.2 }),
      el('rect', { x: 2.5, y: 9, width: 11, height: 4.2, rx: 1.2 }),
      el('circle', { cx: 5, cy: 5.1, r: 0.7, fill: 'currentColor', stroke: 'none' }),
      el('circle', { cx: 5, cy: 11.1, r: 0.7, fill: 'currentColor', stroke: 'none' }),
    );
  }
  parent.append(g);
}

interface BoxRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

function layoutGraph(spec: CeGraphSpec): {
  width: number;
  height: number;
  groupRects: Map<string, BoxRect>;
  nodeRects: Map<string, BoxRect>;
} {
  const maxCol = Math.max(0, ...spec.groups.map((g) => g.col + (g.colSpan || 1) - 1));
  const maxRow = Math.max(0, ...spec.groups.map((g) => g.row + (g.rowSpan || 1) - 1));

  const padX = 28;
  const padY = 24;
  const colW = 336;
  const colGap = 164;
  const nodeH = 66;
  const nodeGap = 44;
  const groupHeadH = 38;
  const groupPadX = 18;
  const groupPadBottom = 18;
  const rowGap = 24;

  // Group nodes by group id
  const nodesByGroup = new Map<string, CeGraphNode[]>();
  for (const g of spec.groups) nodesByGroup.set(g.id, []);
  for (const n of spec.nodes) {
    const arr = nodesByGroup.get(n.group);
    if (arr) arr.push(n);
  }
  for (const arr of nodesByGroup.values()) {
    arr.sort((a, b) => (a.order ?? 0) - (b.order ?? 0));
  }

  // Determine uniform row height from single-row groups
  const rowHeights: number[] = Array(maxRow + 1).fill(groupHeadH + nodeH + groupPadBottom);
  for (const g of spec.groups) {
    const span = g.rowSpan || 1;
    const count = Math.max(1, (nodesByGroup.get(g.id) || []).length);
    const needed = groupHeadH + count * nodeH + Math.max(0, count - 1) * nodeGap + groupPadBottom;
    if (span === 1) {
      rowHeights[g.row] = Math.max(rowHeights[g.row], needed);
    }
  }
  // Ensure multi-row spanning groups have enough total height
  for (const g of spec.groups) {
    const span = g.rowSpan || 1;
    if (span <= 1) continue;
    const count = Math.max(1, (nodesByGroup.get(g.id) || []).length);
    const needed = groupHeadH + count * nodeH + Math.max(0, count - 1) * nodeGap + groupPadBottom;
    let avail = 0;
    for (let r = g.row; r < g.row + span; r += 1) avail += rowHeights[r];
    avail += (span - 1) * rowGap;
    if (needed > avail) {
      rowHeights[g.row + span - 1] += needed - avail;
    }
  }

  const rowY: number[] = [];
  let cy = padY;
  for (let r = 0; r <= maxRow; r += 1) {
    rowY.push(cy);
    cy += rowHeights[r] + rowGap;
  }

  const totalW = padX * 2 + (maxCol + 1) * colW + maxCol * colGap;
  const totalH = cy - rowGap + padY;

  const groupRects = new Map<string, BoxRect>();
  const nodeRects = new Map<string, BoxRect>();

  for (const g of spec.groups) {
    const cSpan = g.colSpan || 1;
    const rSpan = g.rowSpan || 1;
    const gx = padX + g.col * (colW + colGap);
    const gy = rowY[g.row];
    const gw = cSpan * colW + (cSpan - 1) * colGap;
    let gh = 0;
    for (let r = g.row; r < g.row + rSpan; r += 1) gh += rowHeights[r];
    gh += (rSpan - 1) * rowGap;
    groupRects.set(g.id, { x: gx, y: gy, w: gw, h: gh });

    const nodes = nodesByGroup.get(g.id) || [];
    const innerTop = gy + groupHeadH;
    const innerAvail = gh - groupHeadH - groupPadBottom;
    const stackH = nodes.length * nodeH + Math.max(0, nodes.length - 1) * nodeGap;
    const startY = innerTop + Math.max(0, Math.round((innerAvail - stackH) / 2));

    nodes.forEach((n, idx) => {
      nodeRects.set(n.id, {
        x: gx + groupPadX,
        y: startY + idx * (nodeH + nodeGap),
        w: gw - groupPadX * 2,
        h: nodeH,
      });
    });
  }

  return { width: totalW, height: totalH, groupRects, nodeRects };
}

function buildEdgePath(
  from: BoxRect,
  to: BoxRect,
  sameGroup: boolean,
  curveOffset = 0,
): { d: string; lx: number; ly: number } {
  if (sameGroup) {
    // Vertical connection inside the same module capsule
    const x1 = from.x + from.w * 0.5;
    const y1 = from.y + from.h;
    const x2 = to.x + to.w * 0.5;
    const y2 = to.y;
    const midY = (y1 + y2) / 2;
    return {
      d: `M ${x1} ${y1} C ${x1} ${midY}, ${x2} ${midY}, ${x2} ${y2}`,
      lx: (x1 + x2) / 2,
      ly: midY,
    };
  }

  const goingRight = to.x >= from.x;
  const x1 = goingRight ? from.x + from.w : from.x;
  const y1 = from.y + from.h * 0.5 + curveOffset * 0.35;
  const x2 = goingRight ? to.x : to.x + to.w;
  const y2 = to.y + to.h * 0.5 + curveOffset * 0.35;
  const dx = Math.abs(x2 - x1);
  const c = Math.max(48, dx * 0.48);
  const cx1 = goingRight ? x1 + c : x1 - c;
  const cy1 = y1 + curveOffset;
  const cx2 = goingRight ? x2 - c : x2 + c;
  const cy2 = y2 + curveOffset;

  // Point on cubic Bezier at t = 0.5
  const lx = 0.125 * x1 + 0.375 * cx1 + 0.375 * cx2 + 0.125 * x2;
  const ly = 0.125 * y1 + 0.375 * cy1 + 0.375 * cy2 + 0.125 * y2;
  return {
    d: `M ${x1} ${y1} C ${cx1} ${cy1}, ${cx2} ${cy2}, ${x2} ${y2}`,
    lx,
    ly,
  };
}

let graphUid = 0;

function mountCeGraph(figure: HTMLElement, spec: CeGraphSpec): void {
  const uid = ++graphUid;
  const { width, height, groupRects, nodeRects } = layoutGraph(spec);
  const views = spec.views && spec.views.length > 0 ? spec.views : [];
  let activeView = views[0]?.id || 'all';

  figure.innerHTML = '';

  // Header bar with title + view switcher pills
  const head = document.createElement('div');
  head.className = 'ce-graph-head';

  const titleWrap = document.createElement('div');
  titleWrap.className = 'ce-graph-title-wrap';
  const titleSpan = document.createElement('span');
  titleSpan.className = 'ce-graph-title';
  titleSpan.textContent = spec.title || 'Architecture graph';
  titleWrap.append(titleSpan);
  head.append(titleWrap);

  const pills: HTMLButtonElement[] = [];
  if (views.length > 0) {
    const pillGroup = document.createElement('div');
    pillGroup.className = 'ce-graph-views';
    pillGroup.setAttribute('role', 'tablist');
    pillGroup.setAttribute('aria-label', 'Graph view filter');
    for (const v of views) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.role = 'tab';
      btn.className = 'ce-graph-pill';
      btn.textContent = v.label;
      btn.dataset.viewId = v.id;
      btn.setAttribute('aria-selected', String(v.id === activeView));
      pillGroup.append(btn);
      pills.push(btn);
    }
    head.append(pillGroup);
  }
  figure.append(head);

  // Canvas stage
  const stage = document.createElement('div');
  stage.className = 'ce-graph-stage';

  const svg = el('svg', {
    viewBox: `0 0 ${width} ${height}`,
    role: 'img',
    'aria-label': spec.title || 'CodeExplorer architecture graph',
    class: 'ce-graph-svg',
  });

  // Defs: dot-grid pattern + crisp directional arrow markers
  const defs = el('defs');
  const pat = el('pattern', {
    id: `ce-dot-grid-${uid}`,
    width: 20,
    height: 20,
    patternUnits: 'userSpaceOnUse',
  });
  pat.append(el('circle', { cx: 10, cy: 10, r: 1, fill: 'var(--ont-grid-dot)' }));
  defs.append(pat);

  const markerColors: Array<[string, string]> = [
    ['default', 'var(--ink-3)'],
    ['ok', 'var(--ok)'],
    ['violation', 'var(--bad)'],
    ['tolerated', 'var(--signal)'],
  ];
  for (const [status, color] of markerColors) {
    const marker = el('marker', {
      id: `ce-arrow-${status}-${uid}`,
      viewBox: '0 0 10 10',
      refX: 8.5,
      refY: 5,
      markerWidth: 6.5,
      markerHeight: 6.5,
      orient: 'auto-start-reverse',
    });
    marker.append(el('path', { d: 'M 1 1.5 L 9 5 L 1 8.5 z', fill: color }));
    defs.append(marker);
  }
  svg.append(defs);

  // Background dot grid
  svg.append(
    el('rect', { x: 0, y: 0, width, height, fill: 'var(--ont-canvas-bg)' }),
    el('rect', { x: 0, y: 0, width, height, fill: `url(#ce-dot-grid-${uid})` }),
  );

  // 1. Module capsules
  const groupsLayer = el('g', { class: 'ce-graph-groups' });
  for (const g of spec.groups) {
    const r = groupRects.get(g.id);
    if (!r) continue;
    const grp = el('g', { class: 'ce-graph-capsule' });
    grp.append(
      el('rect', {
        x: r.x,
        y: r.y,
        width: r.w,
        height: r.h,
        rx: 14,
        fill: 'var(--bg-raise)',
        'fill-opacity': '0.55',
        stroke: 'var(--line-strong)',
        'stroke-width': '1',
      }),
      el('rect', {
        x: r.x,
        y: r.y,
        width: r.w,
        height: 30,
        rx: 14,
        fill: 'var(--bg-raise-2)',
        'fill-opacity': '0.65',
      }),
      el('line', {
        x1: r.x,
        y1: r.y + 30,
        x2: r.x + r.w,
        y2: r.y + 30,
        stroke: 'var(--line)',
        'stroke-width': '1',
      }),
    );
    const label = el('text', {
      x: r.x + 14,
      y: r.y + 19,
      fill: 'var(--ink-3)',
      'font-family': 'var(--font-mono)',
      'font-size': '11.5',
    });
    label.textContent = g.label;
    grp.append(label);
    groupsLayer.append(grp);
  }
  svg.append(groupsLayer);

  // 2. Edges layer
  const edgesLayer = el('g', { class: 'ce-graph-edges' });
  const nodeById = new Map(spec.nodes.map((n) => [n.id, n]));
  const edgeEls: Array<{ edge: CeGraphEdge; g: SVGGElement }> = [];

  spec.edges.forEach((edge, idx) => {
    const fromRect = nodeRects.get(edge.from);
    const toRect = nodeRects.get(edge.to);
    const fromNode = nodeById.get(edge.from);
    const toNode = nodeById.get(edge.to);
    if (!fromRect || !toRect || !fromNode || !toNode) return;

    const status = edge.status || 'default';
    const color = edgeColor(status);
    const sameGroup = fromNode.group === toNode.group;
    const { d, lx, ly } = buildEdgePath(fromRect, toRect, sameGroup, edge.curve || 0);

    const eg = el('g', {
      class: `ce-graph-edge ce-graph-edge--${status}`,
      'data-edge-index': idx,
    });

    // Wide invisible hit area for effortless hovering
    const hitPath = el('path', {
      d,
      fill: 'none',
      stroke: 'transparent',
      'stroke-width': '16',
    });
    const pathAttrs: Record<string, string | number> = {
      d,
      fill: 'none',
      stroke: color,
      'stroke-width': status === 'violation' || status === 'ok' ? '2.25' : '1.75',
      'marker-end': `url(#ce-arrow-${status}-${uid})`,
    };
    if (status === 'tolerated') {
      pathAttrs['stroke-dasharray'] = '6 5';
    }
    const visPath = el('path', pathAttrs);

    // Crisp pill label on the edge midpoint
    const pillText = edge.label;
    const pillW = Math.max(66, pillText.length * 7.2 + 18);
    const pillH = 22;
    const pillRect = el('rect', {
      x: lx - pillW / 2,
      y: ly - pillH / 2,
      width: pillW,
      height: pillH,
      rx: 11,
      fill: 'var(--bg)',
      stroke: color,
      'stroke-width': '1',
    });
    const pillLabel = el('text', {
      x: lx,
      y: ly + 4,
      'text-anchor': 'middle',
      fill: color,
      'font-family': 'var(--font-mono)',
      'font-size': '10.5',
      'font-weight': '500',
    });
    pillLabel.textContent = pillText;

    eg.append(hitPath, visPath, pillRect, pillLabel);
    edgesLayer.append(eg);
    edgeEls.push({ edge, g: eg });
  });
  svg.append(edgesLayer);

  // 3. Nodes layer
  const nodesLayer = el('g', { class: 'ce-graph-nodes' });
  const nodeEls = new Map<string, SVGGElement>();

  for (const node of spec.nodes) {
    const r = nodeRects.get(node.id);
    if (!r) continue;
    const color = kindColor(node.kind);
    const borderStroke =
      node.tone === 'ok'
        ? 'var(--ok)'
        : node.tone === 'bad'
          ? 'var(--bad)'
          : node.tone === 'warn'
            ? 'var(--signal)'
            : 'var(--line-strong)';

    const ng = el('g', { class: 'ce-graph-node', 'data-node-id': node.id });
    ng.append(
      el('rect', {
        x: r.x,
        y: r.y,
        width: r.w,
        height: r.h,
        rx: 10,
        fill: 'var(--bg-raise)',
        stroke: borderStroke,
        'stroke-width': node.tone && node.tone !== 'default' ? '1.5' : '1',
      }),
      el('circle', {
        cx: r.x + 26,
        cy: r.y + r.h / 2,
        r: 15,
        fill: color,
        'fill-opacity': '0.16',
        stroke: color,
        'stroke-opacity': '0.55',
        'stroke-width': '1',
      }),
    );

    const glyphHost = el('g', { color });
    appendKindGlyph(glyphHost, node.kind, r.x + 26, r.y + r.h / 2);
    ng.append(glyphHost);

    const nameText = el('text', {
      x: r.x + 50,
      y: r.y + (node.meta ? 28 : 37),
      fill: 'var(--ink)',
      'font-family': 'var(--font-sans)',
      'font-size': '14',
      'font-weight': '500',
    });
    nameText.textContent = node.label;
    ng.append(nameText);

    if (node.meta) {
      const metaText = el('text', {
        x: r.x + 50,
        y: r.y + 47,
        fill: 'var(--ink-3)',
        'font-family': 'var(--font-mono)',
        'font-size': '11',
      });
      metaText.textContent = node.meta;
      ng.append(metaText);
    }

    const kindBadgeText = node.badge || node.kind;
    const kbW = Math.max(46, kindBadgeText.length * 6.8 + 14);
    ng.append(
      el('rect', {
        x: r.x + r.w - kbW - 10,
        y: r.y + 10,
        width: kbW,
        height: 19,
        rx: 6,
        fill: 'var(--bg-sunk)',
        stroke: 'var(--line)',
        'stroke-width': '1',
      }),
    );
    const kbLabel = el('text', {
      x: r.x + r.w - kbW / 2 - 10,
      y: r.y + 23,
      'text-anchor': 'middle',
      fill: color,
      'font-family': 'var(--font-mono)',
      'font-size': '10',
    });
    kbLabel.textContent = kindBadgeText;
    ng.append(kbLabel);

    nodesLayer.append(ng);
    nodeEls.set(node.id, ng);
  }
  svg.append(nodesLayer);
  stage.append(svg);
  figure.append(stage);

  // Footer legend + live hover inspector status
  const foot = document.createElement('div');
  foot.className = 'ce-graph-foot';

  const legend = document.createElement('div');
  legend.className = 'ce-graph-legend';
  legend.innerHTML = [
    '<span class="ce-graph-key ce-graph-key--ok">Owning path</span>',
    '<span class="ce-graph-key ce-graph-key--bad">[NEW] Blocked</span>',
    '<span class="ce-graph-key ce-graph-key--warn">[TOL] Baseline</span>',
  ].join('');

  const statusText = document.createElement('span');
  statusText.className = 'ce-graph-status';
  const defaultStatus = spec.subtitle || 'Hover any node or edge to inspect architectural provenance';
  statusText.textContent = defaultStatus;

  foot.append(legend, statusText);
  figure.append(foot);

  // View filtering + hover focus logic
  let hoveredNodeId: string | null = null;
  let hoveredEdgeIdx: number | null = null;

  const updateVisualState = () => {
    const visibleEdgeIndices = new Set<number>();
    edgeEls.forEach(({ edge }, idx) => {
      const inView = !edge.views || edge.views.length === 0 || activeView === 'all' || edge.views.includes(activeView);
      if (inView) visibleEdgeIndices.add(idx);
    });

    edgeEls.forEach(({ edge, g }, idx) => {
      const inView = visibleEdgeIndices.has(idx);
      if (!inView) {
        g.style.opacity = '0.09';
        return;
      }
      if (hoveredEdgeIdx !== null) {
        g.style.opacity = hoveredEdgeIdx === idx ? '1' : '0.2';
      } else if (hoveredNodeId !== null) {
        const connected = edge.from === hoveredNodeId || edge.to === hoveredNodeId;
        g.style.opacity = connected ? '1' : '0.18';
      } else {
        g.style.opacity = '1';
      }
    });

    nodeEls.forEach((ng, nid) => {
      if (hoveredEdgeIdx !== null) {
        const e = edgeEls[hoveredEdgeIdx]?.edge;
        ng.style.opacity = e && (e.from === nid || e.to === nid) ? '1' : '0.35';
      } else if (hoveredNodeId !== null) {
        const linked =
          nid === hoveredNodeId ||
          edgeEls.some(
            ({ edge }, idx) =>
              visibleEdgeIndices.has(idx) &&
              ((edge.from === hoveredNodeId && edge.to === nid) ||
                (edge.to === hoveredNodeId && edge.from === nid)),
          );
        ng.style.opacity = linked ? '1' : '0.32';
      } else {
        ng.style.opacity = '1';
      }
    });
  };

  edgeEls.forEach(({ edge, g }, idx) => {
    g.addEventListener('mouseenter', () => {
      hoveredEdgeIdx = idx;
      hoveredNodeId = null;
      statusText.textContent = edge.note
        ? `${edge.from} -[${edge.label}]-> ${edge.to}: ${edge.note}`
        : `${edge.from} -[${edge.label}]-> ${edge.to}`;
      updateVisualState();
    });
    g.addEventListener('mouseleave', () => {
      hoveredEdgeIdx = null;
      statusText.textContent = defaultStatus;
      updateVisualState();
    });
  });

  for (const node of spec.nodes) {
    const ng = nodeEls.get(node.id);
    if (!ng) continue;
    ng.addEventListener('mouseenter', () => {
      hoveredNodeId = node.id;
      hoveredEdgeIdx = null;
      statusText.textContent = node.meta
        ? `${node.kind} ${node.label} (${node.meta})`
        : `${node.kind} ${node.label}`;
      updateVisualState();
    });
    ng.addEventListener('mouseleave', () => {
      hoveredNodeId = null;
      statusText.textContent = defaultStatus;
      updateVisualState();
    });
  }

  for (const pill of pills) {
    pill.addEventListener('click', () => {
      activeView = pill.dataset.viewId || 'all';
      pills.forEach((p) => p.setAttribute('aria-selected', String(p === pill)));
      hoveredEdgeIdx = null;
      hoveredNodeId = null;
      statusText.textContent = defaultStatus;
      updateVisualState();
    });
  }

  updateVisualState();
}

export function renderBlogCeGraphs(container: HTMLElement): void {
  const figures = Array.from(
    container.querySelectorAll<HTMLElement>('figure.blog-ce-graph[data-ce-graph]'),
  );
  for (const fig of figures) {
    const raw = fig.getAttribute('data-ce-graph');
    if (!raw) continue;
    try {
      const spec = JSON.parse(raw) as CeGraphSpec;
      mountCeGraph(fig, spec);
      fig.classList.add('is-rendered');
    } catch {
      // Leave fallback JSON preview if spec is malformed
    }
  }
}
