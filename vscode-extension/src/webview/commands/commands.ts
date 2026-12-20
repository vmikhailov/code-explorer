import { ICommand } from './types';
import { GraphNode } from '../../../../proto/types';
import { EdgeCategory } from '../components/ProjectFlowView';

export type ViewMode = 'c1' | 'semantic' | 'matrix' | 'project' | 'project-dependencies' | 'cicd' | 'infrastructure' | 'layers' | 'flow' | 'full' | 'grid' | 'mermaid' | 'contexts' | 'settings' | 'gate-editor' | 'ontology' | 'icon-legend' | 'domain-identifier';

/**
 * View modes that fetch their own scoped data over HTTP (or render purely locally)
 * without requesting the full WebSocket architecture graph (`fullGraph`).
 */
export const SELF_LOADING_VIEW_MODES: ReadonlySet<ViewMode> = new Set<ViewMode>([
  'project',
  'project-dependencies',
  'cicd',
  'infrastructure',
  'grid',
  'settings',
  'gate-editor',
  'ontology',
  'icon-legend',
  'domain-identifier',
]);

export interface InitialGraphLoadCheckInput {
  viewMode: ViewMode;
  hasFullGraph: boolean;
  hasFlowGraph: boolean;
  hasContextsGraph: boolean;
  hasLayersGraph: boolean;
  hasDomainGraph: boolean;
  hasC1Graph: boolean;
  connectionStatus: string;
  activeErrorCode?: string;
}

/**
 * Determines whether the central WebSocket graph-loading overlay should be displayed.
 * Self-loading views (such as `'grid'` opened when navigating `Graph Layers` nodes)
 * never load `fullGraph` and manage their own HTTP loading indicators, so they must
 * never display the central WebSocket graph spinner.
 */
export function computeNeedsInitialGraph(input: InitialGraphLoadCheckInput): boolean {
  if (SELF_LOADING_VIEW_MODES.has(input.viewMode)) {
    return false;
  }
  if (
    input.connectionStatus === 'error' ||
    input.connectionStatus === 'disconnected' ||
    input.activeErrorCode === 'SCHEMA_OUTDATED'
  ) {
    return false;
  }
  switch (input.viewMode) {
    case 'flow':
      return !input.hasFlowGraph;
    case 'contexts':
      return !input.hasContextsGraph;
    case 'layers':
      return !input.hasLayersGraph && !input.hasFullGraph;
    case 'semantic':
    case 'matrix':
      return !input.hasDomainGraph && !input.hasFullGraph;
    case 'c1':
      return !input.hasC1Graph && !input.hasFullGraph;
    case 'full':
    case 'mermaid':
      return !input.hasFullGraph;
    default:
      return false;
  }
}

function getViewModeLabel(mode: ViewMode): string {
  switch (mode) {
    case 'c1':
      return 'C1: System Context & Boundaries';
    case 'layers':
      return 'Architecture Tiers';
    case 'flow':
      return 'Project Flow';
    case 'semantic':
      return 'Architecture Map';
    case 'matrix':
      return 'Architecture Matrix';
    case 'project':
      return 'Project Map';
    case 'project-dependencies':
      return 'Project Dependencies';
    case 'contexts':
      return 'Bounded Context Map';
    case 'full':
      return 'Physical Graph';
    case 'grid':
      return 'Node Grid';
    case 'mermaid':
      return 'Mermaid Architecture Diagram';
    case 'settings':
      return 'Settings & AI Model Preferences';
    case 'gate-editor':
      return 'Semantic Invariant Gate Editor';
    case 'ontology':
      return 'Ontology Map';
    case 'icon-legend':
      return 'Icon & Shape Legend';
    case 'domain-identifier':
      return 'Identify Business Domains';
    default:
      return mode;
  }
}

function getCategoryLabel(cat: EdgeCategory): string {
  switch (cat) {
    case 'service_call':
      return 'Service Calls';
    case 'database':
      return 'Database';
    case 'messaging':
      return 'Events/Queues';
    case 'library':
      return 'Libraries';
    default:
      return cat;
  }
}

/**
 * Command for changing view mode between semantic, layers, flow, and full graph.
 */
export class ChangeViewModeCommand implements ICommand {
  public readonly id = 'CHANGE_VIEW_MODE';

  constructor(
    private readonly prevMode: ViewMode,
    private readonly nextMode: ViewMode,
    private readonly prevProject: string,
    private readonly nextProject: string,
    private readonly setMode: (mode: ViewMode) => void,
    private readonly setProject: (project: string) => void,
    private readonly onRequestData?: (mode: ViewMode, project: string) => void
  ) {}

  public get description(): string {
    return `Switch to ${getViewModeLabel(this.nextMode)}`;
  }

  public execute(): void {
    this.setMode(this.nextMode);
    if (this.nextProject !== this.prevProject && this.nextProject) {
      this.setProject(this.nextProject);
    }
    this.onRequestData?.(this.nextMode, this.nextProject);
  }

  public undo(): void {
    this.setMode(this.prevMode);
    if (this.prevProject !== this.nextProject && this.prevProject) {
      this.setProject(this.prevProject);
    }
    this.onRequestData?.(this.prevMode, this.prevProject);
  }
}

/**
 * Command for selecting a project within Project Flow view.
 */
export class SelectProjectCommand implements ICommand {
  public readonly id = 'SELECT_PROJECT';

  constructor(
    private readonly prevProject: string,
    private readonly nextProject: string,
    private readonly setProject: (project: string) => void,
    private readonly onRequestDependencies?: (project: string) => void
  ) {}

  public get description(): string {
    return `Select project: ${this.nextProject}`;
  }

  public execute(): void {
    this.setProject(this.nextProject);
    this.onRequestDependencies?.(this.nextProject);
  }

  public undo(): void {
    this.setProject(this.prevProject);
    if (this.prevProject) {
      this.onRequestDependencies?.(this.prevProject);
    }
  }
}

/**
 * Command for toggling test projects visibility.
 */
export class ToggleShowTestsCommand implements ICommand {
  public readonly id = 'TOGGLE_SHOW_TESTS';

  constructor(
    private readonly prevValue: boolean,
    private readonly nextValue: boolean,
    private readonly setShowTests: (val: boolean) => void
  ) {}

  public get description(): string {
    return this.nextValue ? 'Show test projects' : 'Hide test projects';
  }

  public execute(): void {
    this.setShowTests(this.nextValue);
  }

  public undo(): void {
    this.setShowTests(this.prevValue);
  }
}

/**
 * Command for toggling layer grouping in physical Cytoscape graph.
 */
export class ToggleGroupLayersCommand implements ICommand {
  public readonly id = 'TOGGLE_GROUP_LAYERS';

  constructor(
    private readonly prevValue: boolean,
    private readonly nextValue: boolean,
    private readonly setGroupLayers: (val: boolean) => void
  ) {}

  public get description(): string {
    return this.nextValue ? 'Group layers' : 'Ungroup layers';
  }

  public execute(): void {
    this.setGroupLayers(this.nextValue);
  }

  public undo(): void {
    this.setGroupLayers(this.prevValue);
  }
}

/**
 * Command for toggling an edge type in Project Flow view.
 */
export class ToggleFlowEdgeTypeCommand implements ICommand {
  public readonly id = 'TOGGLE_FLOW_EDGE_TYPE';

  constructor(
    private readonly category: EdgeCategory,
    private readonly prevTypes: Record<EdgeCategory, boolean>,
    private readonly nextTypes: Record<EdgeCategory, boolean>,
    private readonly setVisibleTypes: (types: Record<EdgeCategory, boolean>) => void
  ) {}

  public get description(): string {
    const isVisible = this.nextTypes[this.category];
    return `${isVisible ? 'Show' : 'Hide'} ${getCategoryLabel(this.category)}`;
  }

  public execute(): void {
    this.setVisibleTypes(this.nextTypes);
  }

  public undo(): void {
    this.setVisibleTypes(this.prevTypes);
  }
}

function formatCategoryLabel(category: string): string {
  switch (category) {
    case 'libsOut':
      return 'Libraries (uses)';
    case 'libsIn':
      return 'Libraries (used by)';
    case 'callsOut':
      return 'Service Calls (calls)';
    case 'acceptsIn':
      return 'Service Calls (serves)';
    case 'dbOut':
      return 'Database';
    case 'messagesOut':
      return 'Messages (sends)';
    case 'messagesIn':
      return 'Messages (receives)';
    default:
      return category;
  }
}

/**
 * Command for toggling a communication category on a card in Project Flow.
 */
export class ToggleFlowCategoryCommand implements ICommand {
  public readonly id = 'TOGGLE_FLOW_CATEGORY';

  constructor(
    private readonly projectName: string,
    private readonly category: string,
    private readonly isExpanding: boolean,
    private readonly prevCategories: Map<string, Set<string>>,
    private readonly nextCategories: Map<string, Set<string>>,
    private readonly prevCards: Set<string>,
    private readonly nextCards: Set<string>,
    private readonly setCategories: (cats: Map<string, Set<string>>) => void,
    private readonly setCards: (cards: Set<string>) => void
  ) {}

  public get description(): string {
    return `${this.isExpanding ? 'Expand' : 'Collapse'} ${formatCategoryLabel(this.category)} for ${this.projectName}`;
  }

  public execute(): void {
    this.setCategories(this.nextCategories);
    this.setCards(this.nextCards);
  }

  public undo(): void {
    this.setCategories(this.prevCategories);
    this.setCards(this.prevCards);
  }
}

/**
 * Command for expanding/collapsing a project card in Project Flow.
 */
export class ToggleFlowCardExpandCommand implements ICommand {
  public readonly id = 'TOGGLE_FLOW_CARD_EXPAND';

  constructor(
    private readonly projectName: string,
    private readonly isExpanding: boolean,
    private readonly prevCards: Set<string>,
    private readonly nextCards: Set<string>,
    private readonly setCards: (cards: Set<string>) => void
  ) {}

  public get description(): string {
    return `${this.isExpanding ? 'Expand' : 'Collapse'} card ${this.projectName}`;
  }

  public execute(): void {
    this.setCards(this.nextCards);
  }

  public undo(): void {
    this.setCards(this.prevCards);
  }
}

/**
 * Command for resetting Project Flow layout levels.
 */
export class ResetFlowLevelsCommand implements ICommand {
  public readonly id = 'RESET_FLOW_LEVELS';

  constructor(
    private readonly prevCategories: Map<string, Set<string>>,
    private readonly nextCategories: Map<string, Set<string>>,
    private readonly prevCards: Set<string>,
    private readonly nextCards: Set<string>,
    private readonly setCategories: (cats: Map<string, Set<string>>) => void,
    private readonly setCards: (cards: Set<string>) => void
  ) {}

  public get description(): string {
    return 'Reset Project Flow layout';
  }

  public execute(): void {
    this.setCategories(this.nextCategories);
    this.setCards(this.nextCards);
  }

  public undo(): void {
    this.setCategories(this.prevCategories);
    this.setCards(this.prevCards);
  }
}

/**
 * Command for collapsing/expanding an architectural layer.
 */
export class ToggleLayerCollapseCommand implements ICommand {
  public readonly id = 'TOGGLE_LAYER_COLLAPSE';

  constructor(
    private readonly layerId: string,
    private readonly layerName: string,
    private readonly isCollapsing: boolean,
    private readonly prevCollapsed: Set<string>,
    private readonly nextCollapsed: Set<string>,
    private readonly setCollapsed: (val: Set<string>) => void
  ) {}

  public get description(): string {
    return `${this.isCollapsing ? 'Collapse' : 'Expand'} layer: ${this.layerName}`;
  }

  public execute(): void {
    this.setCollapsed(this.nextCollapsed);
  }

  public undo(): void {
    this.setCollapsed(this.prevCollapsed);
  }
}

/**
 * Command for selecting or closing node details drawer in physical Cytoscape graph.
 */
export class SelectDrawerNodeCommand implements ICommand {
  public readonly id = 'SELECT_DRAWER_NODE';

  constructor(
    private readonly prevNode: GraphNode | null,
    private readonly nextNode: GraphNode | null,
    private readonly setSelectedNode: (node: GraphNode | null) => void
  ) {}

  public get description(): string {
    if (!this.nextNode) {
      return 'Close node inspector';
    }
    return `Inspect node: ${this.nextNode.displayName || this.nextNode.name}`;
  }

  public execute(): void {
    this.setSelectedNode(this.nextNode);
  }

  public undo(): void {
    this.setSelectedNode(this.prevNode);
  }
}

/**
 * Command for hiding an individual node in Domain Architecture view.
 */
export class HideNodeCommand implements ICommand {
  public readonly id = 'HIDE_NODE';

  constructor(
    private readonly nodeName: string,
    private readonly prevHidden: Set<string>,
    private readonly nextHidden: Set<string>,
    private readonly prevForced: Set<string>,
    private readonly nextForced: Set<string>,
    private readonly setHidden: (nodes: Set<string>) => void,
    private readonly setForced: (nodes: Set<string>) => void,
    private readonly onRelayout?: () => void
  ) {}

  public get description(): string {
    return `Hide ${this.nodeName}`;
  }

  public execute(): void {
    this.setHidden(this.nextHidden);
    this.setForced(this.nextForced);
    this.onRelayout?.();
  }

  public undo(): void {
    this.setHidden(this.prevHidden);
    this.setForced(this.prevForced);
    this.onRelayout?.();
  }
}

/**
 * Command for hiding all downstream nodes of a root node.
 */
export class HideDownstreamCommand implements ICommand {
  public readonly id = 'HIDE_DOWNSTREAM';

  constructor(
    private readonly rootNodeName: string,
    private readonly downstreamCount: number,
    private readonly prevHidden: Set<string>,
    private readonly nextHidden: Set<string>,
    private readonly prevForced: Set<string>,
    private readonly nextForced: Set<string>,
    private readonly setHidden: (nodes: Set<string>) => void,
    private readonly setForced: (nodes: Set<string>) => void,
    private readonly onRelayout?: () => void
  ) {}

  public get description(): string {
    return `Hide ${this.downstreamCount} downstream nodes of ${this.rootNodeName}`;
  }

  public execute(): void {
    this.setHidden(this.nextHidden);
    this.setForced(this.nextForced);
    this.onRelayout?.();
  }

  public undo(): void {
    this.setHidden(this.prevHidden);
    this.setForced(this.prevForced);
    this.onRelayout?.();
  }
}

/**
 * Command for hiding all nodes of a specific architectural kind.
 */
export class HideAllOfKindCommand implements ICommand {
  public readonly id = 'HIDE_ALL_OF_KIND';

  constructor(
    private readonly kind: string,
    private readonly prevHiddenTypes: Set<any>,
    private readonly nextHiddenTypes: Set<any>,
    private readonly setHiddenTypes: (types: Set<any>) => void,
    private readonly onRelayout?: () => void
  ) {}

  public get description(): string {
    return `Hide all ${this.kind}s`;
  }

  public execute(): void {
    this.setHiddenTypes(this.nextHiddenTypes);
    this.onRelayout?.();
  }

  public undo(): void {
    this.setHiddenTypes(this.prevHiddenTypes);
    this.onRelayout?.();
  }
}

/**
 * Command for unhiding/restoring a previously hidden node.
 */
export class UnhideNodeCommand implements ICommand {
  public readonly id = 'UNHIDE_NODE';

  constructor(
    private readonly nodeName: string,
    private readonly prevHidden: Set<string>,
    private readonly nextHidden: Set<string>,
    private readonly prevForced: Set<string>,
    private readonly nextForced: Set<string>,
    private readonly setHidden: (nodes: Set<string>) => void,
    private readonly setForced: (nodes: Set<string>) => void,
    private readonly onRelayout?: () => void
  ) {}

  public get description(): string {
    return `Restore ${this.nodeName}`;
  }

  public execute(): void {
    this.setHidden(this.nextHidden);
    this.setForced(this.nextForced);
    this.onRelayout?.();
  }

  public undo(): void {
    this.setHidden(this.prevHidden);
    this.setForced(this.prevForced);
    this.onRelayout?.();
  }
}

/**
 * Command for restoring all hidden nodes and filters.
 */
export class RestoreAllHiddenNodesCommand implements ICommand {
  public readonly id = 'RESTORE_ALL_HIDDEN';

  constructor(
    private readonly prevHidden: Set<string>,
    private readonly prevHiddenTypes: Set<any>,
    private readonly prevHiddenOrbitTiers: Set<number>,
    private readonly prevForced: Set<string>,
    private readonly prevHideSingleConnectionDbs: boolean,
    private readonly prevHideIsolatedNodes: boolean,
    private readonly setHidden: (nodes: Set<string>) => void,
    private readonly setHiddenTypes: (types: Set<any>) => void,
    private readonly setHiddenOrbitTiers: (tiers: Set<number>) => void,
    private readonly setForced: (nodes: Set<string>) => void,
    private readonly setHideSingleConnectionDbs?: (val: boolean) => void,
    private readonly setHideIsolatedNodes?: (val: boolean) => void,
    private readonly onRelayout?: () => void
  ) {}

  public get description(): string {
    return 'Restore all hidden nodes';
  }

  public execute(): void {
    this.setHidden(new Set());
    this.setHiddenTypes(new Set());
    this.setHiddenOrbitTiers(new Set());
    this.setForced(new Set());
    this.setHideSingleConnectionDbs?.(false);
    this.setHideIsolatedNodes?.(false);
    this.onRelayout?.();
  }

  public undo(): void {
    this.setHidden(this.prevHidden);
    this.setHiddenTypes(this.prevHiddenTypes);
    this.setHiddenOrbitTiers(this.prevHiddenOrbitTiers);
    this.setForced(this.prevForced);
    this.setHideSingleConnectionDbs?.(this.prevHideSingleConnectionDbs);
    this.setHideIsolatedNodes?.(this.prevHideIsolatedNodes);
    this.onRelayout?.();
  }
}

