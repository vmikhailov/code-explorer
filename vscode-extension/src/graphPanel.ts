import * as vscode from 'vscode';
import * as path from 'path';
import * as fs from 'fs';
import { LlmBridgeService } from './services/llmBridgeService';
import {
  buildDomainIdentificationPrompt,
  buildDomainsConfigFromEditedList,
  collectDomainSkeleton,
  executeDomainIdentificationDraft,
  loadDomainsFile,
  saveDomainsFile,
  WorkspaceDomainSkeleton,
} from './services/domainIdentifierService';
import { GateStateManager } from './gateStateManager';
import { ServerTransport } from './serverTransport';
import { GraphInspectorViewProvider } from './graphInspectorViewProvider';
import { HostRpcBroker } from './rpc/hostRpcBroker';
import { EngineSupervisor } from './engine/engineSupervisor';
import { WorkspaceProgressCoordinator } from './services/workspaceProgressCoordinator';

export function getViewTitle(viewMode?: string): string {
  switch (viewMode) {
    case 'semantic':
      return 'CodeExplorer: Architecture Map';
    case 'matrix':
      return 'CodeExplorer: Architecture Matrix';
    case 'project':
      return 'CodeExplorer: Project Map';
    case 'project-dependencies':
      return 'CodeExplorer: Project Dependencies';
    case 'cicd':
      return 'CodeExplorer: CI/CD Pipelines';
    case 'infrastructure':
      return 'CodeExplorer: Deployment Map';
    case 'contexts':
      return 'CodeExplorer: Bounded Contexts';
    case 'layers':
      return 'CodeExplorer: Architecture Tiers';
    case 'c1':
      return 'CodeExplorer: C1 System Context';
    case 'flow':
      return 'CodeExplorer: Project Flow';
    case 'full':
      return 'CodeExplorer: Physical Graph';
    case 'grid':
      return 'CodeExplorer: Node Grid';
    case 'mermaid':
      return 'CodeExplorer: Mermaid Diagram';
    case 'settings':
      return 'CodeExplorer: AI & Model Settings';
    case 'gate-editor':
      return 'CodeExplorer: Gate Editor';
    case 'ontology':
      return 'CodeExplorer: Ontology Map';
    case 'icon-legend':
      return 'CodeExplorer: Icon & Shape Legend';
    case 'domain-identifier':
      return 'CodeExplorer: Identify Domains';
    default:
      return 'CodeExplorer: Architecture';
  }
}

export interface GraphRenderLimits {
  maxNodes: number;
  maxEdges: number;
}

function readGraphLimitsConfig(): GraphRenderLimits {
  const cfg = vscode.workspace.getConfiguration('codeExplorer');
  const rawNodes = cfg.get<number>('graph.maxNodes', 300);
  const rawEdges = cfg.get<number>('graph.maxEdges', 3000);
  const maxNodes = typeof rawNodes === 'number' && Number.isFinite(rawNodes) && rawNodes >= 0 ? Math.floor(rawNodes) : 300;
  const maxEdges = typeof rawEdges === 'number' && Number.isFinite(rawEdges) && rawEdges >= 0 ? Math.floor(rawEdges) : 3000;
  return { maxNodes, maxEdges };
}

export class GraphPanel {
  public static readonly VIEW_MODES = [
    'semantic',
    'matrix',
    'project',
    'project-dependencies',
    'cicd',
    'infrastructure',
    'contexts',
    'layers',
    'c1',
    'flow',
    'full',
    'grid',
    'mermaid',
    'settings',
    'gate-editor',
    'ontology',
    'icon-legend',
    'domain-identifier',
  ] as const;
  public static readonly panels = new Map<string, GraphPanel>();
  public static activePanel: GraphPanel | undefined;

  public static get currentPanel(): GraphPanel | undefined {
    return GraphPanel.activePanel || GraphPanel.panels.values().next().value;
  }

  public static broadcast(message: any): void {
    for (const panel of GraphPanel.panels.values()) {
      panel.postMessage(message);
    }
  }


  public static updateAllWsUrls(newWsUrl: string): void {
    for (const panel of GraphPanel.panels.values()) {
      panel.wsUrl = newWsUrl;
      panel.postMessage({
        type: 'UPDATE_WS_URL',
        wsUrl: newWsUrl,
      });
      panel.postMessage({
        type: 'SERVER_CONFIG',
        wsUrl: newWsUrl,
        workspaceRoot: panel.workspaceRoot,
        initialViewMode: panel.initialViewMode,
        graphLimits: readGraphLimitsConfig(),
      });
    }
  }

  private readonly panel: vscode.WebviewPanel;
  private readonly extensionUri: vscode.Uri;
  private readonly viewMode: string;
  private disposables: vscode.Disposable[] = [];
  private isWebviewReady = false;
  private pendingMessages: any[] = [];
  private domainIdCts: vscode.CancellationTokenSource | null = null;
  private cachedDomainSkeleton: WorkspaceDomainSkeleton | null = null;

  public static revive(
    panel: vscode.WebviewPanel,
    extensionUri: vscode.Uri,
    transport: ServerTransport,
    wsUrl: string,
    workspaceRoot: string,
    outputChannel?: vscode.OutputChannel,
    initialViewMode?: string
  ): GraphPanel {
    const mode = initialViewMode || 'semantic';
    panel.webview.options = {
      enableScripts: true,
      localResourceRoots: [vscode.Uri.joinPath(extensionUri, 'dist')],
    };
    panel.title = getViewTitle(mode);

    const revivedPanel = new GraphPanel(
      panel,
      extensionUri,
      transport,
      wsUrl,
      workspaceRoot,
      outputChannel,
      mode
    );
    GraphPanel.panels.set(mode, revivedPanel);
    if (panel.active) {
      GraphPanel.activePanel = revivedPanel;
    }
    revivedPanel.postMessage({ type: 'SET_VIEW_MODE', viewMode: mode });
    return revivedPanel;
  }

  public static createOrShow(
    extensionUri: vscode.Uri,
    transport: ServerTransport,
    wsUrl: string,
    workspaceRoot: string,
    outputChannel?: vscode.OutputChannel,
    initialViewMode?: string,
    project?: string,
    initialGridCategory?: { kind: string; layerTitle?: string; service?: string }
  ): GraphPanel {
    const column = vscode.window.activeTextEditor?.viewColumn ?? vscode.ViewColumn.Active;
    const mode = initialViewMode || 'semantic';

    const existing = GraphPanel.panels.get(mode);
    if (existing) {
      existing.wsUrl = wsUrl;
      existing.panel.title = getViewTitle(mode);
      existing.panel.reveal(existing.panel.viewColumn ?? column);
      existing.postMessage({
        type: 'UPDATE_WS_URL',
        wsUrl,
      });
      existing.postMessage({
        type: 'SERVER_CONFIG',
        wsUrl,
        workspaceRoot,
        initialViewMode: mode,
        graphLimits: readGraphLimitsConfig(),
      });
      existing.postMessage({ type: 'SET_VIEW_MODE', viewMode: mode });
      if (project) {
        existing.postMessage({ type: 'SELECT_PROJECT', project });
      }
      if (initialGridCategory) {
        existing.postMessage({
          type: 'OPEN_NODE_GRID',
          kind: initialGridCategory.kind,
          layerName: initialGridCategory.layerTitle,
          service: initialGridCategory.service,
        });
      }
      return existing;
    }

    const panel = vscode.window.createWebviewPanel(
      `codeExplorerGraph.${mode}`,
      getViewTitle(mode),
      column,
      {
        enableScripts: true,
        retainContextWhenHidden: true,
        localResourceRoots: [vscode.Uri.joinPath(extensionUri, 'dist')],
      }
    );

    const newPanel = new GraphPanel(panel, extensionUri, transport, wsUrl, workspaceRoot, outputChannel, mode, project, initialGridCategory);
    GraphPanel.panels.set(mode, newPanel);
    GraphPanel.activePanel = newPanel;

    if (mode) {
      newPanel.postMessage({ type: 'SET_VIEW_MODE', viewMode: mode });
    }
    if (project) {
      newPanel.postMessage({ type: 'SELECT_PROJECT', project });
    }
    if (initialGridCategory) {
      newPanel.postMessage({
        type: 'OPEN_NODE_GRID',
        kind: initialGridCategory.kind,
        layerName: initialGridCategory.layerTitle,
        service: initialGridCategory.service,
      });
    }

    return newPanel;
  }

  private constructor(
    panel: vscode.WebviewPanel,
    extensionUri: vscode.Uri,
    private readonly transport: ServerTransport,
    private wsUrl: string,
    private workspaceRoot: string,
    private outputChannel?: vscode.OutputChannel,
    private initialViewMode?: string,
    private initialProject?: string,
    private initialGridCategory?: { kind: string; layerTitle?: string; service?: string }
  ) {
    this.viewMode = initialViewMode || 'semantic';
    this.panel = panel;
    this.extensionUri = extensionUri;

    // Subscribe once to transport state changes and server start events so restarts/recoveries immediately notify the webview
    if (this.transport) {
      this.disposables.push(
        this.transport.onDidServerStart((info) => {
          this.wsUrl = info.wsUrl;
          if (this.isWebviewReady) {
            this.panel.webview.postMessage({
              type: 'UPDATE_WS_URL',
              wsUrl: this.wsUrl,
            });
            this.panel.webview.postMessage({
              type: 'SERVER_CONFIG',
              wsUrl: this.wsUrl,
              workspaceRoot: this.workspaceRoot,
              initialViewMode: this.initialViewMode,
              graphLimits: readGraphLimitsConfig(),
            });
          }
        }),
        this.transport.onDidChangeState((snapshot) => {
          if (snapshot.endpoints?.wsUrl && snapshot.endpoints.wsUrl !== this.wsUrl) {
            this.wsUrl = snapshot.endpoints.wsUrl;
            if (this.isWebviewReady) {
              this.panel.webview.postMessage({
                type: 'UPDATE_WS_URL',
                wsUrl: this.wsUrl,
              });
              this.panel.webview.postMessage({
                type: 'SERVER_CONFIG',
                wsUrl: this.wsUrl,
                workspaceRoot: this.workspaceRoot,
                initialViewMode: this.initialViewMode,
                graphLimits: readGraphLimitsConfig(),
              });
            }
          }
        })
      );
    }

    // Listen for VS Code settings changes (e.g. codeExplorer.graph.maxNodes / maxEdges)
    this.disposables.push(
      vscode.workspace.onDidChangeConfiguration((e) => {
        if (
          e.affectsConfiguration('codeExplorer.graph.maxNodes') ||
          e.affectsConfiguration('codeExplorer.graph.maxEdges')
        ) {
          this.postMessage({
            type: 'GRAPH_LIMITS_UPDATED',
            graphLimits: readGraphLimitsConfig(),
          });
        }
      })
    );

    // Track active state for currentPanel getter
    this.panel.onDidChangeViewState(
      (e) => {
        if (e.webviewPanel.active) {
          GraphPanel.activePanel = this;
          this.postMessage({ type: 'REQUEST_INSPECTOR_SYNC' });
        }
      },
      null,
      this.disposables
    );

    // Set webview HTML
    this.updateHtml();

    // Attach to HostRpcBroker for typed RPC_REQUEST / RPC_RESPONSE and RPC_EVENT broadcast
    const rpcBroker = HostRpcBroker.getInstance();
    if (rpcBroker) {
      this.disposables.push(rpcBroker.attachWebview(this.panel.webview));
    }

    // Listen for webview disposal
    this.panel.onDidDispose(() => this.dispose(), null, this.disposables);

    // Handle messages from Webview
    this.panel.webview.onDidReceiveMessage(
      async (message) => {
        switch (message.type) {
          case 'WEBVIEW_READY': {
            this.isWebviewReady = true;
            const liveWsUrl = this.transport?.getEndpoints()?.wsUrl;
            if (liveWsUrl) {
              this.wsUrl = liveWsUrl;
            }
            this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] Webview ready. Sending SERVER_CONFIG (${this.wsUrl}).`);
            this.panel.webview.postMessage({
              type: 'UPDATE_WS_URL',
              wsUrl: this.wsUrl,
            });
            this.panel.webview.postMessage({
              type: 'SERVER_CONFIG',
              wsUrl: this.wsUrl,
              workspaceRoot: this.workspaceRoot,
              initialViewMode: this.initialViewMode,
              graphLimits: readGraphLimitsConfig(),
            });
            const supervisor = EngineSupervisor.getInstance();
            if (this.workspaceRoot && supervisor && (supervisor.getState() !== 'Failed' || supervisor.isRecoverableFailure())) {
              supervisor
                .ensureReady(this.workspaceRoot)
                .then((info) => {
                  if (info?.wsUrl && info.wsUrl !== this.wsUrl) {
                    this.wsUrl = info.wsUrl;
                    this.panel.webview.postMessage({
                      type: 'UPDATE_WS_URL',
                      wsUrl: this.wsUrl,
                    });
                    this.panel.webview.postMessage({
                      type: 'SERVER_CONFIG',
                      wsUrl: this.wsUrl,
                      workspaceRoot: this.workspaceRoot,
                      initialViewMode: this.initialViewMode,
                      graphLimits: readGraphLimitsConfig(),
                    });
                  }
                })
                .catch(() => {});
            } else if (this.transport && this.workspaceRoot && !this.transport.isCircuitOpen() && this.transport.getState() !== 'error') {
              this.transport
                .verifyHealthyConnection(this.workspaceRoot)
                .then((info) => {
                  if (info?.wsUrl && info.wsUrl !== this.wsUrl) {
                    this.wsUrl = info.wsUrl;
                    this.panel.webview.postMessage({
                      type: 'UPDATE_WS_URL',
                      wsUrl: this.wsUrl,
                    });
                    this.panel.webview.postMessage({
                      type: 'SERVER_CONFIG',
                      wsUrl: this.wsUrl,
                      workspaceRoot: this.workspaceRoot,
                      initialViewMode: this.initialViewMode,
                      graphLimits: readGraphLimitsConfig(),
                    });
                  }
                })
                .catch(() => {});
            }
            try {
              const gateStateManager = GateStateManager.getInstance();
              const suite = gateStateManager.getSuite();
              if (suite) {
                this.panel.webview.postMessage({
                  type: 'GATES_UPDATED',
                  suite,
                  isEvaluating: gateStateManager.isEvaluating(),
                  evaluatingGateId: gateStateManager.evaluatingGateId(),
                });
              }
            } catch {}
            while (this.pendingMessages.length > 0) {
              const queuedMsg = this.pendingMessages.shift();
              this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] Delivering queued message: ${queuedMsg.type}`);
              this.panel.webview.postMessage(queuedMsg);
            }
            break;
          }

          case 'REQUEST_RECONNECT':
          case 'REQUEST_WS_URL':
          case 'REQUEST_SERVER_RECONNECT': {
            const supervisor = EngineSupervisor.getInstance();
            const fatalSupervisorFailure =
              supervisor?.getState() === 'Failed' && !supervisor.isRecoverableFailure();
            if (
              fatalSupervisorFailure ||
              (!supervisor && (this.transport.isCircuitOpen() || this.transport.getState() === 'error'))
            ) {
              // Silent on fatal configuration/binary errors: zero log spam and zero infinite respawn loops
              break;
            }
            this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] Webview requested server reconnect handshake (${message.type}).`);
            try {
              const info = supervisor
                ? await supervisor.ensureReady(this.workspaceRoot)
                : await this.transport.verifyHealthyConnection(this.workspaceRoot);
              this.wsUrl = info.wsUrl;
              this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] Responding with UPDATE_WS_URL: ${this.wsUrl}`);
              this.panel.webview.postMessage({
                type: 'UPDATE_WS_URL',
                wsUrl: this.wsUrl,
              });
              this.panel.webview.postMessage({
                type: 'SERVER_CONFIG',
                wsUrl: this.wsUrl,
                workspaceRoot: this.workspaceRoot,
                initialViewMode: this.initialViewMode,
                graphLimits: readGraphLimitsConfig(),
              });
              // Synchronize all open panels with the active server port
              GraphPanel.updateAllWsUrls(this.wsUrl);
            } catch (err: any) {
              const errMsg = err?.message || String(err);
              this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] Reconnect verification notice: ${errMsg}`);
              const isFatal = Boolean(err?.isFatal || (supervisor?.getState() === 'Failed' && !supervisor.isRecoverableFailure()));
              if (isFatal) {
                this.panel.webview.postMessage({
                  type: 'SHOW_ERROR',
                  message: `Failed to reconnect to CodeExplorer server: ${errMsg}`,
                  details: err?.stack || errMsg,
                });
              }
            }
            break;
          }

          case 'LOG':
            this.outputChannel?.appendLine(`[Webview:${this.viewMode} ${message.level || 'INFO'}] ${message.message}`);
            break;

          case 'SCAN_STATUS_UPDATE': {
            const scanning = Boolean(message.isScanning);
            const label = typeof message.scanLabel === 'string' ? message.scanLabel : undefined;
            const explicit = Boolean(message.explicit);
            const coordinator = WorkspaceProgressCoordinator.getInstance();
            if (coordinator) {
              coordinator.notifyWebviewScanState(scanning, label, explicit);
            } else {
              EngineSupervisor.getInstance()?.setScanning(scanning, explicit ? undefined : label);
            }
            break;
          }

          case 'OPEN_VIEW':
            this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] OPEN_VIEW requested: ${message.viewMode} (project=${message.project}, gateId=${message.gateId})`);
            if (message.viewMode === 'gate-editor') {
              const panel = GraphPanel.createOrShow(
                this.extensionUri,
                this.transport,
                this.wsUrl,
                this.workspaceRoot,
                this.outputChannel,
                'gate-editor'
              );
              panel.postMessage({ type: 'SET_VIEW_MODE', viewMode: 'gate-editor' });
              if (message.gateId !== undefined) {
                panel.postMessage({ type: 'OPEN_GATE_EDITOR', gateId: message.gateId });
              }
            } else {
              await vscode.commands.executeCommand('codeExplorer.openView', message.viewMode, message.project);
            }
            break;

          case 'TRIGGER_INTENT':
            this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] TRIGGER_INTENT requested`);
            await vscode.commands.executeCommand('codeExplorer.distillIntents');
            break;

          case 'MANAGE_MODEL':
            this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] MANAGE_MODEL requested`);
            await vscode.commands.executeCommand('codeExplorer.openSettings');
            break;

          case 'OPEN_GRAPH_SETTINGS':
            await vscode.commands.executeCommand('workbench.action.openSettings', 'codeExplorer.graph');
            break;

          case 'GET_AI_SETTINGS': {
            const llm = LlmBridgeService.getInstance();
            const [currentSettings, modelsInfo] = await Promise.all([
              llm.getPublicSettings(),
              llm.listAvailableModels(),
            ]);
            const cfg = vscode.workspace.getConfiguration('codeExplorer');
            this.panel.webview.postMessage({
              type: 'AI_SETTINGS_DATA',
              settings: currentSettings,
              builtinModels: modelsInfo.builtinModels,
              externalModels: modelsInfo.externalModels,
              backends: modelsInfo.backends,
              extensionSettings: {
                packsRegistryUrl: cfg.get<string>('packs.registryUrl', 'https://code-explorer.app/packs'),
                packsOfflineMode: cfg.get<boolean>('packs.offlineMode', false),
                packsDefaultRatchetPolicy: cfg.get<string>('packs.defaultRatchetPolicy', 'ratchet_existing'),
                graphMaxNodes: cfg.get<number>('graph.maxNodes', 300),
                graphMaxEdges: cfg.get<number>('graph.maxEdges', 3000),
                executablePath: cfg.get<string>('executablePath', ''),
                mcpPromptToRegister: cfg.get<boolean>('mcp.promptToRegister', true),
              },
            });
            break;
          }

          case 'SAVE_AI_SETTINGS': {
            const llm = LlmBridgeService.getInstance();
            await llm.saveSettings(message.settings);
            const [updatedSettings, modelsInfo] = await Promise.all([
              llm.getPublicSettings(),
              llm.listAvailableModels(),
            ]);
            GraphPanel.broadcast({
              type: 'AI_SETTINGS_DATA',
              settings: updatedSettings,
              builtinModels: modelsInfo.builtinModels,
              externalModels: modelsInfo.externalModels,
              backends: modelsInfo.backends,
            });
            break;
          }

          case 'SAVE_EXTENSION_SETTINGS': {
            const s = message.settings || {};
            const cfg = vscode.workspace.getConfiguration('codeExplorer');
            if (typeof s.packsRegistryUrl === 'string') {
              await cfg.update('packs.registryUrl', s.packsRegistryUrl, vscode.ConfigurationTarget.Global);
            }
            if (typeof s.packsOfflineMode === 'boolean') {
              await cfg.update('packs.offlineMode', s.packsOfflineMode, vscode.ConfigurationTarget.Global);
            }
            if (typeof s.packsDefaultRatchetPolicy === 'string') {
              await cfg.update('packs.defaultRatchetPolicy', s.packsDefaultRatchetPolicy, vscode.ConfigurationTarget.Global);
            }
            if (typeof s.graphMaxNodes === 'number') {
              await cfg.update('graph.maxNodes', s.graphMaxNodes, vscode.ConfigurationTarget.Global);
            }
            if (typeof s.graphMaxEdges === 'number') {
              await cfg.update('graph.maxEdges', s.graphMaxEdges, vscode.ConfigurationTarget.Global);
            }
            if (typeof s.executablePath === 'string') {
              await cfg.update('executablePath', s.executablePath, vscode.ConfigurationTarget.Global);
            }
            if (typeof s.mcpPromptToRegister === 'boolean') {
              await cfg.update('mcp.promptToRegister', s.mcpPromptToRegister, vscode.ConfigurationTarget.Global);
            }
            vscode.window.showInformationMessage('CodeExplorer: Settings saved.');
            break;
          }

          case 'FETCH_OPENAI_MODELS': {
            const llm = LlmBridgeService.getInstance();
            const fetched = await llm.fetchExternalModels(message.endpoint, message.apiKey);
            this.panel.webview.postMessage({
              type: 'FETCH_OPENAI_MODELS_RESULT',
              models: fetched.models,
              error: fetched.error || null,
            });
            break;
          }

          case 'TEST_AI_CONNECTION': {
            const llm = LlmBridgeService.getInstance();
            const testResult = await llm.testConnection(message.settings);
            this.panel.webview.postMessage({
              type: 'TEST_AI_CONNECTION_RESULT',
              result: testResult,
            });
            break;
          }

          case 'DOMAIN_ID_INIT': {
            const llm = LlmBridgeService.getInstance();
            const [currentSettings, skeleton, modelsInfo] = await Promise.all([
              llm.getPublicSettings(),
              collectDomainSkeleton(this.transport, this.workspaceRoot).catch((err) => {
                this.outputChannel?.appendLine(`[DomainIdentifier] collectDomainSkeleton error: ${err?.message || err}`);
                return {
                  workspaceName: path.basename(this.workspaceRoot),
                  isMonolith: false,
                  projects: [],
                  topologicalClusters: [],
                  sourceFolders: [],
                } as WorkspaceDomainSkeleton;
              }),
              llm.listAvailableModels(),
            ]);
            this.cachedDomainSkeleton = skeleton;
            const savedConfig = loadDomainsFile(this.workspaceRoot);
            const { systemPrompt, userPrompt, payloadJson } = buildDomainIdentificationPrompt(skeleton);
            const fullPromptText = `[System]\n${systemPrompt}\n\n[User]\n${userPrompt}`;
            const payloadKb = (Buffer.byteLength(fullPromptText, 'utf8') / 1024).toFixed(1);
            this.panel.webview.postMessage({
              type: 'DOMAIN_ID_STATE',
              skeleton,
              payloadJson,
              payloadKb,
              fullPromptText,
              savedConfig,
              aiSettings: currentSettings,
              builtinModels: modelsInfo.builtinModels,
              externalModels: modelsInfo.externalModels,
            });
            break;
          }

          case 'DOMAIN_ID_RUN': {
            if (this.domainIdCts) {
              this.domainIdCts.cancel();
              this.domainIdCts.dispose();
            }
            const cts = new vscode.CancellationTokenSource();
            this.domainIdCts = cts;
            const llm = LlmBridgeService.getInstance();
            const skeleton =
              this.cachedDomainSkeleton ||
              (await collectDomainSkeleton(this.transport, this.workspaceRoot));
            this.cachedDomainSkeleton = skeleton;

            try {
              const res = await executeDomainIdentificationDraft({
                skeleton,
                workspaceRoot: this.workspaceRoot,
                extensionRoot: this.extensionUri.fsPath,
                customHint: message.customHint,
                llmBridge: llm,
                overrideSettings: message.overrideSettings,
                modelLabel: message.modelLabel || 'IDE AI',
                token: cts.token,
                onStage: (stage, stageMsg) => {
                  this.panel.webview.postMessage({
                    type: 'DOMAIN_ID_PROGRESS',
                    stage,
                    message: stageMsg,
                  });
                },
              });
              if (cts.token.isCancellationRequested) {
                this.panel.webview.postMessage({ type: 'DOMAIN_ID_RESULT', cancelled: true });
              } else {
                this.panel.webview.postMessage({
                  type: 'DOMAIN_ID_RESULT',
                  draftConfig: res.draftConfig,
                  rawResponse: res.rawResponse,
                  elapsedMs: res.elapsedMs,
                });
              }
            } catch (err: any) {
              const errMsg = err?.message || String(err);
              if (cts.token.isCancellationRequested || /cancelled by user/i.test(errMsg)) {
                this.panel.webview.postMessage({ type: 'DOMAIN_ID_RESULT', cancelled: true });
              } else {
                this.outputChannel?.appendLine(`[DomainIdentifier Error] ${errMsg}`);
                this.panel.webview.postMessage({
                  type: 'DOMAIN_ID_RESULT',
                  error: errMsg,
                });
              }
            } finally {
              if (this.domainIdCts === cts) {
                this.domainIdCts = null;
              }
              cts.dispose();
            }
            break;
          }

          case 'DOMAIN_ID_CANCEL': {
            if (this.domainIdCts) {
              this.domainIdCts.cancel();
              this.domainIdCts.dispose();
              this.domainIdCts = null;
            }
            this.panel.webview.postMessage({ type: 'DOMAIN_ID_RESULT', cancelled: true });
            break;
          }

          case 'DOMAIN_ID_SAVE': {
            try {
              const rebuilt = buildDomainsConfigFromEditedList(
                Array.isArray(message.domains) ? message.domains : [],
                message.model
              );
              saveDomainsFile(this.workspaceRoot, rebuilt);
              await vscode.commands.executeCommand('codeExplorer.refreshTree');
              GraphPanel.broadcast({ type: 'RELOAD_CONTEXTS' });
              this.panel.webview.postMessage({
                type: 'DOMAIN_ID_SAVED',
                savedConfig: rebuilt,
              });
            } catch (err: any) {
              vscode.window.showErrorMessage(`Failed to save .ce/domains.json: ${err?.message || err}`);
            }
            break;
          }

          case 'DOMAIN_ID_OPEN_FILE': {
            await vscode.commands.executeCommand('codeExplorer.openDomainsConfig');
            break;
          }

          case 'DOMAIN_ID_SHOW_TERMINAL': {
            LlmBridgeService.getInstance().revealTerminal();
            break;
          }

          case 'OPEN_FILE':
            this.outputChannel?.appendLine(`[GraphPanel:${this.viewMode}] Open file requested: ${message.filePath}:${message.lineStart || 1}`);
            await this.handleOpenFile(message.filePath, message.lineStart, message.lineEnd);
            break;

          case 'SHOW_INFO':
            vscode.window.showInformationMessage(message.message);
            break;

          case 'SHOW_LOGS':
            this.outputChannel?.show(true);
            break;

          case 'COPY_TO_CLIPBOARD':
            if (message.text) {
              await vscode.env.clipboard.writeText(message.text);
              vscode.window.showInformationMessage('CodeExplorer details copied to clipboard.');
            }
            break;

          case 'SHOW_ERROR': {
            const detailText = message.details ? `\nDetails:\n${message.details}` : '';
            this.outputChannel?.appendLine(`[Webview ERROR] ${message.message}${detailText}`);
            const action = await vscode.window.showErrorMessage(
              `CodeExplorer: ${message.message}`,
              'Show Logs',
              'Copy Error Details'
            );
            if (action === 'Show Logs') {
              this.outputChannel?.show(true);
            } else if (action === 'Copy Error Details') {
              const fullDetails = message.details ? `${message.message}\n\nDetails:\n${message.details}` : message.message;
              await vscode.env.clipboard.writeText(fullDetails);
              vscode.window.showInformationMessage('CodeExplorer error details copied to clipboard.');
            }
            break;
          }

          case 'GET_GATES': {
            try {
              const gateStateManager = GateStateManager.getInstance();
              const suite = gateStateManager.getSuite();
              if (suite) {
                this.panel.webview.postMessage({
                  type: 'GATES_UPDATED',
                  suite,
                  isEvaluating: gateStateManager.isEvaluating(),
                  evaluatingGateId: gateStateManager.evaluatingGateId(),
                });
              } else {
                gateStateManager.loadSuite().catch((err: any) => {
                  this.outputChannel?.appendLine(`[GraphPanel] loadSuite error: ${err.message}`);
                });
              }
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] GET_GATES error: ${err.message}`);
            }
            break;
          }

          case 'EVALUATE_GATES': {
            try {
              const gateStateManager = GateStateManager.getInstance();
              gateStateManager.evaluateSuite(message.gateId).catch((err: any) => {
                vscode.window.showErrorMessage(`Gate evaluation failed: ${err.message}`);
              });
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] EVALUATE_GATES error: ${err.message}`);
            }
            break;
          }

          case 'RATCHET_GATES': {
            try {
              const gateStateManager = GateStateManager.getInstance();
              gateStateManager.ratchetSuite(message.gateId, message.updateAll).catch((err: any) => {
                vscode.window.showErrorMessage(`Ratchet baseline failed: ${err.message}`);
              });
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] RATCHET_GATES error: ${err.message}`);
            }
            break;
          }

          case 'INIT_GATES': {
            try {
              const gateStateManager = GateStateManager.getInstance();
              gateStateManager.initStarterGates(message.overwrite).catch((err: any) => {
                vscode.window.showErrorMessage(`Init starter gate failed: ${err.message}`);
              });
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] INIT_GATES error: ${err.message}`);
            }
            break;
          }

          case 'OPEN_GATE_YAML': {
            try {
              await vscode.commands.executeCommand('codeExplorer.openGateYaml', {
                gateId: message.gateId,
                filePath: message.filePath,
              });
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] OPEN_GATE_YAML error: ${err.message}`);
            }
            break;
          }

          case 'SAVE_GATE': {
            try {
              const gateStateManager = GateStateManager.getInstance();
              const result = await gateStateManager.saveGate(message.gate, message.targetPath);
              this.panel.webview.postMessage({
                type: 'GATE_SAVED',
                requestId: message.requestId,
                success: true,
                result,
              });
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] SAVE_GATE error: ${err.message}`);
              this.panel.webview.postMessage({
                type: 'GATE_SAVED',
                requestId: message.requestId,
                success: false,
                error: err?.message || 'Failed to save gate',
              });
            }
            break;
          }

          case 'TEST_GATE': {
            try {
              const gateStateManager = GateStateManager.getInstance();
              const result = await gateStateManager.testGateQuery(
                message.query,
                message.gateId,
                message.parameters,
                message.message,
                message.target
              );
              this.panel.webview.postMessage({
                type: 'GATE_TEST_RESULT',
                requestId: message.requestId,
                success: true,
                result,
              });
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] TEST_GATE error: ${err.message}`);
              this.panel.webview.postMessage({
                type: 'GATE_TEST_RESULT',
                requestId: message.requestId,
                success: false,
                error: err?.message || 'Failed to test query',
              });
            }
            break;
          }

          case 'GET_ORBIT_CONFIG': {
            let config: unknown = null;
            try {
              const file = this.orbitConfigPath();
              if (fs.existsSync(file)) {
                config = JSON.parse(fs.readFileSync(file, 'utf8'));
              }
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] GET_ORBIT_CONFIG error: ${err.message}`);
            }
            this.panel.webview.postMessage({ type: 'ORBIT_CONFIG', config });
            break;
          }

          case 'SAVE_ORBIT_CONFIG': {
            try {
              const file = this.orbitConfigPath();
              if (message.config === null) {
                if (fs.existsSync(file)) fs.unlinkSync(file);
              } else {
                fs.mkdirSync(path.dirname(file), { recursive: true });
                fs.writeFileSync(file, JSON.stringify(message.config, null, 2) + '\n', 'utf8');
              }
            } catch (err: any) {
              this.outputChannel?.appendLine(`[GraphPanel] SAVE_ORBIT_CONFIG error: ${err.message}`);
            }
            break;
          }

          case 'SYNC_INSPECTOR_STATE': {
            if (GraphPanel.currentPanel === this) {
              GraphInspectorViewProvider.getInstance()?.syncState(message.state);
            }
            break;
          }

          case 'FOCUS_INSPECTOR_VIEW': {
            GraphPanel.activePanel = this;
            const inspector = GraphInspectorViewProvider.getInstance();
            if (inspector) {
              await inspector.reveal(Boolean(message.preserveFocus));
            } else {
              try {
                await vscode.commands.executeCommand('codeExplorerInspectorView.open', {
                  preserveFocus: Boolean(message.preserveFocus)
                });
              } catch {
                try {
                  await vscode.commands.executeCommand('workbench.view.extension.code-explorer-inspector');
                } catch {}
                try {
                  await vscode.commands.executeCommand('codeExplorerInspectorView.focus');
                } catch {}
              }
            }
            break;
          }
        }
      },
      null,
      this.disposables
    );
  }

  public async openFileFromInspector(filePath: string, lineStart?: number, lineEnd?: number) {
    await this.handleOpenFile(filePath, lineStart, lineEnd);
  }

  private orbitConfigPath(): string {
    return path.join(this.workspaceRoot, '.ce', 'orbits.json');
  }

  private async handleOpenFile(filePath: string, lineStart?: number, lineEnd?: number) {
    try {
      if (!filePath) return;

      const resolvedPath = await this.resolveTargetFile(filePath);
      if (!resolvedPath) {
        vscode.window.showWarningMessage(`Could not locate file or project for "${filePath}".`);
        return;
      }

      const stat = fs.statSync(resolvedPath);
      if (stat.isDirectory()) {
        // Reveal directory in file explorer if no text file was found
        const uri = vscode.Uri.file(resolvedPath);
        await vscode.commands.executeCommand('revealInExplorer', uri);
        return;
      }

      const uri = vscode.Uri.file(resolvedPath);
      const doc = await vscode.workspace.openTextDocument(uri);

      let selection: vscode.Range | undefined;
      if (lineStart && lineStart > 0) {
        const startLineIdx = Math.max(0, lineStart - 1);
        const endLineIdx = lineEnd && lineEnd > 0 ? Math.max(0, lineEnd - 1) : startLineIdx;
        selection = new vscode.Range(startLineIdx, 0, endLineIdx, 0);
      }

      await vscode.window.showTextDocument(doc, {
        viewColumn: vscode.ViewColumn.One,
        preserveFocus: false,
        selection,
      });
    } catch (err: any) {
      vscode.window.showErrorMessage(`Failed to open "${filePath}": ${err.message}`);
    }
  }

  private async resolveTargetFile(targetPath: string): Promise<string | null> {
    if (!targetPath) return null;

    // On Windows, a leading single slash like "/src/foo.ts" is treated as absolute by path.isAbsolute
    // (resolving to "C:\src\foo.ts"). Normalize workspace-relative leading slashes before resolving.
    const normalizedTarget =
      process.platform === 'win32' &&
      /^\/[^/]/.test(targetPath)
        ? targetPath.replace(/^\/+/, '')
        : targetPath;

    // 1. Direct path check (if absolute or relative to workspaceRoot)
    const directPath = path.isAbsolute(normalizedTarget)
      ? normalizedTarget
      : path.resolve(this.workspaceRoot, normalizedTarget);

    let candidate = this.checkPathOrDirectory(directPath);
    if (candidate) return candidate;

    // 2. Check under 'cli/' subfolder if workspace is monorepo root
    const cliPath = path.resolve(this.workspaceRoot, 'cli', normalizedTarget);
    candidate = this.checkPathOrDirectory(cliPath);
    if (candidate) return candidate;

    // 3. If targetPath starts with 'cli/', try stripping it in case workspaceRoot is already inside cli/
    if (normalizedTarget.startsWith('cli/') || normalizedTarget.startsWith('cli\\')) {
      const stripped = normalizedTarget.replace(/^cli[\\/]/, '');
      candidate = this.checkPathOrDirectory(path.resolve(this.workspaceRoot, stripped));
      if (candidate) return candidate;
    }

    // 4. Fallback: Search workspace for matching file or project
    const baseName = path.basename(normalizedTarget);
    if (baseName) {
      // If it's a project without extension, search for <baseName>.*proj
      const searchPattern = baseName.includes('.') ? `**/${baseName}` : `**/${baseName}.*proj`;
      const matches = await vscode.workspace.findFiles(searchPattern, '**/node_modules/**', 2);
      if (matches.length > 0) {
        return matches[0].fsPath;
      }

      // If still not found and baseName has no extension, search for directory
      const folderMatches = await vscode.workspace.findFiles(`**/${baseName}/**`, '**/node_modules/**', 5);
      for (const m of folderMatches) {
        const dir = path.dirname(m.fsPath);
        const resolvedProj = this.findProjectFileInDir(dir);
        if (resolvedProj) return resolvedProj;
      }
    }

    return null;
  }

  private checkPathOrDirectory(p: string): string | null {
    if (!fs.existsSync(p)) return null;

    try {
      const stat = fs.statSync(p);
      if (stat.isFile()) {
        return p;
      }

      if (stat.isDirectory()) {
        const proj = this.findProjectFileInDir(p);
        return proj || p;
      }
    } catch {}

    return null;
  }

  private findProjectFileInDir(dir: string): string | null {
    if (!fs.existsSync(dir)) return null;
    try {
      const files = fs.readdirSync(dir);
      const projFile = files.find((f) =>
        f.endsWith('.csproj') ||
        f.endsWith('.fsproj') ||
        f.endsWith('.vbproj') ||
        f === 'package.json' ||
        f === 'go.mod' ||
        f === 'pom.xml' ||
        f === 'Cargo.toml'
      );
      if (projFile) {
        return path.join(dir, projFile);
      }
    } catch {}
    return null;
  }

  public postMessage(message: any) {
    if (!this.isWebviewReady) {
      this.pendingMessages.push(message);
      return;
    }
    this.panel.webview.postMessage(message);
  }

  private updateHtml() {
    const webview = this.panel.webview;
    const scriptUri = webview.asWebviewUri(
      vscode.Uri.joinPath(this.extensionUri, 'dist', 'webview.js')
    );
    const styleUri = webview.asWebviewUri(
      vscode.Uri.joinPath(this.extensionUri, 'dist', 'styles.css')
    );

    const nonce = getNonce();
    const configData = {
      viewMode: this.viewMode,
      wsUrl: this.wsUrl,
      workspaceRoot: this.workspaceRoot,
      project: this.initialProject,
      initialGridCategory: this.initialGridCategory,
      graphLimits: readGraphLimitsConfig(),
    };
    const configScript = `window.__CE_CONFIG__ = ${JSON.stringify(configData).replace(/</g, '\\u003c')};`;

    this.panel.webview.html = `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta http-equiv="Content-Security-Policy" content="
    default-src 'none';
    img-src ${webview.cspSource} https: data:;
    style-src ${webview.cspSource} 'unsafe-inline';
    script-src 'nonce-${nonce}';
    connect-src 'self' ws://127.0.0.1:* ws://localhost:* http://127.0.0.1:* http://localhost:*;
  ">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>CodeExplorer Graph</title>
  <link rel="stylesheet" href="${styleUri}">
  <script nonce="${nonce}">${configScript}</script>
</head>
<body>
  <div id="root"></div>
  <script nonce="${nonce}" src="${scriptUri}"></script>
</body>
</html>`;
  }

  public dispose() {
    if (this.domainIdCts) {
      this.domainIdCts.cancel();
      this.domainIdCts.dispose();
      this.domainIdCts = null;
    }
    GraphPanel.panels.delete(this.viewMode);
    if (GraphPanel.activePanel === this) {
      GraphPanel.activePanel = GraphPanel.panels.values().next().value;
    }
    this.panel.dispose();
    while (this.disposables.length) {
      const d = this.disposables.pop();
      if (d) {
        d.dispose();
      }
    }
  }
}

function getNonce(): string {
  let text = '';
  const possible = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789';
  for (let i = 0; i < 32; i++) {
    text += possible.charAt(Math.floor(Math.random() * possible.length));
  }
  return text;
}
