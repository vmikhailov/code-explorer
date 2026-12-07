import {
  EngineSelectionInput,
  EngineSelectionResult,
  InstalledEngineCandidate,
  ProbeInstalledOptions,
} from './types';
import { compareSemver } from './semver';
import { probeAllInstalledEngines, probeAllInstalledEnginesAsync } from './discovery';

/**
 * Returns the best available native engine candidate across probed sources.
 * Explicit `custom` configuration always wins; otherwise `bundled` VSIX binary is preferred,
 * followed by monorepo `dev-build` and system `path` (`>= 2.0.0`).
 */
export function getBestInstalledEngine(
  input?: InstalledEngineCandidate[] | ProbeInstalledOptions
): InstalledEngineCandidate | null {
  const candidates = Array.isArray(input)
    ? input
    : probeAllInstalledEngines(input);

  return selectBestCandidateFromList(candidates);
}

/**
 * Asynchronously probes available native engine candidates and selects the preferred executable.
 */
export async function getBestInstalledEngineAsync(
  options?: ProbeInstalledOptions
): Promise<InstalledEngineCandidate | null> {
  const candidates = await probeAllInstalledEnginesAsync(options);
  return selectBestCandidateFromList(candidates);
}

function selectBestCandidateFromList(
  candidates: InstalledEngineCandidate[] | null | undefined
): InstalledEngineCandidate | null {
  if (!candidates || candidates.length === 0) return null;

  const custom = candidates.find((c) => c.source === 'custom');
  if (custom) return custom;

  const bundled = candidates.find((c) => c.source === 'bundled');
  if (bundled) return bundled;

  const sourcePriority: Record<InstalledEngineCandidate['source'], number> = {
    custom: 5,
    bundled: 4,
    'dev-build': 3,
    path: 2,
  };

  const sorted = [...candidates].sort((a, b) => {
    const cmp = compareSemver(b.version, a.version);
    if (cmp !== 0) return cmp;
    return (sourcePriority[b.source] ?? 0) - (sourcePriority[a.source] ?? 0);
  });

  return sorted[0] || null;
}

/**
 * Deterministic selection helper prioritizing:
 * 1. Explicit custom executable (`codeExplorer.executablePath` / `CE_EXECUTABLE`)
 * 2. Bundled platform binary shipped inside the VSIX (`<extensionPath>/bin/ce[.exe]`)
 * 3. Monorepo Cargo release build (`../cli/target/release/ce[.exe]`)
 * 4. System PATH native binary (`>= 2.0.0`)
 */
export function selectEngineExecutable(input: EngineSelectionInput): EngineSelectionResult {
  if (input.customExecutable) {
    return {
      command: input.customExecutable.command,
      args: input.customExecutable.args,
      source: 'custom',
      reason: 'Using explicitly configured executable path or environment override.',
    };
  }

  if (input.bundledEngine) {
    return {
      command: input.bundledEngine.command,
      args: input.bundledEngine.args,
      version: input.bundledEngine.version,
      source: 'bundled',
      reason: `Using bundled VSIX native engine (v${input.bundledEngine.version}).`,
    };
  }

  if (input.devBuildEngine) {
    return {
      command: input.devBuildEngine.command,
      args: input.devBuildEngine.args,
      version: input.devBuildEngine.version,
      source: 'dev-build',
      reason: `Using monorepo release build (v${input.devBuildEngine.version}).`,
    };
  }

  if (input.pathEngine) {
    return {
      command: input.pathEngine.command,
      args: input.pathEngine.args,
      version: input.pathEngine.version,
      source: 'path',
      reason: `Using system PATH native engine (v${input.pathEngine.version}).`,
    };
  }

  return {
    command: '',
    args: [],
    source: 'not-found',
    reason: 'No bundled or system CodeExplorer native binary was found.',
  };
}
