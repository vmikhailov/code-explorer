import test from 'node:test';
import assert from 'node:assert/strict';
import {
  formatWorkspaceActivity,
  ServerStatusDto,
  WorkspaceActivitySnapshot,
  WorkspaceProgressCoordinator,
} from './workspaceProgressCoordinator';

test('formatWorkspaceActivity: formats startup DB schema migration (v7 -> v9) distinctly from indexing', () => {
  const mig = formatWorkspaceActivity({
    status: 'migrating',
    isScanning: true,
    isMigrating: true,
    scanProgress: {
      phase: 'Indexing',
      stage: 'migration',
      isMigrating: true,
      fromVersion: 7,
      toVersion: 9,
      percentage: 48.4,
      message: 'Encoding numeric enums for Method nodes...',
    },
  });

  assert.equal(mig.active, true);
  assert.equal(mig.kind, 'migration');
  assert.equal(mig.percentage, 48);
  assert.equal(mig.title, 'CodeExplorer: Migrating Graph Database (v7 → v9)');
  assert.equal(mig.statusBarLabel, 'Migrating DB 48%…');
  assert.equal(mig.treeLabel, 'Migrating graph database (48%)');
  assert.equal(mig.treeDescription, 'v7 → v9');
  assert.equal(mig.detailMessage, 'Encoding numeric enums for Method nodes...');
});

test('formatWorkspaceActivity: formats scan stages and idle state cleanly', () => {
  const idle = formatWorkspaceActivity({ status: 'ok', isScanning: false });
  assert.equal(idle.active, false);
  assert.equal(idle.kind, 'idle');

  const scan = formatWorkspaceActivity(
    {
      status: 'scanning',
      isScanning: true,
      scanProgress: {
        phase: 'Indexing',
        stage: 'layer3_4',
        percentage: 63,
        currentFile: 'src/Orders.Api/OrdersController.cs',
      },
    },
    true
  );
  assert.equal(scan.active, true);
  assert.equal(scan.kind, 'scan');
  assert.equal(scan.title, 'CodeExplorer: Rebuilding Workspace Graph');
  assert.equal(scan.statusBarLabel, 'Parsing 63%…');
  assert.equal(scan.treeLabel, 'Rebuilding workspace graph (63%)');
  assert.equal(scan.detailMessage, 'src/Orders.Api/OrdersController.cs');
});

test('WorkspaceProgressCoordinator: attaches single-flight progress loop on server start migration and refreshes on completion', async () => {
  const statusQueue: ServerStatusDto[] = [
    {
      status: 'migrating',
      isScanning: true,
      isMigrating: true,
      scanProgress: {
        stage: 'migration',
        isMigrating: true,
        fromVersion: 7,
        toVersion: 9,
        percentage: 25,
        message: 'Converting NodeKind column...',
      },
    },
    {
      status: 'migrating',
      isScanning: true,
      isMigrating: true,
      scanProgress: {
        stage: 'migration',
        isMigrating: true,
        fromVersion: 7,
        toVersion: 9,
        percentage: 80,
        message: 'Checkpointing WAL...',
      },
    },
    {
      status: 'ok',
      isScanning: false,
      isMigrating: false,
    },
  ];

  const statusBarUpdates: Array<{ scanning: boolean; label?: string }> = [];
  let projectCountSet: number | undefined;
  let completedCalls = 0;
  const progressReports: Array<{ increment?: number; message?: string }> = [];
  const progressTitles: string[] = [];
  const activitySnapshots: WorkspaceActivitySnapshot[] = [];

  let serverStartListener: (() => void) | null = null;
  const fakeSupervisor: any = {
    setScanning(scanning: boolean, label?: string) {
      statusBarUpdates.push({ scanning, label });
    },
    setProjectCount(count: number) {
      projectCountSet = count;
    },
    ensureReady: async () => ({ port: 19999, httpUrl: 'http://127.0.0.1:19999', wsUrl: 'ws://127.0.0.1:19999/ws' }),
  };

  const fakeTransport: any = {
    onDidServerStart(cb: () => void) {
      serverStartListener = cb;
      return { dispose: () => {} };
    },
    getServerInfo: () => ({ port: 19999, httpUrl: 'http://127.0.0.1:19999', wsUrl: 'ws://127.0.0.1:19999/ws' }),
    get: async (apiPath: string) => {
      if (apiPath === '/api/status') {
        return statusQueue.shift() ?? { status: 'ok', isScanning: false };
      }
      if (apiPath === '/api/projects') {
        return ['Orders.Api', 'Billing.Core'];
      }
      return null;
    },
    post: async () => ({
      success: true,
      started: true,
      isScanning: true,
      scanProgress: { stage: 'discovery', percentage: 5, message: 'Discovering...' },
    }),
  };

  const coordinator = new WorkspaceProgressCoordinator(
    fakeSupervisor,
    fakeTransport,
    () => 'C:/Work/ATS',
    { appendLine: () => {} },
    {
      pollIntervalMs: 10,
      onCompleted: () => {
        completedCalls += 1;
      },
      withProgress: async (title, task) => {
        progressTitles.push(title);
        await task({
          report: (val) => progressReports.push(val),
        });
      },
    }
  );
  coordinator.onDidChangeActivity((snap) => activitySnapshots.push(snap));

  assert.ok(serverStartListener, 'Expected coordinator to subscribe to onDidServerStart');

  // Overlapping probeAndAttach calls must coalesce into ONE withProgress notification!
  await Promise.all([coordinator.probeAndAttach(), coordinator.probeAndAttach()]);

  assert.equal(progressTitles.length, 1);
  assert.equal(progressTitles[0], 'CodeExplorer: Migrating Graph Database (v7 → v9)');
  assert.ok(
    progressReports.some((r) => r.message?.includes('25% — Converting NodeKind column...')),
    `Expected 25% report, got ${JSON.stringify(progressReports)}`
  );
  assert.ok(
    progressReports.some((r) => r.message?.includes('80% — Checkpointing WAL...')),
    `Expected 80% report, got ${JSON.stringify(progressReports)}`
  );
  assert.ok(
    progressReports.some((r) => r.message?.includes('100% — Database schema migrated')),
    `Expected 100% final report, got ${JSON.stringify(progressReports)}`
  );
  assert.equal(completedCalls, 1);
  assert.equal(projectCountSet, 2);
  assert.equal(statusBarUpdates[0]?.scanning, true);
  assert.equal(statusBarUpdates[0]?.label, 'Migrating DB 25%…');
  assert.equal(statusBarUpdates[statusBarUpdates.length - 1]?.scanning, false);
  assert.equal(coordinator.getSnapshot().active, false);

  coordinator.dispose();
});
