export type ArchiveFormat = 'zip' | 'tar.gz';

export type EngineSource =
  | 'custom'
  | 'bundled'
  | 'dev-build'
  | 'path';

export interface TargetInfo {
  platform: string;
  arch: string;
  rid: string;
  archiveName: string;
  binName: string;
  format: ArchiveFormat;
  hasNativeBinary: boolean;
}

export interface EngineVersionConfig {
  pattern: string;
  fallback: string;
}

export interface ParsedSemver {
  major: number;
  minor: number;
  patch: number;
  buildNumber?: number;
  prerelease?: string;
  buildMetadata?: string;
  raw: string;
}

export interface InstalledEngineCandidate {
  command: string;
  args: string[];
  version: string;
  source: EngineSource;
  score?: number;
}

export interface ProbeInstalledOptions {
  workspaceRoot?: string;
  extensionRoot?: string;
  customExecutablePath?: string;
  homedir?: string;
}

export interface EngineSelectionInput {
  customExecutable?: { command: string; args: string[] } | null;
  bundledEngine?: { command: string; args: string[]; version: string } | null;
  devBuildEngine?: { command: string; args: string[]; version: string } | null;
  pathEngine?: { command: string; args: string[]; version: string } | null;
}

export interface EngineSelectionResult {
  command: string;
  args: string[];
  version?: string;
  source: 'custom' | 'bundled' | 'dev-build' | 'path' | 'not-found';
  reason: string;
}

export interface LogOutput {
  appendLine(message: string): void;
}
