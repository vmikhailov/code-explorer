import * as vscode from 'vscode';
import * as cp from 'child_process';
import * as path from 'path';
import * as fs from 'fs';
import * as readline from 'readline';
import {
  BinaryManager,
  getExecutableName,
  ensureExecutablePermissions,
} from './binaryManager';
import { isFatalEngineExit } from './engine/engineLifecycleFsm';

export interface ServerInfo {
  status: string;
  port: number;
  wsUrl: string;
  httpUrl: string;
  workspace: string;
  version?: string;
}

export interface ServerStartOptions {
  port?: number;
  idleTimeout?: number;
}

const CONFIG_SECTION_CODE_EXPLORER = 'codeExplorer';
const CONFIG_KEY_EXECUTABLE_PATH = 'executablePath';
const STREAM_EVENT_LINE = 'line';
const PROC_EVENT_ERROR = 'error';
const PROC_EVENT_EXIT = 'exit';

export class ProcessManager implements vscode.Disposable {
  private serverProcess: cp.ChildProcess | null = null;
  private serverInfo: ServerInfo | null = null;
  private startPromise: Promise<ServerInfo> | null = null;
  private outputChannel: vscode.OutputChannel;
  private binaryManager?: BinaryManager;
  private isStoppingIntentionally = false;

  private _onDidServerStart = new vscode.EventEmitter<ServerInfo>();
  public readonly onDidServerStart = this._onDidServerStart.event;

  private _onDidServerStop = new vscode.EventEmitter<void>();
  public readonly onDidServerStop = this._onDidServerStop.event;

  private _onDidUnexpectedExit = new vscode.EventEmitter<{ code: number | null; signal: string | null }>();
  public readonly onDidUnexpectedExit = this._onDidUnexpectedExit.event;

  constructor(outputChannel: vscode.OutputChannel, context?: vscode.ExtensionContext) {
    this.outputChannel = outputChannel;
    if (context) {
      this.binaryManager = new BinaryManager(outputChannel, context);
    }
  }

  setContext(context: vscode.ExtensionContext) {
    if (!this.binaryManager) {
      this.binaryManager = new BinaryManager(this.outputChannel, context);
    } else {
      this.binaryManager.setContext(context);
    }
  }

  getBinaryManager(): BinaryManager | undefined {
    return this.binaryManager;
  }

  private cachedExecutable: { command: string; args: string[] } | null = null;
  private findExecutablePromise: Promise<{ command: string; args: string[] } | null> | null = null;

  public getServerInfo(): ServerInfo | null {
    if (this.serverInfo && this.serverProcess && !this.serverProcess.killed) {
      return this.serverInfo;
    }
    return null;
  }

  public isStarting(): boolean {
    return this.startPromise !== null;
  }

  /**
   * Checks if .ce directory and database exists in the workspace.
   */
  hasWorkspace(workspaceRoot?: string): boolean {
    if (!workspaceRoot) return false;
    try {
      const ceDir = path.join(workspaceRoot, '.ce');
      return fs.existsSync(ceDir);
    } catch {
      return false;
    }
  }

  /**
   * Executes a one-off CLI command like `ce init` or `ce index`.
   */
  async runCliCommand(
    workspaceRoot: string,
    cliArgs: string[],
    onLine?: (line: string) => void
  ): Promise<void> {
    if (!workspaceRoot) {
      throw new Error('No workspace folder is currently open.');
    }
    const config = vscode.workspace.getConfiguration('codeExplorer');
    const customPath = config.get<string>('executablePath', '');
    const executable = await this.findExecutable(workspaceRoot, customPath);
    if (!executable) {
      throw new Error(
        'Bundled CodeExplorer (ce) binary not found inside the extension. Reinstall the extension or configure "codeExplorer.executablePath".'
      );
    }

    const fullArgs = [...executable.args, ...cliArgs];
    this.outputChannel.appendLine(`[CLI] Running: ${executable.command} ${fullArgs.join(' ')}`);

    return new Promise<void>((resolve, reject) => {
      const isBatch =
        process.platform === 'win32' &&
        (executable.command.toLowerCase().endsWith('.cmd') || executable.command.toLowerCase().endsWith('.bat'));
      const child = cp.spawn(executable.command, fullArgs, {
        cwd: workspaceRoot,
        env: { ...process.env },
        windowsHide: true,
        shell: isBatch,
      });

      if (child.stdout) {
        const rl = readline.createInterface({ input: child.stdout });
        rl.on('line', (line) => {
          if (line.trim()) {
            this.outputChannel.appendLine(`[ce] ${line}`);
          }
          onLine?.(line);
        });
      }

      if (child.stderr) {
        const rl = readline.createInterface({ input: child.stderr });
        rl.on('line', (line) => {
          if (line.trim()) {
            this.outputChannel.appendLine(`[ce] ${line}`);
          }
        });
      }

      child.on('error', (err) => {
        this.outputChannel.appendLine(`[CLI Error] ${err.message}`);
        reject(err);
      });

      child.on('exit', (code) => {
        if (code === 0) {
          resolve();
        } else {
          reject(new Error(`Command exited with code ${code}`));
        }
      });
    });
  }

  /**
   * Returns existing or newly started server info for the given workspace.
   */
  async ensureServerStarted(workspaceRoot?: string, options?: ServerStartOptions): Promise<ServerInfo> {
    if (!workspaceRoot) {
      throw new Error('No workspace folder is currently open.');
    }

    if (this.serverInfo && this.serverProcess && !this.serverProcess.killed) {
      return this.serverInfo;
    }

    if (this.startPromise) {
      return this.startPromise;
    }

    this.startPromise = this.startServer(workspaceRoot, options);
    try {
      this.serverInfo = await this.startPromise;
      return this.serverInfo;
    } finally {
      this.startPromise = null;
    }
  }

  /**
   * Spawns `ce serve` with the specified or configured port and resolves when the ready handshake is received.
   */
  private async startServer(workspaceRoot: string, options?: ServerStartOptions): Promise<ServerInfo> {
    const config = vscode.workspace.getConfiguration(CONFIG_SECTION_CODE_EXPLORER);
    const customPath = config.get<string>(CONFIG_KEY_EXECUTABLE_PATH, '');
    const targetPort = options?.port ?? config.get<number>('serverPort') ?? 0;
    const idleTimeout = options?.idleTimeout ?? config.get<number>('idleTimeout') ?? 0;

    this.outputChannel.appendLine(`[ProcessManager] Preparing CodeExplorer server for workspace: ${workspaceRoot}`);
    const executable = await this.findExecutable(workspaceRoot, customPath);
    if (!executable) {
      this.outputChannel.appendLine('[ProcessManager] Error: Bundled CodeExplorer executable could not be found.');
      throw new Error(
        'Bundled CodeExplorer (ce) binary not found inside the extension. Reinstall the extension or specify "codeExplorer.executablePath" in settings.'
      );
    }

    const serverArgs = [
      ...executable.args,
      'serve',
      '--root',
      workspaceRoot,
      '--port',
      (targetPort ?? 0).toString(),
      '--idle-timeout',
      (idleTimeout ?? 0).toString(),
    ];

    this.outputChannel.appendLine(
      `[ProcessManager] Spawning: ${executable.command} ${serverArgs.join(' ')} (CWD: ${workspaceRoot})`
    );

    return new Promise<ServerInfo>((resolve, reject) => {
      let isReady = false;
      this.isStoppingIntentionally = false;
      const isBatch =
        process.platform === 'win32' &&
        (executable.command.toLowerCase().endsWith('.cmd') || executable.command.toLowerCase().endsWith('.bat'));
      const child = cp.spawn(executable.command, serverArgs, {
        cwd: workspaceRoot,
        env: { ...process.env },
        windowsHide: true,
        shell: isBatch,
      });

      this.serverProcess = child;
      this.outputChannel.appendLine(`[ProcessManager] Server process spawned with PID: ${child.pid}`);

      const timeout = setTimeout(() => {
        if (!isReady) {
          child.kill();
          reject(new Error('Timed out waiting for CodeExplorer server ready handshake.'));
        }
      }, 60000);

      // Read stdout line-by-line to capture the ready JSON handshake
      if (child.stdout) {
        const rl = readline.createInterface({ input: child.stdout });
        rl.on(STREAM_EVENT_LINE, (line) => {
          if (line.trim()) {
            this.outputChannel.appendLine(`[ce] ${line}`);
          }
          if (!isReady && line.trim().startsWith('{')) {
            try {
              const data = JSON.parse(line.trim());
              if (data.status === 'ready' && data.wsUrl) {
                isReady = true;
                clearTimeout(timeout);
                this.serverInfo = data as ServerInfo;
                this.outputChannel.appendLine(`[Server] Ready at ${data.wsUrl} (HTTP ${data.httpUrl})`);
                this._onDidServerStart.fire(this.serverInfo);
                resolve(this.serverInfo);
              }
            } catch {
              // Not a JSON line, continue waiting
            }
          }
        });
      }

      const stderrChunks: string[] = [];
      if (child.stderr) {
        const rlErr = readline.createInterface({ input: child.stderr });
        rlErr.on(STREAM_EVENT_LINE, (line) => {
          stderrChunks.push(line + '\n');
          if (line.trim()) {
            this.outputChannel.appendLine(`[ce] ${line}`);
          }
        });
      }

      child.on(PROC_EVENT_ERROR, (err) => {
        this.outputChannel.appendLine(`[Server Error] Failed to spawn process: ${err.message}`);
        clearTimeout(timeout);
        if (!isReady) {
          const report = diagnoseProcessExit(null, null, err.message, executable.command, serverArgs, workspaceRoot);
          this.outputChannel.appendLine('\n' + report.fullReport + '\n');
          const detailedError: ErrorWithDiagnostics = new Error(
            `${report.title}\n${report.summary}\n\nSuggested Action:\n${report.suggestion}\n\n${report.fullReport}`
          );
          detailedError.diagnosticReport = report;
          detailedError.exitCode = null;
          detailedError.stderr = err.message;
          detailedError.isFatal = report.isFatal;
          reject(detailedError);
        }
      });

      child.on(PROC_EVENT_EXIT, (code, signal) => {
        const wasIntentional = this.isStoppingIntentionally;
        this.outputChannel.appendLine(`[Server] Process exited with code ${code}, signal ${signal}`);
        if (this.serverProcess === child) {
          this.serverProcess = null;
          this.serverInfo = null;
        }
        this._onDidServerStop.fire();
        if (!isReady) {
          clearTimeout(timeout);
          const rawStderr = stderrChunks.join('');
          const report = diagnoseProcessExit(code, signal, rawStderr, executable.command, serverArgs, workspaceRoot);
          this.outputChannel.appendLine('\n' + report.fullReport + '\n');
          const detailedError: ErrorWithDiagnostics = new Error(
            `${report.title}\n${report.summary}\n\nSuggested Action:\n${report.suggestion}\n\n${report.fullReport}`
          );
          detailedError.diagnosticReport = report;
          detailedError.exitCode = code;
          detailedError.signal = signal;
          detailedError.stderr = rawStderr;
          detailedError.isFatal = report.isFatal;
          reject(detailedError);
        } else if (!wasIntentional) {
          this._onDidUnexpectedExit.fire({ code, signal });
        }
      });
    });
  }

  private static readonly CONFIG_SECTION = 'codeExplorer';
  private static readonly SETTING_EXECUTABLE_PATH = 'executablePath';
  private static readonly DEFAULT_BIN_NAME = 'ce';
  private static readonly BIN_SUBDIR = 'bin';
  private static readonly TASKKILL_CMD = 'taskkill';

  /**
   * Synchronously resolves an available CodeExplorer native executable.
   */
  public resolveInstalledExecutableSync(workspaceRoot?: string): { command: string; args: string[] } | null {
    if (this.cachedExecutable) {
      return this.cachedExecutable;
    }

    const config = vscode.workspace.getConfiguration(ProcessManager.CONFIG_SECTION);
    const customPath = config.get<string>(ProcessManager.SETTING_EXECUTABLE_PATH, '')?.trim() || process.env.CE_EXECUTABLE?.trim();
    if (customPath) {
      const resolved = path.isAbsolute(customPath)
        ? customPath
        : (workspaceRoot ? path.resolve(workspaceRoot, customPath) : path.resolve(customPath));
      if (fs.existsSync(resolved)) {
        return { command: resolved, args: [] };
      }
    }

    const bestInstalled = this.binaryManager?.getBestInstalledEngine(workspaceRoot) || null;
    if (bestInstalled) {
      return { command: bestInstalled.command, args: bestInstalled.args };
    }

    return null;
  }

  /**
   * Resolves the bundled or configured CodeExplorer native executable.
   */
  public async resolveExecutable(workspaceRoot?: string): Promise<{ command: string; args: string[] } | null> {
    const config = vscode.workspace.getConfiguration(ProcessManager.CONFIG_SECTION);
    const customPath = config.get<string>(ProcessManager.SETTING_EXECUTABLE_PATH, '');
    return this.findExecutable(workspaceRoot, customPath);
  }

  private async findExecutable(
    workspaceRoot?: string,
    customPath?: string
  ): Promise<{ command: string; args: string[] } | null> {
    if (this.cachedExecutable) {
      return this.cachedExecutable;
    }

    if (this.findExecutablePromise) {
      return this.findExecutablePromise;
    }

    const promise = this.findExecutableCore(workspaceRoot, customPath);
    this.findExecutablePromise = promise;
    try {
      return await promise;
    } finally {
      if (this.findExecutablePromise === promise) {
        this.findExecutablePromise = null;
      }
    }
  }

  private async findExecutableCore(
    workspaceRoot?: string,
    customPath?: string
  ): Promise<{ command: string; args: string[] } | null> {
    if (this.cachedExecutable) {
      return this.cachedExecutable;
    }

    const setAndReturn = (res: { command: string; args: string[] } | null) => {
      if (res) {
        this.cachedExecutable = res;
      }
      return res;
    };

    // 1. Explicit path from user settings (codeExplorer.executablePath) or CE_EXECUTABLE
    const targetPath = customPath && customPath.trim().length > 0 ? customPath.trim() : process.env.CE_EXECUTABLE?.trim();
    if (targetPath) {
      const resolved = path.isAbsolute(targetPath)
        ? targetPath
        : (workspaceRoot ? path.resolve(workspaceRoot, targetPath) : path.resolve(targetPath));

      if (fs.existsSync(resolved)) {
        ensureExecutablePermissions(resolved);
        this.outputChannel.appendLine(
          `[ProcessManager] Using configured executable (${customPath ? 'settings' : 'CE_EXECUTABLE'}): ${resolved}`
        );
        return setAndReturn({ command: resolved, args: [] });
      }
    }

    // 2. Bundled VSIX binary (`<extensionRoot>/bin/ce[.exe]`) via BinaryManager
    if (this.binaryManager) {
      const resolved = await this.binaryManager.resolveEngine(workspaceRoot);
      if (resolved && fs.existsSync(resolved.command)) {
        return setAndReturn(resolved);
      }
    }

    // 3. Direct relative lookup inside extension bundle (`<extensionRoot>/bin/ce[.exe]`)
    const binName = getExecutableName(ProcessManager.DEFAULT_BIN_NAME);
    const extensionRoot = this.binaryManager?.getExtensionRoot() || path.resolve(__dirname, '..');
    const bundledCandidate = path.resolve(extensionRoot, ProcessManager.BIN_SUBDIR, binName);
    if (fs.existsSync(bundledCandidate)) {
      ensureExecutablePermissions(bundledCandidate);
      this.outputChannel.appendLine(`[ProcessManager] Using bundled CodeExplorer binary: ${bundledCandidate}`);
      return setAndReturn({ command: bundledCandidate, args: [] });
    }

    this.outputChannel.appendLine(
      `[ProcessManager] Bundled CodeExplorer binary not found at: ${bundledCandidate}`
    );
    return null;
  }

  stopServer(): void {
    this.isStoppingIntentionally = true;
    if (this.serverProcess && !this.serverProcess.killed) {
      this.outputChannel.appendLine('[Server] Stopping CodeExplorer server process...');
      const proc = this.serverProcess;
      const pid = proc.pid;
      this.serverProcess = null;
      this.serverInfo = null;
      if (process.platform === 'win32' && pid) {
        // Non-blocking tree termination on Windows (never block Extension Host with spawnSync)
        cp.execFile(
          ProcessManager.TASKKILL_CMD,
          ['/F', '/T', '/PID', pid.toString()],
          { windowsHide: true },
          () => {
            try {
              proc.kill();
            } catch {
              // Best effort
            }
          }
        );
      } else {
        try {
          proc.kill();
        } catch {
          // Best effort
        }
      }
      this._onDidServerStop.fire();
    }
    this.cachedExecutable = null;
    this.findExecutablePromise = null;
  }

  async stopServerAsync(): Promise<void> {
    this.isStoppingIntentionally = true;
    const proc = this.serverProcess;
    if (!proc || proc.killed) {
      this.serverProcess = null;
      this.serverInfo = null;
      this.cachedExecutable = null;
      return;
    }

    this.outputChannel.appendLine('[Server] Stopping CodeExplorer server process...');
    const pid = proc.pid;
    this.serverProcess = null;
    this.serverInfo = null;
    this.cachedExecutable = null;

    await new Promise<void>((resolve) => {
      if (process.platform === 'win32' && pid) {
        cp.execFile(
          ProcessManager.TASKKILL_CMD,
          ['/F', '/T', '/PID', pid.toString()],
          { windowsHide: true },
          () => {
            try {
              proc.kill();
            } catch {
              // ignored: process already terminated by taskkill
            }
            resolve();
          }
        );
      } else {
        try {
          proc.kill();
        } catch {
          // ignored: process already terminated
        }
        resolve();
      }
    });
    this._onDidServerStop.fire();
  }

  dispose() {
    this.stopServer();
    this._onDidServerStart.dispose();
    this._onDidServerStop.dispose();
    this._onDidUnexpectedExit.dispose();
  }
}

export interface ProcessDiagnosticReport {
  title: string;
  category: string;
  summary: string;
  suggestion: string;
  fullReport: string;
  isFatal: boolean;
}

export interface ErrorWithDiagnostics extends Error {
  diagnosticReport?: ProcessDiagnosticReport;
  exitCode?: number | null;
  signal?: string | null;
  stderr?: string;
  isFatal?: boolean;
}

export function diagnoseProcessExit(
  code: number | null,
  signal: string | null,
  stderr: string,
  command: string,
  args: string[],
  workspaceRoot: string
): ProcessDiagnosticReport {
  const isPortConflict =
    stderr.includes('already in use') ||
    stderr.includes('EADDRINUSE') ||
    stderr.includes('Failed to bind to address');

  const isDbMissing =
    stderr.includes('Graph database not found') ||
    (stderr.includes('graph.db') && stderr.includes('not found'));

  const isOom = code === 137 || signal === 'SIGKILL';
  const isFatal = isFatalEngineExit(code, stderr);

  let title = 'CodeExplorer Server Process Failed';
  let category = 'Process Exit';
  let summary = `Process exited with code ${code ?? 'unknown'}${signal ? ` (signal: ${signal})` : ''}.`;
  let suggestion = 'Check Output Channel (CodeExplorer) for complete server logs.';

  if (isPortConflict) {
    title = 'Server Port Already In Use';
    category = 'Network / Port Conflict';
    summary = 'The listening port is already occupied by another application or instance.';
    suggestion = 'Set `codeExplorer.serverPort` to 0 in VS Code Settings to allocate an automatic free ephemeral port.';
  } else if (isDbMissing) {
    title = 'Graph Database Not Initialized';
    category = 'Database Missing';
    summary = 'No indexed graph database (.ce/graph.db) exists in this workspace.';
    suggestion = 'Run `ce scan` in the workspace root or trigger index from CodeExplorer command palette.';
  } else if (isOom) {
    title = 'Process Terminated by System (Out Of Memory)';
    category = 'Out Of Memory';
    summary = 'The server process was killed by the operating system due to memory constraints.';
    suggestion = 'Free up system memory or increase virtual memory allocation.';
  }

  const lines = [
    `[CodeExplorer Diagnostics]`,
    `Title: ${title}`,
    `Category: ${category}`,
    `Summary: ${summary}`,
    `Suggested Action: ${suggestion}`,
    `--------------------------------------------------`,
    `Command: ${command} ${args.join(' ')}`,
    `Workspace: ${workspaceRoot}`,
    `Exit Code: ${code} (hex: ${code !== null ? '0x' + (code >>> 0).toString(16).toUpperCase() : 'N/A'}), ` +
    `Signal: ${signal ?? 'none'}`,
    `--------------------------------------------------`,
    `Console stderr output:`,
    stderr.trim() ? stderr.trim() : '(no stderr output recorded)'
  ];

  return {
    title,
    category,
    summary,
    suggestion,
    fullReport: lines.join('\n'),
    isFatal,
  };
}

