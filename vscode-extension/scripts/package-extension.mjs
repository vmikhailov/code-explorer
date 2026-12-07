import { spawnSync } from 'child_process';
import * as path from 'path';
import * as fs from 'fs';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const extensionRoot = path.resolve(__dirname, '..');
const repoRoot = path.resolve(extensionRoot, '..');
const distVsixDir = path.resolve(extensionRoot, 'dist-vsix');
const binDir = path.resolve(extensionRoot, 'bin');
const binStoreDir = path.resolve(extensionRoot, '.bin-cache');

const pkgJson = JSON.parse(fs.readFileSync(path.resolve(extensionRoot, 'package.json'), 'utf8'));
const version = pkgJson.version || '2.0.0';

export const TARGET_PLATFORMS = [
  { rid: 'win-x64', vsceTarget: 'win32-x64', rustTarget: 'x86_64-pc-windows-msvc', binName: 'ce.exe' },
  { rid: 'win-arm64', vsceTarget: 'win32-arm64', rustTarget: 'aarch64-pc-windows-msvc', binName: 'ce.exe' },
  { rid: 'linux-x64', vsceTarget: 'linux-x64', rustTarget: 'x86_64-unknown-linux-gnu', binName: 'ce' },
  { rid: 'linux-arm64', vsceTarget: 'linux-arm64', rustTarget: 'aarch64-unknown-linux-gnu', binName: 'ce' },
  { rid: 'osx-x64', vsceTarget: 'darwin-x64', rustTarget: 'x86_64-apple-darwin', binName: 'ce' },
  { rid: 'osx-arm64', vsceTarget: 'darwin-arm64', rustTarget: 'aarch64-apple-darwin', binName: 'ce' },
];

function detectCurrentTarget() {
  const { platform, arch } = process;
  let rid = 'linux-x64';
  if (platform === 'win32') rid = arch === 'arm64' ? 'win-arm64' : 'win-x64';
  else if (platform === 'darwin') rid = arch === 'arm64' ? 'osx-arm64' : 'osx-x64';
  else if (platform === 'linux') rid = arch === 'arm64' ? 'linux-arm64' : 'linux-x64';
  return TARGET_PLATFORMS.find((t) => t.rid === rid) || TARGET_PLATFORMS[0];
}

const args = process.argv.slice(2);
const isAll = args.includes('--all') || args.includes('--bundled-all');
const targetArg = args.find((a) => a.startsWith('--target='));
const binArg = args.find((a) => a.startsWith('--bin='));
const binDirArg = args.find((a) => a.startsWith('--binaries-dir='));
const rebuildArg = args.includes('--rebuild');

fs.mkdirSync(distVsixDir, { recursive: true });
fs.mkdirSync(binStoreDir, { recursive: true });

// Sync CHANGELOG.md from repository root
const rootChangelog = path.resolve(repoRoot, 'CHANGELOG.md');
const localChangelog = path.resolve(extensionRoot, 'CHANGELOG.md');
if (fs.existsSync(rootChangelog)) {
  fs.copyFileSync(rootChangelog, localChangelog);
  console.log(`[package-extension] Synchronized CHANGELOG.md from repository root.`);
}

console.log(`[package-extension] Preparing CodeExplorer VS Code extension v${version}`);

// 1. Build extension & webview bundle (esbuild production)
console.log(`[package-extension] Bundling extension and webview via build.mjs...`);
const buildRes = spawnSync('node', ['build.mjs', '--production'], {
  cwd: extensionRoot,
  stdio: 'inherit',
  shell: true,
});
if (buildRes.status !== 0) {
  console.error('[package-extension] Extension bundle build failed.');
  process.exit(1);
}

function resolveBinaryForTarget(target) {
  // 1. Explicit `--bin=<path>` passed from CI for single-target packaging
  if (binArg) {
    const explicitBin = path.resolve(binArg.split('=')[1]);
    if (!fs.existsSync(explicitBin)) {
      console.error(`[package-extension] Explicit binary not found: ${explicitBin}`);
      process.exit(1);
    }
    return explicitBin;
  }

  // 2. Explicit `--binaries-dir=<dir>` containing `<rid>/<binName>` (CI matrix artifacts)
  if (binDirArg) {
    const dirRoot = path.resolve(binDirArg.split('=')[1]);
    const candidate = path.resolve(dirRoot, target.rid, target.binName);
    if (!fs.existsSync(candidate)) {
      console.error(`[package-extension] Expected prebuilt binary not found at ${candidate}`);
      process.exit(1);
    }
    return candidate;
  }

  const cachedBin = path.resolve(binStoreDir, target.rid, target.binName);
  const localBuildBin = path.resolve(binDir, target.rid, target.binName);
  const currentHostTarget = detectCurrentTarget();
  const cargoReleaseBin =
    target.rid === currentHostTarget.rid
      ? path.resolve(repoRoot, 'cli', 'target', 'release', target.binName)
      : path.resolve(repoRoot, 'cli', 'target', target.rustTarget, 'release', target.binName);

  if (!rebuildArg) {
    if (fs.existsSync(cargoReleaseBin)) {
      return cargoReleaseBin;
    }
    if (fs.existsSync(cachedBin)) {
      return cachedBin;
    }
    if (fs.existsSync(localBuildBin)) {
      return localBuildBin;
    }
  }

  console.log(`[package-extension] Building Rust binary for ${target.rid}...`);
  const compileRes = spawnSync(
    'node',
    ['scripts/build-extension-binaries.mjs', `--rid=${target.rid}`],
    {
      cwd: extensionRoot,
      stdio: 'inherit',
      shell: true,
    }
  );
  if (compileRes.status !== 0) {
    console.error(`[package-extension] Failed to compile binary for ${target.rid}`);
    process.exit(1);
  }

  const generated = path.resolve(binDir, target.rid, target.binName);
  if (!fs.existsSync(generated)) {
    console.error(`[package-extension] Expected binary not found at ${generated}`);
    process.exit(1);
  }
  fs.mkdirSync(path.dirname(cachedBin), { recursive: true });
  fs.copyFileSync(generated, cachedBin);
  return cachedBin;
}

function packagePlatform(target) {
  console.log(`\n======================================================`);
  console.log(`Packaging bundled platform VSIX: ${target.vsceTarget} (${target.rid})`);
  console.log(`======================================================`);

  const binSource = resolveBinaryForTarget(target);

  // Stage ONLY this platform's binary inside `vscode-extension/bin/<binName>`
  if (fs.existsSync(binDir)) {
    fs.rmSync(binDir, { recursive: true, force: true });
  }
  fs.mkdirSync(binDir, { recursive: true });

  const stagedBin = path.resolve(binDir, target.binName);
  fs.copyFileSync(binSource, stagedBin);

  if (target.binName === 'ce') {
    try {
      fs.chmodSync(stagedBin, 0o755);
    } catch {
      // Best effort on Windows hosts
    }
  }

  const vsixFileName = `code-explorer-${target.vsceTarget}-${version}.vsix`;
  const vsixOut = path.resolve(distVsixDir, vsixFileName);

  const vsceRes = spawnSync(
    'npx',
    [
      'vsce',
      'package',
      '--target',
      target.vsceTarget,
      '--no-dependencies',
      '-o',
      vsixOut,
    ],
    {
      cwd: extensionRoot,
      stdio: 'inherit',
      shell: true,
    }
  );

  if (vsceRes.status !== 0) {
    console.error(`[package-extension] Failed to package VSIX for ${target.vsceTarget}`);
    process.exit(1);
  }

  const stat = fs.statSync(vsixOut);
  const sizeMb = (stat.size / (1024 * 1024)).toFixed(2);
  console.log(`✓ Created: ${vsixFileName} (${sizeMb} MB)`);
}

if (isAll) {
  for (const target of TARGET_PLATFORMS) {
    packagePlatform(target);
  }
  // Restore current host platform binary in `bin/` for local F5 development
  const hostTarget = detectCurrentTarget();
  const hostBin = resolveBinaryForTarget(hostTarget);
  fs.rmSync(binDir, { recursive: true, force: true });
  fs.mkdirSync(binDir, { recursive: true });
  fs.copyFileSync(hostBin, path.resolve(binDir, hostTarget.binName));
} else if (targetArg) {
  const tName = targetArg.split('=')[1];
  const target = TARGET_PLATFORMS.find((t) => t.vsceTarget === tName || t.rid === tName);
  if (!target) {
    console.error(`Unknown target: ${tName}. Valid targets: ${TARGET_PLATFORMS.map((t) => t.vsceTarget).join(', ')}`);
    process.exit(1);
  }
  packagePlatform(target);
} else {
  packagePlatform(detectCurrentTarget());
}

console.log(`\n[package-extension] Packaging complete! Artifacts are in ${distVsixDir}`);
