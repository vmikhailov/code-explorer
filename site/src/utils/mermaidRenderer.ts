/**
 * Lazy-loaded crisp vector Mermaid renderer + pan/zoom diagram lightbox for blog articles.
 * Uses native SVG text (htmlLabels: false) and resizes SVG dimensions directly on zoom
 * (avoiding CSS transform: scale() / will-change bitmap rasterization blur).
 */

interface MermaidApi {
  initialize(cfg: Record<string, unknown>): void;
  render(id: string, definition: string): Promise<{ svg: string }>;
}

declare global {
  interface Window {
    mermaid?: MermaidApi;
  }
}

const MERMAID_SCRIPT_SRC = '/vendor/mermaid.min.js';
let mermaidLoadPromise: Promise<MermaidApi> | null = null;
let mermaidInitialized = false;
let mermaidSeq = 0;

function loadMermaid(): Promise<MermaidApi> {
  if (typeof window === 'undefined') {
    return Promise.reject(new Error('Mermaid requires browser DOM'));
  }
  if (window.mermaid) {
    return Promise.resolve(window.mermaid);
  }
  if (mermaidLoadPromise) {
    return mermaidLoadPromise;
  }

  mermaidLoadPromise = new Promise<MermaidApi>((resolve, reject) => {
    const existing = document.querySelector<HTMLScriptElement>(
      `script[src="${MERMAID_SCRIPT_SRC}"]`,
    );
    if (existing) {
      existing.addEventListener('load', () => {
        if (window.mermaid) resolve(window.mermaid);
        else reject(new Error('Mermaid global missing after load'));
      });
      existing.addEventListener('error', () => reject(new Error('Failed to load Mermaid')));
      return;
    }

    const script = document.createElement('script');
    script.src = MERMAID_SCRIPT_SRC;
    script.async = true;
    script.onload = () => {
      if (window.mermaid) {
        resolve(window.mermaid);
      } else {
        reject(new Error('Mermaid global missing after script load'));
      }
    };
    script.onerror = () => {
      mermaidLoadPromise = null;
      reject(new Error('Failed to load /vendor/mermaid.min.js'));
    };
    document.head.appendChild(script);
  });

  return mermaidLoadPromise;
}

function ensureMermaidInitialized(api: MermaidApi): void {
  if (mermaidInitialized) return;
  api.initialize({
    startOnLoad: false,
    securityLevel: 'strict',
    theme: 'base',
    fontFamily: '"Host Grotesk", ui-sans-serif, system-ui, sans-serif',
    fontSize: 15,
    themeVariables: {
      darkMode: true,
      background: '#060910',
      primaryColor: '#0f1524',
      primaryTextColor: '#eaeef6',
      primaryBorderColor: '#2a3550',
      secondaryColor: '#151c2e',
      secondaryTextColor: '#eaeef6',
      secondaryBorderColor: '#2a3550',
      tertiaryColor: '#090d18',
      tertiaryTextColor: '#a6b0c3',
      tertiaryBorderColor: '#1b2335',
      lineColor: '#838fa6',
      textColor: '#eaeef6',
      mainBkg: '#0f1524',
      nodeBorder: '#2a3550',
      clusterBkg: '#090d18',
      clusterBorder: '#2a3550',
      edgeLabelBackground: '#090d18',
      actorBkg: '#0f1524',
      actorBorder: '#2a3550',
      actorTextColor: '#eaeef6',
      signalColor: '#ffb224',
      signalTextColor: '#eaeef6',
    },
    flowchart: {
      curve: 'basis',
      htmlLabels: false,
      padding: 16,
      nodeSpacing: 40,
      rankSpacing: 56,
    },
  });
  mermaidInitialized = true;
}

function readSvgNaturalSize(svg: SVGSVGElement): { width: number; height: number } {
  const vb = svg.getAttribute('viewBox');
  if (vb) {
    const parts = vb
      .trim()
      .split(/[\s,]+/)
      .map(Number);
    if (parts.length === 4 && parts[2] > 0 && parts[3] > 0) {
      return { width: parts[2], height: parts[3] };
    }
  }
  const rect = svg.getBoundingClientRect();
  return {
    width: Math.max(320, rect.width || 720),
    height: Math.max(200, rect.height || 420),
  };
}

let activeModalCleanup: (() => void) | null = null;

function openDiagramLightbox(svgMarkup: string): void {
  activeModalCleanup?.();

  const backdrop = document.createElement('div');
  backdrop.className = 'blog-diagram-modal-backdrop';
  backdrop.setAttribute('role', 'dialog');
  backdrop.setAttribute('aria-modal', 'true');
  backdrop.setAttribute('aria-label', 'Expanded architecture diagram');

  const modal = document.createElement('div');
  modal.className = 'blog-diagram-modal';

  const head = document.createElement('div');
  head.className = 'blog-diagram-modal-head';

  const titleEl = document.createElement('span');
  titleEl.className = 'blog-diagram-modal-title';
  titleEl.textContent = 'Architecture diagram';

  const controls = document.createElement('div');
  controls.className = 'blog-diagram-modal-controls';

  const zoomOutBtn = document.createElement('button');
  zoomOutBtn.type = 'button';
  zoomOutBtn.className = 'btn btn--sm';
  zoomOutBtn.textContent = '-';
  zoomOutBtn.setAttribute('aria-label', 'Zoom out');

  const zoomResetBtn = document.createElement('button');
  zoomResetBtn.type = 'button';
  zoomResetBtn.className = 'btn btn--sm measured';
  zoomResetBtn.textContent = '100%';

  const zoomInBtn = document.createElement('button');
  zoomInBtn.type = 'button';
  zoomInBtn.className = 'btn btn--sm';
  zoomInBtn.textContent = '+';
  zoomInBtn.setAttribute('aria-label', 'Zoom in');

  const closeBtn = document.createElement('button');
  closeBtn.type = 'button';
  closeBtn.className = 'btn btn--primary btn--sm';
  closeBtn.textContent = 'Close';

  controls.append(zoomOutBtn, zoomResetBtn, zoomInBtn, closeBtn);
  head.append(titleEl, controls);

  const viewport = document.createElement('div');
  viewport.className = 'blog-diagram-modal-viewport';

  const stage = document.createElement('div');
  stage.className = 'blog-diagram-modal-stage';
  stage.innerHTML = svgMarkup;

  viewport.append(stage);

  const foot = document.createElement('div');
  foot.className = 'blog-diagram-modal-foot';
  foot.textContent = 'Drag to pan, scroll wheel to zoom, press Esc to close';

  modal.append(head, viewport, foot);
  backdrop.append(modal);
  document.body.appendChild(backdrop);

  const svg = stage.querySelector<SVGSVGElement>('svg');
  const natural = svg ? readSvgNaturalSize(svg) : { width: 800, height: 480 };
  const vpRect = viewport.getBoundingClientRect();
  const fitScale = Math.min(
    1.6,
    (Math.max(320, vpRect.width - 64)) / natural.width,
    (Math.max(240, vpRect.height - 64)) / natural.height,
  );
  const baseW = natural.width * Math.max(0.75, fitScale);
  const baseH = natural.height * Math.max(0.75, fitScale);

  let scale = 1;
  let panX = 0;
  let panY = 0;
  let dragging = false;
  let startX = 0;
  let startY = 0;

  const applyTransform = () => {
    if (svg) {
      svg.removeAttribute('style');
      svg.style.display = 'block';
      svg.style.width = `${Math.round(baseW * scale)}px`;
      svg.style.height = `${Math.round(baseH * scale)}px`;
      svg.style.maxWidth = 'none';
    }
    stage.style.transform = `translate(${Math.round(panX)}px, ${Math.round(panY)}px)`;
    zoomResetBtn.textContent = `${Math.round(scale * 100)}%`;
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
    dragging = true;
    startX = e.clientX - panX;
    startY = e.clientY - panY;
    viewport.setPointerCapture(e.pointerId);
  };
  const onPointerMove = (e: PointerEvent) => {
    if (!dragging) return;
    panX = e.clientX - startX;
    panY = e.clientY - startY;
    applyTransform();
  };
  const onPointerUp = (e: PointerEvent) => {
    dragging = false;
    if (viewport.hasPointerCapture(e.pointerId)) {
      viewport.releasePointerCapture(e.pointerId);
    }
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Escape') cleanup();
  };
  const onBackdropClick = (e: MouseEvent) => {
    if (e.target === backdrop) cleanup();
  };

  const cleanup = () => {
    window.removeEventListener('keydown', onKeyDown);
    backdrop.remove();
    if (activeModalCleanup === cleanup) {
      activeModalCleanup = null;
    }
  };

  zoomOutBtn.addEventListener('click', onZoomOut);
  zoomInBtn.addEventListener('click', onZoomIn);
  zoomResetBtn.addEventListener('click', onReset);
  closeBtn.addEventListener('click', cleanup);
  backdrop.addEventListener('click', onBackdropClick);
  viewport.addEventListener('wheel', onWheel, { passive: false });
  viewport.addEventListener('pointerdown', onPointerDown);
  viewport.addEventListener('pointermove', onPointerMove);
  viewport.addEventListener('pointerup', onPointerUp);
  window.addEventListener('keydown', onKeyDown);

  activeModalCleanup = cleanup;
  applyTransform();
}

export async function renderBlogMermaidBlocks(container: HTMLElement): Promise<void> {
  const figures = Array.from(
    container.querySelectorAll<HTMLElement>('figure.blog-mermaid[data-mermaid="true"]'),
  );
  if (figures.length === 0) return;

  const mermaid = await loadMermaid();
  ensureMermaidInitialized(mermaid);

  for (const figure of figures) {
    const stage = figure.querySelector<HTMLElement>('.blog-mermaid-stage');
    const srcEl = figure.querySelector<HTMLElement>('.blog-mermaid-source');
    if (!stage || !srcEl) continue;

    const definition = (srcEl.textContent || '').trim();
    if (!definition) continue;

    try {
      const id = `ce-blog-mmd-${++mermaidSeq}`;
      const { svg } = await mermaid.render(id, definition);
      stage.innerHTML = svg;
      const svgEl = stage.querySelector<SVGSVGElement>('svg');
      if (svgEl) {
        const { width } = readSvgNaturalSize(svgEl);
        svgEl.removeAttribute('style');
        svgEl.style.display = 'block';
        svgEl.style.width = '100%';
        svgEl.style.maxWidth = `${Math.round(Math.max(width * 1.15, 760))}px`;
        svgEl.style.height = 'auto';
      }
      figure.classList.add('is-rendered');
      stage.onclick = () => {
        if (window.getSelection()?.toString()) return;
        openDiagramLightbox(svg);
      };
    } catch {
      // Preserve readable source block if a diagram has a syntax error
    }
  }
}
