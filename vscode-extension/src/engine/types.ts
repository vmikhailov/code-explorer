export type EngineSource = 'custom' | 'bundled';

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
}

export interface ProbeInstalledOptions {
  workspaceRoot?: string;
  extensionRoot?: string;
  customExecutablePath?: string;
}
