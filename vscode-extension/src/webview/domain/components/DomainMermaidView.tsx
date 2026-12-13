import React, {
  useState,
  useEffect,
  useRef,
  useMemo,
  useCallback,
  useImperativeHandle,
  forwardRef,
} from 'react';
import mermaid from 'mermaid';
import { SelectedNodeDetail } from '../../components/DomainArchitectureView';
import { calculateNormalizedZoomFactor, calculateAnchorPan } from '../../utils/wheelZoom';

export type MermaidDirection = 'TD' | 'LR';

export interface DomainMermaidHandle {
  zoomIn: () => void;
  zoomOut: () => void;
  resetZoom: () => void;
  fitView: () => void;
  copyCode: () => void;
}

export interface DomainMermaidViewProps {
  nodes: SelectedNodeDetail[];
  edges: Array<{
    source: string;
    target: string;
    label?: string;
    category?: string;
    count?: number;
    kind?: string;
  }>;
  selectedNodeId?: string;
  onSelectNode?: (nodeId: string) => void;
  direction?: MermaidDirection;
  showRawCode?: boolean;
  onZoomChange?: (zoom: number) => void;
  onCopiedChange?: (copied: boolean) => void;
  title?: string;
}

type MermaidBucket =
  | 'ingress'
  | 'service'
  | 'messaging'
  | 'database'
  | 'library'
  | 'external'
  | 'other';

function classifyMermaidBucket(n: SelectedNodeDetail): MermaidBucket {
  const k = (n.kind || '').toLowerCase();
  if (
    k === 'endpoint' ||
    k === 'entrypoint' ||
    k === 'ingress' ||
    k === 'app' ||
    k === 'frontendapp'
  ) {
    return 'ingress';
  }
  if (k === 'topic' || k === 'queue' || k === 'broker' || k === 'eventbus' || k === 'event') {
    return 'messaging';
  }
  if (
    k === 'database' ||
    k === 'table' ||
    k === 'procedure' ||
    k === 'dataset' ||
    k === 'cache' ||
    k === 'storage' ||
    k === 'sqlfile' ||
    k === 'migration'
  ) {
    return 'database';
  }
  if (
    k === 'library' ||
    k === 'sharedlibrary' ||
    k === 'package' ||
    k === 'module' ||
    k === 'testsuite'
  ) {
    return 'library';
  }
  if (
    k === 'externalservice' ||
    k === 'cloudservice' ||
    k === 'cloud' ||
    k === 'cloudresource' ||
    k === 'external'
  ) {
    return 'external';
  }
  if (
    n.isGroup ||
    k === 'group' ||
    k === 'service' ||
    k === 'worker' ||
    k === 'class' ||
    k === 'interface' ||
    k === 'record' ||
    k === 'component' ||
    k === 'clitool'
  ) {
    return 'service';
  }
  return 'other';
}

function edgeLinkStyle(category: string | undefined): string {
  switch ((category || '').toLowerCase()) {
    case 'library':
      return 'stroke:#34d399,stroke-width:1.5px';
    case 'messaging':
      return 'stroke:#fbbf24,stroke-width:1.6px,stroke-dasharray:5 4';
    case 'database':
      return 'stroke:#c084fc,stroke-width:1.8px';
    case 'external':
      return 'stroke:#26a69a,stroke-width:1.5px';
    default:
      return 'stroke:#38bdf8,stroke-width:1.6px';
  }
}

export const DomainMermaidView = forwardRef<DomainMermaidHandle, DomainMermaidViewProps>(
  (
    {
      nodes,
      edges,
      selectedNodeId,
      onSelectNode,
      direction = 'TD',
      showRawCode = false,
      onZoomChange,
      onCopiedChange,
    },
    ref
  ) => {
    const [svgHtml, setSvgHtml] = useState<string>('');
    const [loading, setLoading] = useState<boolean>(false);
    const [error, setError] = useState<string | null>(null);

    const [zoom, setZoom] = useState<number>(1);
    const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
    const isDraggingRef = useRef<boolean>(false);
    const dragStartRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
    const containerRef = useRef<HTMLDivElement>(null);
    const transformRef = useRef<HTMLDivElement>(null);
    const zoomRef = useRef(zoom);
    zoomRef.current = zoom;
    const panRef = useRef(pan);
    panRef.current = pan;
    const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

    const applyZoom = useCallback(
      (nextZoom: number, nextPan?: { x: number; y: number }) => {
        const clamped = Math.min(3.5, Math.max(0.15, nextZoom));
        zoomRef.current = clamped;
        setZoom(clamped);
        if (nextPan) {
          panRef.current = nextPan;
          setPan(nextPan);
        }
        onZoomChange?.(clamped);
      },
      [onZoomChange]
    );

    const fitView = useCallback(() => {
      const container = containerRef.current;
      const svgEl = transformRef.current?.querySelector('svg');
      if (!container || !svgEl) {
        applyZoom(1, { x: 0, y: 0 });
        return;
      }
      const rect = container.getBoundingClientRect();
      const vb = svgEl.viewBox?.baseVal;
      const svgW =
        (vb && vb.width > 0 ? vb.width : parseFloat(svgEl.getAttribute('width') || '0')) ||
        svgEl.getBoundingClientRect().width / Math.max(0.05, zoomRef.current);
      const svgH =
        (vb && vb.height > 0 ? vb.height : parseFloat(svgEl.getAttribute('height') || '0')) ||
        svgEl.getBoundingClientRect().height / Math.max(0.05, zoomRef.current);

      if (rect.width <= 0 || rect.height <= 0 || svgW <= 0 || svgH <= 0) {
        applyZoom(1, { x: 0, y: 0 });
        return;
      }
      const pad = 48;
      const scale = Math.min(
        1.25,
        Math.max(0.15, Math.min((rect.width - pad * 2) / svgW, (rect.height - pad * 2) / svgH))
      );
      const nextPan = {
        x: Math.round((rect.width - svgW * scale) / 2),
        y: Math.round((rect.height - svgH * scale) / 2),
      };
      applyZoom(scale, nextPan);
    }, [applyZoom]);

    // Initialize mermaid with canonical dark CodeExplorer palette
    useEffect(() => {
      mermaid.initialize({
        startOnLoad: false,
        theme: 'base',
        securityLevel: 'strict',
        fontFamily:
          'var(--vscode-font-family, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif)',
        themeVariables: {
          darkMode: true,
          background: '#0b0f19',
          primaryColor: '#1e293b',
          primaryTextColor: '#f8fafc',
          primaryBorderColor: '#38bdf8',
          secondaryColor: '#111827',
          tertiaryColor: '#0f172a',
          lineColor: '#38bdf8',
          textColor: '#f1f5f9',
          clusterBkg: 'rgba(15, 23, 42, 0.72)',
          clusterBorder: '#334155',
          edgeLabelBackground: '#0b0f19',
          fontSize: '12px',
        },
        flowchart: {
          useMaxWidth: false,
          htmlLabels: true,
          curve: 'basis',
        },
      });
    }, []);

    // Generate Mermaid flowchart syntax with canonical CodeExplorer colors
    const { mermaidSource, idToRealIdMap } = useMemo(() => {
      const sanitize = (id: string) => 'n_' + id.replace(/[^a-zA-Z0-9_]/g, '_');
      const esc = (text: string) => (text || '').replace(/"/g, "'").replace(/\n/g, ' ');

      if (!nodes || nodes.length === 0) {
        return {
          mermaidSource: `flowchart ${direction}\n  empty["No visible entities loaded"]`,
          idToRealIdMap: new Map<string, string>(),
        };
      }

      const mapping = new Map<string, string>();
      nodes.forEach((n) => mapping.set(sanitize(n.id), n.id));

      const lines: string[] = [`flowchart ${direction}`];

      const buckets: Record<MermaidBucket, SelectedNodeDetail[]> = {
        ingress: [],
        service: [],
        messaging: [],
        database: [],
        library: [],
        external: [],
        other: [],
      };
      for (const n of nodes) {
        buckets[classifyMermaidBucket(n)].push(n);
      }

      const classMembers: Record<string, string[]> = {
        ceIngress: [],
        ceService: [],
        ceCluster: [],
        ceTopic: [],
        ceDatabase: [],
        ceLibrary: [],
        ceExternal: [],
        ceSelected: [],
      };

      const pushClass = (n: SelectedNodeDetail, baseCls: string) => {
        const sid = sanitize(n.id);
        if (selectedNodeId && n.id === selectedNodeId) {
          classMembers.ceSelected.push(sid);
        } else {
          classMembers[baseCls].push(sid);
        }
      };

      if (buckets.ingress.length > 0) {
        lines.push('  subgraph Ingress ["Endpoints & Ingress"]');
        for (const n of buckets.ingress) {
          lines.push(`    ${sanitize(n.id)}(["${esc(n.displayName || n.name)}"])`);
          pushClass(n, 'ceIngress');
        }
        lines.push('  end');
      }

      if (buckets.service.length > 0) {
        const hasGroups = buckets.service.some((n) => n.isGroup || (n.kind || '').toLowerCase() === 'group');
        const title = hasGroups ? 'Services & Clusters' : 'Application & Domain Services';
        lines.push(`  subgraph Services ["${title}"]`);
        for (const n of buckets.service) {
          const isGrp = Boolean(n.isGroup || (n.kind || '').toLowerCase() === 'group');
          const sid = sanitize(n.id);
          const lbl = esc(n.displayName || n.name);
          lines.push(isGrp ? `    ${sid}{{"${lbl}"}}` : `    ${sid}["${lbl}"]`);
          pushClass(n, isGrp ? 'ceCluster' : 'ceService');
        }
        lines.push('  end');
      }

      if (buckets.messaging.length > 0) {
        lines.push('  subgraph Messaging ["Message Brokers & Topics"]');
        for (const n of buckets.messaging) {
          lines.push(`    ${sanitize(n.id)}[/"${esc(n.displayName || n.name)}"\\]`);
          pushClass(n, 'ceTopic');
        }
        lines.push('  end');
      }

      if (buckets.database.length > 0) {
        lines.push('  subgraph Storage ["Databases & Storage"]');
        for (const n of buckets.database) {
          lines.push(`    ${sanitize(n.id)}[("${esc(n.displayName || n.name)}")]`);
          pushClass(n, 'ceDatabase');
        }
        lines.push('  end');
      }

      if (buckets.library.length > 0) {
        lines.push('  subgraph Foundation ["Libraries & Foundation"]');
        for (const n of buckets.library) {
          lines.push(`    ${sanitize(n.id)}["${esc(n.displayName || n.name)}"]`);
          pushClass(n, 'ceLibrary');
        }
        lines.push('  end');
      }

      if (buckets.external.length > 0) {
        lines.push('  subgraph External ["External Services & APIs"]');
        for (const n of buckets.external) {
          lines.push(`    ${sanitize(n.id)}["${esc(n.displayName || n.name)}"]`);
          pushClass(n, 'ceExternal');
        }
        lines.push('  end');
      }

      if (buckets.other.length > 0) {
        lines.push('  subgraph Other ["Other Entities"]');
        for (const n of buckets.other) {
          lines.push(`    ${sanitize(n.id)}["${esc(n.displayName || n.name)}"]`);
          pushClass(n, 'ceService');
        }
        lines.push('  end');
      }

      // Edges + per-edge linkStyle matching CodeExplorer canonical colors
      const validIds = new Set(nodes.map((n) => n.id));
      const linkStyles: string[] = [];
      let edgeIdx = 0;
      for (const e of edges) {
        if (validIds.has(e.source) && validIds.has(e.target)) {
          const src = sanitize(e.source);
          const tgt = sanitize(e.target);
          const cat = (e.category || '').toLowerCase();
          const arrow = cat === 'messaging' ? '-.->' : cat === 'database' ? '==>' : '-->';
          const rawLabel = (e.label || e.kind || '').trim();
          const hasNumber = /\d/.test(rawLabel);
          const countSuffix = !hasNumber && e.count && e.count > 1 ? ` (${e.count})` : '';
          const label = rawLabel ? `|"${esc(rawLabel + countSuffix)}"|` : '';
          lines.push(`  ${src} ${arrow}${label} ${tgt}`);
          linkStyles.push(`  linkStyle ${edgeIdx} ${edgeLinkStyle(e.category)}`);
          edgeIdx += 1;
        }
      }

      // Canonical CodeExplorer node class definitions
      lines.push('');
      lines.push('  classDef ceIngress fill:#0c4a6e,stroke:#38bdf8,stroke-width:2px,color:#f0f9ff');
      lines.push('  classDef ceService fill:#1e293b,stroke:#38bdf8,stroke-width:1.6px,color:#f8fafc');
      lines.push('  classDef ceCluster fill:#312e81,stroke:#818cf8,stroke-width:2px,stroke-dasharray:4 2,color:#eef2ff');
      lines.push('  classDef ceTopic fill:#451a03,stroke:#fbbf24,stroke-width:1.8px,color:#fef3c7');
      lines.push('  classDef ceDatabase fill:#3b0764,stroke:#c084fc,stroke-width:1.8px,color:#f3e8ff');
      lines.push('  classDef ceLibrary fill:#064e3b,stroke:#34d399,stroke-width:1.6px,color:#ecfdf5');
      lines.push('  classDef ceExternal fill:#134e4a,stroke:#26a69a,stroke-width:1.6px,color:#f0fdfa');
      lines.push('  classDef ceSelected fill:#0284c7,stroke:#ffffff,stroke-width:3px,color:#ffffff');

      for (const [cls, ids] of Object.entries(classMembers)) {
        if (ids.length > 0) {
          lines.push(`  class ${ids.join(',')} ${cls}`);
        }
      }
      for (const ls of linkStyles) {
        lines.push(ls);
      }

      return {
        mermaidSource: lines.join('\n'),
        idToRealIdMap: mapping,
      };
    }, [nodes, edges, direction, selectedNodeId]);

    const copyCode = useCallback(() => {
      const markCopied = () => {
        onCopiedChange?.(true);
        if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
        copyTimerRef.current = setTimeout(() => onCopiedChange?.(false), 1800);
      };
      if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
        navigator.clipboard.writeText(mermaidSource).then(markCopied).catch(() => {
          try {
            const ta = document.createElement('textarea');
            ta.value = mermaidSource;
            ta.style.position = 'fixed';
            ta.style.opacity = '0';
            document.body.appendChild(ta);
            ta.select();
            document.execCommand('copy');
            document.body.removeChild(ta);
            markCopied();
          } catch {
            // ignore clipboard errors
          }
        });
      }
    }, [mermaidSource, onCopiedChange]);

    useImperativeHandle(
      ref,
      () => ({
        zoomIn: () => applyZoom(+(zoomRef.current * 1.25).toFixed(3)),
        zoomOut: () => applyZoom(+(zoomRef.current * 0.8).toFixed(3)),
        resetZoom: () => applyZoom(1, { x: 0, y: 0 }),
        fitView,
        copyCode,
      }),
      [applyZoom, fitView, copyCode]
    );

    // Render Mermaid source to SVG
    useEffect(() => {
      let isMounted = true;
      setLoading(true);
      setError(null);

      const renderId = `domain_mermaid_${Date.now()}_${Math.random().toString(36).substring(2, 6)}`;
      mermaid
        .render(renderId, mermaidSource)
        .then(({ svg }) => {
          if (!isMounted) return;
          setSvgHtml(svg);
          setError(null);
          setLoading(false);
          requestAnimationFrame(() => {
            if (isMounted) fitView();
          });
        })
        .catch((err) => {
          if (!isMounted) return;
          console.error('[DomainMermaidView] Render error:', err);
          setError(`Mermaid Syntax Render Error: ${err.message || String(err)}`);
          setLoading(false);
        });

      return () => {
        isMounted = false;
      };
    }, [mermaidSource, fitView]);

    const handleWheel = (e: React.WheelEvent) => {
      e.preventDefault();
      const container = containerRef.current;
      if (!container) return;

      const currentZoom = zoomRef.current;
      const currentPan = panRef.current;
      const factor = calculateNormalizedZoomFactor(e, 1.0);
      const newZoom = Math.min(3.5, Math.max(0.15, currentZoom * factor));

      const rect = container.getBoundingClientRect();
      const newPan = calculateAnchorPan(
        e.clientX,
        e.clientY,
        rect,
        currentPan,
        currentZoom,
        newZoom
      );

      applyZoom(newZoom, newPan);
    };

    const handleMouseDown = (e: React.MouseEvent) => {
      if (e.button !== 0) return;
      isDraggingRef.current = true;
      dragStartRef.current = {
        x: e.clientX - panRef.current.x,
        y: e.clientY - panRef.current.y,
      };
    };

    const handleMouseMove = (e: React.MouseEvent) => {
      if (!isDraggingRef.current) return;
      const newPan = {
        x: e.clientX - dragStartRef.current.x,
        y: e.clientY - dragStartRef.current.y,
      };
      panRef.current = newPan;
      setPan(newPan);
    };

    const handleMouseUp = () => {
      isDraggingRef.current = false;
    };

    const handleSvgClick = useCallback(
      (e: React.MouseEvent) => {
        if (!onSelectNode) return;
        const target = e.target as HTMLElement | null;
        if (!target) return;
        const nodeG = target.closest('g.node');
        if (!nodeG) return;
        const gId = nodeG.id || '';
        for (const [sanitized, realId] of idToRealIdMap.entries()) {
          if (gId.includes(sanitized)) {
            onSelectNode(realId);
            break;
          }
        }
      },
      [onSelectNode, idToRealIdMap]
    );

    return (
      <div
        className="mermaid-view-container"
        style={{ position: 'relative', width: '100%', height: '100%' }}
      >
        <main
          className="mermaid-canvas-area"
          ref={containerRef}
          onWheel={handleWheel}
          onMouseDown={handleMouseDown}
          onMouseMove={handleMouseMove}
          onMouseUp={handleMouseUp}
          onClick={handleSvgClick}
          style={{ cursor: isDraggingRef.current ? 'grabbing' : 'grab' }}
        >
          {loading && (
            <div className="mermaid-loading-overlay">
              <div
                className="view-loading-spinner"
                style={{ width: 14, height: 14, borderWidth: 2 }}
              />
              <span>Rendering Mermaid diagram...</span>
            </div>
          )}

          {error && (
            <div className="mermaid-error-banner">
              <div className="error-details">
                <strong>Render Error</strong>
                <p>{error}</p>
              </div>
            </div>
          )}

          {showRawCode ? (
            <div className="mermaid-code-viewer">
              <div className="code-viewer-header">
                <span>Mermaid Definition ({nodes.length} nodes, {edges.length} edges)</span>
              </div>
              <pre className="mermaid-code-pre">
                <code>{mermaidSource}</code>
              </pre>
            </div>
          ) : (
            <div className="mermaid-svg-viewport">
              <div
                ref={transformRef}
                className="mermaid-transform-layer"
                style={{
                  transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
                  transformOrigin: '0 0',
                }}
                dangerouslySetInnerHTML={{ __html: svgHtml }}
              />
            </div>
          )}
        </main>
      </div>
    );
  }
);

DomainMermaidView.displayName = 'DomainMermaidView';
