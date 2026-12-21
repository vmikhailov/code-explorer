import type * as vscodeTypes from 'vscode';
import * as fs from 'fs';
import * as path from 'path';
import type { ServerTransport } from '../serverTransport';
import type { AiSettings, LlmBridgeService, ModelDescriptor } from './llmBridgeService';

const CE_DIR_NAME = '.ce';
const DOMAINS_JSON_FILE = 'domains.json';
const VSCODE_MODULE_ID = 'vscode';

const ALLOWED_CODICONS = new Set([
  'globe',
  'database',
  'server-process',
  'shield',
  'credit-card',
  'layers',
  'beaker',
  'terminal',
  'browser',
  'cloud',
  'plug',
  'symbol-namespace',
  'tools',
  'pulse',
  'package',
  'organization',
]);

const DOMAIN_PALETTE = [
  '#4f46e5',
  '#0284c7',
  '#059669',
  '#d97706',
  '#7c3aed',
  '#db2777',
  '#2563eb',
  '#0d9488',
  '#ea580c',
];

const IGNORED_SCAN_DIRS = new Set([
  '.git',
  '.ce',
  '.codeexplorer',
  '.vscode',
  '.idea',
  '.github',
  '.gitlab',
  'node_modules',
  'dist',
  'build',
  'out',
  'target',
  'bin',
  'obj',
  'coverage',
  '.next',
  '.nuxt',
  '.turbo',
  '__pycache__',
  '.venv',
  'venv',
  'vendor',
]);

export interface IdentifiedDomainEntry {
  id: string;
  name: string;
  displayName: string;
  description: string;
  icon?: string;
  codicon?: string;
  color?: string;
  projects: string[];
  paths?: string[];
}

export interface WorkspaceDomainsFile {
  version?: number;
  generatedAtUtc?: string;
  model?: string;
  domains: IdentifiedDomainEntry[];
  overrides: Record<string, string>;
}

export interface SkeletonProjectEntry {
  name: string;
  path?: string;
  kind?: string;
  role?: string;
  language?: string;
  framework?: string;
  isTest?: boolean;
  isLibrary?: boolean;
  endpoints?: string[];
  databases?: string[];
}

export interface SkeletonClusterEntry {
  name: string;
  unitCount: number;
  members: string[];
}

export interface SkeletonFolderEntry {
  path: string;
  fileCount: number;
}

export interface WorkspaceDomainSkeleton {
  workspaceName: string;
  isMonolith: boolean;
  projects: SkeletonProjectEntry[];
  topologicalClusters: SkeletonClusterEntry[];
  sourceFolders: SkeletonFolderEntry[];
}

function getVsCode(): typeof vscodeTypes {
  // Lazy require so pure domain functions remain directly testable in Node.js (`--external:vscode`).
  // eslint-disable-next-line @typescript-eslint/no-require-imports
  return require(VSCODE_MODULE_ID) as typeof vscodeTypes;
}

export function getDomainsFilePath(workspaceRoot: string): string {
  return path.join(workspaceRoot, CE_DIR_NAME, DOMAINS_JSON_FILE);
}

function toPascalIdentifier(input: string): string {
  const words = String(input || '')
    .replace(/[^a-zA-Z0-9]+/g, ' ')
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (words.length === 0) {
    return 'Domain';
  }
  return words.map((w) => w.charAt(0).toUpperCase() + w.slice(1)).join('');
}

function toSlugId(input: string): string {
  const slug = String(input || '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return `domain:${slug || 'general'}`;
}

export function sanitizeRelativeDomainPath(raw: string): string | null {
  const clean = String(raw || '')
    .trim()
    .replace(/\\/g, '/')
    .replace(/^\/+|\/+$/g, '')
    .replace(/^\.\//, '');
  if (!clean || clean === '.' || clean.includes('..') || path.isAbsolute(clean)) {
    return null;
  }
  return clean;
}

/**
 * Loads `.ce/domains.json` if present and merges any `overrides` keys back into
 * `domains[].projects` / `domains[].paths` so manual edits and server mutations stay in sync.
 */
export function loadDomainsFile(workspaceRoot?: string): WorkspaceDomainsFile {
  if (!workspaceRoot) {
    return { domains: [], overrides: {} };
  }
  const filePath = getDomainsFilePath(workspaceRoot);
  if (!fs.existsSync(filePath)) {
    return { domains: [], overrides: {} };
  }

  try {
    const raw = fs.readFileSync(filePath, 'utf8');
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object') {
      return { domains: [], overrides: {} };
    }

    const overrides: Record<string, string> = {};
    if (parsed.overrides && typeof parsed.overrides === 'object') {
      for (const [k, v] of Object.entries(parsed.overrides)) {
        if (typeof v === 'string' && k.trim() && v.trim()) {
          overrides[k.trim()] = v.trim();
        }
      }
    }

    const rawDomains = Array.isArray(parsed.domains) ? parsed.domains : [];
    const byKey = new Map<string, IdentifiedDomainEntry>();

    for (let i = 0; i < rawDomains.length; i++) {
      const d = rawDomains[i];
      if (!d || typeof d !== 'object') continue;
      const rawName = String(d.displayName || d.name || '').trim();
      if (!rawName) continue;

      const pascal = toPascalIdentifier(String(d.name || rawName));
      const displayName = String(d.displayName || rawName).trim();
      const projects = Array.isArray(d.projects)
        ? d.projects.map((p: unknown) => String(p || '').trim()).filter(Boolean)
        : Array.isArray(d.services)
          ? d.services.map((p: unknown) => String(p || '').trim()).filter(Boolean)
          : [];
      const paths = Array.isArray(d.paths)
        ? d.paths
            .map((p: unknown) => sanitizeRelativeDomainPath(String(p || '')))
            .filter((p: string | null): p is string => Boolean(p))
        : [];
      const codicon =
        typeof d.codicon === 'string' && ALLOWED_CODICONS.has(d.codicon) ? d.codicon : undefined;

      const entry: IdentifiedDomainEntry = {
        id: typeof d.id === 'string' && d.id.trim() ? d.id.trim() : toSlugId(displayName),
        name: pascal,
        displayName,
        description: typeof d.description === 'string' ? d.description.trim() : '',
        icon: typeof d.icon === 'string' && d.icon.trim() ? d.icon.trim() : undefined,
        codicon,
        color:
          typeof d.color === 'string' && d.color.trim()
            ? d.color.trim()
            : DOMAIN_PALETTE[i % DOMAIN_PALETTE.length],
        projects: Array.from(new Set(projects)),
        paths: Array.from(new Set(paths)),
      };
      byKey.set(displayName.toLowerCase(), entry);
      byKey.set(pascal.toLowerCase(), entry);
    }

    // Reconcile any manual `SET_DOMAIN_OVERRIDE` entries that aren't yet in `domains[].projects`
    const uniqueEntries = new Set<IdentifiedDomainEntry>(byKey.values());
    for (const [targetKey, domName] of Object.entries(overrides)) {
      const lookup = domName.toLowerCase();
      const pascalLookup = toPascalIdentifier(domName).toLowerCase();
      let entry = byKey.get(lookup) || byKey.get(pascalLookup);
      if (!entry) {
        entry = {
          id: toSlugId(domName),
          name: toPascalIdentifier(domName),
          displayName: domName,
          description: '',
          color: DOMAIN_PALETTE[uniqueEntries.size % DOMAIN_PALETTE.length],
          projects: [],
          paths: [],
        };
        byKey.set(lookup, entry);
        uniqueEntries.add(entry);
      }

      if (targetKey.includes('/')) {
        const cleanPath = sanitizeRelativeDomainPath(targetKey);
        if (cleanPath && !entry.paths?.some((p) => p.toLowerCase() === cleanPath.toLowerCase())) {
          entry.paths = [...(entry.paths || []), cleanPath];
        }
      } else if (!entry.projects.some((p) => p.toLowerCase() === targetKey.toLowerCase())) {
        entry.projects.push(targetKey);
      }
    }

    return {
      version: typeof parsed.version === 'number' ? parsed.version : 1,
      generatedAtUtc: typeof parsed.generatedAtUtc === 'string' ? parsed.generatedAtUtc : undefined,
      model: typeof parsed.model === 'string' ? parsed.model : undefined,
      domains: Array.from(uniqueEntries),
      overrides,
    };
  } catch {
    return { domains: [], overrides: {} };
  }
}

export function hasIdentifiedDomains(workspaceRoot?: string): boolean {
  return loadDomainsFile(workspaceRoot).domains.length > 0;
}

export function saveDomainsFile(workspaceRoot: string, config: WorkspaceDomainsFile): string {
  const filePath = getDomainsFilePath(workspaceRoot);
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, `${JSON.stringify(config, null, 2)}\n`, 'utf8');
  return filePath;
}

export function clearDomainsFile(workspaceRoot: string): void {
  const filePath = getDomainsFilePath(workspaceRoot);
  if (fs.existsSync(filePath)) {
    fs.unlinkSync(filePath);
  }
}

/**
 * Scans up to 2 directory levels (filenames/counts only, ZERO file contents)
 * to assist domain partitioning in single-project monoliths.
 */
export function discoverSourceFolders(workspaceRoot: string, maxFolders = 60): SkeletonFolderEntry[] {
  const results: SkeletonFolderEntry[] = [];

  const countShallowFiles = (dirPath: string): number => {
    try {
      const entries = fs.readdirSync(dirPath, { withFileTypes: true });
      let count = 0;
      for (const e of entries) {
        if (e.isFile() && !e.name.startsWith('.')) count++;
      }
      return count;
    } catch {
      return 0;
    }
  };

  try {
    const level1 = fs.readdirSync(workspaceRoot, { withFileTypes: true });
    for (const d1 of level1) {
      if (!d1.isDirectory() || d1.name.startsWith('.') || IGNORED_SCAN_DIRS.has(d1.name)) {
        continue;
      }
      const p1 = path.join(workspaceRoot, d1.name);
      const subDirs: fs.Dirent[] = [];
      try {
        for (const d2 of fs.readdirSync(p1, { withFileTypes: true })) {
          if (d2.isDirectory() && !d2.name.startsWith('.') && !IGNORED_SCAN_DIRS.has(d2.name)) {
            subDirs.push(d2);
          }
        }
      } catch {
        // ignore unreadable directories
      }

      if (subDirs.length > 0) {
        for (const d2 of subDirs) {
          const p2 = path.join(p1, d2.name);
          const rel2 = `${d1.name}/${d2.name}`;
          let fileCount = countShallowFiles(p2);
          // Also check one level deeper (e.g. src/app/billing, src/modules/orders)
          try {
            const level3 = fs.readdirSync(p2, { withFileTypes: true });
            const sub3 = level3.filter(
              (d3) => d3.isDirectory() && !d3.name.startsWith('.') && !IGNORED_SCAN_DIRS.has(d3.name)
            );
            if (sub3.length >= 2 && ['src', 'app', 'apps', 'packages', 'services', 'lib'].includes(d1.name.toLowerCase())) {
              for (const d3 of sub3.slice(0, 15)) {
                const p3 = path.join(p2, d3.name);
                results.push({
                  path: `${rel2}/${d3.name}`,
                  fileCount: Math.max(1, countShallowFiles(p3)),
                });
              }
              continue;
            }
            fileCount += sub3.length;
          } catch {
            // ignore
          }
          results.push({ path: rel2, fileCount: Math.max(1, fileCount) });
        }
      } else {
        results.push({ path: d1.name, fileCount: Math.max(1, countShallowFiles(p1)) });
      }
    }
  } catch {
    return [];
  }

  return results
    .sort((a, b) => b.fileCount - a.fileCount || a.path.localeCompare(b.path))
    .slice(0, maxFolders);
}

/**
 * Collects a compact, source-code-free structural skeleton from the running `ce serve` daemon.
 */
export async function collectDomainSkeleton(
  transport: Pick<ServerTransport, 'get'>,
  workspaceRoot: string
): Promise<WorkspaceDomainSkeleton> {
  const [projectsList, projectNodesResp, servicesList, clustersResp, entrypointsResp, databasesResp] =
    await Promise.all([
      transport.get<string[]>('/api/projects').catch(() => [] as string[]),
      transport
        .get<{ nodes?: Array<{ name: string; filePath?: string; properties?: Record<string, string> }> }>(
          '/api/nodes?kind=Project&limit=500'
        )
        .catch(() => ({ nodes: [] })),
      transport
        .get<
          Array<{
            serviceName: string;
            kind?: string;
            primaryRole?: string;
            language?: string;
            framework?: string;
          }>
        >('/api/ontology/services')
        .catch(() => []),
      transport
        .get<{
          clusters?: Array<{ name: string; unitCount?: number; unit_count?: number; members?: string[] }>;
        }>('/api/clusters')
        .catch(() => ({ clusters: [] })),
      transport
        .get<{ items?: Array<{ name?: string; service?: string; serviceName?: string; route?: string }> }>(
          '/api/catalog/entrypoints'
        )
        .catch(() => ({ items: [] })),
      transport
        .get<{ items?: Array<{ name?: string; service?: string; serviceName?: string; engine?: string }> }>(
          '/api/catalog/databases'
        )
        .catch(() => ({ items: [] })),
    ]);

  const serviceByLow = new Map<string, (typeof servicesList)[number]>();
  for (const s of Array.isArray(servicesList) ? servicesList : []) {
    if (s?.serviceName) {
      serviceByLow.set(s.serviceName.toLowerCase(), s);
    }
  }

  const nodeByLow = new Map<
    string,
    { name: string; filePath?: string; properties?: Record<string, string> }
  >();
  for (const n of projectNodesResp?.nodes || []) {
    if (n?.name) {
      nodeByLow.set(n.name.toLowerCase(), n);
    }
  }

  const epsByService = new Map<string, string[]>();
  for (const ep of entrypointsResp?.items || []) {
    const svc = (ep.serviceName || ep.service || '').toLowerCase();
    const label = (ep.route || ep.name || '').trim();
    if (!svc || !label) continue;
    const arr = epsByService.get(svc) || [];
    if (arr.length < 5 && !arr.includes(label)) {
      arr.push(label);
      epsByService.set(svc, arr);
    }
  }

  const dbsByService = new Map<string, string[]>();
  for (const db of databasesResp?.items || []) {
    const svc = (db.serviceName || db.service || '').toLowerCase();
    const label = (db.name || db.engine || '').trim();
    if (!svc || !label) continue;
    const arr = dbsByService.get(svc) || [];
    if (arr.length < 5 && !arr.includes(label)) {
      arr.push(label);
      dbsByService.set(svc, arr);
    }
  }

  const allNames = new Set<string>();
  for (const p of Array.isArray(projectsList) ? projectsList : []) {
    if (typeof p === 'string' && p.trim() && !p.toLowerCase().startsWith('environment.')) {
      allNames.add(p.trim());
    }
  }
  for (const n of projectNodesResp?.nodes || []) {
    if (n?.name && !n.name.toLowerCase().startsWith('environment.')) {
      allNames.add(n.name.trim());
    }
  }
  for (const s of Array.isArray(servicesList) ? servicesList : []) {
    if (s?.serviceName && !s.serviceName.toLowerCase().startsWith('environment.')) {
      allNames.add(s.serviceName.trim());
    }
  }

  const projects: SkeletonProjectEntry[] = [];
  for (const name of Array.from(allNames).sort((a, b) => a.localeCompare(b))) {
    const low = name.toLowerCase();
    const node = nodeByLow.get(low);
    const svc = serviceByLow.get(low);
    const props = node?.properties || {};
    const isTest =
      props.is_test === 'true' ||
      svc?.kind === 'TestSuite' ||
      /(?:^|[._-])(tests?|specs?)$/i.test(name);
    const isLibrary = props.is_library === 'true' || svc?.kind === 'Library';

    const entry: SkeletonProjectEntry = { name };
    if (node?.filePath) entry.path = node.filePath.replace(/\\/g, '/');
    if (svc?.kind) entry.kind = svc.kind;
    if (svc?.primaryRole || props.role) entry.role = svc?.primaryRole || props.role;
    if (svc?.language || props.language) entry.language = svc?.language || props.language;
    if (svc?.framework) entry.framework = svc.framework;
    if (isTest) entry.isTest = true;
    if (isLibrary) entry.isLibrary = true;
    const eps = epsByService.get(low);
    if (eps && eps.length > 0) entry.endpoints = eps;
    const dbs = dbsByService.get(low);
    if (dbs && dbs.length > 0) entry.databases = dbs;
    projects.push(entry);
  }

  const nonTestProjects = projects.filter((p) => !p.isTest);
  const isMonolith = nonTestProjects.length <= 2;

  const topologicalClusters: SkeletonClusterEntry[] = (clustersResp?.clusters || [])
    .slice(0, 25)
    .map((c) => ({
      name: c.name,
      unitCount: Number(c.unitCount ?? c.unit_count ?? c.members?.length ?? 0),
      members: (c.members || []).slice(0, 30),
    }))
    .filter((c) => c.members.length > 0);

  const sourceFolders = isMonolith ? discoverSourceFolders(workspaceRoot) : [];

  const testProjects = projects.filter((p) => p.isTest);
  const keptProjects = [...nonTestProjects, ...testProjects];

  return {
    workspaceName: path.basename(workspaceRoot),
    isMonolith,
    projects: keptProjects,
    topologicalClusters,
    sourceFolders,
  };
}

export function buildDomainIdentificationPrompt(
  skeleton: WorkspaceDomainSkeleton,
  customHint?: string
): {
  systemPrompt: string;
  userPrompt: string;
  payloadJson: string;
} {
  const nonTestProjects = skeleton.projects.filter((p) => !p.isTest);
  const payloadObj = {
    workspace: skeleton.workspaceName,
    architectureStyle: skeleton.isMonolith ? 'single-project-or-monolith' : 'multi-project',
    projects: nonTestProjects,
    ...(skeleton.topologicalClusters.length > 0
      ? { callGraphClusters: skeleton.topologicalClusters }
      : {}),
    ...(skeleton.sourceFolders.length > 0 ? { sourceFolders: skeleton.sourceFolders } : {}),
  };
  // Local UI validation snapshot only — NEVER dumped into the LLM prompt!
  const payloadJson = JSON.stringify(payloadObj, null, 2);

  const systemPrompt = [
    'You are a Principal Software Architect identifying high-level Business & Architectural Domains using the attached CodeExplorer MCP knowledge-graph tools.',
    'IMPORTANT:',
    '- Do NOT read raw source files from disk and do NOT run shell commands.',
    '- Query the workspace strictly through the CodeExplorer MCP tools (`get_architecture_map`, `get_workspace_clusters`, `get_service_contracts`, `get_project_dependencies`, `inspect_data_lineage`, `find_symbol`, `execute_custom_read_cypher`, `get_taxonomy`).',
    '- Start with `get_architecture_map` and `get_workspace_clusters`. For ambiguous or opaquely-named projects, also check `get_service_contracts`, `get_project_dependencies`, `inspect_data_lineage`, or bounded `execute_custom_read_cypher` (e.g. class hierarchy `MATCH (t:Type)-[:INHERITS_FROM|IMPLEMENTS]->(b:Type) WHERE t.file_path STARTS WITH \'<prefix>\' RETURN t.name, b.name LIMIT 40`, key `:Type`/`:Table` names, or `:File` paths in monoliths). Only inspect types for unclear projects — never dump all classes.',
    '- Once you have explored the graph, respond with STRICT JSON ONLY (no markdown prose outside JSON).',
    'Domain Grouping Rules:',
    '1. Group the workspace into 2 to 8 cohesive, meaningful domains with clear human names (e.g., "Checkout & Billing", "Graph Storage & Query", "IDE Extension & UI").',
    '2. NEVER create 1 domain per project when projects can be grouped logically. Use call-graph clusters, shared databases, service contracts, and project dependencies from CodeExplorer MCP as evidence.',
    '3. In multi-project workspaces, assign EVERY non-test project name from `get_architecture_map` (exact spelling!) to its best matching domain in `projects` (exclude test projects like `*.Tests`).',
    '4. In single-project/monolith workspaces (where <= 2 non-test projects exist), partition top-level source directories across domains using `paths` (relative folder prefixes like `"src/billing"`, `"crates/core"`).',
    '5. `codicon` MUST be one of: globe, database, server-process, shield, credit-card, layers, beaker, terminal, browser, cloud, plug, symbol-namespace, tools, pulse, package, organization.',
  ].join('\n');

  const modeHint = skeleton.isMonolith
    ? `Workspace "${skeleton.workspaceName}" is a single-project / monolith workspace (${skeleton.sourceFolders.length} top-level source folders indexed). Use CodeExplorer MCP tools (and \`execute_custom_read_cypher\` on \`:File\` / \`:Module\` paths) to partition relative folder prefixes into \`paths\`.`
    : `Workspace "${skeleton.workspaceName}" is a multi-project workspace (~${nonTestProjects.length} non-test projects indexed in .ce/graph.db). Use CodeExplorer MCP tools (\`get_architecture_map\`, \`get_workspace_clusters\`, \`get_project_dependencies\`, \`get_service_contracts\`, \`execute_custom_read_cypher\`) to inspect all projects and classify every non-test project into \`projects\`.`;

  const userPrompt = [
    modeHint,
    '',
    'Explore the architecture via CodeExplorer MCP tools now, then respond strictly with JSON matching:',
    '{',
    '  "domains": [',
    '    {',
    '      "name": "PascalCaseIdentifier",',
    '      "displayName": "Human Domain Title",',
    '      "description": "One concise sentence describing what this domain owns.",',
    '      "codicon": "symbol-namespace",',
    '      "projects": ["exact-project-name"],',
    '      "paths": ["optional/relative/folder"]',
    '    }',
    '  ]',
    '}',
    ...(customHint && customHint.trim()
      ? ['', 'Additional Architect Instructions (MUST follow):', customHint.trim()]
      : []),
  ].join('\n');

  return { systemPrompt, userPrompt, payloadJson };
}

export function extractJsonObject(rawText: string): any {
  const trimmed = String(rawText || '').trim();
  if (!trimmed) {
    throw new Error('Model returned an empty response.');
  }

  const fenceMatch = trimmed.match(/```(?:json)?\s*([\s\S]*?)```/i);
  const candidate = fenceMatch ? fenceMatch[1].trim() : trimmed;

  try {
    return JSON.parse(candidate);
  } catch {
    const start = candidate.indexOf('{');
    const end = candidate.lastIndexOf('}');
    if (start >= 0 && end > start) {
      return JSON.parse(candidate.slice(start, end + 1));
    }
    throw new Error('Model response did not contain valid JSON.');
  }
}

/**
 * Validates and normalizes LLM output against the actual workspace skeleton so
 * hallucinated project names or unsafe paths are rejected, and builds `overrides`
 * compatible with `ce-http-server` (`ontology_api.rs`, `topology.rs`) and `ce-intent`.
 */
export function parseAndNormalizeDomainsResponse(
  rawText: string,
  skeleton: WorkspaceDomainSkeleton,
  modelLabel?: string
): WorkspaceDomainsFile {
  const parsed = extractJsonObject(rawText);
  const rawDomains = Array.isArray(parsed?.domains)
    ? parsed.domains
    : Array.isArray(parsed)
      ? parsed
      : null;

  if (!rawDomains || rawDomains.length === 0) {
    throw new Error('Model JSON did not include a non-empty "domains" array.');
  }

  const canonicalProjectByLow = new Map<string, string>();
  for (const p of skeleton.projects) {
    canonicalProjectByLow.set(p.name.toLowerCase(), p.name);
  }

  const assignedProjects = new Set<string>();
  const assignedPaths = new Set<string>();
  const domains: IdentifiedDomainEntry[] = [];
  const overrides: Record<string, string> = {};
  const usedIds = new Set<string>();

  for (let i = 0; i < rawDomains.length; i++) {
    const d = rawDomains[i];
    if (!d || typeof d !== 'object') continue;

    const displayName = String(d.displayName || d.title || d.name || '').trim();
    if (!displayName) continue;

    const name = toPascalIdentifier(String(d.name || displayName));
    let id = toSlugId(displayName);
    let suffix = 2;
    while (usedIds.has(id)) {
      id = `${toSlugId(displayName)}-${suffix++}`;
    }
    usedIds.add(id);

    const matchedProjects: string[] = [];
    if (Array.isArray(d.projects)) {
      for (const rawProj of d.projects) {
        const key = String(rawProj || '').trim().toLowerCase();
        const canonical = canonicalProjectByLow.get(key);
        if (canonical && !assignedProjects.has(canonical.toLowerCase())) {
          assignedProjects.add(canonical.toLowerCase());
          matchedProjects.push(canonical);
          overrides[canonical] = displayName;
        }
      }
    }

    const matchedPaths: string[] = [];
    if (Array.isArray(d.paths)) {
      for (const rawPath of d.paths) {
        const cleanPath = sanitizeRelativeDomainPath(String(rawPath || ''));
        if (cleanPath && !assignedPaths.has(cleanPath.toLowerCase())) {
          assignedPaths.add(cleanPath.toLowerCase());
          matchedPaths.push(cleanPath);
          overrides[cleanPath] = displayName;
        }
      }
    }

    if (matchedProjects.length === 0 && matchedPaths.length === 0) {
      continue;
    }

    const rawCodicon = typeof d.codicon === 'string' ? d.codicon.trim() : '';
    const codicon = ALLOWED_CODICONS.has(rawCodicon) ? rawCodicon : 'symbol-namespace';
    const color = DOMAIN_PALETTE[domains.length % DOMAIN_PALETTE.length];

    domains.push({
      id,
      name,
      displayName,
      description: typeof d.description === 'string' ? d.description.trim() : '',
      codicon,
      color,
      projects: matchedProjects,
      ...(matchedPaths.length > 0 ? { paths: matchedPaths } : {}),
    });
  }

  if (domains.length === 0) {
    throw new Error(
      'None of the domains returned by the model matched real workspace projects or folders.'
    );
  }

  return {
    version: 1,
    generatedAtUtc: new Date().toISOString(),
    ...(modelLabel ? { model: modelLabel } : {}),
    domains,
    overrides,
  };
}

/**
 * Rebuilds a clean `WorkspaceDomainsFile` (including canonical `overrides` for `ce-http-server`
 * and `ce-intent`) from an array of user-reviewed / edited `IdentifiedDomainEntry` items.
 */
export function buildDomainsConfigFromEditedList(
  rawDomains: IdentifiedDomainEntry[],
  modelLabel?: string
): WorkspaceDomainsFile {
  const domains: IdentifiedDomainEntry[] = [];
  const overrides: Record<string, string> = {};
  const seenProjects = new Set<string>();
  const seenPaths = new Set<string>();
  const usedIds = new Set<string>();

  for (let i = 0; i < rawDomains.length; i++) {
    const d = rawDomains[i];
    if (!d) continue;
    const displayName = String(d.displayName || d.name || '').trim();
    if (!displayName) continue;

    const name = toPascalIdentifier(String(d.name || displayName));
    let id = d.id && d.id.trim() ? d.id.trim() : toSlugId(displayName);
    let suffix = 2;
    while (usedIds.has(id)) {
      id = `${toSlugId(displayName)}-${suffix++}`;
    }
    usedIds.add(id);

    const projects: string[] = [];
    for (const p of d.projects || []) {
      const clean = String(p || '').trim();
      if (clean && !seenProjects.has(clean.toLowerCase())) {
        seenProjects.add(clean.toLowerCase());
        projects.push(clean);
        overrides[clean] = displayName;
      }
    }

    const paths: string[] = [];
    for (const rawPath of d.paths || []) {
      const cleanPath = sanitizeRelativeDomainPath(String(rawPath || ''));
      if (cleanPath && !seenPaths.has(cleanPath.toLowerCase())) {
        seenPaths.add(cleanPath.toLowerCase());
        paths.push(cleanPath);
        overrides[cleanPath] = displayName;
      }
    }

    const codicon =
      typeof d.codicon === 'string' && ALLOWED_CODICONS.has(d.codicon)
        ? d.codicon
        : 'symbol-namespace';
    const color =
      typeof d.color === 'string' && d.color.trim()
        ? d.color.trim()
        : DOMAIN_PALETTE[domains.length % DOMAIN_PALETTE.length];

    domains.push({
      id,
      name,
      displayName,
      description: typeof d.description === 'string' ? d.description.trim() : '',
      ...(d.icon ? { icon: d.icon } : {}),
      codicon,
      color,
      projects,
      ...(paths.length > 0 ? { paths } : {}),
    });
  }

  return {
    version: 1,
    generatedAtUtc: new Date().toISOString(),
    ...(modelLabel ? { model: modelLabel } : {}),
    domains,
    overrides,
  };
}

/**
 * Runs AI domain identification for the dedicated `DomainIdentifierView` studio,
 * reporting progress stages and returning a validated draft without overwriting `.ce/domains.json`
 * until the user clicks Save.
 */
export async function executeDomainIdentificationDraft(params: {
  skeleton: WorkspaceDomainSkeleton;
  workspaceRoot?: string;
  extensionRoot?: string;
  customHint?: string;
  llmBridge: LlmBridgeService;
  overrideSettings?: Partial<AiSettings>;
  modelLabel: string;
  token?: vscodeTypes.CancellationToken;
  onStage?: (stage: 'prompt_built' | 'calling_llm' | 'validating', message: string) => void;
}): Promise<{
  draftConfig: WorkspaceDomainsFile;
  rawResponse: string;
  payloadKb: string;
  elapsedMs: number;
}> {
  const started = Date.now();
  const {
    skeleton,
    workspaceRoot,
    extensionRoot,
    customHint,
    llmBridge,
    overrideSettings,
    modelLabel,
    token,
    onStage,
  } = params;
  const { systemPrompt, userPrompt } = buildDomainIdentificationPrompt(skeleton, customHint);
  const promptKb = (
    Buffer.byteLength(`${systemPrompt}\n${userPrompt}`, 'utf8') / 1024
  ).toFixed(1);

  onStage?.('prompt_built', `Attached CodeExplorer MCP server (${promptKb} KB mission prompt, 0 JSON dump).`);
  onStage?.('calling_llm', `Agent exploring graph via CodeExplorer MCP (${modelLabel})...`);

  const rawResponse = await llmBridge.sendPrompt({
    prompt: userPrompt,
    systemPrompt,
    overrideSettings,
    token,
    mcpContext: workspaceRoot ? { workspaceRoot, extensionRoot } : undefined,
  });

  onStage?.('validating', 'Validating response and matching workspace projects/folders...');
  const draftConfig = parseAndNormalizeDomainsResponse(rawResponse, skeleton, modelLabel);
  const elapsedMs = Date.now() - started;

  return {
    draftConfig,
    rawResponse,
    payloadKb: promptKb,
    elapsedMs,
  };
}

interface ModelPickItem extends vscodeTypes.QuickPickItem {
  action: 'run-model' | 'preview' | 'settings' | 'open-prompt';
  overrideSettings?: Partial<AiSettings>;
  modelLabel?: string;
}

/**
 * Interactive VS Code entry point for `codeExplorer.identifyDomains`.
 * Lets Enterprise & IC users explicitly choose/approve the IDE or endpoint model
 * (and optionally preview the exact 0-source-code metadata payload before sending).
 */
export async function runInteractiveDomainIdentification(params: {
  workspaceRoot: string;
  transport: ServerTransport;
  llmBridge: LlmBridgeService;
  outputChannel: vscodeTypes.OutputChannel;
  onDomainsUpdated: () => void;
}): Promise<void> {
  const vscode = getVsCode();
  const { workspaceRoot, transport, llmBridge, outputChannel, onDomainsUpdated } = params;

  let skeleton: WorkspaceDomainSkeleton;
  try {
    skeleton = await vscode.window.withProgress(
      {
        location: vscode.ProgressLocation.Notification,
        title: 'CodeExplorer: Collecting architecture skeleton...',
        cancellable: false,
      },
      () => collectDomainSkeleton(transport, workspaceRoot)
    );
  } catch (err: any) {
    vscode.window.showErrorMessage(`Failed to read workspace graph: ${err?.message || err}`);
    return;
  }

  const nonTestProjects = skeleton.projects.filter((p) => !p.isTest);
  if (nonTestProjects.length === 0 && skeleton.sourceFolders.length === 0) {
    vscode.window.showWarningMessage(
      'CodeExplorer graph has no indexed projects or modules yet. Please scan the workspace first.'
    );
    return;
  }

  const { systemPrompt, userPrompt, payloadJson } = buildDomainIdentificationPrompt(skeleton);
  const payloadKb = (Buffer.byteLength(payloadJson, 'utf8') / 1024).toFixed(1);
  const scopeSummary = skeleton.isMonolith
    ? `${skeleton.sourceFolders.length} folders · ${payloadKb} KB metadata · 0 source lines`
    : `${nonTestProjects.length} projects · ${skeleton.topologicalClusters.length} clusters · ${payloadKb} KB metadata · 0 source lines`;

  const currentSettings = llmBridge.getSettings();
  const discovered = await llmBridge.listAvailableModels();

  const buildPickItems = (): ModelPickItem[] => {
    const items: ModelPickItem[] = [];

    const sortedBuiltins: ModelDescriptor[] = [...discovered.builtinModels].sort((a, b) => {
      const aPref = currentSettings.model && a.id === currentSettings.model ? -1 : 0;
      const bPref = currentSettings.model && b.id === currentSettings.model ? -1 : 0;
      return aPref - bPref || a.name.localeCompare(b.name);
    });

    for (const m of sortedBuiltins) {
      items.push({
        label: `$(sparkle) ${m.name}`,
        description: `${m.vendor} (IDE Built-in)`,
        detail: `Send ${scopeSummary}`,
        action: 'run-model',
        overrideSettings: { provider: 'builtin', model: m.id },
        modelLabel: `${m.vendor}/${m.id}`,
      });
    }

    if (currentSettings.provider === 'openai' && currentSettings.endpoint) {
      const epModel = currentSettings.model || discovered.externalModels[0]?.id || 'default';
      items.push({
        label: `$(cloud) ${epModel}`,
        description: `Configured Endpoint (${currentSettings.endpoint})`,
        detail: `Send ${scopeSummary}`,
        action: 'run-model',
        overrideSettings: {
          provider: 'openai',
          endpoint: currentSettings.endpoint,
          model: epModel,
          apiKey: currentSettings.apiKey,
        },
        modelLabel: `openai-compatible/${epModel}`,
      });
    } else {
      for (const ext of discovered.externalModels.slice(0, 5)) {
        items.push({
          label: `$(server) ${ext.name}`,
          description: ext.description || 'OpenAI-Compatible Endpoint',
          detail: `Send ${scopeSummary}`,
          action: 'run-model',
          overrideSettings: {
            provider: 'openai',
            endpoint: currentSettings.endpoint,
            model: ext.id,
            apiKey: currentSettings.apiKey,
          },
          modelLabel: `endpoint/${ext.id}`,
        });
      }
    }

    items.push({
      label: '$(eye) Preview Metadata Payload Before Sending',
      description: `${payloadKb} KB JSON · 0 lines of source code`,
      detail: 'Inspect exact project, route, and database metadata that will be sent to the model',
      action: 'preview',
    });

    if (items.filter((i) => i.action === 'run-model').length === 0) {
      items.unshift({
        label: '$(file-code) Open Identification Prompt in Editor',
        description: 'No direct IDE model detected — run in your IDE agent chat & save .ce/domains.json',
        detail: `Target file: ${getDomainsFilePath(workspaceRoot)}`,
        action: 'open-prompt',
      });
    }

    items.push({
      label: '$(gear) Configure Custom / Enterprise AI Endpoint...',
      description: 'Open CodeExplorer AI Settings',
      action: 'settings',
    });

    return items;
  };

  let picked = await vscode.window.showQuickPick(buildPickItems(), {
    title: 'CodeExplorer: Identify Business Domains',
    placeHolder: `Select AI model to classify ${scopeSummary}`,
    ignoreFocusOut: true,
  });

  if (!picked) {
    return;
  }

  if (picked.action === 'preview') {
    const doc = await vscode.workspace.openTextDocument({
      language: 'json',
      content: payloadJson,
    });
    await vscode.window.showTextDocument(doc, { preview: true });
    const next = await vscode.window.showInformationMessage(
      `Metadata payload opened (${payloadKb} KB, 0 lines of source code). Proceed with Domain Identification?`,
      'Choose Model & Run',
      'Cancel'
    );
    if (next !== 'Choose Model & Run') {
      return;
    }
    picked = await vscode.window.showQuickPick(
      buildPickItems().filter((i) => i.action !== 'preview'),
      {
        title: 'CodeExplorer: Select AI Model for Domain Identification',
        placeHolder: `Approved payload (${payloadKb} KB) — select model`,
        ignoreFocusOut: true,
      }
    );
    if (!picked) return;
  }

  if (picked.action === 'settings') {
    await vscode.commands.executeCommand('codeExplorer.openSettings');
    return;
  }

  if (picked.action === 'open-prompt') {
    const targetPath = getDomainsFilePath(workspaceRoot);
    const mdContent = [
      '# CodeExplorer — Identify Business Domains',
      '',
      `Save the resulting JSON to: \`${targetPath}\``,
      '',
      '## System Instructions',
      systemPrompt,
      '',
      '## Prompt & Workspace Skeleton',
      userPrompt,
    ].join('\n');
    const doc = await vscode.workspace.openTextDocument({ language: 'markdown', content: mdContent });
    await vscode.window.showTextDocument(doc, { preview: false });
    return;
  }

  const chosenSettings = picked.overrideSettings;
  const chosenLabel = picked.modelLabel || 'ai-model';

  await vscode.window.withProgress(
    {
      location: vscode.ProgressLocation.Notification,
      title: `CodeExplorer: Identifying Domains via ${chosenLabel}...`,
      cancellable: true,
    },
    async (_progress, token) => {
      try {
        outputChannel.appendLine(
          `[IdentifyDomains] Sending ${payloadKb} KB skeleton (${scopeSummary}) to ${chosenLabel}...`
        );
        const rawResponse = await llmBridge.sendPrompt({
          prompt: userPrompt,
          systemPrompt,
          overrideSettings: chosenSettings,
          token,
          mcpContext: { workspaceRoot },
        });

        if (token.isCancellationRequested) {
          outputChannel.appendLine('[IdentifyDomains] Cancelled by user.');
          return;
        }

        const normalized = parseAndNormalizeDomainsResponse(rawResponse, skeleton, chosenLabel);
        const savedPath = saveDomainsFile(workspaceRoot, normalized);
        outputChannel.appendLine(
          `[IdentifyDomains] Saved ${normalized.domains.length} domains (${Object.keys(normalized.overrides).length} mappings) to ${savedPath}`
        );

        onDomainsUpdated();

        const choice = await vscode.window.showInformationMessage(
          `CodeExplorer: Identified ${normalized.domains.length} domains (.ce/domains.json saved).`,
          'Edit domains.json'
        );
        if (choice === 'Edit domains.json') {
          const doc = await vscode.workspace.openTextDocument(vscode.Uri.file(savedPath));
          await vscode.window.showTextDocument(doc);
        }
      } catch (err: any) {
        if (token.isCancellationRequested) return;
        const msg = err?.message || String(err);
        outputChannel.appendLine(`[IdentifyDomains Error] ${msg}`);
        const choice = await vscode.window.showErrorMessage(
          `Domain identification failed: ${msg}`,
          'AI Settings',
          'Show Logs'
        );
        if (choice === 'AI Settings') {
          await vscode.commands.executeCommand('codeExplorer.openSettings');
        } else if (choice === 'Show Logs') {
          outputChannel.show(true);
        }
      }
    }
  );
}
