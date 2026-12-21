export type DomainUnitDisplayMode = 'list' | 'tree';

export type DomainUnitSortMode = 'name-asc' | 'name-desc' | 'path-asc' | 'language' | 'role';

export interface DomainUnitItem {
  label: string;
  isPath: boolean;
}

export interface DomainUnitMeta {
  path?: string;
  language?: string;
  role?: string;
  kind?: string;
}

export interface DomainUnitFolderNode {
  key: string;
  name: string;
  fullPath: string;
  folders: DomainUnitFolderNode[];
  units: DomainUnitItem[];
  /** All descendant units under this folder (in display order), used for folder-level drag & drop. */
  allUnits: DomainUnitItem[];
}

export interface DomainUnitTree {
  rootFolders: DomainUnitFolderNode[];
  rootUnits: DomainUnitItem[];
}

function normalizePath(raw?: string): string {
  if (!raw) return '';
  return raw.replace(/\\/g, '/').replace(/^\.\/+/, '').replace(/^\/+|\/+$/g, '');
}

/**
 * Extracts the parent folder segments for a unit so projects located in
 * `apps/web/portal/package.json` or `apps/web/portal` group under `apps/web`.
 */
export function getUnitFolderSegments(unit: DomainUnitItem, meta?: DomainUnitMeta): string[] {
  const norm = normalizePath(unit.isPath ? unit.label : meta?.path);
  if (!norm) return [];
  const parts = norm.split('/').filter(Boolean);
  if (parts.length <= 1) return [];

  // Strip trailing manifest/file segment if present (e.g. Cargo.toml, *.csproj, package.json)
  const last = parts[parts.length - 1];
  const looksLikeFile = /\.[a-z0-9]{1,8}$/i.test(last) && !last.startsWith('.');
  const dirParts = looksLikeFile ? parts.slice(0, -1) : parts;
  if (dirParts.length <= 1) return [];

  // Drop the project's own leaf folder if it matches the project name so sibling projects share their parent folder
  const leaf = dirParts[dirParts.length - 1].toLowerCase();
  const labelLow = unit.label.toLowerCase();
  const parentParts =
    leaf === labelLow || (!unit.isPath && dirParts.length >= 2)
      ? dirParts.slice(0, -1)
      : dirParts;
  return parentParts;
}

export function sortDomainUnits(
  units: DomainUnitItem[],
  sortMode: DomainUnitSortMode,
  metaMap: Map<string, DomainUnitMeta>
): DomainUnitItem[] {
  const copy = [...units];
  const getMeta = (u: DomainUnitItem) => (!u.isPath ? metaMap.get(u.label.toLowerCase()) : undefined);

  copy.sort((a, b) => {
    const ma = getMeta(a);
    const mb = getMeta(b);
    switch (sortMode) {
      case 'name-desc':
        return b.label.localeCompare(a.label, undefined, { sensitivity: 'base' });
      case 'path-asc': {
        const pa = normalizePath(a.isPath ? a.label : ma?.path) || a.label;
        const pb = normalizePath(b.isPath ? b.label : mb?.path) || b.label;
        const cmp = pa.localeCompare(pb, undefined, { sensitivity: 'base' });
        return cmp !== 0 ? cmp : a.label.localeCompare(b.label, undefined, { sensitivity: 'base' });
      }
      case 'language': {
        const la = (ma?.language || 'zzz').toLowerCase();
        const lb = (mb?.language || 'zzz').toLowerCase();
        const cmp = la.localeCompare(lb);
        return cmp !== 0 ? cmp : a.label.localeCompare(b.label, undefined, { sensitivity: 'base' });
      }
      case 'role': {
        const ra = (ma?.role || ma?.kind || 'zzz').toLowerCase();
        const rb = (mb?.role || mb?.kind || 'zzz').toLowerCase();
        const cmp = ra.localeCompare(rb);
        return cmp !== 0 ? cmp : a.label.localeCompare(b.label, undefined, { sensitivity: 'base' });
      }
      case 'name-asc':
      default:
        return a.label.localeCompare(b.label, undefined, { sensitivity: 'base' });
    }
  });
  return copy;
}

interface MutableFolder {
  name: string;
  fullPath: string;
  children: Map<string, MutableFolder>;
  units: DomainUnitItem[];
}

function compressAndFinalize(
  node: MutableFolder,
  sortMode: DomainUnitSortMode,
  metaMap: Map<string, DomainUnitMeta>
): DomainUnitFolderNode {
  // Compress single-child folder chains (VS Code compact folders style)
  let curr = node;
  let displayName = curr.name;
  let fullPath = curr.fullPath;
  while (curr.units.length === 0 && curr.children.size === 1) {
    const onlyChild = curr.children.values().next().value!;
    displayName = `${displayName}/${onlyChild.name}`;
    fullPath = onlyChild.fullPath;
    curr = onlyChild;
  }

  const folders = Array.from(curr.children.values())
    .map((ch) => compressAndFinalize(ch, sortMode, metaMap))
    .sort((a, b) =>
      sortMode === 'name-desc'
        ? b.name.localeCompare(a.name, undefined, { sensitivity: 'base' })
        : a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
    );

  const sortedUnits = sortDomainUnits(curr.units, sortMode, metaMap);
  const allUnits: DomainUnitItem[] = [];
  for (const f of folders) {
    allUnits.push(...f.allUnits);
  }
  allUnits.push(...sortedUnits);

  return {
    key: fullPath.toLowerCase(),
    name: displayName,
    fullPath,
    folders,
    units: sortedUnits,
    allUnits,
  };
}

export function buildDomainUnitTree(
  units: DomainUnitItem[],
  sortMode: DomainUnitSortMode,
  metaMap: Map<string, DomainUnitMeta>
): DomainUnitTree {
  const rootMap = new Map<string, MutableFolder>();
  const rootUnits: DomainUnitItem[] = [];

  for (const u of units) {
    const meta = !u.isPath ? metaMap.get(u.label.toLowerCase()) : undefined;
    const segs = getUnitFolderSegments(u, meta);
    if (segs.length === 0) {
      rootUnits.push(u);
      continue;
    }
    let map = rootMap;
    let prefix = '';
    let target: MutableFolder | null = null;
    for (const seg of segs) {
      prefix = prefix ? `${prefix}/${seg}` : seg;
      const segKey = seg.toLowerCase();
      let folder = map.get(segKey);
      if (!folder) {
        folder = { name: seg, fullPath: prefix, children: new Map(), units: [] };
        map.set(segKey, folder);
      }
      target = folder;
      map = folder.children;
    }
    target!.units.push(u);
  }

  const rootFolders = Array.from(rootMap.values())
    .map((f) => compressAndFinalize(f, sortMode, metaMap))
    .sort((a, b) =>
      sortMode === 'name-desc'
        ? b.name.localeCompare(a.name, undefined, { sensitivity: 'base' })
        : a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })
    );

  return {
    rootFolders,
    rootUnits: sortDomainUnits(rootUnits, sortMode, metaMap),
  };
}

/**
 * Returns all currently visible units in visual tree order so Shift+click range selection
 * matches what the user sees on screen.
 */
export function flattenVisibleTreeUnits(
  tree: DomainUnitTree,
  scopeKey: string,
  collapsedFolders: Set<string>
): DomainUnitItem[] {
  const out: DomainUnitItem[] = [];
  const visit = (folder: DomainUnitFolderNode) => {
    const collapseId = `${scopeKey}:${folder.key}`;
    if (collapsedFolders.has(collapseId)) return;
    for (const child of folder.folders) visit(child);
    out.push(...folder.units);
  };
  for (const f of tree.rootFolders) visit(f);
  out.push(...tree.rootUnits);
  return out;
}
