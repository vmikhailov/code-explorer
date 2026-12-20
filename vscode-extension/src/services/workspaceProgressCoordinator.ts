import type * as vscode from 'vscode';
import type { EngineSupervisor } from '../engine/engineSupervisor';
import type { ServerTransport } from '../serverTransport';

const VSCODE_MODULE_ID = 'vscode';

function tryGetVscode(): typeof vscode | null {
  try {
    // eslint-disable-next-line @typescript-eslint/no-require-imports
    return require(VSCODE_MODULE_ID) as typeof vscode;
  } catch {
    return null;
  }
}

class SimpleEmitter<T> {
  private readonly _listeners = new Set<(e: T) => any>();
  public readonly event: vscode.Event<T> = (listener: (e: T) => any) => {
    this._listeners.add(listener);
    return { dispose: () => this._listeners.delete(listener) };
  };
  public fire(data: T): void {
    for (const listener of Array.from(this._listeners)) {
      listener(data);
    }
  }
  public dispose(): void {
    this._listeners.clear();
  }
}

export interface ServerStatusProgressPayload {
  phase?: string;
  stage?: string;
  tag?: string;
  isMigrating?: boolean;
  fromVersion?: number;
  toVersion?: number;
  percentage?: number;
  currentFile?: string;
  message?: string;
  totalFiles?: number;
  processedFiles?: number;
}

export interface ServerStatusDto {
  status?: string;
  version?: string;
  workspace?: string;
  nodes?: string;
  edges?: string;
  isScanning?: boolean;
  isMigrating?: boolean;
  scanProgress?: ServerStatusProgressPayload;
}

export interface ScanTriggerResponseDto {
  success?: boolean;
  started?: boolean;
  isScanning?: boolean;
  scanProgress?: ServerStatusProgressPayload;
}

export interface WorkspaceActivitySnapshot {
  active: boolean;
  kind: 'idle' | 'migration' | 'scan';
  stage?: string;
  percentage: number;
  title: string;
  treeLabel: string;
  treeDescription: string;
  statusBarLabel: string;
  detailMessage: string;
  fromVersion?: number;
  toVersion?: number;
}

const IDLE_ACTIVITY: WorkspaceActivitySnapshot = {
  active: false,
  kind: 'idle',
  percentage: 0,
  title: '',
  treeLabel: '',
  treeDescription: '',
  statusBarLabel: '',
  detailMessage: '',
};

const STAGE_LABELS: Record<string, { short: string; verb: string }> = {
  migration: { short: 'Migrating DB', verb: 'Migrating database schema' },
  discovery: { short: 'Discovering', verb: 'Discovering workspace files' },
  layer1: { short: 'Topology', verb: 'Building file topology' },
  layer2: { short: 'Projects', verb: 'Detecting projects' },
  layer3_4: { short: 'Parsing', verb: 'Parsing source files' },
  layer5: { short: 'Linking', verb: 'Resolving cross-references & clusters' },
  persist: { short: 'Saving', verb: 'Saving graph database' },
};

export function formatWorkspaceActivity(
  status: ServerStatusDto | null | undefined,
  isFullRebuild = false
): WorkspaceActivitySnapshot {
  if (!status?.isScanning) {
    return IDLE_ACTIVITY;
  }

  const prog = status.scanProgress;
  const pct = Math.min(100, Math.max(0, Math.round(Number(prog?.percentage ?? 0))));
  const isMigrating = Boolean(
    status.isMigrating ||
      status.status === 'migrating' ||
      prog?.isMigrating ||
      prog?.stage === 'migration'
  );

  if (isMigrating) {
    const fromVer = prog?.fromVersion;
    const toVer = prog?.toVersion;
    const verLabel = fromVer && toVer ? `v${fromVer} → v${toVer}` : 'schema upgrade';
    const detail =
      prog?.message?.trim() ||
      prog?.currentFile?.trim() ||
      `Upgrading SQLite graph database (${verLabel})…`;
    return {
      active: true,
      kind: 'migration',
      stage: 'migration',
      percentage: pct,
      title:
        fromVer && toVer
          ? `CodeExplorer: Migrating Graph Database (v${fromVer} → v${toVer})`
          : 'CodeExplorer: Migrating Graph Database',
      treeLabel: `Migrating graph database (${pct}%)`,
      treeDescription: verLabel,
      statusBarLabel: `Migrating DB ${pct}%…`,
      detailMessage: detail,
      fromVersion: fromVer,
      toVersion: toVer,
    };
  }

  const stageKey = prog?.stage || '';
  const stageMeta = STAGE_LABELS[stageKey] ?? {
    short: 'Scanning',
    verb: 'Indexing workspace',
  };
  const detail =
    prog?.currentFile?.trim() ||
    prog?.message?.trim() ||
    `${stageMeta.verb}…`;

  return {
    active: true,
    kind: 'scan',
    stage: stageKey || undefined,
    percentage: pct,
    title: isFullRebuild
      ? 'CodeExplorer: Rebuilding Workspace Graph'
      : 'CodeExplorer: Indexing Workspace',
    treeLabel: isFullRebuild
      ? `Rebuilding workspace graph (${pct}%)`
      : `Indexing workspace (${pct}%)`,
    treeDescription: `${stageMeta.short}…`,
    statusBarLabel: `${stageMeta.short} ${pct}%…`,
    detailMessage: detail,
  };
}

export type ProgressReporterFn = (
  title: string,
  task: (progress: { report(value: { increment?: number; message?: string }): void }) => Promise<void>
) => Promise<void>;

export interface WorkspaceProgressCoordinatorOptions {
  pollIntervalMs?: number;
  onCompleted?: () => void | Promise<void>;
  withProgress?: ProgressReporterFn;
}

/**
 * Single source of truth for workspace background progress (startup DB schema migration
 * and incremental/full workspace scans) across VS Code Notifications, Status Bar, and Sidebar Tree.
 *
 * Uses zero background timers when idle; polls `GET /api/status` every 250ms strictly while
 * `isScanning === true`.
 */
export class WorkspaceProgressCoordinator implements vscode.Disposable {
  private static _instance: WorkspaceProgressCoordinator | null = null;

  private _snapshot: WorkspaceActivitySnapshot = IDLE_ACTIVITY;
  private _probePromise: Promise<void> | null = null;
  private _trackingPromise: Promise<void> | null = null;
  private _pollTimer: ReturnType<typeof setTimeout> | null = null;
  private _pollWakeup: (() => void) | null = null;
  private _isFullRebuild = false;
  private _isDisposed = false;
  private readonly _pollIntervalMs: number;
  private readonly _onCompleted?: () => void | Promise<void>;
  private readonly _withProgress: ProgressReporterFn;
  private readonly _disposables: Array<{ dispose(): void }> = [];

  private readonly _onDidChangeActivity = new SimpleEmitter<WorkspaceActivitySnapshot>();
  public readonly onDidChangeActivity: vscode.Event<WorkspaceActivitySnapshot> =
    this._onDidChangeActivity.event;

  public static initialize(
    supervisor: EngineSupervisor,
    transport: ServerTransport,
    getWorkspaceRoot: () => string | undefined,
    outputChannel: Pick<vscode.OutputChannel, 'appendLine'>,
    options?: WorkspaceProgressCoordinatorOptions
  ): WorkspaceProgressCoordinator {
    if (WorkspaceProgressCoordinator._instance) {
      WorkspaceProgressCoordinator._instance.dispose();
    }
    WorkspaceProgressCoordinator._instance = new WorkspaceProgressCoordinator(
      supervisor,
      transport,
      getWorkspaceRoot,
      outputChannel,
      options
    );
    return WorkspaceProgressCoordinator._instance;
  }

  public static getInstance(): WorkspaceProgressCoordinator | null {
    return WorkspaceProgressCoordinator._instance;
  }

  public constructor(
    private readonly supervisor: EngineSupervisor,
    private readonly transport: ServerTransport,
    private readonly getWorkspaceRoot: () => string | undefined,
    private readonly outputChannel: Pick<vscode.OutputChannel, 'appendLine'>,
    options?: WorkspaceProgressCoordinatorOptions
  ) {
    this._pollIntervalMs = options?.pollIntervalMs ?? 250;
    this._onCompleted = options?.onCompleted;
    this._withProgress =
      options?.withProgress ??
      (async (title, task) => {
        const vs = tryGetVscode();
        if (vs?.window?.withProgress) {
          await vs.window.withProgress(
            {
              location: vs.ProgressLocation.Notification,
              title,
              cancellable: false,
            },
            (p) => task(p)
          );
        } else {
          await task({ report: () => {} });
        }
      });
    this._disposables.push(this._onDidChangeActivity);

    if (typeof this.transport.onDidServerStart === 'function') {
      this._disposables.push(
        this.transport.onDidServerStart(() => {
          void this.probeAndAttach();
        })
      );
    }
  }

  public getSnapshot(): WorkspaceActivitySnapshot {
    return this._snapshot;
  }

  /**
   * Probes `/api/status` once without starting the engine; if a startup DB migration or scan
   * is currently running, attaches the unified VS Code progress notification and Status Bar loop.
   */
  public probeAndAttach(): Promise<void> {
    if (this._isDisposed) {
      return Promise.resolve();
    }
    if (this._trackingPromise) {
      return this._trackingPromise;
    }
    if (this._probePromise) {
      return this._probePromise;
    }
    this._probePromise = (async () => {
      const status = await this.fetchStatusSafe();
      if (!status?.isScanning) {
        await this.refreshProjectCountQuietly();
        return;
      }
      await this.attachProgressLoop(status);
    })().finally(() => {
      this._probePromise = null;
    });
    return this._probePromise;
  }

  /**
   * Called when a Webview reports `SCAN_STATUS_UPDATE` (e.g. user clicked Rescan inside a diagram toolbar).
   * Ensures the host notification, Status Bar, and Tree completion refresh stay synchronized.
   */
  public notifyWebviewScanState(isScanning: boolean, fallbackLabel?: string): void {
    if (this._isDisposed) return;
    if (isScanning) {
      if (!this._trackingPromise) {
        this.supervisor.setScanning(true, fallbackLabel || 'Scanning…');
        void this.probeAndAttach();
      }
    } else if (!this._trackingPromise) {
      this.supervisor.setScanning(false);
    }
  }

  /**
   * Triggers a single-flight background workspace scan via `POST /api/scan` without forcing open
   * any Webview tabs, then tracks progress to completion.
   */
  public async triggerScan(workspaceRoot: string, clear: boolean): Promise<void> {
    if (this._isDisposed) return;
    this._isFullRebuild = clear;

    await this.supervisor.ensureReady(workspaceRoot);
    const resp = await this.transport.post<ScanTriggerResponseDto>(
      '/api/scan',
      { clear },
      { autoStart: false, timeoutMs: 15000 }
    );

    const initialStatus: ServerStatusDto = {
      status: 'scanning',
      isScanning: resp?.isScanning ?? true,
      isMigrating: Boolean(resp?.scanProgress?.isMigrating),
      scanProgress: resp?.scanProgress ?? {
        phase: 'Starting',
        stage: 'discovery',
        percentage: 0,
        message: clear ? 'Rebuilding workspace graph…' : 'Starting workspace scan…',
      },
    };

    await this.attachProgressLoop(initialStatus);
  }

  private attachProgressLoop(initialStatus: ServerStatusDto): Promise<void> {
    if (this._trackingPromise) {
      return this._trackingPromise;
    }

    const initialSnap = formatWorkspaceActivity(initialStatus, this._isFullRebuild);
    this.applySnapshot(initialSnap, true);

    this._trackingPromise = Promise.resolve(
      this._withProgress(initialSnap.title || 'CodeExplorer: Working…', async (progress) => {
          let lastPct = 0;
          const reportSnap = (snap: WorkspaceActivitySnapshot) => {
            const inc = Math.max(0, snap.percentage - lastPct);
            lastPct = Math.max(lastPct, snap.percentage);
            progress.report({
              increment: inc,
              message: `${snap.percentage}% — ${snap.detailMessage}`,
            });
          };

          reportSnap(initialSnap);

          while (!this._isDisposed) {
            await this.sleep(this._pollIntervalMs);
            if (this._isDisposed) break;

            const status = await this.fetchStatusSafe();
            if (!status || !status.isScanning) {
              if (lastPct < 100) {
                progress.report({
                  increment: 100 - lastPct,
                  message:
                    initialSnap.kind === 'migration'
                      ? '100% — Database schema migrated'
                      : '100% — Workspace graph ready',
                });
              }
              break;
            }

            const nextSnap = formatWorkspaceActivity(status, this._isFullRebuild);
            this.applySnapshot(nextSnap, false);
            reportSnap(nextSnap);
          }
      })
    ).finally(async () => {
      const finishedKind = this._snapshot.kind;
      this._trackingPromise = null;
      this._isFullRebuild = false;
      this.applySnapshot(IDLE_ACTIVITY, true);
      if (!this._isDisposed) {
        this.outputChannel.appendLine(
          `[CodeExplorer] Background ${finishedKind === 'migration' ? 'database schema migration' : 'workspace scan'} completed.`
        );
        await this.refreshProjectCountQuietly();
        try {
          await this._onCompleted?.();
        } catch (err: any) {
          this.outputChannel.appendLine(
            `[CodeExplorer] Post-progress refresh notice: ${err?.message || err}`
          );
        }
      }
    });

    return this._trackingPromise;
  }

  private applySnapshot(next: WorkspaceActivitySnapshot, forceTreeEvent: boolean): void {
    const prev = this._snapshot;
    this._snapshot = next;

    if (next.active) {
      this.supervisor.setScanning(true, next.statusBarLabel);
    } else {
      this.supervisor.setScanning(false);
    }

    const prevBucket = Math.floor(prev.percentage / 5);
    const nextBucket = Math.floor(next.percentage / 5);
    if (
      forceTreeEvent ||
      prev.active !== next.active ||
      prev.kind !== next.kind ||
      prev.stage !== next.stage ||
      prevBucket !== nextBucket
    ) {
      this._onDidChangeActivity.fire(next);
    }
  }

  private async fetchStatusSafe(): Promise<ServerStatusDto | null> {
    const root = this.getWorkspaceRoot();
    if (!root || !this.transport.getServerInfo()) {
      return null;
    }
    try {
      return await this.transport.get<ServerStatusDto>('/api/status', {
        autoStart: false,
        timeoutMs: 3000,
      });
    } catch {
      return null;
    }
  }

  private async refreshProjectCountQuietly(): Promise<void> {
    const root = this.getWorkspaceRoot();
    if (!root || !this.transport.getServerInfo()) {
      return;
    }
    try {
      const projects = await this.transport.get<string[]>('/api/projects', {
        autoStart: false,
        timeoutMs: 4000,
      });
      if (Array.isArray(projects)) {
        this.supervisor.setProjectCount(projects.length);
      }
    } catch {
      // Non-critical status bar enrichment
    }
  }

  private sleep(ms: number): Promise<void> {
    return new Promise((resolve) => {
      if (this._isDisposed) {
        resolve();
        return;
      }
      this._pollWakeup = resolve;
      this._pollTimer = setTimeout(() => {
        this._pollTimer = null;
        this._pollWakeup = null;
        resolve();
      }, ms);
    });
  }

  public dispose(): void {
    this._isDisposed = true;
    if (this._pollTimer) {
      clearTimeout(this._pollTimer);
      this._pollTimer = null;
    }
    if (this._pollWakeup) {
      const wake = this._pollWakeup;
      this._pollWakeup = null;
      wake();
    }
    if (WorkspaceProgressCoordinator._instance === this) {
      WorkspaceProgressCoordinator._instance = null;
    }
    while (this._disposables.length > 0) {
      this._disposables.pop()?.dispose();
    }
  }
}
