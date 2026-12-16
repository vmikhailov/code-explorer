import * as fs from 'fs';
import * as path from 'path';

/**
 * Returns the binary executable name for the specified platform (e.g. 'ce.exe' on win32, 'ce' on POSIX).
 */
export function getExecutableName(
  baseName: string = 'ce',
  platform: NodeJS.Platform = process.platform
): string {
  return platform === 'win32' ? `${baseName}.exe` : baseName;
}

/**
 * Sets executable permissions (0o755) on Unix binaries.
 */
export function ensureExecutablePermissions(
  binPath: string,
  platform: NodeJS.Platform = process.platform
): void {
  if (platform !== 'win32' && fs.existsSync(binPath)) {
    try {
      fs.chmodSync(binPath, 0o755);
    } catch {
      // Ignore if chmod fails (e.g. read-only volume)
    }
  }
}

/**
 * Resolves all candidate paths for an executable command by searching directories in PATH.
 * Cross-platform: works without external utilities (which/where.exe), but falls back to them if needed.
 */
export function findInPath(
  commandName: string,
  envPath?: string,
  platform: NodeJS.Platform = process.platform
): string[] {
  const results: string[] = [];
  const rawPath = envPath !== undefined ? envPath : (process.env.PATH || process.env.Path || '');
  if (!rawPath) return results;

  const delimiter = platform === 'win32' ? ';' : ':';
  const dirs = rawPath
    .split(delimiter)
    .map((d) => d.trim().replace(/^"(.*)"$/, '$1'))
    .filter(Boolean);

  const extensions = platform === 'win32'
    ? (process.env.PATHEXT ? process.env.PATHEXT.split(';') : ['.EXE', '.CMD', '.BAT', '.COM'])
    : [''];

  for (const dir of dirs) {
    try {
      const hasExt = platform === 'win32' && extensions.some((ext) => commandName.toUpperCase().endsWith(ext.toUpperCase()));
      if (hasExt || platform !== 'win32') {
        const fullPath = path.join(dir, commandName);
        if (fs.existsSync(fullPath)) {
          if (platform === 'win32') {
            results.push(fullPath);
          } else {
            try {
              fs.accessSync(fullPath, fs.constants.X_OK);
              results.push(fullPath);
            } catch {
              // Not executable
            }
          }
        }
      } else {
        // Windows without extension: try appending extensions
        for (const ext of extensions) {
          const candidate = path.join(dir, `${commandName}${ext.toLowerCase()}`);
          if (fs.existsSync(candidate)) {
            results.push(candidate);
          }
          const upperCandidate = path.join(dir, `${commandName}${ext.toUpperCase()}`);
          if (upperCandidate !== candidate && fs.existsSync(upperCandidate)) {
            results.push(upperCandidate);
          }
        }
      }
    } catch {
      // Ignore directory access errors
    }
  }

  // Return unique results without blocking main thread via spawnSync
  return Array.from(new Set(results));
}
