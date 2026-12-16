import {
  InstalledEngineCandidate,
  ProbeInstalledOptions,
} from './types';
import { probeAllInstalledEngines, probeAllInstalledEnginesAsync } from './discovery';

/**
 * Returns the best available native engine candidate across probed sources.
 * Explicit `custom` configuration always wins; otherwise the extension's own
 * `bundled` VSIX binary is used with no fallback to local/system PATH binaries.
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

  return null;
}
