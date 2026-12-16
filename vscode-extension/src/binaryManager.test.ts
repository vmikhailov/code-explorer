import test from 'node:test';
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as os from 'node:os';
import * as path from 'node:path';
import {
  BinaryManager,
  parseSemver,
  cleanSemver,
  extractVersionFromOutput,
  getBestInstalledEngine,
  probeAllInstalledEngines,
  probeAllInstalledEnginesAsync,
  clearEngineDiscoveryCache,
  InstalledEngineCandidate,
  getExecutableName,
  findInPath,
  ensureExecutablePermissions,
} from './binaryManager';

test('parseSemver, cleanSemver, and extractVersionFromOutput', () => {
  const p1 = parseSemver('ce 2.0.0+403774d8ab48e368e15ea6d5dc06106eb4a0e0c9');
  assert.ok(p1);
  assert.equal(p1.major, 2);
  assert.equal(p1.minor, 0);
  assert.equal(p1.patch, 0);
  assert.equal(cleanSemver('ce 2.0.0+403774d8ab48e368e15ea6d5dc06106eb4a0e0c9'), '2.0.0');
  assert.equal(extractVersionFromOutput('ce 2.0.0\n'), '2.0.0');
});

test('getBestInstalledEngine: prefers custom first, then bundled VSIX binary', () => {
  const candidates: InstalledEngineCandidate[] = [
    { command: '/ext/bin/ce', args: [], version: '2.0.0', source: 'bundled' },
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

test('probeAllInstalledEngines: discovers bundled binary and never falls back to sibling cli/target/release or PATH', async () => {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'ce-bundled-ext-'));
  const prevEnv = process.env.CE_EXECUTABLE;
  delete process.env.CE_EXECUTABLE;
  clearEngineDiscoveryCache();
  try {
    const extRoot = path.join(tempRoot, 'vscode-extension');
    const devReleaseDir = path.join(tempRoot, 'cli', 'target', 'release');
    fs.mkdirSync(extRoot, { recursive: true });
    fs.mkdirSync(devReleaseDir, { recursive: true });
    const binName = getExecutableName('ce');
    // Place a binary in sibling cli/target/release — extension must ignore it.
    fs.writeFileSync(path.join(devReleaseDir, binName), 'dev-stub');

    const withoutBundledSync = probeAllInstalledEngines({ extensionRoot: extRoot });
    assert.deepEqual(withoutBundledSync, [], 'sync probe must not fall back to cli/target/release');
    const withoutBundledAsync = await probeAllInstalledEnginesAsync({ extensionRoot: extRoot });
    assert.deepEqual(withoutBundledAsync, [], 'async probe must not fall back to cli/target/release or PATH');

    // Once bundled binary exists inside <extRoot>/bin, it is selected.
    clearEngineDiscoveryCache();
    const binDir = path.join(extRoot, 'bin');
    fs.mkdirSync(binDir, { recursive: true });
    const fakeBin = path.join(binDir, binName);
    fs.writeFileSync(fakeBin, 'stub');

    const discovered = probeAllInstalledEngines({ extensionRoot: extRoot });
    assert.equal(discovered.length, 1);
    assert.equal(discovered[0].source, 'bundled');
    assert.equal(discovered[0].command, fakeBin);
  } finally {
    if (prevEnv !== undefined) process.env.CE_EXECUTABLE = prevEnv;
    clearEngineDiscoveryCache();
    fs.rmSync(tempRoot, { recursive: true, force: true });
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
