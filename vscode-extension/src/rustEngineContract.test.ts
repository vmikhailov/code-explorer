import * as assert from 'assert';
import * as cp from 'child_process';
import * as crypto from 'crypto';
import * as fs from 'fs';
import * as net from 'net';
import * as os from 'os';
import * as path from 'path';

const DEFAULT_RUST_BIN = path.resolve(
  __dirname,
  '..',
  '..',
  '..',
  'cli',
  'target',
  'release',
  process.platform === 'win32' ? 'ce.exe' : 'ce'
);
const RUST_CE_BIN = process.env.RUST_CE_BIN || DEFAULT_RUST_BIN;

// Inject minimal VS Code host shim for running real extension services in Node
const createMockEmitter = <T>() => {
  const listeners = new Set<(e: T) => void>();
  return {
    event: (listener: (e: T) => void) => {
      listeners.add(listener);
      return { dispose: () => listeners.delete(listener) };
    },
    fire: (data: T) => {
      for (const l of Array.from(listeners)) {
        l(data);
      }
    },
    dispose: () => listeners.clear(),
  };
};

let activeConfigExecutablePath = '';

let serverTransportExports: unknown = null;

const Module = require('module');
const origLoad = Module._load;
Module._load = function (request: string, parent: unknown, isMain: boolean) {
  if (request === '../serverTransport' && serverTransportExports) {
    return serverTransportExports;
  }
  if (request === 'vscode') {
    return {
      Disposable: class {
        constructor(private readonly callOnDispose: () => void) {}
        public dispose() {
          this.callOnDispose();
        }
      },
      EventEmitter: class<T> {
        private impl = createMockEmitter<T>();
        public event = this.impl.event;
        public fire = this.impl.fire;
        public dispose = this.impl.dispose;
      },
      TreeItem: class {
        public label?: string;
        public collapsibleState?: number;
        public description?: string;
        public tooltip?: string;
        public iconPath?: unknown;
        public contextValue?: string;
        public command?: unknown;
        constructor(label?: string, collapsibleState?: number) {
          this.label = label;
          this.collapsibleState = collapsibleState;
        }
      },
      TreeItemCollapsibleState: {
        None: 0,
        Collapsed: 1,
        Expanded: 2,
      },
      ThemeIcon: class {
        constructor(public readonly id: string, public readonly color?: unknown) {}
      },
      ThemeColor: class {
        constructor(public readonly id: string) {}
      },
      Uri: {
        file: (p: string) => ({ fsPath: p, path: p, scheme: 'file' }),
      },
      workspace: {
        getConfiguration: (_section?: string) => ({
          get: (key: string, defaultVal: unknown) => {
            if (key === 'executablePath') return activeConfigExecutablePath;
            return defaultVal;
          },
        }),
      },
    };
  }
  return origLoad.apply(this, [request, parent, isMain]);
};

// eslint-disable-next-line @typescript-eslint/no-var-requires
const { ProcessManager } = require('./processManager') as typeof import('./processManager');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const serverTransportMod = require('./serverTransport') as typeof import('./serverTransport');
serverTransportExports = serverTransportMod;
const { ServerTransport } = serverTransportMod;
// eslint-disable-next-line @typescript-eslint/no-var-requires
const { EngineSupervisor } = require('./engine/engineSupervisor') as typeof import('./engine/engineSupervisor');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const { HostRpcBroker } = require('./rpc/hostRpcBroker') as typeof import('./rpc/hostRpcBroker');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const { WebviewRpcClient } = require('./webview/rpc/webviewRpcClient') as typeof import('./webview/rpc/webviewRpcClient');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const { GateStateManager } = require('./gateStateManager') as typeof import('./gateStateManager');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const { CodeExplorerTreeDataProvider } = require('./codeExplorerTreeProvider') as typeof import('./codeExplorerTreeProvider');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const {
  clearDomainsFile,
  collectDomainSkeleton,
  parseAndNormalizeDomainsResponse,
  saveDomainsFile,
} = require('./services/domainIdentifierService') as typeof import('./services/domainIdentifierService');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const { buildMcpEntryPayload } = require('./mcpRegistration') as typeof import('./mcpRegistration');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const {
  parseUniversalGraph,
  computeUniversalVisibleGraph,
} = require('./webview/components/UniversalGraphMap') as typeof import('./webview/components/UniversalGraphMap');
// eslint-disable-next-line @typescript-eslint/no-var-requires
const {
  getOntologyHierarchies,
  getDefaultExpandedHierarchies,
  resolveHierarchyVisibility,
} = require('./webview/domain/ontologyModel') as typeof import('./webview/domain/ontologyModel');

class RawWsClient {
  private sock!: net.Socket;
  private buf = Buffer.alloc(0);

  static async connect(wsUrl: string): Promise<RawWsClient> {
    const u = new URL(wsUrl);
    const port = Number(u.port);
    const host = u.hostname;
    const cli = new RawWsClient();
    await new Promise<void>((resolve, reject) => {
      const key = crypto.randomBytes(16).toString('base64');
      const s = net.createConnection({ host, port }, () => {
        s.write(
          `GET ${u.pathname || '/ws'} HTTP/1.1\r\n` +
            `Host: ${host}:${port}\r\n` +
            `Upgrade: websocket\r\n` +
            `Connection: Upgrade\r\n` +
            `Sec-WebSocket-Key: ${key}\r\n` +
            `Sec-WebSocket-Version: 13\r\n\r\n`
        );
      });
      s.once('error', reject);
      const onData = (chunk: Buffer) => {
        cli.buf = Buffer.concat([cli.buf, chunk]);
        const idx = cli.buf.indexOf('\r\n\r\n');
        if (idx !== -1) {
          const head = cli.buf.subarray(0, idx).toString('utf8');
          cli.buf = cli.buf.subarray(idx + 4);
          s.off('data', onData);
          if (!head.startsWith('HTTP/1.1 101')) {
            reject(new Error(`WS upgrade failed: ${head}`));
            return;
          }
          cli.sock = s;
          resolve();
        }
      };
      s.on('data', onData);
    });
    return cli;
  }

  sendJson(msg: unknown): void {
    const payload = Buffer.from(JSON.stringify(msg), 'utf8');
    const mask = Buffer.from([0x19, 0x84, 0x42, 0x77]);
    const header: number[] = [0x81];
    if (payload.length <= 125) {
      header.push(0x80 | payload.length);
    } else {
      header.push(0x80 | 126, (payload.length >> 8) & 0xff, payload.length & 0xff);
    }
    const masked = Buffer.alloc(payload.length);
    for (let i = 0; i < payload.length; i++) {
      masked[i] = payload[i] ^ mask[i % 4];
    }
    this.sock.write(Buffer.concat([Buffer.from(header), mask, masked]));
  }

  async recvJson(): Promise<any> {
    const readExact = async (n: number): Promise<Buffer> => {
      while (this.buf.length < n) {
        await new Promise<void>((resolve, reject) => {
          const onData = (c: Buffer) => {
            this.buf = Buffer.concat([this.buf, c]);
            cleanup();
            resolve();
          };
          const onErr = (e: Error) => {
            cleanup();
            reject(e);
          };
          const cleanup = () => {
            this.sock.off('data', onData);
            this.sock.off('error', onErr);
          };
          this.sock.once('data', onData);
          this.sock.once('error', onErr);
        });
      }
      const out = this.buf.subarray(0, n);
      this.buf = this.buf.subarray(n);
      return out;
    };

    const h = await readExact(2);
    let len = h[1] & 0x7f;
    if (len === 126) {
      const ext = await readExact(2);
      len = ext.readUInt16BE(0);
    } else if (len === 127) {
      const ext = await readExact(8);
      len = Number(ext.readBigUInt64BE(0));
    }
    const body = len > 0 ? await readExact(len) : Buffer.alloc(0);
    return JSON.parse(body.toString('utf8'));
  }

  close(): void {
    try {
      this.sock.destroy();
    } catch {}
  }
}

function createSampleSolution(wsDir: string): void {
  fs.mkdirSync(path.join(wsDir, 'Orders.Api'), { recursive: true });
  fs.writeFileSync(
    path.join(wsDir, 'Orders.Api', 'Orders.Api.csproj'),
    '<Project Sdk="Microsoft.NET.Sdk.Web"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup>' +
      '<ItemGroup><ProjectReference Include="..\\Billing.Core\\Billing.Core.csproj" /></ItemGroup></Project>'
  );
  fs.writeFileSync(
    path.join(wsDir, 'Orders.Api', 'OrdersController.cs'),
    `using System;
using System.Data.SqlClient;
using Microsoft.AspNetCore.Mvc;
using Billing.Core;

namespace Orders.Api;

[ApiController]
[Route("api/orders")]
public class OrdersController : ControllerBase
{
    private readonly PaymentService _payments = new PaymentService();

    [HttpPost("create")]
    public string CreateOrder(string item)
    {
        try
        {
            var ok = _payments.ValidatePayment(item);
            using var cmd = new SqlCommand("INSERT INTO orders (item, status) VALUES (@i, 'NEW')");
            return ok ? "created" : "rejected";
        }
        catch (Exception)
        {
        }
        return "err";
    }
}
`
  );

  fs.mkdirSync(path.join(wsDir, 'Billing.Core'), { recursive: true });
  fs.writeFileSync(
    path.join(wsDir, 'Billing.Core', 'Billing.Core.csproj'),
    '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>'
  );
  fs.writeFileSync(
    path.join(wsDir, 'Billing.Core', 'PaymentService.cs'),
    `using System.Data.SqlClient;

namespace Billing.Core;

public class PaymentService
{
    public bool ValidatePayment(string item)
    {
        using var cmd = new SqlCommand("SELECT id, status FROM ledger_entries WHERE item = @item");
        return !string.IsNullOrEmpty(item);
    }
}
`
  );
}

async function runRustEngineContractTests(): Promise<void> {
  if (!fs.existsSync(RUST_CE_BIN)) {
    console.log(`[SKIP] Rust ce binary not found at ${RUST_CE_BIN}`);
    return;
  }

  console.log(`Running VS Code Extension TypeScript contract E2E against Rust engine: ${RUST_CE_BIN}`);
  activeConfigExecutablePath = RUST_CE_BIN;

  const tempWs = fs.mkdtempSync(path.join(os.tmpdir(), 'ce_ext_rust_e2e_'));
  createSampleSolution(tempWs);

  const logs: string[] = [];
  const mockChannel: any = {
    appendLine: (line: string) => logs.push(line),
    show: () => {},
    dispose: () => {},
  };
  const mockContext: any = {
    extensionPath: path.resolve(__dirname, '..', '..'),
    globalStorageUri: { fsPath: path.join(tempWs, '.global-storage') },
    extension: { packageJSON: { version: '2.0.0' } },
    subscriptions: [],
  };

  const pm = new ProcessManager(mockChannel, mockContext);
  const transport = ServerTransport.initialize(pm, () => tempWs, mockChannel);
  const supervisor = EngineSupervisor.initialize(pm, transport, () => tempWs, mockChannel, mockChannel);
  const broker = HostRpcBroker.initialize(supervisor, mockChannel);
  const gateMgr = GateStateManager.initialize(transport, () => tempWs, mockChannel);
  const treeProvider = new CodeExplorerTreeDataProvider(pm, () => tempWs, mockChannel, gateMgr, transport);

  try {
    // 1. Pre-init TreeProvider & ProcessManager.hasWorkspace
    assert.strictEqual(pm.hasWorkspace(tempWs), false, 'hasWorkspace must be false before ce init');
    const preInitItems = await treeProvider.getChildren();
    assert.ok(preInitItems.some((i) => i.itemType === 'init-action'), 'Sidebar must show Initialize & Scan action before init');

    // 2. Real CLI lifecycle via ProcessManager.runCliCommand (`init`, `index`, `intent`, `model`)
    await pm.runCliCommand(tempWs, ['init']);
    assert.strictEqual(pm.hasWorkspace(tempWs), true, 'hasWorkspace(.ce/graph.db) must be true after Rust ce init');

    await pm.runCliCommand(tempWs, ['index']);
    await pm.runCliCommand(tempWs, ['intent', '--domains-only']);
    await pm.runCliCommand(tempWs, ['intent', '--reset-errors']);
    await pm.runCliCommand(tempWs, ['intent', '--clear']);
    await pm.runCliCommand(tempWs, ['intent', '--stop']);
    await pm.runCliCommand(tempWs, ['model', 'download']);

    // 3. Real MCP stdio registration contract (`ce mcp -q` with WORKSPACE_ROOT)
    const mcpPayload = buildMcpEntryPayload({ command: RUST_CE_BIN, args: [] }, 'vscode');
    assert.deepStrictEqual(mcpPayload.args, ['mcp', '-q']);
    const mcpReply = await new Promise<any>((resolve, reject) => {
      const proc = cp.spawn(RUST_CE_BIN, ['mcp', '-q'], {
        cwd: os.tmpdir(),
        env: { ...process.env, WORKSPACE_ROOT: tempWs },
        stdio: ['pipe', 'pipe', 'pipe'],
      });
      let out = '';
      proc.stdout.on('data', (d) => {
        out += String(d);
        const lines = out.split(/\r?\n/).filter(Boolean);
        if (lines.length >= 2) {
          proc.kill();
          resolve(lines.map((l) => JSON.parse(l)));
        }
      });
      proc.on('error', reject);
      proc.stdin.write(
        JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'initialize', params: { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'vscode-test', version: '1.0' } } }) +
          '\n' +
          JSON.stringify({ jsonrpc: '2.0', id: 2, method: 'tools/call', params: { name: 'get_architecture_map', arguments: {} } }) +
          '\n'
      );
    });
    assert.strictEqual(mcpReply[0].id, 1);
    assert.strictEqual(mcpReply[1].id, 2);
    assert.ok(!mcpReply[1].result.isError, `MCP get_architecture_map failed: ${JSON.stringify(mcpReply[1])}`);

    // 4. Server startup + SemVer v2.0.0 PID stability check (no restart loop on 1.109.7 vs 2.0.0!)
    const info1 = await supervisor.ensureReady(tempWs);
    assert.strictEqual(info1.status, 'ready');
    assert.ok(info1.version?.startsWith('2.'), `Expected Rust v2.x server version, got ${info1.version}`);
    const info2 = await pm.ensureServerStarted(tempWs);
    assert.strictEqual(info2.port, info1.port, 'ensureServerStarted must reuse active v2.0.0 server without restarting');

    // 5. Real WebviewRpcClient <-> HostRpcBroker diagram projections -> parsed through real UniversalGraphMap!
    const hostListeners = new Set<(msg: any) => void>();
    const webviewListeners = new Set<(msg: any) => void>();
    const attachment = broker.attachWebview({
      postMessage: (msg: any) => {
        for (const l of Array.from(webviewListeners)) l(msg);
        return true;
      },
      onDidReceiveMessage: (listener: (e: any) => any) => {
        hostListeners.add(listener);
        return { dispose: () => hostListeners.delete(listener) };
      },
    });
    const rpcClient = new WebviewRpcClient({
      postMessage: (msg: any) => {
        for (const l of Array.from(hostListeners)) l(msg);
      },
      onMessage: (listener: (msg: any) => void) => {
        webviewListeners.add(listener);
        return () => webviewListeners.delete(listener);
      },
    });

    try {
      for (const viewType of ['domain', 'contexts', 'tiers', 'c1', 'c2', 'project-map', 'project-dependencies']) {
        const graphData: any = await rpcClient.fetchDiagram({
          viewType,
          query: { view: viewType, scope: 'Orders.Api', includeLibraries: 'true' },
        });
        assert.ok(Array.isArray(graphData.nodes) && graphData.nodes.length > 0, `Empty nodes on view ${viewType}`);
        assert.ok(Array.isArray(graphData.edges), `Missing edges array on view ${viewType}`);

        const parsed = parseUniversalGraph(graphData);
        const visible = computeUniversalVisibleGraph({ parsedGraph: parsed });
        assert.ok(visible.visibleNodes.length > 0, `UniversalGraphMap produced 0 visible nodes for view '${viewType}'`);
      }
    } finally {
      rpcClient.dispose();
      attachment.dispose();
    }

    // Clustered domain view round-trip through UniversalGraphMap
    const clusteredGraph = await transport.get<any>('/api/view?view=domain&includeLibraries=true&clustered=true');
    assert.strictEqual(clusteredGraph.metadata.isClustered, 'true');
    const parsedClustered = parseUniversalGraph(clusteredGraph);
    const visClustered = computeUniversalVisibleGraph({ parsedGraph: parsedClustered });
    assert.ok(visClustered.visibleNodes.length >= 1, 'Clustered DomainMap must parse cleanly');

    // 6. OntologyExplorerView & ontologyModel live verification
    const ontologyRes = await transport.get<any>('/api/ontology');
    assert.ok(ontologyRes.schema && Array.isArray(ontologyRes.schema.nodes) && ontologyRes.schema.nodes.length > 20);
    assert.ok(ontologyRes.workspace && ontologyRes.workspace.totalNodes > 10);
    const hierarchies = getOntologyHierarchies(ontologyRes.schema);
    const expanded = getDefaultExpandedHierarchies(ontologyRes.schema);
    const resolvedVis = resolveHierarchyVisibility(ontologyRes.schema, ontologyRes.schema.nodes, expanded);
    assert.ok(hierarchies.length > 0 && resolvedVis.visibleNodes.length > 20);

    // 7. NodeGridView, Usages Drawer, DomainInspector Evidence, and Mermaid plain-text endpoints
    const nodesPage = await transport.get<any>('/api/nodes?kind=Function&offset=0&limit=10&search=Order');
    assert.strictEqual(nodesPage.kind, 'Function');
    assert.ok(nodesPage.total >= 1 && typeof nodesPage.nodes[0].id === 'string' && typeof nodesPage.nodes[0].kind === 'string');

    const usagesRes = await transport.get<any>('/api/nodes/usages?id=ValidatePayment');
    assert.strictEqual(usagesRes.targetName, 'ValidatePayment');
    assert.ok(Array.isArray(usagesRes.usages) && usagesRes.usages.length >= 1);

    const edgeEv = await transport.get<any>(
      '/api/architecture/edge-evidence?sourceIds=Orders.Api&sourceIds=service:orders.api&targetIds=Billing.Core'
    );
    assert.ok(Array.isArray(edgeEv.items) && edgeEv.items.length >= 1 && typeof edgeEv.items[0].lineStart === 'number');

    const nodeEv = await transport.get<any>('/api/architecture/node-evidence?ids=Orders.Api');
    assert.ok(Array.isArray(nodeEv.items) && nodeEv.items.length >= 2);

    const dbEv = await transport.get<any>('/api/database/evidence?id=orders');
    assert.ok(Array.isArray(dbEv.items) && dbEv.items.length >= 1);

    const mermaidRes = await fetch(`${info1.httpUrl}/api/diagram?type=architecture&format=mermaid`);
    assert.strictEqual(mermaidRes.status, 200);
    const mermaidText = await mermaidRes.text();
    assert.ok(mermaidText.startsWith('flowchart '), `MermaidDiagramView expects raw flowchart text, got: ${mermaidText.slice(0, 80)}`);

    // 8. Full GateStateManager lifecycle (`loadSuite` -> `initStarterGates` -> `saveGate` -> `testGateQuery` -> `evaluateSuite` -> `ratchetSuite`)
    const initialSuite = await gateMgr.loadSuite(true);
    assert.strictEqual(initialSuite?.totalGates, 0, 'uninitialized workspace must report 0 gates');

    const initGatesRes = await gateMgr.initStarterGates(false);
    assert.strictEqual(initGatesRes.success, true);
    assert.ok(
      (gateMgr.getSuite()?.totalGates ?? 0) >= 55,
      'initStarterGates must populate >= 55 starter gates'
    );
    assert.ok(
      fs.existsSync(path.join(tempWs, '.ce', 'gates', 'example-gate.yaml.example')),
      'initStarterGates must write .ce/gates/example-gate.yaml.example'
    );
    assert.ok(
      gateMgr.getSuite()?.gates.every((g) => g.status === 'Pending'),
      'initStarterGates must leave gates Pending without running a full suite evaluation'
    );

    const saveRes = await gateMgr.saveGate({
      id: 'SIG-CUSTOM-TS-001',
      name: 'Audit CreateOrder',
      category: 'Architectural',
      platform: 'agnostic',
      scope: 'Method',
      dimension: 'Rules',
      severity: 'Error',
      message: 'Matched {fn.name}',
      query: "MATCH (fn:Function) WHERE fn.name CONTAINS 'CreateOrder' RETURN fn",
      ratchetEnabled: true,
    });
    assert.strictEqual(saveRes.success, true);
    assert.strictEqual(
      gateMgr.getSuite()?.gates.filter((g) => g.status !== 'Pending').length,
      1,
      'saveGate must only evaluate the saved gate, leaving all other gates Pending'
    );

    const testQueryRes = await gateMgr.testGateQuery(
      "MATCH (fn:Function) WHERE fn.name CONTAINS 'CreateOrder' RETURN fn",
      'SIG-CUSTOM-TS-001',
      undefined,
      'Matched {fn.name}'
    );
    assert.strictEqual(testQueryRes.success, true);
    assert.ok(testQueryRes.violationsCount >= 1);

    const eval1 = await gateMgr.evaluateSuite('SIG-CUSTOM-TS-001');
    const custom1 = eval1?.gates.find((g) => g.id === 'SIG-CUSTOM-TS-001');
    assert.strictEqual(custom1?.status, 'FailedNew');
    assert.strictEqual(
      eval1?.gates.filter((g) => g.status !== 'Pending').length,
      1,
      'evaluateSuite(gateId) must only evaluate the requested gate'
    );

    const ratchetRes = await gateMgr.ratchetSuite('SIG-CUSTOM-TS-001');
    assert.strictEqual(ratchetRes.success, true);
    assert.strictEqual(
      gateMgr.getSuite()?.gates.filter((g) => g.status !== 'Pending').length,
      1,
      'ratchetSuite(gateId) must only re-evaluate the ratcheted gate, never all gates'
    );

    const eval2 = await gateMgr.evaluateSuite('SIG-CUSTOM-TS-001');
    const custom2 = eval2?.gates.find((g) => g.id === 'SIG-CUSTOM-TS-001');
    assert.strictEqual(custom2?.status, 'PassedTolerated');
    assert.strictEqual(
      eval2?.gates.filter((g) => g.status !== 'Pending').length,
      1,
      're-evaluating single gate after ratchet must keep all other gates Pending'
    );

    // 9. Real CodeExplorerTreeDataProvider recursive sidebar expansion (5 root sections including Domains empty + populated states)
    clearDomainsFile(tempWs);
    treeProvider.refresh();
    const emptyDomRoots = await treeProvider.getChildren();
    assert.strictEqual(emptyDomRoots.length, 5, `Expected 5 sidebar root sections, got ${emptyDomRoots.length}`);
    assert.strictEqual(emptyDomRoots[0].itemType, 'root-domains');
    assert.strictEqual(emptyDomRoots[0].description, 'Not identified');
    const emptyDomChildren = await treeProvider.getChildren(emptyDomRoots[0]);
    assert.strictEqual(emptyDomChildren.length, 1);
    assert.strictEqual(emptyDomChildren[0].itemType, 'domain-identify-action');
    assert.strictEqual(emptyDomChildren[0].command?.command, 'codeExplorer.identifyDomains');

    // Verify full E2E Domain Identifier skeleton collection + normalization + tree drill-down against live Rust engine
    const liveSkeleton = await collectDomainSkeleton(transport, tempWs);
    const normalizedDomains = parseAndNormalizeDomainsResponse(
      JSON.stringify({
        domains: [
          {
            name: 'OrderCommerce',
            displayName: 'Order & Billing Commerce',
            description: 'Order creation and payment validation.',
            codicon: 'credit-card',
            projects: ['Orders.Api', 'Billing.Core'],
          },
        ],
      }),
      liveSkeleton,
      'test/e2e-model'
    );
    saveDomainsFile(tempWs, normalizedDomains);

    treeProvider.refresh();
    const rootSections = await treeProvider.getChildren();
    assert.strictEqual(rootSections.length, 5, `Expected 5 sidebar root sections, got ${rootSections.length}`);
    assert.strictEqual(rootSections[0].description, '1 domain');
    for (const section of rootSections) {
      const children = await treeProvider.getChildren(section);
      assert.ok(children.length >= 1, `Expected children under sidebar section ${section.label}`);
      for (const child of children.slice(0, 6)) {
        if (child.collapsibleState && child.collapsibleState > 0) {
          const grandChildren = await treeProvider.getChildren(child);
          for (const grand of grandChildren.slice(0, 3)) {
            if (grand.collapsibleState && grand.collapsibleState > 0) {
              await treeProvider.getChildren(grand);
            }
          }
        }
      }
    }

    // 10. Real App.tsx WebSocket flow (`HANDSHAKE` -> `GET_DEPENDENCIES` -> `SET_DOMAIN_OVERRIDE` -> `EXECUTE_CYPHER` -> `TRIGGER_SCAN`)
    const ws = await RawWsClient.connect(info1.wsUrl);
    try {
      ws.sendJson({ type: 'HANDSHAKE_REQUEST', requestId: 'hs_1', payload: { clientVersion: '2.0.0' } });
      const hs = await ws.recvJson();
      assert.strictEqual(hs.type, 'HANDSHAKE_RESPONSE');
      assert.strictEqual(hs.payload.isSchemaOutdated, false);

      ws.sendJson({ type: 'GET_DEPENDENCIES_REQUEST', requestId: 'req_dep_1', payload: { projectName: 'Orders.Api' } });
      const depResp = await ws.recvJson();
      assert.strictEqual(depResp.type, 'QUERY_RESPONSE');
      assert.strictEqual(depResp.payload.graph.metadata.graphType, 'flow');
      assert.ok(depResp.payload.graph.nodes.some((n: any) => n.properties?.column === 'center'));

      ws.sendJson({
        type: 'SET_DOMAIN_OVERRIDE_REQUEST',
        requestId: 'req_ov_1',
        payload: { serviceName: 'Orders.Api', domain: 'OrderFulfillment', context: 'Orders', removeOverride: false },
      });
      const ovResp = await ws.recvJson();
      assert.strictEqual(ovResp.type, 'DOMAIN_MUTATION_RESPONSE');
      assert.strictEqual(ovResp.payload.success, true);

      ws.sendJson({
        type: 'EXECUTE_CYPHER_REQUEST',
        requestId: 'req_cyp_1',
        payload: { query: 'MATCH (p:Project) RETURN p.name AS name ORDER BY name' },
      });
      const cypResp = await ws.recvJson();
      assert.strictEqual(cypResp.type, 'QUERY_RESPONSE');
      const parsedCypher = JSON.parse(cypResp.payload.rawJson);
      assert.strictEqual(parsedCypher.length, 2);

      ws.sendJson({ type: 'TRIGGER_SCAN_REQUEST', requestId: 'req_scan_ts', payload: { clear: false } });
      let sawStarting = false;
      let sawCompleted = false;
      while (!sawCompleted) {
        const frame = await ws.recvJson();
        if (frame.type === 'SCAN_PROGRESS_EVENT') {
          if (frame.payload.phase === 'Starting') sawStarting = true;
          if (frame.payload.phase === 'Completed') sawCompleted = true;
          if (frame.payload.phase === 'Failed') throw new Error(`Scan failed: ${frame.payload.currentFile}`);
        }
      }
      assert.ok(sawStarting && sawCompleted, 'App.tsx expects Starting -> Completed scan phase casing');
    } finally {
      ws.close();
    }

    console.log('✓ All VS Code Extension TypeScript contract E2E checks passed against Rust ce.exe!');
  } finally {
    gateMgr.dispose();
    broker.dispose();
    supervisor.dispose();
    transport.dispose();
    pm.dispose();
    try {
      fs.rmSync(tempWs, { recursive: true, force: true });
    } catch {}
  }
}

runRustEngineContractTests().catch((err) => {
  console.error('Rust engine contract E2E test failed:', err);
  process.exit(1);
});
