/**
 * Native CodeExplorer JSON Architecture Graph Renderer (` ```ce-graph ` blocks).
 *
 * Uses the exact same semantic visual grammar as CodeExplorer's VS Code Extension
 * (`iconRegistry.ts`, `ontologyCanvasRenderer.ts`, `UniversalGraphMap.tsx`) and
 * `/ontology`:
 * - 3 semantic node shapes:
 *   - `ellipse`: code, workloads, logical entities (Service, App, Type, Function, Module, Domain)
 *   - `round-rectangle`: data stores, brokers, external boundaries (Table, Database, Topic, Cache, ExternalService)
 *   - `round-hexagon`: collapsed clusters / groups (`Group`)
 * - Exact CodeExplorer `bgColor`, white rim stroke, and 64x64 normalized white vector glyphs
 * - Compact dark slate label pill below each token + optional rim badge at top-right (-42 deg)
 * - Rim-to-rim Bezier curves with notched arrowheads and dark monospace edge pills
 * - `#0b101b` deep space canvas with 32px spatial dot matrix and interactive ego-hover + view toggles
 */

export type CeNodeTone = 'default' | 'ok' | 'violation' | 'tolerated' | 'warn' | 'bad';
export type CeEdgeTone = 'default' | 'ok' | 'violation' | 'tolerated' | 'warn' | 'bad';
export type CeNodeShape = 'ellipse' | 'round-rectangle' | 'round-hexagon';

type NormalizedTone = 'default' | 'ok' | 'violation' | 'tolerated';

function normalizeTone(raw?: string): NormalizedTone {
  if (raw === 'ok') return 'ok';
  if (raw === 'violation' || raw === 'bad') return 'violation';
  if (raw === 'tolerated' || raw === 'warn') return 'tolerated';
  return 'default';
}

export interface CeGraphGroup {
  id: string;
  label: string;
  col: number;
  row: number;
  colSpan?: number;
  rowSpan?: number;
  tone?: CeNodeTone;
}

export interface CeGraphNode {
  id: string;
  label: string;
  subtitle?: string;
  meta?: string;
  kind: string;
  group: string;
  order?: number;
  badge?: string;
  tone?: CeNodeTone;
  status?: CeNodeTone;
  detail?: string;
  note?: string;
}

export interface CeGraphEdge {
  id?: string;
  from: string;
  to: string;
  label: string;
  tone?: CeEdgeTone;
  status?: CeEdgeTone;
  dashed?: boolean;
  views?: string[];
  detail?: string;
  note?: string;
  curve?: number;
}

export interface CeGraphView {
  id: string;
  label: string;
  hint?: string;
}

export interface CeGraphLegendItem {
  label: string;
  tone?: 'default' | 'ok' | 'violation' | 'tolerated';
}

export interface CeGraphSpec {
  title?: string;
  subtitle?: string;
  views?: CeGraphView[];
  legend?: CeGraphLegendItem[];
  groups: CeGraphGroup[];
  nodes: CeGraphNode[];
  edges: CeGraphEdge[];
}

interface EntityVisualSpec {
  code: string;
  bgColor: string;
  borderColor: string;
  shape: CeNodeShape;
  rawIconSvg: string;
}

const SVG_NS = 'http://www.w3.org/2000/svg';

// Authentic CodeExplorer icon registry (synced with vscode-extension/src/webview/domain/iconRegistry.ts)
const ENTITY_ICON_SPECS: Record<string, EntityVisualSpec> = {
  Domain: {
    code: 'DOM',
    bgColor: '#4338ca',
    borderColor: '#312e81',
    shape: 'ellipse',
    rawIconSvg:
      '<circle cx="32" cy="24" r="11" /><ellipse cx="32" cy="24" rx="5.2" ry="11" /><line x1="21" y1="24" x2="43" y2="24" />',
  },
  BoundedContext: {
    code: 'CTX',
    bgColor: '#7c3aed',
    borderColor: '#4c1d95',
    shape: 'ellipse',
    rawIconSvg:
      '<rect x="20" y="14" width="24" height="20" rx="4" stroke-dasharray="4 2.5" /><circle cx="28" cy="24" r="3" /><circle cx="36" cy="24" r="3" />',
  },
  Group: {
    code: 'GRP',
    bgColor: '#4f46e5',
    borderColor: '#a5b4fc',
    shape: 'round-hexagon',
    rawIconSvg:
      '<circle cx="32" cy="15.5" r="3.6" /><circle cx="22" cy="30.5" r="3.6" /><circle cx="42" cy="30.5" r="3.6" /><path d="M29.8 18.6 L24.2 27.4 M34.2 18.6 L39.8 27.4 M25.8 30.5 L38.2 30.5" />',
  },
  Service: {
    code: 'SVC',
    bgColor: '#e53935',
    borderColor: '#7f1d1d',
    shape: 'ellipse',
    rawIconSvg:
      '<path d="M32 12 L43 18 L43 30 L32 36 L21 30 L21 18 Z" /><path d="M32 24 L32 36 M32 24 L21 18 M32 24 L43 18" />',
  },
  Workload: {
    code: 'WKL',
    bgColor: '#6d28d9',
    borderColor: '#4c1d95',
    shape: 'ellipse',
    rawIconSvg:
      '<polygon points="32 13 44 19 32 25 20 19" /><path d="M20 24.5 L32 30.5 L44 24.5" /><path d="M20 29.5 L32 35.5 L44 29.5" />',
  },
  App: {
    code: 'APP',
    bgColor: '#0288d1',
    borderColor: '#01579b',
    shape: 'ellipse',
    rawIconSvg:
      '<rect x="19" y="14" width="26" height="19" rx="2.5" /><line x1="19" y1="20.5" x2="45" y2="20.5" /><circle cx="23.5" cy="17.2" r="0.9" fill="#ffffff" stroke="none" /><circle cx="26.5" cy="17.2" r="0.9" fill="#ffffff" stroke="none" /><circle cx="29.5" cy="17.2" r="0.9" fill="#ffffff" stroke="none" /><rect x="23" y="24" width="6" height="5.5" rx="1" stroke-width="1.8" /><line x1="32.5" y1="24.5" x2="40.5" y2="24.5" stroke-width="1.8" /><line x1="32.5" y1="28.5" x2="37.5" y2="28.5" stroke-width="1.8" />',
  },
  Worker: {
    code: 'WRK',
    bgColor: '#c026d3',
    borderColor: '#86198f',
    shape: 'ellipse',
    rawIconSvg: '<path d="M34 12.5 L23.5 24 L31.5 24 L29 35.5 L40.5 23 L32.5 23 Z" />',
  },
  CliTool: {
    code: 'CLI',
    bgColor: '#d97706',
    borderColor: '#92400e',
    shape: 'ellipse',
    rawIconSvg:
      '<rect x="19" y="14.5" width="26" height="19" rx="3" /><path d="M24.5 21 L29 24 L24.5 27" /><line x1="32" y1="27" x2="38" y2="27" />',
  },
  Module: {
    code: 'MOD',
    bgColor: '#2563eb',
    borderColor: '#1e40af',
    shape: 'ellipse',
    rawIconSvg:
      '<rect x="21" y="14" width="9" height="9" rx="1.8" /><rect x="34" y="14" width="9" height="9" rx="1.8" /><rect x="21" y="26.5" width="9" height="9" rx="1.8" /><rect x="34" y="26.5" width="9" height="9" rx="1.8" />',
  },
  Library: {
    code: 'LIB',
    bgColor: '#4b5563',
    borderColor: '#1f2937',
    shape: 'ellipse',
    rawIconSvg:
      '<rect x="20.5" y="14.5" width="5.5" height="19.5" rx="1" /><rect x="28.5" y="14.5" width="5.5" height="19.5" rx="1" /><path d="M36.5 15.5 L42 14.5 L44 33 L38.5 34 Z" />',
  },
  TestSuite: {
    code: 'TST',
    bgColor: '#059669',
    borderColor: '#065f46',
    shape: 'ellipse',
    rawIconSvg:
      '<path d="M32 13 L43 17 V24.5 C43 30.5 32 35.5 32 35.5 C32 35.5 21 30.5 21 24.5 V17 Z" /><path d="M27 24 L30.5 27.5 L37 21" stroke-width="2.6" />',
  },
  Endpoint: {
    code: 'EPT',
    bgColor: '#0891b2',
    borderColor: '#155e75',
    shape: 'ellipse',
    rawIconSvg: '<circle cx="23.5" cy="24" r="3.8" /><path d="M27.5 24 H42 M37 19 L42 24 L37 29" />',
  },
  Database: {
    code: 'DB',
    bgColor: '#7b1fa2',
    borderColor: '#4a148c',
    shape: 'round-rectangle',
    rawIconSvg:
      '<ellipse cx="32" cy="16" rx="11" ry="3.8" /><path d="M21 16 v15 a11 3.8 0 0 0 22 0 v-15" /><path d="M21 23.5 a11 3.8 0 0 0 22 0" />',
  },
  Table: {
    code: 'TBL',
    bgColor: '#9333ea',
    borderColor: '#581c87',
    shape: 'round-rectangle',
    rawIconSvg:
      '<rect x="19" y="14" width="26" height="20" rx="2.5" /><line x1="19" y1="20.5" x2="45" y2="20.5" /><line x1="19" y1="27" x2="45" y2="27" /><line x1="28" y1="20.5" x2="28" y2="34" />',
  },
  Query: {
    code: 'QRY',
    bgColor: '#a855f7',
    borderColor: '#6b21a8',
    shape: 'round-rectangle',
    rawIconSvg:
      '<circle cx="29.5" cy="22" r="7.5" /><line x1="35" y1="27.5" x2="42" y2="34.5" stroke-width="2.6" />',
  },
  Cache: {
    code: 'CCH',
    bgColor: '#db2777',
    borderColor: '#831843',
    shape: 'round-rectangle',
    rawIconSvg:
      '<rect x="21" y="14" width="22" height="20" rx="2.5" /><path d="M33 17.5 L27.5 24.5 H32 L30.5 30.5 L36.5 23.5 H32 Z" stroke-width="1.8" />',
  },
  Topic: {
    code: 'MSG',
    bgColor: '#f59e0b',
    borderColor: '#b45309',
    shape: 'round-rectangle',
    rawIconSvg: '<rect x="19.5" y="15.5" width="25" height="17" rx="2.5" /><path d="M20.5 17 L32 25 L43.5 17" />',
  },
  ExternalService: {
    code: 'EXT',
    bgColor: '#0d9488',
    borderColor: '#115e59',
    shape: 'round-rectangle',
    rawIconSvg:
      '<circle cx="30" cy="25" r="9.5" /><path d="M21 25 H39 M30 15.5 A5 9.5 0 0 1 30 34.5 M30 15.5 A5 9.5 0 0 0 30 34.5" stroke-width="1.8" /><path d="M36 14 H43 V21 M43 14 L35.5 21.5" stroke-width="2.2" />',
  },
  Type: {
    code: 'CLS',
    bgColor: '#6366f1',
    borderColor: '#3730a3',
    shape: 'ellipse',
    rawIconSvg:
      '<path d="M26 14 C22.5 14 22 16 22 18.5 V21.5 C22 23 20.5 24 19 24 C20.5 24 22 25 22 26.5 V29.5 C22 32 22.5 34 26 34" /><path d="M38 14 C41.5 14 42 16 42 18.5 V21.5 C42 23 43.5 24 45 24 C43.5 24 42 25 42 26.5 V29.5 C42 32 41.5 34 38 34" /><rect x="29" y="21" width="6" height="6" rx="1.2" transform="rotate(45 32 24)" />',
  },
  Function: {
    code: 'FN',
    bgColor: '#3b82f6',
    borderColor: '#1d4ed8',
    shape: 'ellipse',
    rawIconSvg:
      '<path d="M37 14 C33 14 31.5 16 31 20 L29 31 C28.5 34 27 35.5 24 35.5" /><line x1="25" y1="23.5" x2="36.5" y2="23.5" />',
  },
  Project: {
    code: 'PRJ',
    bgColor: '#334155',
    borderColor: '#0f172a',
    shape: 'ellipse',
    rawIconSvg:
      '<rect x="20" y="14" width="24" height="20" rx="2.5" /><line x1="20" y1="20.5" x2="44" y2="20.5" /><path d="M25 26 H33 M25 30 H38" stroke-width="1.9" />',
  },
  File: {
    code: 'FIL',
    bgColor: '#64748b',
    borderColor: '#334155',
    shape: 'round-rectangle',
    rawIconSvg: '<path d="M23 13.5 H35 L41 19.5 V34.5 H23 Z" /><path d="M35 13.5 V19.5 H41" />',
  },
  Folder: {
    code: 'DIR',
    bgColor: '#475569',
    borderColor: '#1e293b',
    shape: 'round-rectangle',
    rawIconSvg: '<path d="M20 16.5 H28 L30.5 19.5 H44 V33.5 H20 Z" />',
  },
};

function getEntityVisual(kind: string): EntityVisualSpec {
  return (
    ENTITY_ICON_SPECS[kind] ||
    ENTITY_ICON_SPECS[
      Object.keys(ENTITY_ICON_SPECS).find((k) => k.toLowerCase() === kind.toLowerCase()) || ''
    ] ||
    ENTITY_ICON_SPECS.Service
  );
}

// Authentic CodeExplorer edge palette (ontologyCanvasRenderer + flowEdgeRenderer + SIG tones)
const EDGE_STYLE: Record<
  NormalizedTone,
  { stroke: string; pillBorder: string; pillText: string }
> = {
  default: {
    stroke: '#38bdf8',
    pillBorder: 'rgba(125, 211, 252, 0.42)',
    pillText: '#e2e8f0',
  },
  ok: {
    stroke: '#34d399',
    pillBorder: 'rgba(52, 211, 153, 0.56)',
    pillText: '#a7f3d0',
  },
  violation: {
    stroke: '#f87171',
    pillBorder: 'rgba(248, 113, 113, 0.65)',
    pillText: '#fecaca',
  },
  tolerated: {
    stroke: '#fbbf24',
    pillBorder: 'rgba(251, 191, 36, 0.56)',
    pillText: '#fde68a',
  },
};

const TONE_HALO: Record<NormalizedTone, { fill: string; ring: string; badgeText: string; badgeBorder: string }> = {
  default: {
    fill: 'rgba(248, 250, 252, 0.14)',
    ring: 'rgba(226, 232, 240, 0.88)',
    badgeText: '#cbd5e1',
    badgeBorder: 'rgba(148, 163, 184, 0.45)',
  },
  ok: {
    fill: 'rgba(52, 211, 153, 0.24)',
    ring: '#34d399',
    badgeText: '#6ee7b7',
    badgeBorder: 'rgba(52, 211, 153, 0.6)',
  },
  violation: {
    fill: 'rgba(248, 113, 113, 0.26)',
    ring: '#f87171',
    badgeText: '#fca5a5',
    badgeBorder: 'rgba(248, 113, 113, 0.65)',
  },
  tolerated: {
    fill: 'rgba(251, 191, 36, 0.24)',
    ring: '#fbbf24',
    badgeText: '#fcd34d',
    badgeBorder: 'rgba(251, 191, 36, 0.6)',
  },
};

function el<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attrs: Record<string, string | number | undefined> = {},
): SVGElementTagNameMap[K] {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v !== undefined) node.setAttribute(k, String(v));
  }
  return node;
}

interface BoxRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface NodeTokenPos {
  cx: number;
  cy: number;
  r: number;
  shape: CeNodeShape;
  labelBottomY: number;
}

const TOKEN_RADIUS = 24;

function layoutGraph(spec: CeGraphSpec): {
  width: number;
  height: number;
  groupRects: Map<string, BoxRect>;
  nodePositions: Map<string, NodeTokenPos>;
} {
  const maxCol = Math.max(0, ...spec.groups.map((g) => g.col + (g.colSpan || 1) - 1));
  const maxRow = Math.max(0, ...spec.groups.map((g) => g.row + (g.rowSpan || 1) - 1));

  const padX = 28;
  const padY = 24;
  const colW = 300;
  const colGap = 210;
  const rowGap = 28;
  const slotH = 172;
  const groupHeadH = 34;

  const nodesByGroup = new Map<string, CeGraphNode[]>();
  for (const g of spec.groups) nodesByGroup.set(g.id, []);
  for (const n of spec.nodes) {
    const arr = nodesByGroup.get(n.group);
    if (arr) arr.push(n);
  }
  for (const arr of nodesByGroup.values()) {
    arr.sort((a, b) => (a.order ?? 0) - (b.order ?? 0));
  }

  // Row heights: each single-row slot comfortably holds 1 icon token + bottom pill + subtitle
  const rowHeights: number[] = Array(maxRow + 1).fill(slotH);
  for (const g of spec.groups) {
    const span = g.rowSpan || 1;
    const count = Math.max(1, (nodesByGroup.get(g.id) || []).length);
    if (span === 1 && count > 1) {
      const needed = groupHeadH + count * 144 + 24;
      rowHeights[g.row] = Math.max(rowHeights[g.row], needed);
    }
  }
  for (const g of spec.groups) {
    const span = g.rowSpan || 1;
    if (span <= 1) continue;
    const count = Math.max(1, (nodesByGroup.get(g.id) || []).length);
    const needed = groupHeadH + count * 144 + 24;
    let avail = 0;
    for (let r = g.row; r < g.row + span; r += 1) avail += rowHeights[r];
    avail += (span - 1) * rowGap;
    if (needed > avail) {
      rowHeights[g.row + span - 1] += needed - avail;
    }
  }

  const rowY: number[] = [];
  let curY = padY;
  for (let r = 0; r <= maxRow; r += 1) {
    rowY.push(curY);
    curY += rowHeights[r] + rowGap;
  }

  const totalW = padX * 2 + (maxCol + 1) * colW + maxCol * colGap;
  const totalH = curY - rowGap + padY;

  const groupRects = new Map<string, BoxRect>();
  const nodePositions = new Map<string, NodeTokenPos>();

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
    const centerX = gx + gw / 2;

    nodes.forEach((n, idx) => {
      const vis = getEntityVisual(n.kind);
      let cy: number;
      if (rSpan === nodes.length && rSpan > 1) {
        // Align each stacked node horizontally with its corresponding row slot
        const targetRow = g.row + idx;
        cy = rowY[targetRow] + 74;
      } else if (nodes.length === 1) {
        cy = gy + 74;
      } else {
        const innerTop = gy + groupHeadH + 36;
        const innerBot = gy + gh - 72;
        const step = nodes.length > 1 ? (innerBot - innerTop) / (nodes.length - 1) : 0;
        cy = innerTop + idx * step;
      }
      const sub = n.subtitle || n.meta;
      const labelBottomY = cy + TOKEN_RADIUS + (sub ? 52 : 34);
      nodePositions.set(n.id, {
        cx: centerX,
        cy,
        r: TOKEN_RADIUS,
        shape: vis.shape,
        labelBottomY,
      });
    });
  }

  return { width: totalW, height: totalH, groupRects, nodePositions };
}

function buildRimEdge(
  from: NodeTokenPos,
  to: NodeTokenPos,
  sameGroup: boolean,
  curveOffset = 0,
): { d: string; mx: number; my: number; endAngle: number; tipX: number; tipY: number } {
  const isVerticalDown = sameGroup || (Math.abs(from.cx - to.cx) < 12 && to.cy > from.cy);
  if (isVerticalDown) {
    // Vertical connection inside the same group or column: start cleanly below top node's label
    const x1 = from.cx;
    const y1 = from.labelBottomY + 6;
    const x2 = to.cx;
    const y2 = to.cy - to.r - 5;
    const midY = (y1 + y2) / 2;
    return {
      d: `M ${x1} ${y1} L ${x2} ${y2}`,
      mx: (x1 + x2) / 2,
      my: midY,
      endAngle: Math.atan2(y2 - y1, x2 - x1),
      tipX: x2,
      tipY: y2,
    };
  }

  // Rim-to-rim quadratic Bezier matching ontologyCanvasRenderer.ts
  const dx = to.cx - from.cx;
  const dy = to.cy - from.cy;
  const dist = Math.hypot(dx, dy) || 1;
  const nx = -dy / dist;
  const ny = dx / dist;

  const cpx = (from.cx + to.cx) / 2 + nx * curveOffset;
  const cpy = (from.cy + to.cy) / 2 + ny * curveOffset;

  const svx = cpx - from.cx;
  const svy = cpy - from.cy;
  const sLen = Math.hypot(svx, svy) || 1;
  const sx = from.cx + (svx / sLen) * (from.r + 3);
  const sy = from.cy + (svy / sLen) * (from.r + 3);

  const evx = to.cx - cpx;
  const evy = to.cy - cpy;
  const eLen = Math.hypot(evx, evy) || 1;
  const tx = to.cx - (evx / eLen) * (to.r + 6);
  const ty = to.cy - (evy / eLen) * (to.r + 6);

  // Midpoint of quadratic Bezier at t = 0.5
  const mx = 0.25 * sx + 0.5 * cpx + 0.25 * tx;
  const my = 0.25 * sy + 0.5 * cpy + 0.25 * ty;
  const endAngle = Math.atan2(evy, evx);

  return {
    d: `M ${sx.toFixed(1)} ${sy.toFixed(1)} Q ${cpx.toFixed(1)} ${cpy.toFixed(1)} ${tx.toFixed(1)} ${ty.toFixed(1)}`,
    mx,
    my,
    endAngle,
    tipX: tx,
    tipY: ty,
  };
}

function buildTokenShapeElement(
  shape: CeNodeShape,
  cx: number,
  cy: number,
  r: number,
  attrs: Record<string, string | number | undefined>,
): SVGElement {
  if (shape === 'round-rectangle') {
    return el('rect', {
      x: cx - r,
      y: cy - r,
      width: r * 2,
      height: r * 2,
      rx: Math.round(r * 0.42),
      ...attrs,
    });
  }
  if (shape === 'round-hexagon') {
    const pts: string[] = [];
    for (let i = 0; i < 6; i += 1) {
      const a = (Math.PI / 3) * i;
      pts.push(`${(cx + Math.cos(a) * r * 1.08).toFixed(1)},${(cy + Math.sin(a) * r * 1.08).toFixed(1)}`);
    }
    return el('polygon', { points: pts.join(' '), ...attrs });
  }
  return el('circle', { cx, cy, r, ...attrs });
}

let graphUid = 0;
let activeCeModalCleanup: (() => void) | null = null;

interface MountCeGraphOptions {
  isModal?: boolean;
  initialView?: string;
  initialSelectedNodeId?: string | null;
  initialSelectedEdgeIndex?: number | null;
  onClose?: () => void;
}

function openCeGraphModal(
  spec: CeGraphSpec,
  initialView: string,
  initialSelectedNodeId: string | null,
  initialSelectedEdgeIndex: number | null,
): void {
  activeCeModalCleanup?.();

  const backdrop = document.createElement('div');
  backdrop.className = 'blog-diagram-modal-backdrop';
  backdrop.setAttribute('role', 'dialog');
  backdrop.setAttribute('aria-modal', 'true');
  backdrop.setAttribute('aria-label', spec.title || 'Expanded architecture diagram');

  const modal = document.createElement('div');
  modal.className = 'blog-diagram-modal blog-diagram-modal--ce-graph';
  backdrop.append(modal);
  document.body.appendChild(backdrop);

  const prevOverflow = document.body.style.overflow;
  document.body.style.overflow = 'hidden';

  let modalInternalCleanup: (() => void) | null = null;

  const close = () => {
    modalInternalCleanup?.();
    document.removeEventListener('keydown', onKeyDown);
    backdrop.removeEventListener('click', onBackdropClick);
    document.body.style.overflow = prevOverflow;
    backdrop.remove();
    if (activeCeModalCleanup === close) {
      activeCeModalCleanup = null;
    }
  };

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Escape') {
      close();
    }
  };
  const onBackdropClick = (e: MouseEvent) => {
    if (e.target === backdrop) {
      close();
    }
  };

  document.addEventListener('keydown', onKeyDown);
  backdrop.addEventListener('click', onBackdropClick);
  activeCeModalCleanup = close;

  modalInternalCleanup = mountCeGraph(modal, spec, {
    isModal: true,
    initialView,
    initialSelectedNodeId,
    initialSelectedEdgeIndex,
    onClose: close,
  });
}

function mountCeGraph(
  figure: HTMLElement,
  spec: CeGraphSpec,
  opts: MountCeGraphOptions = {},
): () => void {
  const isModal = Boolean(opts.isModal);
  const uid = ++graphUid;
  const { width, height, groupRects, nodePositions } = layoutGraph(spec);
  const views = spec.views && spec.views.length > 0 ? spec.views : [];
  let activeView = opts.initialView || views[0]?.id || 'all';

  figure.innerHTML = '';

  // Top HUD bar with title + view filter pills + Expand (or zoom/Close in modal)
  const head = document.createElement('div');
  head.className = isModal ? 'blog-diagram-modal-head ce-graph-modal-head' : 'ce-graph-head';

  const titleWrap = document.createElement('div');
  titleWrap.className = 'ce-graph-title-wrap';
  const titleSpan = document.createElement('span');
  titleSpan.className = isModal ? 'blog-diagram-modal-title ce-graph-title' : 'ce-graph-title';
  titleSpan.textContent = spec.title || 'Architecture graph';
  titleWrap.append(titleSpan);
  head.append(titleWrap);

  const actionsWrap = document.createElement('div');
  actionsWrap.className = isModal
    ? 'blog-diagram-modal-controls ce-graph-head-actions'
    : 'ce-graph-head-actions';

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
      btn.dataset.view = v.id;
      btn.textContent = v.label;
      btn.setAttribute('aria-selected', v.id === activeView ? 'true' : 'false');
      pillGroup.append(btn);
      pills.push(btn);
    }
    actionsWrap.append(pillGroup);
  }

  let zoomOutBtn: HTMLButtonElement | null = null;
  let zoomResetBtn: HTMLButtonElement | null = null;
  let zoomInBtn: HTMLButtonElement | null = null;
  let expandBtn: HTMLButtonElement | null = null;

  if (isModal) {
    const zoomGroup = document.createElement('div');
    zoomGroup.className = 'ce-graph-zoom-controls';

    zoomOutBtn = document.createElement('button');
    zoomOutBtn.type = 'button';
    zoomOutBtn.className = 'btn btn--sm';
    zoomOutBtn.textContent = '-';
    zoomOutBtn.setAttribute('aria-label', 'Zoom out');

    zoomResetBtn = document.createElement('button');
    zoomResetBtn.type = 'button';
    zoomResetBtn.className = 'btn btn--sm measured';
    zoomResetBtn.textContent = '100%';

    zoomInBtn = document.createElement('button');
    zoomInBtn.type = 'button';
    zoomInBtn.className = 'btn btn--sm';
    zoomInBtn.textContent = '+';
    zoomInBtn.setAttribute('aria-label', 'Zoom in');

    const closeBtn = document.createElement('button');
    closeBtn.type = 'button';
    closeBtn.className = 'btn btn--primary btn--sm';
    closeBtn.textContent = 'Close';
    closeBtn.addEventListener('click', () => opts.onClose?.());

    zoomGroup.append(zoomOutBtn, zoomResetBtn, zoomInBtn, closeBtn);
    actionsWrap.append(zoomGroup);
  } else {
    expandBtn = document.createElement('button');
    expandBtn.type = 'button';
    expandBtn.className = 'btn btn--sm ce-graph-expand-btn';
    expandBtn.textContent = 'Expand';
    expandBtn.setAttribute('aria-label', `Expand ${spec.title || 'architecture diagram'}`);
    actionsWrap.append(expandBtn);
  }

  head.append(actionsWrap);
  figure.append(head);

  // Canvas stage (or pan/zoom viewport in modal)
  const stage = document.createElement('div');
  stage.className = isModal ? 'blog-diagram-modal-stage ce-graph-modal-stage' : 'ce-graph-stage';
  let viewport: HTMLDivElement | null = null;
  if (isModal) {
    viewport = document.createElement('div');
    viewport.className = 'blog-diagram-modal-viewport ce-graph-modal-viewport';
    viewport.append(stage);
  }

  const svg = el('svg', {
    class: 'ce-graph-svg',
    viewBox: `0 0 ${width} ${height}`,
    role: 'img',
    'aria-label': spec.title || 'CodeExplorer architecture diagram',
  });

  // Defs: 32px spatial dot grid (exact ontologyCanvasRenderer pattern) + drop shadow
  const defs = el('defs');
  const pat = el('pattern', {
    id: `ce-dot-grid-${uid}`,
    width: 32,
    height: 32,
    patternUnits: 'userSpaceOnUse',
  });
  pat.append(el('rect', { x: 1, y: 1, width: 1.5, height: 1.5, fill: 'rgba(148, 163, 184, 0.14)' }));
  defs.append(pat);
  svg.append(defs);

  // Deep space canvas backdrop
  svg.append(el('rect', { x: 0, y: 0, width, height, fill: '#0b101b' }));
  svg.append(el('rect', { x: 0, y: 0, width, height, fill: `url(#ce-dot-grid-${uid})` }));

  const groupsLayer = el('g', { class: 'ce-graph-groups' });
  const edgesLayer = el('g', { class: 'ce-graph-edges' });
  const nodesLayer = el('g', { class: 'ce-graph-nodes' });
  const edgePillsLayer = el('g', { class: 'ce-graph-edge-pills' });
  svg.append(groupsLayer, edgesLayer, nodesLayer, edgePillsLayer);

  const nodeMap = new Map<string, CeGraphNode>();
  for (const n of spec.nodes) nodeMap.set(n.id, n);

  // 1. Subtle dashed module boundary capsules
  for (const g of spec.groups) {
    const r = groupRects.get(g.id);
    if (!r) continue;
    const isOk = g.tone === 'ok';
    const isWarn = g.tone === 'tolerated';
    const isBad = g.tone === 'violation';

    const capsuleBorder = isOk
      ? 'rgba(52, 211, 153, 0.28)'
      : isWarn
        ? 'rgba(251, 191, 36, 0.28)'
        : isBad
          ? 'rgba(248, 113, 113, 0.32)'
          : 'rgba(148, 163, 184, 0.22)';

    const grp = el('g', { class: 'ce-graph-group', 'data-group': g.id });
    grp.append(
      el('rect', {
        x: r.x,
        y: r.y,
        width: r.w,
        height: r.h,
        rx: 12,
        fill: 'rgba(15, 23, 42, 0.34)',
        stroke: capsuleBorder,
        'stroke-width': 1,
        'stroke-dasharray': '5 4',
      }),
    );

    // Compact top-left module badge pill
    const lblText = g.label;
    const lblW = Math.max(88, Math.round(lblText.length * 6.4 + 18));
    grp.append(
      el('rect', {
        x: r.x + 12,
        y: r.y - 10,
        width: lblW,
        height: 20,
        rx: 6,
        fill: '#0f172a',
        stroke: capsuleBorder,
        'stroke-width': 1,
      }),
    );
    const label = el('text', {
      x: r.x + 12 + lblW / 2,
      y: r.y + 3.5,
      'text-anchor': 'middle',
      fill: '#94a3b8',
      'font-size': 10.5,
      'font-family': 'var(--font-mono)',
      'letter-spacing': '0.02em',
    });
    label.textContent = lblText;
    grp.append(label);
    groupsLayer.append(grp);
  }

  // 2. Rim-to-rim Bezier edges + notched arrowheads + dark monospace edge pills
  interface EdgeBinding {
    edge: CeGraphEdge;
    lineGroup: SVGGElement;
    pillGroup: SVGGElement;
  }
  const edgeBindings: EdgeBinding[] = [];

  for (const edge of spec.edges) {
    const fromPos = nodePositions.get(edge.from);
    const toPos = nodePositions.get(edge.to);
    const fromNode = nodeMap.get(edge.from);
    const toNode = nodeMap.get(edge.to);
    if (!fromPos || !toPos || !fromNode || !toNode) continue;

    const tone = normalizeTone(edge.status || edge.tone);
    const style = EDGE_STYLE[tone];
    const isDashed = edge.dashed ?? tone === 'tolerated';
    const sameGroup = fromNode.group === toNode.group;
    const { d, mx, my, endAngle, tipX, tipY } = buildRimEdge(fromPos, toPos, sameGroup, edge.curve || 0);

    const lineGroup = el('g', {
      class: `ce-graph-edge ce-graph-edge--${tone}`,
      'data-from': edge.from,
      'data-to': edge.to,
    });

    // Wide transparent hit area
    lineGroup.append(
      el('path', {
        d,
        fill: 'none',
        stroke: 'transparent',
        'stroke-width': 16,
      }),
    );

    // Luminous curve
    lineGroup.append(
      el('path', {
        class: 'ce-graph-edge-line',
        d,
        fill: 'none',
        stroke: style.stroke,
        'stroke-width': 1.8,
        'stroke-dasharray': isDashed ? '5 4' : undefined,
        'stroke-linecap': 'round',
      }),
    );

    // Authentic ontologyCanvasRenderer notched chevron arrowhead
    const arrowDeg = (endAngle * 180) / Math.PI;
    const arrow = el('path', {
      d: 'M 0 0 L -8.5 -4.4 L -6.4 0 L -8.5 4.4 Z',
      fill: style.stroke,
      transform: `translate(${tipX.toFixed(1)} ${tipY.toFixed(1)}) rotate(${arrowDeg.toFixed(1)})`,
    });
    lineGroup.append(arrow);

    // Compact dark monospace edge pill rendered above nodes/edges
    const pillGroup = el('g', {
      class: `ce-graph-edge ce-graph-edge-pill ce-graph-edge--${tone}`,
      'data-from': edge.from,
      'data-to': edge.to,
    });
    const pillW = Math.max(52, Math.round(edge.label.length * 6.5 + 16));
    const pillH = 19;
    pillGroup.append(
      el('rect', {
        x: mx - pillW / 2,
        y: my - pillH / 2,
        width: pillW,
        height: pillH,
        rx: 5,
        fill: 'rgba(15, 23, 42, 0.94)',
        stroke: style.pillBorder,
        'stroke-width': 1,
      }),
    );
    const pillText = el('text', {
      x: mx,
      y: my + 3.5,
      'text-anchor': 'middle',
      fill: style.pillText,
      'font-size': 10,
      'font-family': 'var(--font-mono)',
      'font-weight': 500,
    });
    pillText.textContent = edge.label;
    pillGroup.append(pillText);

    edgesLayer.append(lineGroup);
    edgePillsLayer.append(pillGroup);
    edgeBindings.push({ edge, lineGroup, pillGroup });
  }

  // 3. Authentic CodeExplorer 3-shape icon tokens + bottom label pills + rim badges
  interface NodeBinding {
    node: CeGraphNode;
    el: SVGGElement;
  }
  const nodeBindings: NodeBinding[] = [];

  for (const node of spec.nodes) {
    const pos = nodePositions.get(node.id);
    if (!pos) continue;
    const vis = getEntityVisual(node.kind);
    const tone = normalizeTone(node.status || node.tone);
    const halo = TONE_HALO[tone];

    const g = el('g', {
      class: `ce-graph-node ce-graph-node--${tone}`,
      'data-node': node.id,
      tabindex: '0',
      role: 'group',
      'aria-label': `${node.label} (${node.kind})`,
    });

    // Subtle colored status halo around non-default nodes (or on hover)
    if (tone !== 'default') {
      g.append(
        buildTokenShapeElement(vis.shape, pos.cx, pos.cy, pos.r + 7, {
          fill: halo.fill,
        }),
      );
      g.append(
        buildTokenShapeElement(vis.shape, pos.cx, pos.cy, pos.r + 4.5, {
          fill: 'none',
          stroke: halo.ring,
          'stroke-width': 1.25,
          'stroke-dasharray': tone === 'tolerated' ? '4 3' : undefined,
          opacity: 0.85,
        }),
      );
    }

    // Solid colored CodeExplorer icon token + crisp white outer rim
    g.append(
      buildTokenShapeElement(vis.shape, pos.cx, pos.cy, pos.r, {
        fill: vis.bgColor,
        stroke: 'rgba(226, 232, 240, 0.88)',
        'stroke-width': 1.8,
      }),
    );

    // Exact 64x64 normalized white vector glyph from iconRegistry.ts
    const glyphSize = pos.r * 1.24;
    const iconSvg = el('svg', {
      x: pos.cx - glyphSize / 2,
      y: pos.cy - glyphSize / 2,
      width: glyphSize,
      height: glyphSize,
      viewBox: '14 6.5 36 36',
    });
    const iconGroup = el('g', {
      stroke: '#f8fafc',
      'stroke-width': 2.4,
      'stroke-linecap': 'round',
      'stroke-linejoin': 'round',
      fill: 'none',
      opacity: 0.97,
    });
    iconGroup.innerHTML = vis.rawIconSvg;
    iconSvg.append(iconGroup);
    g.append(iconSvg);

    // Top-right rim badge pill (exact ontologyCanvasRenderer -42 deg placement)
    const rimBadge = node.badge || vis.code;
    const badgeW = Math.max(24, Math.round(rimBadge.length * 6.2 + 11));
    const badgeH = 17;
    const bx = pos.cx + pos.r * 0.72 - badgeW / 2 + 6;
    const by = pos.cy - pos.r * 0.76 - badgeH / 2;
    g.append(
      el('rect', {
        x: bx,
        y: by,
        width: badgeW,
        height: badgeH,
        rx: 8.5,
        fill: '#0f172a',
        stroke: halo.badgeBorder,
        'stroke-width': 1.1,
      }),
    );
    const bTxt = el('text', {
      x: bx + badgeW / 2,
      y: by + badgeH / 2 + 3.2,
      'text-anchor': 'middle',
      fill: halo.badgeText,
      'font-size': 9.5,
      'font-family': 'var(--font-mono)',
      'font-weight': 500,
    });
    bTxt.textContent = rimBadge;
    g.append(bTxt);

    // Centered dark slate label pill below the token (exact all_services.png / selected_services.png look)
    const namePillW = Math.min(274, Math.max(96, Math.round(node.label.length * 7.6 + 18)));
    const namePillH = 22;
    const nameY = pos.cy + pos.r + 10;
    g.append(
      el('rect', {
        x: pos.cx - namePillW / 2,
        y: nameY,
        width: namePillW,
        height: namePillH,
        rx: 5,
        fill: 'rgba(15, 23, 42, 0.92)',
        stroke:
          tone === 'default'
            ? 'rgba(148, 163, 184, 0.24)'
            : halo.badgeBorder,
        'stroke-width': 1,
      }),
    );
    const nameTxt = el('text', {
      x: pos.cx,
      y: nameY + 14.5,
      'text-anchor': 'middle',
      fill: '#f1f5f9',
      'font-size': 12.2,
      'font-weight': 500,
      'font-family': 'var(--font-sans)',
    });
    nameTxt.textContent = node.label;
    g.append(nameTxt);

    const subtitleText = node.subtitle || node.meta;
    if (subtitleText) {
      const subTxt = el('text', {
        x: pos.cx,
        y: nameY + namePillH + 14,
        'text-anchor': 'middle',
        fill: '#94a3b8',
        'font-size': 10.5,
        'font-family': 'var(--font-mono)',
      });
      subTxt.textContent = subtitleText;
      g.append(subTxt);
    }

    nodesLayer.append(g);
    nodeBindings.push({ node, el: g });
  }

  stage.append(svg);
  if (isModal && viewport) {
    figure.append(viewport);
  } else {
    figure.append(stage);
  }

  // Footer with compact legend + interactive click-selection status
  const foot = document.createElement('div');
  foot.className = isModal ? 'ce-graph-foot ce-graph-modal-foot' : 'ce-graph-foot';

  const legend = document.createElement('div');
  legend.className = 'ce-graph-legend';
  const legendItems: CeGraphLegendItem[] =
    spec.legend && spec.legend.length > 0
      ? spec.legend
      : [
          { label: 'Owning path', tone: 'ok' },
          { label: '[NEW] Blocked', tone: 'violation' },
          { label: '[TOL] Baseline', tone: 'tolerated' },
        ];
  for (const item of legendItems) {
    const span = document.createElement('span');
    const cls =
      item.tone === 'ok'
        ? 'ce-graph-key--ok'
        : item.tone === 'violation'
          ? 'ce-graph-key--bad'
          : item.tone === 'tolerated'
            ? 'ce-graph-key--warn'
            : 'ce-graph-key--info';
    span.className = `ce-graph-key ${cls}`;
    span.textContent = item.label;
    legend.append(span);
  }

  const normalizeHint = (raw?: string): string => {
    const base = raw || 'Click any node or edge to inspect details.';
    return base.replace(/\bHover\b/g, 'Click');
  };

  const getDefaultStatus = (): string => {
    const hint = normalizeHint(views.find((v) => v.id === activeView)?.hint || spec.subtitle);
    return isModal ? `${hint} Drag to pan, scroll wheel to zoom, press Esc to close.` : hint;
  };

  const status = document.createElement('div');
  status.className = 'ce-graph-status';
  status.textContent = getDefaultStatus();

  foot.append(legend, status);
  figure.append(foot);

  // View filtering + click-to-focus highlighting (no hover flicker)
  let selectedNodeId: string | null = opts.initialSelectedNodeId ?? null;
  let selectedEdge: CeGraphEdge | null =
    typeof opts.initialSelectedEdgeIndex === 'number' &&
    opts.initialSelectedEdgeIndex >= 0 &&
    opts.initialSelectedEdgeIndex < edgeBindings.length
      ? edgeBindings[opts.initialSelectedEdgeIndex].edge
      : null;

  const isEdgeInView = (edge: CeGraphEdge): boolean =>
    !edge.views || edge.views.length === 0 || edge.views.includes(activeView);

  const applyState = (): void => {
    const activeNodes = new Set<string>();
    for (const { edge, lineGroup, pillGroup } of edgeBindings) {
      const inView = isEdgeInView(edge);
      lineGroup.style.display = inView ? '' : 'none';
      pillGroup.style.display = inView ? '' : 'none';
      if (!inView) continue;

      let opacity = '1';
      if (selectedEdge) {
        opacity = selectedEdge === edge ? '1' : '0.18';
      } else if (selectedNodeId) {
        const incident = edge.from === selectedNodeId || edge.to === selectedNodeId;
        opacity = incident ? '1' : '0.16';
        if (incident) {
          activeNodes.add(edge.from);
          activeNodes.add(edge.to);
        }
      }
      lineGroup.style.opacity = opacity;
      pillGroup.style.opacity = opacity;
    }

    if (selectedEdge) {
      activeNodes.add(selectedEdge.from);
      activeNodes.add(selectedEdge.to);
    }
    if (selectedNodeId) {
      activeNodes.add(selectedNodeId);
    }

    for (const { node, el: nodeEl } of nodeBindings) {
      const dim = (selectedNodeId || selectedEdge) && !activeNodes.has(node.id);
      nodeEl.style.opacity = dim ? '0.28' : '1';
      nodeEl.setAttribute('aria-pressed', selectedNodeId === node.id ? 'true' : 'false');
    }

    if (selectedEdge) {
      status.textContent =
        selectedEdge.note ||
        selectedEdge.detail ||
        `${selectedEdge.from} -[${selectedEdge.label}]-> ${selectedEdge.to}`;
    } else if (selectedNodeId) {
      const n = nodeMap.get(selectedNodeId);
      const sub = n?.note || n?.detail || n?.subtitle || n?.meta;
      status.textContent = sub ? `${n?.label} (${n?.kind}): ${sub}` : `${n?.label} (${n?.kind})`;
    } else {
      status.textContent = getDefaultStatus();
    }
  };

  for (const btn of pills) {
    btn.addEventListener('click', () => {
      activeView = btn.dataset.view || 'all';
      for (const b of pills) {
        b.setAttribute('aria-selected', b.dataset.view === activeView ? 'true' : 'false');
      }
      selectedNodeId = null;
      selectedEdge = null;
      applyState();
    });
  }

  let suppressClickAfterDrag = false;

  const toggleNode = (nodeId: string, e: Event) => {
    if (suppressClickAfterDrag) return;
    e.stopPropagation();
    selectedEdge = null;
    selectedNodeId = selectedNodeId === nodeId ? null : nodeId;
    applyState();
  };

  const toggleEdge = (edge: CeGraphEdge, e: Event) => {
    if (suppressClickAfterDrag) return;
    e.stopPropagation();
    selectedNodeId = null;
    selectedEdge = selectedEdge === edge ? null : edge;
    applyState();
  };

  for (const { node, el: nodeEl } of nodeBindings) {
    nodeEl.setAttribute('role', 'button');
    nodeEl.setAttribute('aria-pressed', 'false');
    nodeEl.addEventListener('click', (e) => toggleNode(node.id, e));
    nodeEl.addEventListener('keydown', (e: KeyboardEvent) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        toggleNode(node.id, e);
      }
    });
  }

  for (const { edge, lineGroup, pillGroup } of edgeBindings) {
    lineGroup.addEventListener('click', (e) => toggleEdge(edge, e));
    pillGroup.addEventListener('click', (e) => toggleEdge(edge, e));
  }

  // Click empty canvas to clear selection
  svg.addEventListener('click', () => {
    if (suppressClickAfterDrag) return;
    if (selectedNodeId || selectedEdge) {
      selectedNodeId = null;
      selectedEdge = null;
      applyState();
    }
  });

  if (expandBtn) {
    expandBtn.addEventListener('click', () => {
      const edgeIdx = selectedEdge
        ? edgeBindings.findIndex((b) => b.edge === selectedEdge)
        : null;
      openCeGraphModal(spec, activeView, selectedNodeId, edgeIdx);
    });
  }

  applyState();

  // Pan/zoom controller when mounted inside the expanded modal
  if (isModal && viewport && zoomOutBtn && zoomResetBtn && zoomInBtn) {
    const vp = viewport;
    const zOut = zoomOutBtn;
    const zReset = zoomResetBtn;
    const zIn = zoomInBtn;

    const vpRect = vp.getBoundingClientRect();
    const fitScale = Math.min(
      1.65,
      Math.max(360, vpRect.width - 48) / width,
      Math.max(260, vpRect.height - 48) / height,
    );
    const baseW = width * Math.max(0.85, fitScale);
    const baseH = height * Math.max(0.85, fitScale);

    let scale = 1;
    let panX = 0;
    let panY = 0;
    let pointerDown = false;
    let dragging = false;
    let downX = 0;
    let downY = 0;
    let startPanX = 0;
    let startPanY = 0;

    const applyTransform = () => {
      svg.style.display = 'block';
      svg.style.width = `${Math.round(baseW * scale)}px`;
      svg.style.height = `${Math.round(baseH * scale)}px`;
      svg.style.maxWidth = 'none';
      stage.style.transform = `translate(${Math.round(panX)}px, ${Math.round(panY)}px)`;
      zReset.textContent = `${Math.round(scale * 100)}%`;
    };

    const clampScale = (next: number) => Math.max(0.5, Math.min(3.5, next));

    const onZoomOut = () => {
      scale = clampScale(scale / 1.2);
      applyTransform();
    };
    const onZoomIn = () => {
      scale = clampScale(scale * 1.2);
      applyTransform();
    };
    const onReset = () => {
      scale = 1;
      panX = 0;
      panY = 0;
      applyTransform();
    };
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const factor = e.deltaY < 0 ? 1.12 : 1 / 1.12;
      scale = clampScale(scale * factor);
      applyTransform();
    };
    const onPointerDown = (e: PointerEvent) => {
      if (e.button !== 0) return;
      pointerDown = true;
      dragging = false;
      suppressClickAfterDrag = false;
      downX = e.clientX;
      downY = e.clientY;
      startPanX = panX;
      startPanY = panY;
    };
    const onPointerMove = (e: PointerEvent) => {
      if (!pointerDown) return;
      const dx = e.clientX - downX;
      const dy = e.clientY - downY;
      if (!dragging && Math.hypot(dx, dy) >= 5) {
        dragging = true;
        vp.setPointerCapture(e.pointerId);
      }
      if (dragging) {
        panX = startPanX + dx;
        panY = startPanY + dy;
        applyTransform();
      }
    };
    const onPointerUp = (e: PointerEvent) => {
      if (dragging) {
        suppressClickAfterDrag = true;
        setTimeout(() => {
          suppressClickAfterDrag = false;
        }, 0);
        if (vp.hasPointerCapture(e.pointerId)) {
          vp.releasePointerCapture(e.pointerId);
        }
      }
      pointerDown = false;
      dragging = false;
    };

    zOut.addEventListener('click', onZoomOut);
    zIn.addEventListener('click', onZoomIn);
    zReset.addEventListener('click', onReset);
    vp.addEventListener('wheel', onWheel, { passive: false });
    vp.addEventListener('pointerdown', onPointerDown);
    vp.addEventListener('pointermove', onPointerMove);
    vp.addEventListener('pointerup', onPointerUp);
    vp.addEventListener('pointercancel', onPointerUp);

    applyTransform();

    return () => {
      zOut.removeEventListener('click', onZoomOut);
      zIn.removeEventListener('click', onZoomIn);
      zReset.removeEventListener('click', onReset);
      vp.removeEventListener('wheel', onWheel);
      vp.removeEventListener('pointerdown', onPointerDown);
      vp.removeEventListener('pointermove', onPointerMove);
      vp.removeEventListener('pointerup', onPointerUp);
      vp.removeEventListener('pointercancel', onPointerUp);
    };
  }

  return () => {};
}

export function renderBlogCeGraphs(root: HTMLElement | null): void {
  if (!root || typeof window === 'undefined') return;
  const figures = Array.from(root.querySelectorAll<HTMLElement>('figure.blog-ce-graph[data-ce-graph]'));
  for (const fig of figures) {
    if (fig.dataset.ceRendered === 'true') continue;
    const raw = fig.getAttribute('data-ce-graph');
    if (!raw) continue;
    try {
      const spec = JSON.parse(raw) as CeGraphSpec;
      if (!Array.isArray(spec.groups) || !Array.isArray(spec.nodes) || !Array.isArray(spec.edges)) {
        continue;
      }
      mountCeGraph(fig, spec);
      fig.dataset.ceRendered = 'true';
    } catch {
      // Leave JSON fallback code block visible
    }
  }
}
