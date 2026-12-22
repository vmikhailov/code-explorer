import { EntityKind } from './types';

/**
 * Semantic 3-shape visual grammar across all CodeExplorer views:
 * - `ellipse`: single code, workload, or logical entity (Service, App, Class, Function, Module, Domain)
 * - `round-rectangle`: single data store, broker, external boundary, or physical filesystem entity
 * - `round-hexagon`: collapsed cluster or group container (`×N` members)
 */
export type NodeShape = 'ellipse' | 'round-rectangle' | 'round-hexagon';

export interface EntityBadgeSpec {
  kind: EntityKind;
  code: string;
  label: string;
  bgColor: string;
  borderColor: string;
  shape: NodeShape;
  layer: 1 | 2 | 3 | 4 | 5;
  rawIconSvg: string;
}

/**
 * Exact width/height aspect ratio of a regular flat-top hexagon (`2 / sqrt(3) ≈ 1.1547`).
 * Cytoscape's `round-hexagon` stretches vertices into a unit square, so hexagon nodes must set
 * `width = height * HEXAGON_ASPECT_RATIO` to preserve true 120° regular hexagon geometry.
 */
export const HEXAGON_ASPECT_RATIO = 2 / Math.sqrt(3);
export const HEXAGON_VIEWBOX_WIDTH = 74;
export const HEXAGON_VIEWBOX_HEIGHT = 64;

/**
 * Regular flat-top rounded hexagon in a 74x64 viewBox (aspect ratio 74/64 ≈ 2/sqrt(3)).
 * All 6 sides have equal length (34) and all interior angles are 120°.
 */
export const HEXAGON_OUTER_PATH =
  'M 23.5 2.6 H 50.5 Q 54 2.6 55.75 5.6 L 69.25 29 Q 71 32 69.25 35 L 55.75 58.4 Q 54 61.4 50.5 61.4 H 23.5 Q 20 61.4 18.25 58.4 L 4.75 35 Q 3 32 4.75 29 L 18.25 5.6 Q 20 2.6 23.5 2.6 Z';

/**
 * Inset regular flat-top rounded hexagon contour for dashed cluster framing inside 74x64 node SVGs.
 */
export const HEXAGON_INNER_DASHED_PATH =
  'M 25.25 6.45 H 48.75 Q 51.75 6.45 53.25 9.05 L 65 29.4 Q 66.5 32 65 34.6 L 53.25 54.95 Q 51.75 57.55 48.75 57.55 H 25.25 Q 22.25 57.55 20.75 54.95 L 9 34.6 Q 7.5 32 9 29.4 L 20.75 9.05 Q 22.25 6.45 25.25 6.45 Z';

/**
 * Global single source of truth for all CodeExplorer entity icons, colors, and semantic shapes.
 * Every canonical ontology NodeKind (L1–L5) plus UI meta-kinds (`Group`, `Interface`, `Enum`, `Struct`, `DataSet`)
 * has a unique vector glyph inside a normalized 64x64 coordinate space (centered at (32, 24.5)).
 */
export const ENTITY_ICON_SPECS: Record<string, EntityBadgeSpec> = {
  // ── Layer 5: Logical & Architectural Grouping ────────────────────────────────
  Domain: {
    kind: 'Domain',
    code: 'DOM',
    label: 'Domain',
    bgColor: '#4338ca',
    borderColor: '#312e81',
    shape: 'ellipse',
    layer: 5,
    rawIconSvg: `
      <circle cx="32" cy="24" r="11" />
      <ellipse cx="32" cy="24" rx="5.2" ry="11" />
      <line x1="21" y1="24" x2="43" y2="24" />
    `,
  },
  BoundedContext: {
    kind: 'BoundedContext',
    code: 'CTX',
    label: 'Bounded Context',
    bgColor: '#7c3aed',
    borderColor: '#4c1d95',
    shape: 'ellipse',
    layer: 5,
    rawIconSvg: `
      <rect x="20" y="14" width="24" height="20" rx="4" stroke-dasharray="4 2.5" />
      <circle cx="28" cy="24" r="3" />
      <circle cx="36" cy="24" r="3" />
    `,
  },
  Cluster: {
    kind: 'Cluster',
    code: 'CLU',
    label: 'Cluster',
    bgColor: '#4f46e5',
    borderColor: '#a5b4fc',
    shape: 'round-hexagon',
    layer: 5,
    rawIconSvg: `
      <circle cx="32" cy="24" r="3.4" />
      <circle cx="32" cy="14" r="2.6" />
      <circle cx="22.5" cy="29.5" r="2.6" />
      <circle cx="41.5" cy="29.5" r="2.6" />
      <path d="M32 16.6 L32 20.6 M29.1 25.8 L24.7 28.2 M34.9 25.8 L39.3 28.2" />
    `,
  },
  Group: {
    kind: 'Group',
    code: 'GRP',
    label: 'Cluster / Group',
    bgColor: '#4f46e5',
    borderColor: '#a5b4fc',
    shape: 'round-hexagon',
    layer: 5,
    rawIconSvg: `
      <circle cx="32" cy="15.5" r="3.6" />
      <circle cx="22" cy="30.5" r="3.6" />
      <circle cx="42" cy="30.5" r="3.6" />
      <path d="M29.8 18.6 L24.2 27.4 M34.2 18.6 L39.8 27.4 M25.8 30.5 L38.2 30.5" />
    `,
  },

  // ── Layer 4: Runtime Workloads, Modules & Contracts ──────────────────────────
  Service: {
    kind: 'Service',
    code: 'SVC',
    label: 'Service',
    bgColor: '#e53935',
    borderColor: '#7f1d1d',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <path d="M32 12 L43 18 L43 30 L32 36 L21 30 L21 18 Z" />
      <path d="M32 24 L32 36 M32 24 L21 18 M32 24 L43 18" />
    `,
  },
  Workload: {
    kind: 'Workload',
    code: 'WKL',
    label: 'Workload',
    bgColor: '#6d28d9',
    borderColor: '#4c1d95',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <polygon points="32 13 44 19 32 25 20 19" />
      <path d="M20 24.5 L32 30.5 L44 24.5" />
      <path d="M20 29.5 L32 35.5 L44 29.5" />
    `,
  },
  App: {
    kind: 'App',
    code: 'APP',
    label: 'App',
    bgColor: '#0288d1',
    borderColor: '#01579b',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <rect x="19" y="14" width="26" height="19" rx="2.5" />
      <line x1="19" y1="20.5" x2="45" y2="20.5" />
      <circle cx="23.5" cy="17.2" r="0.9" fill="#ffffff" stroke="none" />
      <circle cx="26.5" cy="17.2" r="0.9" fill="#ffffff" stroke="none" />
      <circle cx="29.5" cy="17.2" r="0.9" fill="#ffffff" stroke="none" />
      <rect x="23" y="24" width="6" height="5.5" rx="1" stroke-width="1.8" />
      <line x1="32.5" y1="24.5" x2="40.5" y2="24.5" stroke-width="1.8" />
      <line x1="32.5" y1="28.5" x2="37.5" y2="28.5" stroke-width="1.8" />
    `,
  },
  Worker: {
    kind: 'Worker',
    code: 'WRK',
    label: 'Worker',
    bgColor: '#c026d3',
    borderColor: '#86198f',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <path d="M34 12.5 L23.5 24 L31.5 24 L29 35.5 L40.5 23 L32.5 23 Z" />
    `,
  },
  CliTool: {
    kind: 'CliTool',
    code: 'CLI',
    label: 'CLI Tool',
    bgColor: '#d97706',
    borderColor: '#92400e',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <rect x="19" y="14.5" width="26" height="19" rx="3" />
      <path d="M24.5 21 L29 24 L24.5 27" />
      <line x1="32" y1="27" x2="38" y2="27" />
    `,
  },
  Module: {
    kind: 'Module',
    code: 'MOD',
    label: 'Module',
    bgColor: '#2563eb',
    borderColor: '#1e40af',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <rect x="21" y="14" width="9" height="9" rx="1.8" />
      <rect x="34" y="14" width="9" height="9" rx="1.8" />
      <rect x="21" y="26.5" width="9" height="9" rx="1.8" />
      <rect x="34" y="26.5" width="9" height="9" rx="1.8" />
    `,
  },
  Library: {
    kind: 'Library',
    code: 'LIB',
    label: 'Library',
    bgColor: '#4b5563',
    borderColor: '#1f2937',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <rect x="20.5" y="14.5" width="5.5" height="19.5" rx="1" />
      <rect x="28.5" y="14.5" width="5.5" height="19.5" rx="1" />
      <path d="M36.5 15.5 L42 14.5 L44 33 L38.5 34 Z" />
    `,
  },
  TestSuite: {
    kind: 'TestSuite',
    code: 'TST',
    label: 'Test Suite',
    bgColor: '#059669',
    borderColor: '#065f46',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <path d="M32 13 L43 17 V24.5 C43 30.5 32 35.5 32 35.5 C32 35.5 21 30.5 21 24.5 V17 Z" />
      <path d="M27 24 L30.5 27.5 L37 21" stroke-width="2.6" />
    `,
  },
  Endpoint: {
    kind: 'Endpoint',
    code: 'EPT',
    label: 'Endpoint',
    bgColor: '#0891b2',
    borderColor: '#155e75',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <circle cx="23.5" cy="24" r="3.8" />
      <path d="M27.5 24 H42 M37 19 L42 24 L37 29" />
    `,
  },
  Job: {
    kind: 'Job',
    code: 'JOB',
    label: 'Scheduled Job',
    bgColor: '#ea580c',
    borderColor: '#9a3412',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <circle cx="32" cy="24" r="10.5" />
      <path d="M32 18 V24 L36.5 27" />
    `,
  },
  Policy: {
    kind: 'Policy',
    code: 'POL',
    label: 'Auth Policy',
    bgColor: '#0f766e',
    borderColor: '#134e4a',
    shape: 'ellipse',
    layer: 4,
    rawIconSvg: `
      <rect x="23" y="22.5" width="18" height="12.5" rx="2.5" />
      <path d="M26.5 22.5 V18.5 A5.5 5.5 0 0 1 37.5 18.5 V22.5" />
      <circle cx="32" cy="28.5" r="1.4" fill="#ffffff" stroke="none" />
    `,
  },

  // ── Layer 4: Data, Messaging & External Infrastructure (round-rectangle) ─────
  Database: {
    kind: 'Database',
    code: 'DB',
    label: 'Database',
    bgColor: '#7b1fa2',
    borderColor: '#4a148c',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <ellipse cx="32" cy="16" rx="11" ry="3.8" />
      <path d="M21 16 v15 a11 3.8 0 0 0 22 0 v-15" />
      <path d="M21 23.5 a11 3.8 0 0 0 22 0" />
    `,
  },
  DbSchema: {
    kind: 'DbSchema',
    code: 'SCH',
    label: 'DB Schema',
    bgColor: '#8b5cf6',
    borderColor: '#5b21b6',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <rect x="23" y="13" width="18" height="6" rx="1.5" />
      <rect x="19" y="28" width="10" height="6.5" rx="1.5" />
      <rect x="35" y="28" width="10" height="6.5" rx="1.5" />
      <path d="M32 19 V23.5 M24 28 V23.5 H40 V28" stroke-width="1.9" />
    `,
  },
  Table: {
    kind: 'Table',
    code: 'TBL',
    label: 'Table',
    bgColor: '#9333ea',
    borderColor: '#581c87',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <rect x="19" y="14" width="26" height="20" rx="2.5" />
      <line x1="19" y1="20.5" x2="45" y2="20.5" />
      <line x1="19" y1="27" x2="45" y2="27" />
      <line x1="28" y1="20.5" x2="28" y2="34" />
    `,
  },
  Procedure: {
    kind: 'Procedure',
    code: 'PRC',
    label: 'Stored Procedure',
    bgColor: '#6d28d9',
    borderColor: '#4c1d95',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <ellipse cx="32" cy="15.5" rx="10" ry="3.2" />
      <path d="M22 15.5 v14 a10 3.2 0 0 0 20 0 v-14" />
      <path d="M28 22.5 L31.5 25 L28 27.5 M33 27.5 H36.5" />
    `,
  },
  Query: {
    kind: 'Query',
    code: 'QRY',
    label: 'SQL Query',
    bgColor: '#a855f7',
    borderColor: '#6b21a8',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <circle cx="29.5" cy="22" r="7.5" />
      <line x1="35" y1="27.5" x2="42" y2="34.5" stroke-width="2.6" />
    `,
  },
  DataSet: {
    kind: 'DataSet',
    code: 'DST',
    label: 'Data Set',
    bgColor: '#7e22ce',
    borderColor: '#581c87',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <line x1="20" y1="34" x2="44" y2="34" />
      <rect x="22" y="25" width="4.5" height="9" rx="1" />
      <rect x="29.8" y="19" width="4.5" height="15" rx="1" />
      <rect x="37.5" y="14" width="4.5" height="20" rx="1" />
    `,
  },
  Cache: {
    kind: 'Cache',
    code: 'CCH',
    label: 'Cache',
    bgColor: '#db2777',
    borderColor: '#831843',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <rect x="21" y="14" width="22" height="20" rx="2.5" />
      <path d="M33 17.5 L27.5 24.5 H32 L30.5 30.5 L36.5 23.5 H32 Z" stroke-width="1.8" />
    `,
  },
  Transaction: {
    kind: 'Transaction',
    code: 'TXN',
    label: 'Transaction',
    bgColor: '#be185d',
    borderColor: '#831843',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <path d="M23 22 A9.5 9.5 0 0 1 40 19" />
      <polyline points="36.5 19.5 40.5 19.5 40 15.5" />
      <path d="M41 26 A9.5 9.5 0 0 1 24 29" />
      <polyline points="27.5 28.5 23.5 28.5 24 32.5" />
    `,
  },
  Topic: {
    kind: 'Topic',
    code: 'MSG',
    label: 'Topic',
    bgColor: '#f59e0b',
    borderColor: '#b45309',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <rect x="19.5" y="15.5" width="25" height="17" rx="2.5" />
      <path d="M20.5 17 L32 25 L43.5 17" />
    `,
  },
  Message: {
    kind: 'Message',
    code: 'EVT',
    label: 'CQRS Message',
    bgColor: '#eab308',
    borderColor: '#854d0e',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <path d="M20 23.5 L43 14.5 L35.5 34 L31.5 26.5 Z" />
      <line x1="43" y1="14.5" x2="31.5" y2="26.5" stroke-width="1.9" />
    `,
  },
  ExternalService: {
    kind: 'ExternalService',
    code: 'EXT',
    label: 'External Service',
    bgColor: '#0d9488',
    borderColor: '#115e59',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <circle cx="30" cy="25" r="9.5" />
      <path d="M21 25 H39 M30 15.5 A5 9.5 0 0 1 30 34.5 M30 15.5 A5 9.5 0 0 0 30 34.5" stroke-width="1.8" />
      <path d="M36 14 H43 V21 M43 14 L35.5 21.5" stroke-width="2.2" />
    `,
  },
  Cloud: {
    kind: 'Cloud',
    code: 'CLD',
    label: 'Cloud',
    bgColor: '#0284c7',
    borderColor: '#075985',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <path d="M23 30 h18 a5.5 5.5 0 0 0 2 -10.5 a7 7 0 0 0 -13 -3 a5.5 5.5 0 0 0 -7 13.5 z" />
    `,
  },
  CloudResource: {
    kind: 'CloudResource',
    code: 'RES',
    label: 'Cloud Resource',
    bgColor: '#0369a1',
    borderColor: '#0c4a6e',
    shape: 'round-rectangle',
    layer: 4,
    rawIconSvg: `
      <path d="M23 26.5 h18 a4.8 4.8 0 0 0 1.7 -9.2 a6.2 6.2 0 0 0 -11.5 -2.6 a4.8 4.8 0 0 0 -8.2 11.8 z" />
      <rect x="24" y="30.5" width="16" height="4.5" rx="1.2" stroke-width="1.9" />
    `,
  },

  // ── Layer 3: Code & Syntax Symbols (Indigo / Blue family) ────────────────────
  Type: {
    kind: 'Type',
    code: 'CLS',
    label: 'Class',
    bgColor: '#6366f1',
    borderColor: '#3730a3',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <path d="M26 14 C22.5 14 22 16 22 18.5 V21.5 C22 23 20.5 24 19 24 C20.5 24 22 25 22 26.5 V29.5 C22 32 22.5 34 26 34" />
      <path d="M38 14 C41.5 14 42 16 42 18.5 V21.5 C42 23 43.5 24 45 24 C43.5 24 42 25 42 26.5 V29.5 C42 32 41.5 34 38 34" />
      <rect x="29" y="21" width="6" height="6" rx="1.2" transform="rotate(45 32 24)" />
    `,
  },
  Interface: {
    kind: 'Interface',
    code: 'INT',
    label: 'Interface',
    bgColor: '#818cf8',
    borderColor: '#4338ca',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <circle cx="24.5" cy="24" r="5" />
      <line x1="29.5" y1="24" x2="43" y2="24" />
      <circle cx="41.5" cy="24" r="1.5" fill="#ffffff" stroke="none" />
    `,
  },
  Enum: {
    kind: 'Enum',
    code: 'ENM',
    label: 'Enum',
    bgColor: '#4f46e5',
    borderColor: '#312e81',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <circle cx="22.5" cy="17" r="1.8" fill="#ffffff" stroke="none" />
      <circle cx="22.5" cy="24" r="1.8" fill="#ffffff" stroke="none" />
      <circle cx="22.5" cy="31" r="1.8" fill="#ffffff" stroke="none" />
      <line x1="28" y1="17" x2="42" y2="17" />
      <line x1="28" y1="24" x2="42" y2="24" />
      <line x1="28" y1="31" x2="38" y2="31" />
    `,
  },
  Struct: {
    kind: 'Struct',
    code: 'STR',
    label: 'Struct',
    bgColor: '#4338ca',
    borderColor: '#312e81',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <rect x="21" y="14.5" width="22" height="19" rx="2.5" />
      <line x1="21" y1="24" x2="43" y2="24" />
      <circle cx="26" cy="19.2" r="1.4" fill="#ffffff" stroke="none" />
      <circle cx="26" cy="28.8" r="1.4" fill="#ffffff" stroke="none" />
      <line x1="30.5" y1="19.2" x2="38.5" y2="19.2" stroke-width="1.9" />
      <line x1="30.5" y1="28.8" x2="38.5" y2="28.8" stroke-width="1.9" />
    `,
  },
  Function: {
    kind: 'Function',
    code: 'FN',
    label: 'Function',
    bgColor: '#3b82f6',
    borderColor: '#1d4ed8',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <path d="M37 14 C33 14 31.5 16 31 20 L29 31 C28.5 34 27 35.5 24 35.5" />
      <line x1="25" y1="23.5" x2="36.5" y2="23.5" />
    `,
  },
  Member: {
    kind: 'Member',
    code: 'MBR',
    label: 'Member',
    bgColor: '#2563eb',
    borderColor: '#1e3a8a',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <circle cx="23.5" cy="24" r="3" fill="#ffffff" stroke="none" />
      <line x1="30" y1="20.5" x2="42" y2="20.5" />
      <line x1="30" y1="27.5" x2="38" y2="27.5" />
    `,
  },
  Scope: {
    kind: 'Scope',
    code: 'SCP',
    label: 'Scope',
    bgColor: '#475569',
    borderColor: '#1e293b',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <rect x="21" y="15" width="22" height="18" rx="3" stroke-dasharray="3.5 2.5" />
      <path d="M28 21 L25 24 L28 27 M36 21 L39 24 L36 27" stroke-width="1.9" />
    `,
  },
  Parameter: {
    kind: 'Parameter',
    code: 'PRM',
    label: 'Parameter',
    bgColor: '#64748b',
    borderColor: '#334155',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <path d="M26 16 L20 24 L26 32 M38 16 L44 24 L38 32" />
      <circle cx="32" cy="24" r="2.2" fill="#ffffff" stroke="none" />
    `,
  },
  CallArgument: {
    kind: 'CallArgument',
    code: 'ARG',
    label: 'Call Argument',
    bgColor: '#64748b',
    borderColor: '#334155',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <path d="M19 24 H31 M27.5 20.5 L31 24 L27.5 27.5" />
      <circle cx="39" cy="24" r="4.2" />
    `,
  },
  CallLiteral: {
    kind: 'CallLiteral',
    code: 'LIT',
    label: 'Call Literal',
    bgColor: '#64748b',
    borderColor: '#334155',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <path d="M23 23 H28 V28 H23 Z M28 23 C28 19 26 17 23.5 16.5" />
      <path d="M35 23 H40 V28 H35 Z M40 23 C40 19 38 17 35.5 16.5" />
    `,
  },

  // ── Layer 2: Project Boundaries ──────────────────────────────────────────────
  Project: {
    kind: 'Project',
    code: 'PRJ',
    label: 'Project',
    bgColor: '#334155',
    borderColor: '#0f172a',
    shape: 'ellipse',
    layer: 2,
    rawIconSvg: `
      <rect x="20" y="14" width="24" height="20" rx="2.5" />
      <line x1="20" y1="20.5" x2="44" y2="20.5" />
      <path d="M25 26 H33 M25 30 H38" stroke-width="1.9" />
    `,
  },
  EntryPoint: {
    kind: 'EntryPoint',
    code: 'ENT',
    label: 'EntryPoint',
    bgColor: '#0ea5e9',
    borderColor: '#0369a1',
    shape: 'ellipse',
    layer: 2,
    rawIconSvg: `
      <polygon points="25 15 41 24 25 33" />
    `,
  },
  Package: {
    kind: 'Package',
    code: 'PKG',
    label: 'Package',
    bgColor: '#57534e',
    borderColor: '#292524',
    shape: 'ellipse',
    layer: 2,
    rawIconSvg: `
      <rect x="21" y="15.5" width="22" height="18" rx="2.5" />
      <line x1="21" y1="21.5" x2="43" y2="21.5" />
      <line x1="32" y1="15.5" x2="32" y2="25" />
    `,
  },

  // ── Layer 1: Physical Filesystem (round-rectangle) ───────────────────────────
  Folder: {
    kind: 'Folder',
    code: 'DIR',
    label: 'Folder',
    bgColor: '#475569',
    borderColor: '#1e293b',
    shape: 'round-rectangle',
    layer: 1,
    rawIconSvg: `
      <path d="M20 16.5 H28 L30.5 19.5 H44 V33.5 H20 Z" />
    `,
  },
  File: {
    kind: 'File',
    code: 'FIL',
    label: 'Source File',
    bgColor: '#64748b',
    borderColor: '#334155',
    shape: 'round-rectangle',
    layer: 1,
    rawIconSvg: `
      <path d="M23 13.5 H35 L41 19.5 V34.5 H23 Z" />
      <path d="M35 13.5 V19.5 H41" />
    `,
  },
  GitSettings: {
    kind: 'GitSettings',
    code: 'GIT',
    label: 'Git Repo',
    bgColor: '#c2410c',
    borderColor: '#7c2d12',
    shape: 'round-rectangle',
    layer: 1,
    rawIconSvg: `
      <circle cx="25" cy="17.5" r="2.8" />
      <circle cx="39" cy="17.5" r="2.8" />
      <circle cx="25" cy="31.5" r="2.8" />
      <path d="M25 20.5 V28.5 M39 20.5 C39 25 25 25 25 28.5" />
    `,
  },

  // ── Safe Neutral Fallback (never silently mimics Service) ────────────────────
  Unknown: {
    kind: 'Unknown',
    code: 'UNK',
    label: 'Entity',
    bgColor: '#475569',
    borderColor: '#1e293b',
    shape: 'ellipse',
    layer: 3,
    rawIconSvg: `
      <circle cx="32" cy="24" r="10.5" stroke-dasharray="3.5 2.5" />
      <circle cx="32" cy="24" r="2.2" fill="#ffffff" stroke="none" />
    `,
  },
};

const ALIAS_MAP: Record<string, EntityKind> = {
  // L5
  domain: 'Domain',
  domains: 'Domain',
  dom: 'Domain',
  boundedcontext: 'BoundedContext',
  bounded_context: 'BoundedContext',
  context: 'BoundedContext',
  ctx: 'BoundedContext',
  group: 'Group',
  groups: 'Group',
  cluster: 'Cluster',
  clusters: 'Cluster',
  grp: 'Group',
  clu: 'Cluster',
  // L4 Workloads & Modules
  service: 'Service',
  services: 'Service',
  svc: 'Service',
  workload: 'Workload',
  workloads: 'Workload',
  wkl: 'Workload',
  app: 'App',
  apps: 'App',
  ingress: 'App',
  frontendapp: 'App',
  frontend: 'App',
  worker: 'Worker',
  workers: 'Worker',
  wrk: 'Worker',
  clitool: 'CliTool',
  cli_tool: 'CliTool',
  'cli tool': 'CliTool',
  cli: 'CliTool',
  scriptproject: 'CliTool',
  module: 'Module',
  modules: 'Module',
  projectmodule: 'Module',
  mod: 'Module',
  library: 'Library',
  libraries: 'Library',
  sharedlibrary: 'Library',
  lib: 'Library',
  testsuite: 'TestSuite',
  test_suite: 'TestSuite',
  test: 'TestSuite',
  tests: 'TestSuite',
  tst: 'TestSuite',
  endpoint: 'Endpoint',
  endpoints: 'Endpoint',
  ept: 'Endpoint',
  job: 'Job',
  jobs: 'Job',
  scheduledjob: 'Job',
  policy: 'Policy',
  policies: 'Policy',
  pol: 'Policy',
  // L4 Data, Messaging & External
  database: 'Database',
  databases: 'Database',
  db: 'Database',
  dbschema: 'DbSchema',
  schema: 'DbSchema',
  sch: 'DbSchema',
  table: 'Table',
  tables: 'Table',
  tbl: 'Table',
  procedure: 'Procedure',
  procedures: 'Procedure',
  storedprocedure: 'Procedure',
  prc: 'Procedure',
  query: 'Query',
  queries: 'Query',
  qry: 'Query',
  dataset: 'DataSet',
  dst: 'DataSet',
  cache: 'Cache',
  caches: 'Cache',
  cch: 'Cache',
  transaction: 'Transaction',
  transactions: 'Transaction',
  txn: 'Transaction',
  topic: 'Topic',
  topics: 'Topic',
  queue: 'Topic',
  broker: 'Topic',
  msg: 'Topic',
  message: 'Message',
  messages: 'Message',
  event: 'Message',
  evt: 'Message',
  externalservice: 'ExternalService',
  external: 'ExternalService',
  ext: 'ExternalService',
  cloud: 'Cloud',
  cloudservice: 'Cloud',
  cld: 'Cloud',
  aws: 'Cloud',
  cloudresource: 'CloudResource',
  res: 'CloudResource',
  // L3 Syntax
  type: 'Type',
  types: 'Type',
  class: 'Type',
  classes: 'Type',
  cls: 'Type',
  interface: 'Interface',
  interfaces: 'Interface',
  trait: 'Interface',
  protocol: 'Interface',
  int: 'Interface',
  enum: 'Enum',
  enums: 'Enum',
  enm: 'Enum',
  struct: 'Struct',
  structs: 'Struct',
  record: 'Struct',
  str: 'Struct',
  function: 'Function',
  functions: 'Function',
  method: 'Function',
  methods: 'Function',
  fn: 'Function',
  member: 'Member',
  members: 'Member',
  field: 'Member',
  property: 'Member',
  mbr: 'Member',
  scope: 'Scope',
  scopes: 'Scope',
  scp: 'Scope',
  parameter: 'Parameter',
  parameters: 'Parameter',
  param: 'Parameter',
  prm: 'Parameter',
  callargument: 'CallArgument',
  argument: 'CallArgument',
  arg: 'CallArgument',
  callliteral: 'CallLiteral',
  literal: 'CallLiteral',
  lit: 'CallLiteral',
  // L2 Project
  project: 'Project',
  projects: 'Project',
  prj: 'Project',
  entrypoint: 'EntryPoint',
  entrypoints: 'EntryPoint',
  ent: 'EntryPoint',
  package: 'Package',
  packages: 'Package',
  pkg: 'Package',
  // L1 Physical
  folder: 'Folder',
  folders: 'Folder',
  directory: 'Folder',
  dir: 'Folder',
  file: 'File',
  files: 'File',
  fil: 'File',
  gitsettings: 'GitSettings',
  git: 'GitSettings',
};

/**
 * Resolves any entity kind or alias (case-insensitive) to its canonical icon spec.
 * Never silently falls back to `Service` for unknown kinds — returns neutral `Unknown` instead.
 */
export function getEntityIconSpec(kind: EntityKind | string | undefined | null): EntityBadgeSpec {
  if (!kind) return ENTITY_ICON_SPECS.Unknown;
  const direct = ENTITY_ICON_SPECS[kind];
  if (direct) return direct;
  const normalized = ALIAS_MAP[String(kind).trim().toLowerCase()];
  if (normalized && ENTITY_ICON_SPECS[normalized]) {
    return ENTITY_ICON_SPECS[normalized];
  }
  return ENTITY_ICON_SPECS.Unknown;
}

/**
 * Resolves a graph node's canonical visual EntityKind, refining `Type` sub-kinds
 * (`interface`/`trait` -> `Interface`, `enum` -> `Enum`, `struct`/`record` -> `Struct`)
 * when present in node properties.
 */
export function resolveEntityKind(
  rawKind: string | undefined | null,
  properties?: Record<string, string>
): EntityKind {
  const base = getEntityIconSpec(rawKind).kind;
  if (base === 'Type' && properties) {
    const sub = String(properties.sub_kind || properties.type_kind || properties.kind || '')
      .trim()
      .toLowerCase();
    if (sub === 'interface' || sub === 'trait' || sub === 'protocol') return 'Interface';
    if (sub === 'enum' || sub === 'enumeration') return 'Enum';
    if (sub === 'struct' || sub === 'record' || sub === 'value_type') return 'Struct';
  }
  if ((base === 'Project' || base === 'Workload') && properties) {
    const roleRaw = String(properties.entity_kind || properties.primary_role || properties.role || '').trim();
    if (roleRaw) {
      const refined = getEntityIconSpec(roleRaw).kind;
      if (
        refined === 'Service' ||
        refined === 'App' ||
        refined === 'Worker' ||
        refined === 'CliTool' ||
        refined === 'Library' ||
        refined === 'TestSuite'
      ) {
        return refined;
      }
    }
  }
  return base;
}
