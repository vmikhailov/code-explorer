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
export type MermaidLayoutEngine =
  | 'dagre'
  | 'elk'
  | 'elk.stress'
  | 'elk.force'
  | 'elk.mrtree';

export const MERMAID_LAYOUT_OPTIONS: Array<{ id: MermaidLayoutEngine; label: string }> = [
  { id: 'dagre', label: 'Dagre' },
  { id: 'elk', label: 'ELK Layered' },
  { id: 'elk.stress', label: 'ELK Stress' },
  { id: 'elk.force', label: 'ELK Force' },
  { id: 'elk.mrtree', label: 'ELK Tree' },
];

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
  layoutEngine?: MermaidLayoutEngine;
  showRawCode?: boolean;
  onZoomChange?: (zoom: number) => void;
  onCopiedChange?: (copied: boolean) => void;
  title?: string;
}

const MermaidSvgInner = React.memo(({ svgHtml }: { svgHtml: string }) => (
  <div dangerouslySetInnerHTML={{ __html: svgHtml }} />
));
MermaidSvgInner.displayName = 'MermaidSvgInner';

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
      return 'stroke:#5b9e84,stroke-width:1.2px';
    case 'messaging':
      return 'stroke:#b59654,stroke-width:1.2px,stroke-dasharray:4 3';
    case 'database':
      return 'stroke:#927ab3,stroke-width:1.2px';
    case 'external':
      return 'stroke:#548c8d,stroke-width:1.2px';
    default:
      return 'stroke:#6495bd,stroke-width:1.2px';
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
      layoutEngine = 'dagre',
      showRawCode = false,
      onZoomChange,
      onCopiedChange,
    },
    ref
  ) => {
    const [svgHtml, setSvgHtml] = useState<string>('');
    const [loading, setLoading] = useState<boolean>(false);
    const [error, setError] = useState<string | null>(null);

    const isDraggingRef = useRef<boolean>(false);
    const didDragRef = useRef<boolean>(false);
    const dragStartRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
    const containerRef = useRef<HTMLDivElement>(null);
    const transformRef = useRef<HTMLDivElement>(null);
    const zoomRef = useRef<number>(1);
    const panRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
    const lastReportedPctRef = useRef<number>(100);
    const rafIdRef = useRef<number | null>(null);
    const lastRenderedSourceRef = useRef<string>('');
    const onZoomChangeRef = useRef(onZoomChange);
    onZoomChangeRef.current = onZoomChange;
    const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

    const flushTransformToDom = useCallback(() => {
      const el = transformRef.current;
      if (el) {
        const { x, y } = panRef.current;
        const z = zoomRef.current;
        el.style.transform = `translate3d(${x}px, ${y}px, 0) scale(${z})`;
      }
      const pct = Math.round(zoomRef.current * 100);
      if (pct !== lastReportedPctRef.current) {
        lastReportedPctRef.current = pct;
        onZoomChangeRef.current?.(zoomRef.current);
      }
    }, []);

    const scheduleTransformFlush = useCallback(() => {
      if (rafIdRef.current !== null) return;
      rafIdRef.current = requestAnimationFrame(() => {
        rafIdRef.current = null;
        flushTransformToDom();
      });
    }, [flushTransformToDom]);

    useEffect(() => {
      return () => {
        if (rafIdRef.current !== null) {
          cancelAnimationFrame(rafIdRef.current);
        }
      };
    }, []);

    const applyZoom = useCallback(
      (nextZoom: number, nextPan?: { x: number; y: number }) => {
        const clamped = Math.min(3.5, Math.max(0.1, nextZoom));
        zoomRef.current = clamped;
        if (nextPan) {
          panRef.current = nextPan;
        }
        flushTransformToDom();
      },
      [flushTransformToDom]
    );

    const zoomAroundCenter = useCallback(
      (multiplier: number) => {
        const container = containerRef.current;
        const curZoom = zoomRef.current;
        const nextZoom = Math.min(3.5, Math.max(0.1, curZoom * multiplier));
        if (!container) {
          applyZoom(nextZoom);
          return;
        }
        const rect = container.getBoundingClientRect();
        const nextPan = calculateAnchorPan(
          rect.left + rect.width / 2,
          rect.top + rect.height / 2,
          rect,
          panRef.current,
          curZoom,
          nextZoom
        );
        applyZoom(nextZoom, nextPan);
      },
      [applyZoom]
    );

    const fitView = useCallback(() => {
      const container = containerRef.current;
      const svgEl = transformRef.current?.querySelector('svg');
      if (!container || !svgEl) {
        applyZoom(1, { x: 24, y: 24 });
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
        applyZoom(1, { x: 24, y: 24 });
        return;
      }
      const pad = 40;
      const scale = Math.min(
        1.25,
        Math.max(0.1, Math.min((rect.width - pad * 2) / svgW, (rect.height - pad * 2) / svgH))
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
        maxTextSize: 500000,
        maxEdges: 5000,
        fontFamily:
          'var(--vscode-font-family, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif)',
        themeVariables: {
          darkMode: true,
          background: '#0b0f19',
          primaryColor: '#161d29',
          primaryTextColor: '#e2e8f0',
          primaryBorderColor: '#475569',
          secondaryColor: 'transparent',
          tertiaryColor: 'transparent',
          lineColor: '#6495bd',
          textColor: '#cbd5e1',
          clusterBkg: 'transparent',
          clusterBorder: '#334155',
          edgeLabelBackground: '#0d121d',
          fontSize: '18px',
        },
        flowchart: {
          useMaxWidth: false,
          htmlLabels: true,
          curve: 'basis',
          nodeSpacing: 45,
          rankSpacing: 55,
        },
      });
    }, []);

    // Generate Mermaid flowchart syntax with compact short IDs (n0, n1, ...) to avoid maxTextSize overflow
    const { mermaidSource, shortToRealIdMap, realToShortIdMap } = useMemo(() => {
      const esc = (text: string) => (text || '').replace(/"/g, "'").replace(/\n/g, ' ');

      if (!nodes || nodes.length === 0) {
        return {
          mermaidSource: `flowchart ${direction}\n  empty["No visible entities loaded"]`,
          shortToRealIdMap: new Map<string, string>(),
          realToShortIdMap: new Map<string, string>(),
        };
      }

      const shortToReal = new Map<string, string>();
      const realToShort = new Map<string, string>();
      nodes.forEach((n, idx) => {
        const sid = `n${idx}`;
        shortToReal.set(sid, n.id);
        realToShort.set(n.id, sid);
      });
      const shortIdOf = (id: string) => realToShort.get(id) ?? `n_${id.replace(/[^a-zA-Z0-9_]/g, '_')}`;

      const lines: string[] = [];
      if (layoutEngine && layoutEngine !== 'dagre') {
        lines.push('---');
        lines.push('config:');
        lines.push(`  layout: ${layoutEngine}`);
        lines.push('---');
      }
      lines.push(`flowchart ${direction}`);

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
        classMembers[baseCls].push(shortIdOf(n.id));
      };

      if (buckets.ingress.length > 0) {
        lines.push('  subgraph Ingress ["Endpoints & Ingress"]');
        for (const n of buckets.ingress) {
          lines.push(`    ${shortIdOf(n.id)}["${esc(n.displayName || n.name)}"]`);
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
          const sid = shortIdOf(n.id);
          const lbl = esc(n.displayName || n.name);
          lines.push(`    ${sid}["${lbl}"]`);
          pushClass(n, isGrp ? 'ceCluster' : 'ceService');
        }
        lines.push('  end');
      }

      if (buckets.messaging.length > 0) {
        lines.push('  subgraph Messaging ["Message Brokers & Topics"]');
        for (const n of buckets.messaging) {
          lines.push(`    ${shortIdOf(n.id)}["${esc(n.displayName || n.name)}"]`);
          pushClass(n, 'ceTopic');
        }
        lines.push('  end');
      }

      if (buckets.database.length > 0) {
        lines.push('  subgraph Storage ["Databases & Storage"]');
        for (const n of buckets.database) {
          lines.push(`    ${shortIdOf(n.id)}["${esc(n.displayName || n.name)}"]`);
          pushClass(n, 'ceDatabase');
        }
        lines.push('  end');
      }

      if (buckets.library.length > 0) {
        lines.push('  subgraph Foundation ["Libraries & Foundation"]');
        for (const n of buckets.library) {
          lines.push(`    ${shortIdOf(n.id)}["${esc(n.displayName || n.name)}"]`);
          pushClass(n, 'ceLibrary');
        }
        lines.push('  end');
      }

      if (buckets.external.length > 0) {
        lines.push('  subgraph External ["External Services & APIs"]');
        for (const n of buckets.external) {
          lines.push(`    ${shortIdOf(n.id)}["${esc(n.displayName || n.name)}"]`);
          pushClass(n, 'ceExternal');
        }
        lines.push('  end');
      }

      if (buckets.other.length > 0) {
        lines.push('  subgraph Other ["Other Entities"]');
        for (const n of buckets.other) {
          lines.push(`    ${shortIdOf(n.id)}["${esc(n.displayName || n.name)}"]`);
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
          const src = shortIdOf(e.source);
          const tgt = shortIdOf(e.target);
          const cat = (e.category || '').toLowerCase();
          const arrow = cat === 'messaging' ? '-.->' : '-->';
          const rawLabel = (e.label || e.kind || '').trim();
          const hasNumber = /\d/.test(rawLabel);
          const countSuffix = !hasNumber && e.count && e.count > 1 ? ` (${e.count})` : '';
          const label = rawLabel ? `|"${esc(rawLabel + countSuffix)}"|` : '';
          lines.push(`  ${src} ${arrow}${label} ${tgt}`);
          linkStyles.push(`  linkStyle ${edgeIdx} ${edgeLinkStyle(e.category)}`);
          edgeIdx += 1;
        }
      }

      // Calm muted node class definitions (standard rectangles, no loud neon fills)
      lines.push('');
      lines.push('  classDef ceIngress fill:#142230,stroke:#5b9bd5,stroke-width:1.2px,color:#dbeafe');
      lines.push('  classDef ceService fill:#161d29,stroke:#526580,stroke-width:1.2px,color:#e2e8f0');
      lines.push('  classDef ceCluster fill:#1a1f30,stroke:#7480b8,stroke-width:1.2px,color:#e2e8f0');
      lines.push('  classDef ceTopic fill:#231e16,stroke:#b8944f,stroke-width:1.2px,color:#efe5ce');
      lines.push('  classDef ceDatabase fill:#201829,stroke:#9378b5,stroke-width:1.2px,color:#e8dff2');
      lines.push('  classDef ceLibrary fill:#142420,stroke:#51987e,stroke-width:1.2px,color:#d9ede5');
      lines.push('  classDef ceExternal fill:#142224,stroke:#4e8b8c,stroke-width:1.2px,color:#d8ecec');
      lines.push('  classDef ceSelected fill:#1d3550,stroke:#93c5fd,stroke-width:2px,color:#ffffff');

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
        shortToRealIdMap: shortToReal,
        realToShortIdMap: realToShort,
      };
    }, [nodes, edges, direction, layoutEngine]);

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
        zoomIn: () => zoomAroundCenter(1.25),
        zoomOut: () => zoomAroundCenter(0.8),
        resetZoom: () => applyZoom(1, { x: 24, y: 24 }),
        fitView,
        copyCode,
      }),
      [zoomAroundCenter, applyZoom, fitView, copyCode]
    );

    useEffect(() => {
      if (!showRawCode) {
        flushTransformToDom();
      }
    }, [showRawCode, flushTransformToDom]);

    // Highlight selected node directly in SVG DOM without re-running Mermaid layout
    useEffect(() => {
      const root = transformRef.current;
      if (!root) return;
      const targetShortId = selectedNodeId ? realToShortIdMap.get(selectedNodeId) ?? null : null;
      const nodeEls = root.querySelectorAll('g.node');
      nodeEls.forEach((el) => {
        const match = el.id?.match(/(?:^|-)(n\d+)(?:-|$)/);
        const isMatch = Boolean(targetShortId && match && match[1] === targetShortId);
        el.classList.toggle('ce-mermaid-selected', isMatch);
      });
    }, [selectedNodeId, svgHtml, realToShortIdMap]);

    // Render Mermaid source to SVG only when source actually changes
    useEffect(() => {
      if (mermaidSource === lastRenderedSourceRef.current) {
        return;
      }
      let isMounted = true;
      setLoading(true);
      setError(null);

      const renderId = `domain_mermaid_${Date.now()}_${Math.random().toString(36).substring(2, 6)}`;
      mermaid
        .render(renderId, mermaidSource)
        .then(({ svg }) => {
          if (!isMounted) return;
          lastRenderedSourceRef.current = mermaidSource;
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

    // Native non-passive wheel listener for smooth anchor-accurate zooming
    useEffect(() => {
      const container = containerRef.current;
      if (!container || showRawCode) return;

      const onWheel = (e: WheelEvent) => {
        e.preventDefault();
        const currentZoom = zoomRef.current;
        const currentPan = panRef.current;
        const factor = calculateNormalizedZoomFactor(e, 1.0);
        const newZoom = Math.min(3.5, Math.max(0.1, currentZoom * factor));

        const rect = container.getBoundingClientRect();
        const newPan = calculateAnchorPan(
          e.clientX,
          e.clientY,
          rect,
          currentPan,
          currentZoom,
          newZoom
        );

        zoomRef.current = newZoom;
        panRef.current = newPan;
        scheduleTransformFlush();
      };

      container.addEventListener('wheel', onWheel, { passive: false });
      return () => container.removeEventListener('wheel', onWheel);
    }, [showRawCode, scheduleTransformFlush]);

    // Window-level drag tracking for 60fps zero-re-render panning
    useEffect(() => {
      const onWindowMouseMove = (e: MouseEvent) => {
        if (!isDraggingRef.current) return;
        const nx = e.clientX - dragStartRef.current.x;
        const ny = e.clientY - dragStartRef.current.y;
        if (Math.abs(nx - panRef.current.x) > 2 || Math.abs(ny - panRef.current.y) > 2) {
          didDragRef.current = true;
        }
        panRef.current = { x: nx, y: ny };
        scheduleTransformFlush();
      };

      const onWindowMouseUp = () => {
        if (!isDraggingRef.current) return;
        isDraggingRef.current = false;
        if (containerRef.current) {
          containerRef.current.style.cursor = 'grab';
        }
      };

      window.addEventListener('mousemove', onWindowMouseMove);
      window.addEventListener('mouseup', onWindowMouseUp);
      return () => {
        window.removeEventListener('mousemove', onWindowMouseMove);
        window.removeEventListener('mouseup', onWindowMouseUp);
      };
    }, [scheduleTransformFlush]);

    const handleMouseDown = (e: React.MouseEvent) => {
      if (e.button !== 0 || showRawCode) return;
      isDraggingRef.current = true;
      didDragRef.current = false;
      dragStartRef.current = {
        x: e.clientX - panRef.current.x,
        y: e.clientY - panRef.current.y,
      };
      if (containerRef.current) {
        containerRef.current.style.cursor = 'grabbing';
      }
    };

    const handleSvgClick = useCallback(
      (e: React.MouseEvent) => {
        if (didDragRef.current) {
          didDragRef.current = false;
          return;
        }
        if (!onSelectNode) return;
        const target = e.target as HTMLElement | null;
        if (!target) return;
        const nodeG = target.closest('g.node');
        if (!nodeG) return;
        const gId = nodeG.id || '';
        const match = gId.match(/(?:^|-)(n\d+)(?:-|$)/);
        if (match) {
          const realId = shortToRealIdMap.get(match[1]);
          if (realId) {
            onSelectNode(realId);
          }
        }
      },
      [onSelectNode, shortToRealIdMap]
    );

    return (
      <div
        className="mermaid-view-container"
        style={{ position: 'relative', width: '100%', height: '100%' }}
      >
        <main
          className="mermaid-canvas-area"
          ref={containerRef}
          onMouseDown={handleMouseDown}
          onClick={handleSvgClick}
          style={{ cursor: showRawCode ? 'default' : 'grab' }}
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
              >
                <MermaidSvgInner svgHtml={svgHtml} />
              </div>
            </div>
          )}
        </main>
      </div>
    );
  }
);

DomainMermaidView.displayName = 'DomainMermaidView';
