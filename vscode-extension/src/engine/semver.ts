import { ParsedSemver } from './types';

/**
 * Parses a version string into a structured SemVer representation.
 * Handles prefixes ("v", "ce ", "ce-"), build metadata ("+..."),
 * prereleases ("-..."), and 4-part .NET assembly versions.
 */
export function parseSemver(version: string): ParsedSemver | null {
  if (!version || typeof version !== 'string') return null;

  const trimmed = version.trim();
  // Match a real SemVer pattern containing at least MAJOR.MINOR (\d+\.\d+)
  const match = trimmed.match(/(?:^|[^\w.])v?(\d+\.\d+(?:\.\d+)?(?:\.\d+)?(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?)/);
  if (!match) return null;

  const cleaned = match[1];
  if (!cleaned) return null;

  let buildMetadata: string | undefined;
  let withoutBuild = cleaned;
  const plusIdx = cleaned.indexOf('+');
  if (plusIdx !== -1) {
    buildMetadata = cleaned.slice(plusIdx + 1);
    withoutBuild = cleaned.slice(0, plusIdx);
  }

  let prerelease: string | undefined;
  let core = withoutBuild;
  const dashIdx = withoutBuild.indexOf('-');
  if (dashIdx !== -1) {
    prerelease = withoutBuild.slice(dashIdx + 1);
    core = withoutBuild.slice(0, dashIdx);
  }

  const parts = core.split('.').map((p) => parseInt(p, 10));
  if (parts.length < 2 || isNaN(parts[0]) || isNaN(parts[1])) return null;

  const major = parts[0];
  const minor = parts[1];
  const patch = parts.length > 2 && !isNaN(parts[2]) ? parts[2] : 0;
  const buildNumber = parts.length > 3 && !isNaN(parts[3]) ? parts[3] : undefined;

  return {
    major,
    minor,
    patch,
    buildNumber,
    prerelease,
    buildMetadata,
    raw: trimmed,
  };
}

/**
 * Normalizes a version string to clean canonical semver "MAJOR.MINOR.PATCH[-PRERELEASE]".
 * Strips build metadata (+...) and normalizes 4-part assembly versions.
 * Returns empty string if string does not contain a valid semver.
 */
export function cleanSemver(version: string): string {
  const p = parseSemver(version);
  if (!p) return '';
  const pre = p.prerelease ? `-${p.prerelease}` : '';
  return `${p.major}.${p.minor}.${p.patch}${pre}`;
}
