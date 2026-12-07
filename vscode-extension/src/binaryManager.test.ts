import test from 'node:test';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import {
  BinaryManager,
  resolveTargetAsset,
  matchesEnginePattern,
  compareSemver,
  getEngineConfigFromExtensionVersion,
  parseSemver,
  cleanSemver,
  isBuildDifferenceOnly,
  selectEngineExecutable,
  extractVersionFromOutput,
  getBestInstalledEngine,
  probeAllInstalledEngines,
  InstalledEngineCandidate,
  getExecutableName,
  findInPath,
  ensureExecutablePermissions,
  isNativeBinarySupported,
} from './binaryManager';

test('resolveTargetAsset: correctly resolves platform archives, binary names, and native binary availability', () => {
  const win64 = resolveTargetAsset('win32', 'x64');
  assert.equal(win64.archiveName, 'ce-win-x64.zip');
  assert.equal(win64.binName, 'ce.exe');
  assert.equal(win64.format, 'zip');
  assert.equal(win64.hasNativeBinary, true);
  assert.equal(isNativeBinarySupported('win32', 'x64'), true);

  const winArm = resolveTargetAsset('win32', 'arm64');
  assert.equal(winArm.archiveName, 'ce-win-arm64.zip');
  assert.equal(winArm.binName, 'ce.exe');
  assert.equal(winArm.format, 'zip');
  assert.equal(winArm.hasNativeBinary, true);
  assert.equal(isNativeBinarySupported('win32', 'arm64'), true);

  const linux64 = resolveTargetAsset('linux', 'x64');
  assert.equal(linux64.archiveName, 'ce-linux-x64.tar.gz');
  assert.equal(linux64.binName, 'ce');
  assert.equal(linux64.format, 'tar.gz');
  assert.equal(linux64.hasNativeBinary, true);
  assert.equal(isNativeBinarySupported('linux', 'x64'), true);

  const linuxArm = resolveTargetAsset('linux', 'arm64');
  assert.equal(linuxArm.archiveName, 'ce-linux-arm64.tar.gz');
  assert.equal(linuxArm.binName, 'ce');
  assert.equal(linuxArm.format, 'tar.gz');
  assert.equal(linuxArm.hasNativeBinary, true);
  assert.equal(isNativeBinarySupported('linux', 'arm64'), true);

  const osxArm = resolveTargetAsset('darwin', 'arm64');
  assert.equal(osxArm.archiveName, 'ce-osx-arm64.tar.gz');
  assert.equal(osxArm.binName, 'ce');
  assert.equal(osxArm.format, 'tar.gz');
  assert.equal(osxArm.hasNativeBinary, true);
  assert.equal(isNativeBinarySupported('darwin', 'arm64'), true);

  const osx64 = resolveTargetAsset('darwin', 'x64');
  assert.equal(osx64.archiveName, 'ce-osx-x64.tar.gz');
  assert.equal(osx64.binName, 'ce');
  assert.equal(osx64.format, 'tar.gz');
  assert.equal(osx64.hasNativeBinary, true);
  assert.equal(isNativeBinarySupported('darwin', 'x64'), true);
});

test('getEngineConfigFromExtensionVersion: derives ^major.minor.0 pattern dynamically from extension version', () => {
  const cfg = getEngineConfigFromExtensionVersion('2.4.9');
  assert.equal(cfg.pattern, '^2.4.0');
  assert.equal(cfg.fallback, '2.4.9');
});

test('parseSemver, cleanSemver, compareSemver, and matchesEnginePattern', () => {
  const p1 = parseSemver('ce 2.0.0+403774d8ab48e368e15ea6d5dc06106eb4a0e0c9');
  assert.ok(p1);
  assert.equal(p1.major, 2);
  assert.equal(p1.minor, 0);
  assert.equal(p1.patch, 0);
  assert.equal(cleanSemver('ce 2.0.0+403774d8ab48e368e15ea6d5dc06106eb4a0e0c9'), '2.0.0');

  assert.equal(extractVersionFromOutput('ce 2.0.0\n'), '2.0.0');
  assert.ok(isBuildDifferenceOnly('2.0.0+abc', '2.0.0+xyz'));
  assert.ok(matchesEnginePattern('2.0.3', '2.0.*'));
  assert.ok(matchesEnginePattern('2.1.0', '^2.0.0'));
  assert.ok(compareSemver('2.0.0', '1.110.0') > 0);
});

test('selectEngineExecutable: prioritizes custom > bundled > dev-build > path', () => {
  const customWins = selectEngineExecutable({
    customExecutable: { command: '/custom/ce', args: [] },
    bundledEngine: { command: '/ext/bin/ce', args: [], version: '2.0.0' },
    devBuildEngine: { command: '/repo/cli/target/release/ce', args: [], version: '2.0.0' },
  });
  assert.equal(customWins.source, 'custom');
  assert.equal(customWins.command, '/custom/ce');

  const bundledWins = selectEngineExecutable({
    bundledEngine: { command: '/ext/bin/ce', args: [], version: '2.0.0' },
    devBuildEngine: { command: '/repo/cli/target/release/ce', args: [], version: '2.0.0' },
    pathEngine: { command: '/usr/local/bin/ce', args: [], version: '2.0.0' },
  });
  assert.equal(bundledWins.source, 'bundled');
  assert.equal(bundledWins.command, '/ext/bin/ce');

  const devWins = selectEngineExecutable({
    devBuildEngine: { command: '/repo/cli/target/release/ce', args: [], version: '2.0.0' },
    pathEngine: { command: '/usr/local/bin/ce', args: [], version: '2.0.0' },
  });
  assert.equal(devWins.source, 'dev-build');
  assert.equal(devWins.command, '/repo/cli/target/release/ce');

  const pathFallback = selectEngineExecutable({
    pathEngine: { command: '/usr/local/bin/ce', args: [], version: '2.0.0' },
  });
  assert.equal(pathFallback.source, 'path');
  assert.equal(pathFallback.command, '/usr/local/bin/ce');

  const notFound = selectEngineExecutable({});
  assert.equal(notFound.source, 'not-found');
  assert.equal(notFound.command, '');
});

test('getBestInstalledEngine: prefers custom first, then bundled VSIX binary, then higher SemVer dev/path', () => {
  const candidates: InstalledEngineCandidate[] = [
    { command: '/usr/local/bin/ce', args: [], version: '2.1.0', source: 'path' },
    { command: '/ext/bin/ce', args: [], version: '2.0.0', source: 'bundled' },
    { command: '/repo/cli/target/release/ce', args: [], version: '2.0.0', source: 'dev-build' },
  ];

  const best = getBestInstalledEngine(candidates);
  assert.ok(best);
  assert.equal(best.source, 'bundled');
  assert.equal(best.command, '/ext/bin/ce');

  const withCustom: InstalledEngineCandidate[] = [
    ...candidates,
    { command: '/my/custom/ce', args: [], version: '2.0.0-custom', source: 'custom' },
  ];
  const customBest = getBestInstalledEngine(withCustom);
  assert.ok(customBest);
  assert.equal(customBest.source, 'custom');
  assert.equal(customBest.command, '/my/custom/ce');

  assert.equal(getBestInstalledEngine([]), null);
});

test('probeAllInstalledEngines: discovers bundled binary inside extensionRoot/bin without spawning processes', () => {
  const tempExt = fs.mkdtempSync(path.join(os.tmpdir(), 'ce-bundled-ext-'));
  try {
    const binDir = path.join(tempExt, 'bin');
    fs.mkdirSync(binDir, { recursive: true });
    const fakeBin = path.join(binDir, getExecutableName('ce'));
    fs.writeFileSync(fakeBin, 'stub');

    const discovered = probeAllInstalledEngines({ extensionRoot: tempExt });
    assert.ok(discovered.some((c) => c.source === 'bundled' && c.command === fakeBin));
  } finally {
    fs.rmSync(tempExt, { recursive: true, force: true });
  }
});

test('getExecutableName, findInPath, and ensureExecutablePermissions', () => {
  assert.equal(getExecutableName('ce', 'win32'), 'ce.exe');
  assert.equal(getExecutableName('ce', 'darwin'), 'ce');
  assert.equal(getExecutableName('ce', 'linux'), 'ce');

  assert.deepEqual(findInPath('nonexistent-binary-12345', '/bin:/usr/bin', 'linux'), []);
  assert.deepEqual(findInPath('nonexistent-binary-12345', 'C:\\Windows', 'win32'), []);

  assert.doesNotThrow(() => {
    ensureExecutablePermissions('/nonexistent/path/ce', 'linux');
    ensureExecutablePermissions('C:\\nonexistent\\ce.exe', 'win32');
  });
});

test('BinaryManager.resolveEngine: coalesces concurrent calls into a single in-flight resolution', async () => {
  const logs: string[] = [];
  const fakeChannel: any = {
    appendLine: (line: string) => logs.push(line),
  };
  const manager = new BinaryManager(fakeChannel);
  let coreInvocations = 0;

  (manager as any).resolveEngineCore = async () => {
    coreInvocations++;
    await new Promise((r) => setTimeout(r, 40));
    return {
      command: '/ext/bin/ce',
      args: [],
    };
  };

  const [res1, res2, res3] = await Promise.all([
    manager.resolveEngine(),
    manager.resolveEngine(),
    manager.resolveEngine(),
  ]);

  assert.equal(coreInvocations, 1, 'Concurrent resolveEngine calls must execute core pipeline only once');
  assert.equal(res1?.command, '/ext/bin/ce');
  assert.equal(res2?.command, '/ext/bin/ce');
  assert.equal(res3?.command, '/ext/bin/ce');
});
