import * as fs from 'fs';
import * as path from 'path';
import * as os from 'os';
import * as cp from 'child_process';
import { InstalledEngineCandidate, ProbeInstalledOptions } from './types';
import { cleanSemver, compareSemver } from './semver';
import { ensureExecutablePermissions, findInPath, getExecutableName } from './platform';

const EVT_DATA = 'data';
const EVT_ERROR = 'error';
const EVT_CLOSE = 'close';
const ENCODING_UTF8: BufferEncoding = 'utf8';
const BIN_CE = 'ce';
const MIN_SUPPORTED_ENGINE_VERSION = '2.0.0';

const sessionVersionCache = new Map<string, string>();
let sessionCandidatesCache: {
  cacheKey: string;
  candidates: InstalledEngineCandidate[];
} | null = null;

/**
 * Clears the in-memory session discovery cache (e.g. when executablePath settings change).
 */
export function clearEngineDiscoveryCache(): void {
  sessionVersionCache.clear();
  sessionCandidatesCache = null;
}

/**
 * Extracts a normalized SemVer string from command output, ignoring warning/log lines.
 */
export function extractVersionFromOutput(stdout?: string | null, stderr?: string | null): string | null {
  const parseLines = (text: string | null | undefined): string | null => {
    if (!text) return null;
    const lines = text.split(/\r?\n/).map((l) => l.trim()).filter(Boolean);
    for (let i = lines.length - 1; i >= 0; i--) {
      const line = lines[i];
      if (/^\s*(?:ce\s+|ce-)?v?\d+\.\d+(?:\.\d+)?/i.test(line)) {
        const cleaned = cleanSemver(line);
        if (cleaned) return cleaned;
      }
    }
    for (let i = lines.length - 1; i >= 0; i--) {
      const cleaned = cleanSemver(lines[i]);
      if (cleaned) return cleaned;
    }
    return null;
  };

  return parseLines(stdout) || parseLines(stderr);
}

function makeCommandCacheKey(cmd: string, args: string[]): string {
  return `${path.normalize(cmd).toLowerCase()}|${args.join(' ')}`;
}

/**
 * Non-blocking async version probe using `cp.execFile` (or `cp.spawn` for Windows .cmd/.bat shims).
 * Caches resolved versions in memory for the duration of the extension session.
 */
export function probeCommandVersionAsync(cmd: string, args: string[] = []): Promise<string | null> {
  const key = makeCommandCacheKey(cmd, args);
  const cached = sessionVersionCache.get(key);
  if (cached) {
    return Promise.resolve(cached);
  }

  return new Promise<string | null>((resolve) => {
    try {
      const isWin = process.platform === 'win32';
      const isBatch = isWin && (cmd.toLowerCase().endsWith('.cmd') || cmd.toLowerCase().endsWith('.bat'));
      const fullArgs = [...args, '--version'];

      if (isBatch) {
        const child = cp.spawn(cmd, fullArgs, {
          windowsHide: true,
          shell: true,
        });
        let stdout = '';
        let stderr = '';
        const timer = setTimeout(() => {
          try {
            child.kill();
          } catch {
            // ignored
          }
          resolve(null);
        }, 5000);

        child.stdout?.on(EVT_DATA, (d) => (stdout += String(d)));
        child.stderr?.on(EVT_DATA, (d) => (stderr += String(d)));
        child.on(EVT_ERROR, () => {
          clearTimeout(timer);
          resolve(null);
        });
        child.on(EVT_CLOSE, (code) => {
          clearTimeout(timer);
          if (code === 0) {
            const ver = extractVersionFromOutput(stdout, stderr);
            if (ver) {
              sessionVersionCache.set(key, ver);
            }
            resolve(ver);
          } else {
            resolve(null);
          }
        });
        return;
      }

      cp.execFile(
        cmd,
        fullArgs,
        { encoding: 'utf8', timeout: 5000, windowsHide: true },
        (err, stdout, stderr) => {
          if (!err) {
            const ver = extractVersionFromOutput(stdout, stderr);
            if (ver) {
              sessionVersionCache.set(key, ver);
            }
            resolve(ver);
          } else {
            resolve(null);
          }
        }
      );
    } catch {
      resolve(null);
    }
  });
}

/**
 * Synchronous non-blocking version lookup from session cache or adjacent version metadata files.
 * Never calls `cp.spawnSync`.
 */
export function probeCommandVersion(cmd: string, args: string[] = []): string | null {
  const key = makeCommandCacheKey(cmd, args);
  const cached = sessionVersionCache.get(key);
  if (cached) {
    return cached;
  }

  try {
    const dir = path.dirname(cmd);
    const verFile = path.join(dir, 'version.json');
    if (fs.existsSync(verFile)) {
      const verData = JSON.parse(fs.readFileSync(verFile, ENCODING_UTF8));
      if (verData?.version) {
        const cleaned = cleanSemver(String(verData.version));
        if (cleaned) {
          sessionVersionCache.set(key, cleaned);
          return cleaned;
        }
      }
    }
  } catch {
    // Ignore
  }

  return null;
}

function getStandardSystemCandidatePaths(home: string): string[] {
  const binName = getExecutableName(BIN_CE);
  const extra: string[] = [];
  if (process.platform === 'win32') {
    const localAppData = process.env.LOCALAPPDATA || path.join(home, 'AppData', 'Local');
    extra.push(path.join(localAppData, 'CodeExplorer', 'bin', binName));
  } else {
    extra.push(
      path.join(home, '.local', 'bin', binName),
      '/opt/homebrew/bin/ce',
      '/usr/local/bin/ce'
    );
  }
  return [...extra, ...findInPath(BIN_CE)];
}

/**
 * Asynchronously probes available native engine candidates across bundled VSIX, dev builds, and PATH.
 * Never performs network downloads.
 */
export async function probeAllInstalledEnginesAsync(
  options?: ProbeInstalledOptions
): Promise<InstalledEngineCandidate[]> {
  const envPath = process.env.CE_EXECUTABLE || '';
  const cacheKey = JSON.stringify({
    ws: options?.workspaceRoot || '',
    ext: options?.extensionRoot || '',
    custom: options?.customExecutablePath || envPath,
    home: options?.homedir || '',
  });

  if (
    sessionCandidatesCache &&
    sessionCandidatesCache.cacheKey === cacheKey &&
    sessionCandidatesCache.candidates.every((c) => fs.existsSync(c.command))
  ) {
    return sessionCandidatesCache.candidates;
  }

  const candidates: InstalledEngineCandidate[] = [];
  const seenCommands = new Set<string>();
  const binName = getExecutableName(BIN_CE);

  const addCandidate = (cand: InstalledEngineCandidate) => {
    const norm = path.normalize(cand.command).toLowerCase();
    const key = `${norm}|${cand.args.join(' ')}`;
    if (!seenCommands.has(key)) {
      seenCommands.add(key);
      candidates.push(cand);
    }
  };

  // 1. Explicit custom path (`codeExplorer.executablePath`) or `CE_EXECUTABLE`
  const customTarget = options?.customExecutablePath?.trim() || envPath.trim();
  if (customTarget) {
    try {
      const resolved = path.isAbsolute(customTarget)
        ? customTarget
        : options?.workspaceRoot
          ? path.resolve(options.workspaceRoot, customTarget)
          : path.resolve(customTarget);
      if (fs.existsSync(resolved)) {
        ensureExecutablePermissions(resolved);
        const ver = (await probeCommandVersionAsync(resolved)) || '2.0.0-custom';
        addCandidate({
          command: resolved,
          args: [],
          version: ver,
          source: 'custom',
        });
      }
    } catch {
      // Ignore
    }
  }

  // 2. Bundled platform-specific binary inside the installed VSIX (`<extensionRoot>/bin/ce[.exe]`)
  if (options?.extensionRoot) {
    try {
      const bundledBin = path.join(options.extensionRoot, 'bin', binName);
      if (fs.existsSync(bundledBin)) {
        ensureExecutablePermissions(bundledBin);
        const ver =
          probeCommandVersion(bundledBin) ||
          (await probeCommandVersionAsync(bundledBin));
        if (ver) {
          addCandidate({
            command: bundledBin,
            args: [],
            version: ver,
            source: 'bundled',
          });
        }
      }
    } catch {
      // Ignore
    }

    // 3. Monorepo Cargo release build (`../cli/target/release/ce[.exe]`) for local development / F5
    try {
      const devBin = path.resolve(options.extensionRoot, '..', 'cli', 'target', 'release', binName);
      if (fs.existsSync(devBin)) {
        ensureExecutablePermissions(devBin);
        const ver =
          probeCommandVersion(devBin) ||
          (await probeCommandVersionAsync(devBin));
        if (ver) {
          addCandidate({
            command: devBin,
            args: [],
            version: ver,
            source: 'dev-build',
          });
        }
      }
    } catch {
      // Ignore
    }
  }

  // 4. System PATH / standard install directories (`>= 2.0.0` only; rejects legacy v1 .dotnet/tools shims)
  try {
    const home = options?.homedir || os.homedir();
    for (const sysPath of getStandardSystemCandidatePaths(home)) {
      if (!fs.existsSync(sysPath)) continue;
      if (sysPath.toLowerCase().includes(`${path.sep}.dotnet${path.sep}tools${path.sep}`)) {
        continue;
      }
      const ver = await probeCommandVersionAsync(sysPath);
      if (ver && compareSemver(ver, MIN_SUPPORTED_ENGINE_VERSION) >= 0) {
        addCandidate({
          command: sysPath,
          args: [],
          version: ver,
          source: 'path',
        });
      }
    }
  } catch {
    // Ignore
  }

  sessionCandidatesCache = { cacheKey, candidates };
  return candidates;
}

/**
 * Synchronous non-blocking candidate lookup using session cache and filesystem checks (0 `spawnSync`).
 */
export function probeAllInstalledEngines(options?: ProbeInstalledOptions): InstalledEngineCandidate[] {
  if (
    sessionCandidatesCache &&
    sessionCandidatesCache.candidates.every((c) => fs.existsSync(c.command))
  ) {
    return sessionCandidatesCache.candidates;
  }

  const candidates: InstalledEngineCandidate[] = [];
  const binName = getExecutableName(BIN_CE);
  const envPath = process.env.CE_EXECUTABLE || '';
  const customTarget = options?.customExecutablePath?.trim() || envPath.trim();

  if (customTarget) {
    const resolved = path.isAbsolute(customTarget)
      ? customTarget
      : options?.workspaceRoot
        ? path.resolve(options.workspaceRoot, customTarget)
        : path.resolve(customTarget);
    if (fs.existsSync(resolved)) {
      candidates.push({
        command: resolved,
        args: [],
        version: probeCommandVersion(resolved) || '2.0.0-custom',
        source: 'custom',
      });
    }
  }

  if (options?.extensionRoot) {
    const bundledBin = path.join(options.extensionRoot, 'bin', binName);
    if (fs.existsSync(bundledBin)) {
      candidates.push({
        command: bundledBin,
        args: [],
        version: probeCommandVersion(bundledBin) || '2.0.0',
        source: 'bundled',
      });
    }

    const devBin = path.resolve(options.extensionRoot, '..', 'cli', 'target', 'release', binName);
    if (fs.existsSync(devBin)) {
      candidates.push({
        command: devBin,
        args: [],
        version: probeCommandVersion(devBin) || '2.0.0',
        source: 'dev-build',
      });
    }
  }

  return candidates;
}
