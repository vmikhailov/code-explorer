import * as fs from 'fs';
import * as path from 'path';
import * as vscode from 'vscode';
import { ProcessManager, ServerInfo } from './processManager';
import { ServerTransport } from './serverTransport';
import { EngineSupervisor } from './engine/engineSupervisor';
import { GateSuiteSummaryDto, DatabaseEvidenceResponseDto } from '../../proto/types';
import { GateStateManager } from './gateStateManager';
import {
  MetadataDto,
  NodeDto,
  NodesResponseDto,
  OntologyCategoryDto,
  OntologyLayerDto,
  OntologyLayersResponseDto,
  ServiceSummaryDto,
  ServiceCapabilityItemDto,
  ServiceOntologyGroupDto,
  ServiceOntologyDetailsDto,
  DomainDto,
  BoundedContextItemDto,
  BoundedContextMapDto,
  TreeItemType,
  CodeExplorerTreeItem,
  buildGateRootItems,
  buildGateViolationItems,
  buildBoundedContextTreeItem,
  buildBoundedContextItemsForDomain,
  buildBoundedContextDetailItems,
  buildContextSectionLeafItems,
  buildDiagramItems,
  buildGraphLayerGroups,
  buildLayerCategoryItems,
  buildServicesListItems,
  buildServiceOntologyGroups,
  buildServiceGroupItems,
  buildDatabaseEvidenceItems,
  formatGraphUpdateTime,
  buildManagementItems,
  buildIdentifyDomainsActionItem,
  buildConfiguredDomainRootItems,
  buildIdentifiedDomainChildItems,
  buildServiceTreeItemForDomain,
  TREE_ITEM_TYPES,
  TREE_ICONS,
  TREE_LABELS,
} from './codeExplorerTreeHelpers';
import { loadDomainsFile } from './services/domainIdentifierService';
import { WorkspaceProgressCoordinator } from './services/workspaceProgressCoordinator';

const DATABASE_NODES_ENDPOINT = '/api/nodes?kind=Database&limit=500';
const DATABASE_PROP_ENGINE = 'engine';
const DATABASE_PROP_TYPE = 'db_type';
const DATABASE_PROP_SCHEMA = 'schema';
const QUERY_PARAM_SERVICE = 'service';

// Re-export all types, interfaces, and helper items so existing imports from codeExplorerTreeProvider remain 100% compatible
export {
  MetadataDto,
  NodeDto,
  NodesResponseDto,
  OntologyCategoryDto,
  OntologyLayerDto,
  OntologyLayersResponseDto,
  ServiceSummaryDto,
  ServiceCapabilityItemDto,
  ServiceOntologyGroupDto,
  ServiceOntologyDetailsDto,
  DomainDto,
  BoundedContextItemDto,
  BoundedContextMapDto,
  TreeItemType,
  CodeExplorerTreeItem,
  buildGateRootItems,
  buildGateViolationItems,
  buildBoundedContextTreeItem,
  buildBoundedContextItemsForDomain,
  buildBoundedContextDetailItems,
  buildContextSectionLeafItems,
  buildDiagramItems,
  buildGraphLayerGroups,
  buildLayerCategoryItems,
  buildServicesListItems,
  buildServiceOntologyGroups,
  buildServiceGroupItems,
  buildDatabaseEvidenceItems,
  formatGraphUpdateTime,
  buildManagementItems,
};

export class CodeExplorerTreeDataProvider implements vscode.TreeDataProvider<CodeExplorerTreeItem> {
  private _onDidChangeTreeData: vscode.EventEmitter<CodeExplorerTreeItem | undefined | null | void> =
    new vscode.EventEmitter<CodeExplorerTreeItem | undefined | null | void>();
  readonly onDidChangeTreeData: vscode.Event<CodeExplorerTreeItem | undefined | null | void> =
    this._onDidChangeTreeData.event;

  constructor(
    private readonly processManager: ProcessManager,
    private readonly getWorkspaceRoot: () => string | undefined,
    private readonly outputChannel: vscode.OutputChannel,
    private readonly gateStateManager: GateStateManager = GateStateManager.getInstance(),
    private readonly transport: ServerTransport = ServerTransport.getInstance()
  ) {
    this.transport.onDidChangeState(() => {
      this.refresh();
    });
    this.gateStateManager.onDidChangeSuite(() => {
      this._onDidChangeTreeData.fire();
    });
  }

  private _ontologyCache: OntologyLayersResponseDto | null = null;
  private _servicesCache: ServiceSummaryDto[] | null = null;
  private _servicesInFlight: Promise<ServiceSummaryDto[]> | null = null;
  private _projectsCache: string[] | null = null;
  private _projectsInFlight: Promise<string[] | null> | null = null;
  private _serviceDetailsCache = new Map<string, ServiceOntologyDetailsDto>();
  private _boundedContextsCache: BoundedContextMapDto | null = null;
  private _metadataCache: MetadataDto | null = null;
  private _metadataInFlight: Promise<MetadataDto | null> | null = null;
  private _metadataFailedAt = 0;

  refresh(): void {
    this._ontologyCache = null;
    this._servicesCache = null;
    this._servicesInFlight = null;
    this._projectsCache = null;
    this._projectsInFlight = null;
    this._serviceDetailsCache.clear();
    this._boundedContextsCache = null;
    this._metadataCache = null;
    this._metadataInFlight = null;
    this._metadataFailedAt = 0;
    this._onDidChangeTreeData.fire();
  }

  refreshViewOnly(): void {
    this._onDidChangeTreeData.fire();
  }

  setGatesSuite(suite: GateSuiteSummaryDto): void {
    this.gateStateManager.setSuite(suite);
  }

  async getGatesSuite(force = false): Promise<GateSuiteSummaryDto | null> {
    return this.gateStateManager.loadSuite(force);
  }

  private async getMetadata(): Promise<MetadataDto | null> {
    if (this._metadataCache) {
      return this._metadataCache;
    }
    if (this._metadataInFlight) {
      return this._metadataInFlight;
    }
    if (this._metadataFailedAt > 0 && Date.now() - this._metadataFailedAt < 5000) {
      return null;
    }
    const serverInfo = await this.getServerInfo();
    if (!serverInfo) {
      return null;
    }
    this._metadataInFlight = (async () => {
      try {
        const meta = await this.transport.get<MetadataDto>('/api/metadata', { autoStart: false });
        if (meta) {
          this._metadataCache = meta;
          this._metadataFailedAt = 0;
          return meta;
        }
      } catch (e: any) {
        this._metadataFailedAt = Date.now();
        this.outputChannel.appendLine(`[TreeProvider] getMetadata error: ${e.message}`);
      }
      return null;
    })().finally(() => {
      this._metadataInFlight = null;
    });
    return this._metadataInFlight;
  }

  private async getBoundedContextMap(): Promise<BoundedContextMapDto | null> {
    if (this._boundedContextsCache) {
      return this._boundedContextsCache;
    }
    const serverInfo = await this.getServerInfo();
    if (serverInfo) {
      try {
        const res = await this.transport.get<BoundedContextMapDto>('/api/ontology/bounded-contexts', { autoStart: false });
        if (res && res.contexts) {
          this._boundedContextsCache = res;
          return res;
        }
      } catch (e: any) {
        this.outputChannel.appendLine(`[TreeProvider] getBoundedContextMap error: ${e.message}`);
      }
    }
    return null;
  }

  private async getOntologyLayers(): Promise<OntologyLayersResponseDto | null> {
    if (this._ontologyCache) {
      return this._ontologyCache;
    }
    const serverInfo = await this.getServerInfo();
    if (serverInfo) {
      try {
        const res = await this.transport.get<OntologyLayersResponseDto>('/api/ontology/layers', { autoStart: false });
        if (res && res.layers && res.layers.length > 0) {
          this._ontologyCache = res;
          return res;
        }
      } catch {}
    }
    return null;
  }

  private async getOntologyServices(): Promise<ServiceSummaryDto[]> {
    if (this._servicesCache !== null) {
      return this._servicesCache;
    }
    if (this._servicesInFlight) {
      return this._servicesInFlight;
    }
    this._servicesInFlight = (async () => {
      const serverInfo = await this.getServerInfo();
      if (serverInfo) {
        try {
          const res = await this.transport.get<ServiceSummaryDto[]>('/api/ontology/services', { autoStart: false });
          if (Array.isArray(res)) {
            this._servicesCache = res;
            return res;
          }
        } catch (e: any) {
          this.outputChannel.appendLine(`[TreeProvider] getOntologyServices error: ${e.message}`);
        }
      }
      return [];
    })().finally(() => {
      this._servicesInFlight = null;
    });
    return this._servicesInFlight;
  }

  private async getServiceCapabilities(serviceName: string): Promise<ServiceOntologyDetailsDto | null> {
    if (this._serviceDetailsCache.has(serviceName)) {
      return this._serviceDetailsCache.get(serviceName)!;
    }
    const serverInfo = await this.getServerInfo();
    if (serverInfo) {
      try {
        const res = await this.transport.get<ServiceOntologyDetailsDto>(
          `/api/ontology/services/${encodeURIComponent(serviceName)}`,
          { autoStart: false }
        );
        if (res && res.groups) {
          this._serviceDetailsCache.set(serviceName, res);
          return res;
        }
      } catch (e: any) {
        this.outputChannel.appendLine(`[TreeProvider] getServiceCapabilities error: ${e.message}`);
      }
    }
    return null;
  }

  private isScanOrMigrationActive(): boolean {
    return Boolean(
      WorkspaceProgressCoordinator.getInstance()?.getSnapshot().active ||
        EngineSupervisor.getInstance()?.getStatus().isScanning
    );
  }

  private hasGraphDatabase(root: string): boolean {
    return (
      fs.existsSync(path.join(root, '.ce', 'graph.db')) ||
      fs.existsSync(path.join(root, '.codeexplorer', 'graph.db'))
    );
  }

  private async getServerInfo(): Promise<ServerInfo | null> {
    if (this.isScanOrMigrationActive()) return null;
    const root = this.getWorkspaceRoot();
    if (!root) return null;
    if (!this.transport.hasWorkspace(root)) return null;
    if (!this.hasGraphDatabase(root)) return null;

    return this.transport.getServerInfo();
  }

  getTreeItem(element: CodeExplorerTreeItem): vscode.TreeItem {
    return element;
  }

  async getChildren(element?: CodeExplorerTreeItem): Promise<CodeExplorerTreeItem[]> {
    const root = this.getWorkspaceRoot();
    if (!root) {
      return [];
    }

    if (!element) {
      if (!this.processManager.hasWorkspace(root)) {
        const initItem = new CodeExplorerTreeItem(
          'init-action',
          'Initialize & Scan Workspace',
          vscode.TreeItemCollapsibleState.None
        );
        initItem.description = 'Build graph database';
        initItem.iconPath = new vscode.ThemeIcon('rocket');
        initItem.tooltip = 'Click to run `ce init` and `ce index` to scan this project';
        initItem.command = {
          command: 'codeExplorer.initAndScan',
          title: 'Initialize & Scan Workspace',
        };

        const noticeItem = new CodeExplorerTreeItem(
          'empty-notice',
          'No .ce directory found',
          vscode.TreeItemCollapsibleState.None
        );
        noticeItem.description = 'Graph not yet generated';
        noticeItem.iconPath = new vscode.ThemeIcon('info');
        noticeItem.tooltip = 'Run Initialize & Scan Workspace to parse ASTs and build the architecture graph.';

        const ontologyPreviewItem = new CodeExplorerTreeItem(
          TREE_ITEM_TYPES.DIAGRAM_ITEM,
          'Ontology Map',
          vscode.TreeItemCollapsibleState.None,
          { viewMode: 'ontology' }
        );
        ontologyPreviewItem.description = '5-layer schema & properties';
        ontologyPreviewItem.iconPath = new vscode.ThemeIcon('symbol-structure');
        ontologyPreviewItem.tooltip = 'Explore all 5 ontology layers, properties, and relationships collected by CodeExplorer';
        ontologyPreviewItem.command = {
          command: 'codeExplorer.openOntologyMap',
          title: 'Open Ontology Map',
        };

        return [initItem, ontologyPreviewItem, noticeItem];
      }

      const activity = WorkspaceProgressCoordinator.getInstance()?.getSnapshot();

      // Root level sections:
      const domainsCfg = loadDomainsFile(root);
      const domainCount = domainsCfg.domains.length;
      const domainsRoot = new CodeExplorerTreeItem(
        TREE_ITEM_TYPES.ROOT_DOMAINS,
        TREE_LABELS.ROOT_DOMAINS,
        domainCount === 0
          ? vscode.TreeItemCollapsibleState.Expanded
          : vscode.TreeItemCollapsibleState.Collapsed
      );
      domainsRoot.id = TREE_ITEM_TYPES.ROOT_DOMAINS;
      domainsRoot.iconPath = new vscode.ThemeIcon(TREE_ICONS.GLOBE);
      domainsRoot.description =
        domainCount === 0
          ? 'Not identified'
          : `${domainCount} ${domainCount === 1 ? 'domain' : 'domains'}`;
      domainsRoot.tooltip =
        domainCount === 0
          ? 'Business domains have not been identified yet. Click "Identify Domains (AI)" inside to classify workspace modules into .ce/domains.json.'
          : `Business domains loaded from .ce/domains.json (${domainCount} configured). Use inline actions to re-identify via AI or edit .ce/domains.json.`;

      const diagramsRoot = new CodeExplorerTreeItem(
        TREE_ITEM_TYPES.ROOT_DIAGRAMS,
        TREE_LABELS.ROOT_DIAGRAMS,
        vscode.TreeItemCollapsibleState.Expanded
      );
      diagramsRoot.iconPath = new vscode.ThemeIcon(TREE_ICONS.LAYOUT);
      diagramsRoot.tooltip = 'Architecture diagrams, service maps, tiers, and project flow visualizers';

      const layersRoot = new CodeExplorerTreeItem(
        TREE_ITEM_TYPES.ROOT_LAYERS,
        TREE_LABELS.ROOT_LAYERS,
        vscode.TreeItemCollapsibleState.Collapsed
      );
      layersRoot.iconPath = new vscode.ThemeIcon(TREE_ICONS.LAYERS);
      layersRoot.tooltip = 'Decoupled 5-layer ontology graph model';

      const gatesCache = this.gateStateManager.getSuite();
      const isEvaluating = this.gateStateManager.isEvaluating();
      const gatesRoot = new CodeExplorerTreeItem(
        TREE_ITEM_TYPES.ROOT_GATES,
        TREE_LABELS.ROOT_GATES,
        vscode.TreeItemCollapsibleState.Collapsed
      );
      gatesRoot.id = TREE_ITEM_TYPES.ROOT_GATES;
      gatesRoot.iconPath = new vscode.ThemeIcon(TREE_ICONS.SHIELD);
      if (isEvaluating) {
        const evalId = this.gateStateManager.evaluatingGateId();
        gatesRoot.description = evalId ? `Evaluating ${evalId}...` : 'Evaluating all gates...';
      } else if (gatesCache) {
        const isEvaluated = gatesCache.gates && gatesCache.gates.length > 0 && gatesCache.gates.some((g) => g.status !== 'Pending');
        if (gatesCache.totalGates === 0) {
          gatesRoot.description = 'No gates configured';
        } else if (!isEvaluated) {
          gatesRoot.description = `${gatesCache.totalGates} configured · Not evaluated`;
        } else if (gatesCache.failedCount > 0) {
          gatesRoot.description = `${gatesCache.passedCount}/${gatesCache.totalGates} passed · ${gatesCache.newViolationsCount} new`;
        } else if (gatesCache.toleratedViolationsCount > 0) {
          gatesRoot.description = `${gatesCache.passedCount}/${gatesCache.totalGates} passed (${gatesCache.toleratedViolationsCount} tolerated)`;
        } else {
          gatesRoot.description = `${gatesCache.passedCount}/${gatesCache.totalGates} passed`;
        }
      } else if (!activity?.active) {
        this.getServerInfo().then((info) => {
          if (info && !this.gateStateManager.isEvaluating() && !this.gateStateManager.getSuite()) {
            this.gateStateManager.loadSuite().catch(() => {});
          }
        });
      } else {
        gatesRoot.description = activity.kind === 'migration' ? 'Waiting for DB migration…' : 'Waiting for scan…';
      }
      gatesRoot.tooltip = 'Semantic Invariant Gates (SIG): Architectural fitness functions, OpenCypher checks, and ratchet baselines';

      const serverInfo = this.transport.getServerInfo();
      const isStarting = this.transport.isStarting();
      const metaCache = this._metadataCache;

      const managementRoot = new CodeExplorerTreeItem(
        TREE_ITEM_TYPES.ROOT_MANAGEMENT,
        TREE_LABELS.ROOT_MANAGEMENT,
        vscode.TreeItemCollapsibleState.Collapsed
      );
      managementRoot.iconPath = new vscode.ThemeIcon(TREE_ICONS.TOOLS);
      managementRoot.description = serverInfo
        ? (metaCache ? `Online :${serverInfo.port} · ${metaCache.totalNodes.toLocaleString()} nodes` : `Online :${serverInfo.port}`)
        : isStarting ? 'Starting...' : 'Offline';
      managementRoot.tooltip = 'Graph server, SQLite WAL storage, AI models, and workspace lifecycle';

      return [domainsRoot, diagramsRoot, layersRoot, gatesRoot, managementRoot];
    }

    if (element.itemType === 'root-gates') {
      const suite = await this.getGatesSuite();
      return buildGateRootItems(suite, this.gateStateManager.isEvaluating(), this.gateStateManager.evaluatingGateId());
    }

    if (element.itemType === 'gate-item') {
      return buildGateViolationItems(element.data?.gate);
    }

    if (element.itemType === 'root-domains') {
      return this.getDomainRootItems();
    }

    if (element.itemType === 'domain-item') {
      if (element.data?.identifiedDomain) {
        const [services, projects] = await Promise.all([
          this.getOntologyServices(),
          this.getWorkspaceProjects(),
        ]);
        const nonTestCount = (projects || []).filter(
          (p) => p && !p.toLowerCase().startsWith('environment.') && !/(?:^|[._-])(tests?|specs?)$/i.test(p)
        ).length;
        return buildIdentifiedDomainChildItems(
          element.data.identifiedDomain,
          services,
          nonTestCount <= 2
        );
      }
      return buildBoundedContextItemsForDomain(element.data?.domain, element.data?.map);
    }

    if (element.itemType === 'domain-unassigned-item') {
      const unassigned: string[] = element.data?.unassignedProjects || [];
      const services = await this.getOntologyServices();
      const serviceMap = new Map<string, ServiceSummaryDto>();
      for (const s of services || []) {
        serviceMap.set(s.serviceName.toLowerCase(), s);
        serviceMap.set(s.serviceId.toLowerCase(), s);
      }
      return unassigned.map((projName) => buildServiceTreeItemForDomain(projName, serviceMap));
    }

    if (element.itemType === 'bounded-context-item') {
      const services = await this.getOntologyServices();
      return buildBoundedContextDetailItems(element.data?.context, services);
    }

    if (element.itemType === 'context-section') {
      return buildContextSectionLeafItems(element.data?.items);
    }

    if (element.itemType === 'root-diagrams') {
      return buildDiagramItems();
    }

    if (element.itemType === 'root-layers') {
      const ontology = await this.getOntologyLayers();
      return buildGraphLayerGroups(ontology);
    }

    if (element.itemType === 'layer-group') {
      const ontology = await this.getOntologyLayers();
      return buildLayerCategoryItems(ontology, element.data?.layerId, element.data?.title);
    }

    if (element.itemType === 'services-container' || element.itemType === 'services-category') {
      const services = await this.getOntologyServices();
      return buildServicesListItems(services, element.data?.layerTitle, element.data?.kind);
    }

    if (element.itemType === 'database-category') {
      return this.getDatabaseListItems();
    }

    if (element.itemType === 'database-node-item') {
      return this.getDatabaseEvidenceItems(element.data?.databaseId, element.data?.serviceId);
    }

    if (element.itemType === 'ontology-service') {
      const details = await this.getServiceCapabilities(element.data?.serviceName);
      return buildServiceOntologyGroups(details, element.data?.serviceName);
    }

    if (element.itemType === 'service-group') {
      return buildServiceGroupItems(element.data?.serviceName, element.data?.categoryKey, element.data?.items);
    }

    if (element.itemType === 'root-management') {
      return this.getManagementItems();
    }

    return [];
  }

  private async getWorkspaceProjects(): Promise<string[] | null> {
    if (this._projectsCache !== null) {
      return this._projectsCache;
    }
    if (this._projectsInFlight) {
      return this._projectsInFlight;
    }
    this._projectsInFlight = (async () => {
      const serverInfo = await this.getServerInfo();
      if (serverInfo) {
        try {
          const res = await this.transport.get<string[]>('/api/projects', { autoStart: false });
          if (Array.isArray(res)) {
            this._projectsCache = res;
            return res;
          }
        } catch (e: any) {
          this.outputChannel.appendLine(`[TreeProvider] getWorkspaceProjects error: ${e.message}`);
        }
      }
      return null;
    })().finally(() => {
      this._projectsInFlight = null;
    });
    return this._projectsInFlight;
  }

  private async getDomainRootItems(): Promise<CodeExplorerTreeItem[]> {
    const root = this.getWorkspaceRoot();
    const domainsCfg = loadDomainsFile(root);
    if (!domainsCfg || domainsCfg.domains.length === 0) {
      return [buildIdentifyDomainsActionItem()];
    }

    const [services, projects] = await Promise.all([
      this.getOntologyServices(),
      this.getWorkspaceProjects(),
    ]);
    return buildConfiguredDomainRootItems(domainsCfg, services, projects);
  }

  private async getDatabaseListItems(): Promise<CodeExplorerTreeItem[]> {
    const serverInfo = await this.getServerInfo();
    if (!serverInfo) {
      const label = this.isScanOrMigrationActive()
        ? 'Scanning workspace…'
        : TREE_LABELS.NO_DATABASES;
      return [new CodeExplorerTreeItem(TREE_ITEM_TYPES.EMPTY_NOTICE, label, vscode.TreeItemCollapsibleState.None)];
    }
    try {
      const resp = await this.transport.get<NodesResponseDto>(DATABASE_NODES_ENDPOINT, { autoStart: false });
      if (!resp || !resp.nodes || resp.nodes.length === 0) {
        return [new CodeExplorerTreeItem(TREE_ITEM_TYPES.EMPTY_NOTICE, TREE_LABELS.NO_DATABASES, vscode.TreeItemCollapsibleState.None)];
      }

      const sorted = [...resp.nodes].sort((a, b) => (a.displayName || a.name).localeCompare(b.displayName || b.name));

      return sorted.map((n) => {
        const item = new CodeExplorerTreeItem(
          TREE_ITEM_TYPES.DATABASE_NODE_ITEM,
          n.displayName || n.name,
          vscode.TreeItemCollapsibleState.Collapsed,
          { databaseId: n.id, databaseName: n.name }
        );
        item.iconPath = new vscode.ThemeIcon(TREE_ICONS.DATABASE);
        item.description = n.properties?.[DATABASE_PROP_ENGINE] || n.properties?.[DATABASE_PROP_TYPE] || 'database';
        item.tooltip = `${n.displayName || n.name}\nID: ${n.id}\nEngine: ${n.properties?.[DATABASE_PROP_ENGINE] || 'Unknown'}\nSchema: ${n.properties?.[DATABASE_PROP_SCHEMA] || 'default'}`;
        return item;
      });
    } catch (err: any) {
      const dbErrorLabel = `Failed to load databases: ${err?.message || err}`;
      return [new CodeExplorerTreeItem(TREE_ITEM_TYPES.EMPTY_NOTICE, dbErrorLabel, vscode.TreeItemCollapsibleState.None)];
    }
  }

  private async getDatabaseEvidenceItems(databaseId?: string, serviceId?: string): Promise<CodeExplorerTreeItem[]> {
    if (!databaseId) return [];
    const serverInfo = await this.getServerInfo();
    if (!serverInfo) return [];
    try {
      const queryParams = new URLSearchParams({ id: databaseId });
      if (serviceId) queryParams.set(QUERY_PARAM_SERVICE, serviceId);
      const evidenceUrl = `/api/database/evidence?${queryParams.toString()}`;
      const res = await this.transport.get<DatabaseEvidenceResponseDto>(evidenceUrl, { autoStart: false });
      return buildDatabaseEvidenceItems(res);
    } catch (err: any) {
      const evErrorLabel = `Failed to load evidence: ${err?.message || err}`;
      return [new CodeExplorerTreeItem(TREE_ITEM_TYPES.EMPTY_NOTICE, evErrorLabel, vscode.TreeItemCollapsibleState.None)];
    }
  }

  private async getManagementItems(): Promise<CodeExplorerTreeItem[]> {
    const serverInfo = this.transport.getServerInfo();
    const isStarting = this.transport.isStarting();
    const meta = await this.getMetadata();
    const wsRoot = this.getWorkspaceRoot();

    let engineVersion = meta?.version;
    if (!engineVersion) {
      const best = this.processManager.getBinaryManager()?.getBestInstalledEngine(wsRoot);
      engineVersion =
        best?.version ||
        this.processManager.getBinaryManager()?.getExtensionVersion() ||
        '';
    }

    return buildManagementItems(serverInfo, isStarting, meta, wsRoot, engineVersion, null);
  }
}
