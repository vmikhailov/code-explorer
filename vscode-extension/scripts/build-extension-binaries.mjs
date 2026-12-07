import { spawnSync } from 'child_process';
import * as path from 'path';
import * as fs from 'fs';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const extensionRoot = path.resolve(__dirname, '..');
const repoRoot = path.resolve(extensionRoot, '..');
const cargoManifestPath = path.resolve(repoRoot, 'cli', 'Cargo.toml');

export const TARGET_PLATFORMS = [
  { rid: 'win-x64', vsceTarget: 'win32-x64', rustTarget: 'x86_64-pc-windows-msvc', binName: 'ce.exe' },
  { rid: 'win-arm64', vsceTarget: 'win32-arm64', rustTarget: 'aarch64-pc-windows-msvc', binName: 'ce.exe' },
  { rid: 'linux-x64', vsceTarget: 'linux-x64', rustTarget: 'x86_64-unknown-linux-gnu', binName: 'ce' },
  { rid: 'linux-arm64', vsceTarget: 'linux-arm64', rustTarget: 'aarch64-unknown-linux-gnu', binName: 'ce' },
  { rid: 'osx-x64', vsceTarget: 'darwin-x64', rustTarget: 'x86_64-apple-darwin', binName: 'ce' },
  { rid: 'osx-arm64', vsceTarget: 'darwin-arm64', rustTarget: 'aarch64-apple-darwin', binName: 'ce' },
];

export function detectCurrentRid() {
  const { platform, arch } = process;
  if (platform === 'win32') return arch === 'arm64' ? 'win-arm64' : 'win-x64';
  if (platform === 'darwin') return arch === 'arm64' ? 'osx-arm64' : 'osx-x64';
  if (platform === 'linux') return arch === 'arm64' ? 'linux-arm64' : 'linux-x64';
  return 'linux-x64';
}

const args = process.argv.slice(2);
const ridArg = args.find((a) => a.startsWith('--rid='));
const targetArg = args.find((a) => a.startsWith('--target='));
const currentArg = args.includes('--current');
const flatArg = args.includes('--flat');

const currentRid = detectCurrentRid();
let selectedTargets = TARGET_PLATFORMS;

if (ridArg) {
  const rid = ridArg.split('=')[1];
  selectedTargets = TARGET_PLATFORMS.filter((t) => t.rid === rid);
  if (selectedTargets.length === 0) {
    console.error(`Unknown RID: ${rid}. Available RIDs: ${TARGET_PLATFORMS.map((t) => t.rid).join(', ')}`);
    process.exit(1);
  }
} else if (targetArg) {
  const target = targetArg.split('=')[1];
  selectedTargets = TARGET_PLATFORMS.filter((t) => t.vsceTarget === target);
  if (selectedTargets.length === 0) {
    console.error(`Unknown target: ${target}. Available targets: ${TARGET_PLATFORMS.map((t) => t.vsceTarget).join(', ')}`);
    process.exit(1);
  }
} else if (currentArg || !args.includes('--all')) {
  selectedTargets = TARGET_PLATFORMS.filter((t) => t.rid === currentRid);
}

console.log(`[build-binaries] Building native Rust 'ce' binaries for: ${selectedTargets.map((t) => t.rid).join(', ')}`);

for (const target of selectedTargets) {
  const isHostNative = target.rid === currentRid;
  const cargoArgs = ['build', '--release', '--manifest-path', cargoManifestPath, '-p', 'ce-cli'];
  if (!isHostNative) {
    cargoArgs.push('--target', target.rustTarget);
  }

  console.log(`\n========================================`);
  console.log(`Building ${target.rid} (${target.rustTarget})`);
  console.log(`cargo ${cargoArgs.join(' ')}`);
  console.log(`========================================`);

  const result = spawnSync('cargo', cargoArgs, {
    cwd: repoRoot,
    stdio: 'inherit',
  });

  if (result.status !== 0) {
    console.error(`[build-binaries] Failed to build ${target.rid} (exit code ${result.status})`);
    process.exit(result.status || 1);
  }

  const builtBin = isHostNative
    ? path.resolve(repoRoot, 'cli', 'target', 'release', target.binName)
    : path.resolve(repoRoot, 'cli', 'target', target.rustTarget, 'release', target.binName);

  if (!fs.existsSync(builtBin)) {
    console.error(`[build-binaries] Built binary not found at ${builtBin}`);
    process.exit(1);
  }

  const outDir = flatArg
    ? path.resolve(extensionRoot, 'bin')
    : path.resolve(extensionRoot, 'bin', target.rid);
  fs.mkdirSync(outDir, { recursive: true });
  const destBin = path.resolve(outDir, target.binName);
  fs.copyFileSync(builtBin, destBin);

  if (target.binName === 'ce') {
    try {
      fs.chmodSync(destBin, 0o755);
    } catch {
      // Best effort on Windows hosts
    }
  }

  console.log(`✓ Staged ${target.binName} -> ${destBin}`);
}
