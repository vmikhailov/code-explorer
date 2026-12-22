import React, { useState, useEffect, useRef, useCallback } from 'react';
import mermaid from 'mermaid';
import { GraphData, isProjectKind } from '../../../../proto/types';
import { calculateNormalizedZoomFactor, calculateAnchorPan } from '../utils/wheelZoom';
import {
  estimateMermaidGraphSize,
  evaluateGraphSizeGuard,
  GraphSizeGuardResult,
  useGraphLimits,
} from '../utils/graphLimits';
import { GraphTooLargeGuard } from './GraphTooLargeGuard';
import {
  PuzzleIcon,
  GlobeIcon,
  RefreshCwIcon,
  DatabaseIcon,
  MailIcon,
  RotateCcwIcon,
  BarChartIcon,
  CodeBracesIcon,
  CopyIcon,
  CheckIcon,
  ZapIcon,
  AlertTriangleIcon,
} from './Icons';

interface MermaidDiagramViewProps {
  graph: GraphData | null;
  serverHttpUrl?: string;
  onOpenFile: (filePath: string, lineStart?: number) => void;
  onFocusNode?: (nodeId: string, kind?: string) => void;
  onOpenNodeGrid?: () => void;
}

export type DiagramType = 'domain' | 'architecture' | 'flow' | 'lineage' | 'cqrs';

export const MermaidDiagramView: React.FC<MermaidDiagramViewProps> = ({
  graph,
  serverHttpUrl,
  onOpenFile,
  onFocusNode,
  onOpenNodeGrid,
}) => {
  const graphLimits = useGraphLimits();
  const [diagramType, setDiagramType] = useState<DiagramType>('domain');
  const [mermaidSource, setMermaidSource] = useState<string>('');
  const [svgHtml, setSvgHtml] = useState<string>('');
  const [showRawCode, setShowRawCode] = useState<boolean>(false);
  const [copied, setCopied] = useState<boolean>(false);
  const [loading, setLoading] = useState<boolean>(false);
  const [error, setError] = useState<string | null>(null);
  const [forceRender, setForceRender] = useState<boolean>(false);
  const [guardState, setGuardState] = useState<GraphSizeGuardResult | null>(null);

  useEffect(() => {
    setForceRender(false);
  }, [diagramType, graph, graphLimits.maxNodes, graphLimits.maxEdges]);

  // Pan & Zoom state
  const [zoom, setZoom] = useState<number>(1);
  const [pan, setPan] = useState<{ x: number; y: number }>({ x: 0, y: 0 });
  const isDraggingRef = useRef<boolean>(false);
  const dragStartRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });
  const containerRef = useRef<HTMLDivElement>(null);

  // Initialize mermaid on mount
  useEffect(() => {
    mermaid.initialize({
      startOnLoad: false,
      theme: 'dark',
      securityLevel: 'strict',
      fontFamily: 'var(--vscode-font-family, sans-serif)',
      flowchart: {
        useMaxWidth: false,
        htmlLabels: true,
        curve: 'basis',
      },
    });
  }, []);

  // Fallback: Generate Mermaid code client-side from graph data
  const generateClientMermaid = useCallback(
    (type: DiagramType): string => {
      if (!graph?.nodes) {
        return 'flowchart TD\n  empty["No graph nodes loaded"]';
      }

      const sanitize = (str: string) => str.replace(/[^a-zA-Z0-9_]/g, '_');
      const esc = (str: string) => (str || '').replace(/"/g, "'");
      const isMessagingEdge = (edge: any) => {
        const kind = (edge.kind || '').toUpperCase();
        return (
          edge.category === 'messaging' ||
          kind === 'TRIGGERS' ||
          kind === 'PUBLISHES' ||
          kind === 'PUBLISHES_TO' ||
          kind === 'SUBSCRIBES_TO'
        );
      };
      const lines: string[] = ['flowchart TD'];

      if (type === 'domain') {
        // 1. Ingress / Apps
        const ingress = graph.nodes.filter(
          (n) => n.kind === 'Ingress' || n.kind === 'App' || n.kind === 'FrontendApp'
        );
        if (ingress.length > 0) {
          lines.push('  subgraph Ingress ["Apps & Ingress"]');
          for (const node of ingress) {
            lines.push(`    ${sanitize(node.id)}["${esc(node.displayName || node.name)}"]`);
          }
          lines.push('  end');
        }

        // 2. Core Services & Workers
        const services = graph.nodes.filter(
          (n) => n.kind === 'Service' || n.kind === 'Worker'
        );
        if (services.length > 0) {
          lines.push('  subgraph Services ["Core Services"]');
          for (const node of services) {
            lines.push(`    ${sanitize(node.id)}["${esc(node.displayName || node.name)}"]`);
          }
          lines.push('  end');
        }

        // 3. Databases
        const dbs = graph.nodes.filter((n) => n.kind === 'Database');
        if (dbs.length > 0) {
          lines.push('  subgraph Databases ["Databases"]');
          for (const node of dbs) {
            lines.push(`    ${sanitize(node.id)}[("🗄️ ${esc(node.displayName || node.name)}")]`);
          }
          lines.push('  end');
        }

        // 4. Topics
        const topics = graph.nodes.filter((n) => n.kind === 'Topic');
        if (topics.length > 0) {
          lines.push('  subgraph Topics ["Message Queues"]');
          for (const node of topics) {
            lines.push(`    ${sanitize(node.id)}>\"📬 ${esc(node.displayName || node.name)}\"]`);
          }
          lines.push('  end');
        }

        // 5. External Systems
        const exts = graph.nodes.filter(
          (n) => n.kind === 'ExternalService' || n.kind === 'CloudService'
        );
        if (exts.length > 0) {
          lines.push('  subgraph External ["External Systems"]');
          for (const node of exts) {
            lines.push(`    ${sanitize(node.id)}["🌐 ${esc(node.displayName || node.name)}"]`);
          }
          lines.push('  end');
        }

        // 6. Edges
        if (graph.edges) {
          const validIds = new Set(graph.nodes.map((n) => n.id));
          for (const edge of graph.edges) {
            if (validIds.has(edge.source) && validIds.has(edge.target)) {
              const arrow = isMessagingEdge(edge) ? '-.->' : '-->';
              lines.push(`  ${sanitize(edge.source)} ${arrow}|${edge.kind || 'CALLS'}| ${sanitize(edge.target)}`);
            }
          }
        }
      } else if (type === 'architecture' || type === 'flow') {
        // 1. Projects
        const projects = graph.nodes.filter((n) => isProjectKind(n.kind));
        if (projects.length > 0) {
          lines.push('  subgraph Projects ["Applications & Services"]');
          for (const p of projects) {
            const id = sanitize(p.id);
            const label = p.displayName || p.name || 'Project';
            lines.push(`    ${id}["${label}"]`);
          }
          lines.push('  end');
        }

        // 2. Databases & Tables
        const dbs = graph.nodes.filter((n) => n.kind === 'Database' || n.kind === 'Table');
        if (dbs.length > 0) {
          lines.push('  subgraph Databases ["Data Storage"]');
          for (const d of dbs) {
            const id = sanitize(d.id);
            const label = d.displayName || d.name || 'Database';
            lines.push(`    ${id}[("🗄️ ${label}")]`);
          }
          lines.push('  end');
        }

        // 3. Topics
        const topics = graph.nodes.filter((n) => n.kind === 'Topic');
        if (topics.length > 0) {
          lines.push('  subgraph Brokers ["Message Brokers & Topics"]');
          for (const t of topics) {
            const id = sanitize(t.id);
            const label = t.displayName || t.name || 'Topic';
            lines.push(`    ${id}{{"📬 ${label}"}}`);
          }
          lines.push('  end');
        }

        // 4. External Services
        const exts = graph.nodes.filter((n) => n.kind === 'ExternalService' || n.kind === 'CloudService');
        if (exts.length > 0) {
          lines.push('  subgraph External ["External Services & APIs"]');
          for (const e of exts) {
            const id = sanitize(e.id);
            const label = e.displayName || e.name || 'External';
            lines.push(`    ${id}["☁️ ${label}"]`);
          }
          lines.push('  end');
        }

        // 5. Edges
        if (graph.edges) {
          const validIds = new Set(graph.nodes.map((n) => n.id));
          for (const edge of graph.edges) {
            if (validIds.has(edge.source) && validIds.has(edge.target)) {
              const src = sanitize(edge.source);
              const tgt = sanitize(edge.target);
              const kind = edge.kind || 'CALLS';
              const arrow = isMessagingEdge(edge) ? '-.->' : '-->';
              lines.push(`    ${src} ${arrow}|${kind}| ${tgt}`);
            }
          }
        }
      } else if (type === 'lineage') {
        lines.push('  subgraph Lineage ["Data Lineage: Tables & Queries"]');
        const tables = graph.nodes.filter((n) => n.kind === 'Table' || n.kind === 'Database');
        for (const t of tables) {
          lines.push(`    ${sanitize(t.id)}[("🗄️ ${t.name}")]`);
        }
        lines.push('  end');
      } else if (type === 'cqrs') {
        lines.push('  subgraph EventPipeline ["Event Pipeline: Producers & Consumers"]');
        const topics = graph.nodes.filter((n) => n.kind === 'Topic');
        for (const t of topics) {
          lines.push(`    ${sanitize(t.id)}{{"📬 ${t.name}"}}`);
        }
        lines.push('  end');
      }

      return lines.join('\n');
    },
    [graph]
  );

  // Fetch or generate diagram source code
  const fetchDiagram = useCallback(async () => {
    setLoading(true);
    setError(null);

    let src = '';
    if (serverHttpUrl) {
      try {
        const url = `${serverHttpUrl}/api/diagram?type=${diagramType}&format=mermaid`;
        const res = await fetch(url);
        if (res.ok) {
          src = await res.text();
        }
      } catch (err: any) {
        console.warn('[MermaidDiagramView] Server fetch failed, generating client-side diagram:', err.message);
      }
    }

    if (!src || src.trim().length === 0) {
      src = generateClientMermaid(diagramType);
    }

    setMermaidSource(src);

    // Guard before invoking mermaid.render() on massive diagrams that freeze dagre/SVG
    const est = estimateMermaidGraphSize(src);
    const guard = evaluateGraphSizeGuard({
      graph: est.nodes > 0 || est.edges > 0 ? null : graph,
      nodeCount: est.nodes,
      edgeCount: est.edges,
      limits: graphLimits,
      profile: 'mermaid',
      forceBypass: forceRender,
    });
    if (guard.isGuarded) {
      setGuardState(guard);
      setSvgHtml('');
      setLoading(false);
      return;
    }
    setGuardState(null);

    // Render Mermaid to SVG
    try {
      const renderId = `mermaid_svg_${Date.now()}`;
      const { svg } = await mermaid.render(renderId, src);
      setSvgHtml(svg);
    } catch (renderErr: any) {
      console.error('[MermaidDiagramView] Render error:', renderErr);
      setError(`Mermaid Syntax Render Error: ${renderErr.message || renderErr}`);
      setSvgHtml('');
    } finally {
      setLoading(false);
    }
  }, [serverHttpUrl, diagramType, generateClientMermaid, graph, graphLimits, forceRender]);

  useEffect(() => {
    fetchDiagram();
  }, [fetchDiagram]);

  const handleCopyCode = async () => {
    try {
      await navigator.clipboard.writeText(mermaidSource);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch (err) {
      console.error('Copy failed:', err);
    }
  };

  // Pan & Zoom Handlers with refs to prevent stale closure rubber-banding
  const zoomRef = useRef(zoom);
  zoomRef.current = zoom;
  const panRef = useRef(pan);
  panRef.current = pan;

  const handleWheel = (e: React.WheelEvent) => {
    e.preventDefault();
    const container = containerRef.current;
    if (!container) return;

    const currentZoom = zoomRef.current;
    const currentPan = panRef.current;

    const factor = calculateNormalizedZoomFactor(e, 1.0);
    const newZoom = Math.min(3.0, Math.max(0.3, currentZoom * factor));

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
    setZoom(newZoom);
    setPan(newPan);
  };

  const handleMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return; // Only left click
    isDraggingRef.current = true;
    dragStartRef.current = { x: e.clientX - panRef.current.x, y: e.clientY - panRef.current.y };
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

  const handleResetView = () => {
    zoomRef.current = 1;
    panRef.current = { x: 0, y: 0 };
    setZoom(1);
    setPan({ x: 0, y: 0 });
  };

  return (
    <div className="mermaid-view-container">
      {/* Top Diagram Toolbar */}
      <header className="mermaid-toolbar">
        <div className="mermaid-toolbar-left">
          <div className="diagram-type-tabs">
            <button
              className={`tab-btn ${diagramType === 'domain' ? 'active' : ''}`}
              onClick={() => setDiagramType('domain')}
              title="Domain Microservices & Bounded Contexts Map"
              style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
            >
              <PuzzleIcon size={12} />
              <span>Domain Services</span>
            </button>
            <button
              className={`tab-btn ${diagramType === 'architecture' ? 'active' : ''}`}
              onClick={() => setDiagramType('architecture')}
              title="C1: System Context Diagram"
              style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
            >
              <GlobeIcon size={12} />
              <span>C1: System Context</span>
            </button>
            <button
              className={`tab-btn ${diagramType === 'flow' ? 'active' : ''}`}
              onClick={() => setDiagramType('flow')}
              title="C2: Service Flow Diagram"
              style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
            >
              <RefreshCwIcon size={12} />
              <span>C2: Service Flow</span>
            </button>
            <button
              className={`tab-btn ${diagramType === 'lineage' ? 'active' : ''}`}
              onClick={() => setDiagramType('lineage')}
              title="Data Lineage Diagram"
              style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
            >
              <DatabaseIcon size={12} />
              <span>Data Lineage</span>
            </button>
            <button
              className={`tab-btn ${diagramType === 'cqrs' ? 'active' : ''}`}
              onClick={() => setDiagramType('cqrs')}
              title="CQRS & Events Diagram"
              style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
            >
              <MailIcon size={12} />
              <span>Event Pipeline</span>
            </button>
          </div>
        </div>

        <div className="mermaid-toolbar-right">
          {/* Zoom Controls - matching Domain Microservices Map HUD controls */}
          <div className="zoom-controls" title="Zoom Controls">
            <button
              className="ctrl-btn"
              onClick={() => setZoom((z) => Math.max(0.3, z / 1.2))}
              title="Zoom Out (−)"
            >
              −
            </button>
            <span
              className="zoom-pct"
              onClick={handleResetView}
              title="Reset Zoom to 100%"
            >
              {Math.round(zoom * 100)}%
            </span>
            <button
              className="ctrl-btn"
              onClick={() => setZoom((z) => Math.min(3.0, z * 1.2))}
              title="Zoom In (+)"
            >
              +
            </button>
            <button
              className="ctrl-btn reset-btn"
              onClick={handleResetView}
              title="Reset Zoom and Pan"
              style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
            >
              <RotateCcwIcon size={11} />
              <span>Reset</span>
            </button>
          </div>

          <div className="toolbar-separator" />

          {/* Toggle Raw Code vs Rendered Diagram */}
          <button
            className={`action-btn ${showRawCode ? 'primary' : 'secondary'}`}
            onClick={() => setShowRawCode(!showRawCode)}
            title="Toggle between SVG diagram and Mermaid Markdown"
            style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
          >
            {showRawCode ? <><BarChartIcon size={12} /><span>Diagram</span></> : <><CodeBracesIcon size={12} /><span>Markdown</span></>}
          </button>

          {/* Copy Mermaid Code */}
          <button
            className={`action-btn ${copied ? 'copied' : 'secondary'}`}
            onClick={handleCopyCode}
            title="Copy Mermaid source to clipboard"
            style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
          >
            {copied ? <><CheckIcon size={12} /><span>Copied</span></> : <><CopyIcon size={12} /><span>Copy</span></>}
          </button>

          {/* Refresh Diagram */}
          <button
            className="action-btn secondary"
            onClick={fetchDiagram}
            title="Re-render diagram"
            disabled={loading}
            style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}
          >
            <RefreshCwIcon size={12} />
            <span>Refresh</span>
          </button>
        </div>
      </header>

      {/* Main View Area */}
      <main className="mermaid-canvas-area" ref={containerRef} onWheel={handleWheel}>
        {loading && (
          <div className="mermaid-loading-overlay">
            <span className="loading-spinner"><ZapIcon size={16} /></span>
            <span>Rendering Mermaid diagram...</span>
          </div>
        )}

        {error && (
          <div className="mermaid-error-banner">
            <span className="error-icon"><AlertTriangleIcon size={16} /></span>
            <div className="error-details">
              <strong>Diagram Rendering Notice:</strong>
              <p>{error}</p>
            </div>
            <button className="action-btn primary" onClick={() => setShowRawCode(true)}>
              Inspect Source
            </button>
          </div>
        )}

        {showRawCode ? (
          <div className="mermaid-code-viewer">
            <div className="code-viewer-header">
              <span>Mermaid Definition ({diagramType})</span>
              <button
                className={`mini-btn ${copied ? 'copied' : ''}`}
                onClick={handleCopyCode}
                title="Copy source markdown"
                style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}
              >
                {copied ? <><CheckIcon size={11} /><span>Copied</span></> : <><CopyIcon size={11} /><span>Copy Source</span></>}
              </button>
            </div>
            <pre className="mermaid-code-pre">
              <code>{mermaidSource}</code>
            </pre>
          </div>
        ) : guardState?.isGuarded ? (
          <GraphTooLargeGuard
            guard={guardState}
            viewTitle="Mermaid Diagram"
            onOpenNodeGrid={onOpenNodeGrid}
            secondaryAction={
              mermaidSource
                ? { label: 'View Mermaid Code', onClick: () => setShowRawCode(true) }
                : undefined
            }
            onLoadAnyway={() => setForceRender(true)}
          />
        ) : (
          <div
            className="mermaid-svg-viewport"
            onMouseDown={handleMouseDown}
            onMouseMove={handleMouseMove}
            onMouseUp={handleMouseUp}
            onMouseLeave={handleMouseUp}
            style={{
              cursor: isDraggingRef.current ? 'grabbing' : 'grab',
            }}
          >
            <div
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
};
