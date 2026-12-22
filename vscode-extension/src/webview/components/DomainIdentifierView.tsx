import React, { useState, useEffect, useMemo, useCallback } from 'react';
import { getVsCodeApi } from '../vscodeApi';
import type { AiSettings, ModelDescriptor } from './SettingsView';
import {
  groupModelsByReasoningEffort,
  resolveBestEffortVariant,
  type ReasoningEffortKey,
} from '../domain/modelEffortGrouping';
import {
  buildDomainUnitTree,
  flattenVisibleTreeUnits,
  sortDomainUnits,
  type DomainUnitDisplayMode,
  type DomainUnitFolderNode,
  type DomainUnitItem,
  type DomainUnitSortMode,
} from '../domain/domainEditorTree';
import {
  SparklesIcon,
  FileTextIcon,
  MapIcon,
  SettingsIcon,
  CopyIcon,
  SaveIcon,
  RefreshCwIcon,
} from './Icons';

export interface DomainEntryDto {
  id: string;
  name: string;
  displayName: string;
  description: string;
  icon?: string;
  codicon?: string;
  color?: string;
  projects: string[];
  paths?: string[];
}

export interface DomainsFileDto {
  version?: number;
  generatedAtUtc?: string;
  model?: string;
  domains: DomainEntryDto[];
  overrides: Record<string, string>;
}

export interface SkeletonProjectDto {
  name: string;
  path?: string;
  kind?: string;
  role?: string;
  language?: string;
  framework?: string;
  isTest?: boolean;
  isLibrary?: boolean;
  endpoints?: string[];
  databases?: string[];
}

export interface SkeletonClusterDto {
  name: string;
  unitCount: number;
  members: string[];
}

export interface SkeletonFolderDto {
  path: string;
  fileCount: number;
}

export interface WorkspaceSkeletonDto {
  workspaceName: string;
  isMonolith: boolean;
  projects: SkeletonProjectDto[];
  topologicalClusters: SkeletonClusterDto[];
  sourceFolders: SkeletonFolderDto[];
}

export interface DomainIdentifierViewProps {
  onOpenSettings: () => void;
  onOpenArchitectureMap: () => void;
}

interface ModelOption {
  key: string;
  label: string;
  rawName: string;
  group: 'builtin' | 'endpoint';
  provider: 'builtin' | 'openai';
  modelId: string;
  vendor: string;
  endpoint?: string;
  apiKey?: string;
}

const DOMAIN_COLORS = [
  '#4f46e5',
  '#0284c7',
  '#059669',
  '#d97706',
  '#7c3aed',
  '#db2777',
  '#2563eb',
  '#0d9488',
  '#ea580c',
];

const CODICON_OPTIONS: Array<{ id: string; label: string }> = [
  { id: 'symbol-namespace', label: 'Domain' },
  { id: 'credit-card', label: 'Billing' },
  { id: 'database', label: 'Data / Storage' },
  { id: 'server-process', label: 'Backend / Core' },
  { id: 'browser', label: 'Frontend / UI' },
  { id: 'shield', label: 'Auth / Security' },
  { id: 'cloud', label: 'Cloud / Infra' },
  { id: 'plug', label: 'Integrations' },
  { id: 'layers', label: 'Platform' },
  { id: 'terminal', label: 'CLI / Tooling' },
  { id: 'pulse', label: 'Analytics / Events' },
  { id: 'globe', label: 'Public / Edge' },
];

const DomainIconSvg: React.FC<{ codicon?: string; size?: number; color?: string }> = ({
  codicon,
  size = 15,
  color = 'currentColor',
}) => {
  const common: React.SVGProps<SVGSVGElement> = {
    width: size,
    height: size,
    viewBox: '0 0 16 16',
    fill: 'none',
    stroke: color,
    strokeWidth: 1.4,
    strokeLinecap: 'round',
    strokeLinejoin: 'round',
    'aria-hidden': true,
    style: { flexShrink: 0, display: 'block' },
  };
  switch (codicon) {
    case 'credit-card':
      return (
        <svg {...common}>
          <rect x="1.75" y="3.25" width="12.5" height="9.5" rx="1.5" />
          <line x1="1.75" y1="6.5" x2="14.25" y2="6.5" />
          <line x1="4.25" y1="9.75" x2="7.25" y2="9.75" />
        </svg>
      );
    case 'database':
      return (
        <svg {...common}>
          <ellipse cx="8" cy="3.75" rx="5.25" ry="2" />
          <path d="M2.75 3.75v8.5c0 1.1 2.35 2 5.25 2s5.25-.9 5.25-2v-8.5" />
          <path d="M2.75 8c0 1.1 2.35 2 5.25 2s5.25-.9 5.25-2" />
        </svg>
      );
    case 'server-process':
      return (
        <svg {...common}>
          <rect x="2" y="2.25" width="12" height="4.5" rx="1" />
          <rect x="2" y="9.25" width="12" height="4.5" rx="1" />
          <circle cx="4.75" cy="4.5" r="0.6" fill={color} stroke="none" />
          <circle cx="4.75" cy="11.5" r="0.6" fill={color} stroke="none" />
        </svg>
      );
    case 'browser':
      return (
        <svg {...common}>
          <rect x="1.75" y="2.5" width="12.5" height="11" rx="1.5" />
          <line x1="1.75" y1="5.75" x2="14.25" y2="5.75" />
          <circle cx="4" cy="4.15" r="0.55" fill={color} stroke="none" />
          <circle cx="6" cy="4.15" r="0.55" fill={color} stroke="none" />
        </svg>
      );
    case 'shield':
      return (
        <svg {...common}>
          <path d="M8 1.75L2.75 3.8v4.1c0 3.1 2.2 5.5 5.25 6.35 3.05-.85 5.25-3.25 5.25-6.35V3.8L8 1.75z" />
        </svg>
      );
    case 'cloud':
      return (
        <svg {...common}>
          <path d="M4.6 12.75h7.15a2.75 2.75 0 0 0 .42-5.47A4.1 4.1 0 0 0 4.3 6.2a2.95 2.95 0 0 0 .3 6.55z" />
        </svg>
      );
    case 'plug':
      return (
        <svg {...common}>
          <path d="M6 2v3.25M10 2v3.25M4.25 5.25h7.5v2.25a3.75 3.75 0 0 1-7.5 0V5.25zM8 11.25V14" />
        </svg>
      );
    case 'layers':
      return (
        <svg {...common}>
          <path d="M8 2L1.75 5.5 8 9l6.25-3.5L8 2z" />
          <path d="M1.75 8.5L8 12l6.25-3.5" />
          <path d="M1.75 11.5L8 15l6.25-3.5" />
        </svg>
      );
    case 'terminal':
      return (
        <svg {...common}>
          <rect x="1.75" y="2.5" width="12.5" height="11" rx="1.5" />
          <path d="M4.5 6.25L6.75 8.25 4.5 10.25" />
          <line x1="8.25" y1="10.25" x2="11.5" y2="10.25" />
        </svg>
      );
    case 'pulse':
      return (
        <svg {...common}>
          <path d="M1.75 8.25h2.75l1.6-4.5 2.6 8.5 1.7-4h3.85" />
        </svg>
      );
    case 'globe':
      return (
        <svg {...common}>
          <circle cx="8" cy="8" r="6" />
          <ellipse cx="8" cy="8" rx="2.75" ry="6" />
          <line x1="2.2" y1="8" x2="13.8" y2="8" />
        </svg>
      );
    case 'symbol-namespace':
    default:
      return (
        <svg {...common}>
          <path d="M8 1.75L13.5 4.9v6.2L8 14.25 2.5 11.1V4.9L8 1.75z" />
          <path d="M8 8v6.25M8 8l5.5-3.1M8 8L2.5 4.9" />
        </svg>
      );
  }
};

export const DomainIdentifierView: React.FC<DomainIdentifierViewProps> = ({
  onOpenSettings,
  onOpenArchitectureMap,
}) => {
  const vscode = useMemo(() => getVsCodeApi(), []);

  const [isLoadingInit, setIsLoadingInit] = useState<boolean>(true);
  const [skeleton, setSkeleton] = useState<WorkspaceSkeletonDto | null>(null);
  const [payloadJson, setPayloadJson] = useState<string>('');
  const [fullPromptText, setFullPromptText] = useState<string>('');
  const [payloadKb, setPayloadKb] = useState<string>('0.0');

  const [savedConfig, setSavedConfig] = useState<DomainsFileDto>({ domains: [], overrides: {} });
  const [workingDomains, setWorkingDomains] = useState<DomainEntryDto[]>([]);
  const [workingModelLabel, setWorkingModelLabel] = useState<string | undefined>(undefined);
  const [isDirty, setIsDirty] = useState<boolean>(false);
  const [isAiDraft, setIsAiDraft] = useState<boolean>(false);
  const [isSaving, setIsSaving] = useState<boolean>(false);
  const [saveToast, setSaveToast] = useState<string | null>(null);
  type DraggableUnit = { label: string; isPath: boolean; sourceDomIdx: number | null };
  const makeUnitKey = (sourceDomIdx: number | null, isPath: boolean, label: string) =>
    `${sourceDomIdx ?? 'u'}:${isPath ? 'p' : 'm'}:${label.toLowerCase()}`;

  const [draggedUnits, setDraggedUnits] = useState<DraggableUnit[]>([]);
  const [dropTarget, setDropTarget] = useState<number | 'unassigned' | null>(null);
  const [selectedUnits, setSelectedUnits] = useState<Map<string, DraggableUnit>>(() => new Map());
  const [selectionAnchor, setSelectionAnchor] = useState<{ sourceDomIdx: number | null; index: number } | null>(null);
  const [openIconPickerIdx, setOpenIconPickerIdx] = useState<number | null>(null);
  const [displayMode, setDisplayMode] = useState<DomainUnitDisplayMode>(() => {
    try {
      const saved = localStorage.getItem('ce_domain_id_display_mode');
      if (saved === 'list' || saved === 'tree') return saved;
    } catch {}
    return 'list';
  });
  const [sortMode, setSortMode] = useState<DomainUnitSortMode>(() => {
    try {
      const saved = localStorage.getItem('ce_domain_id_sort_mode');
      if (
        saved === 'name-asc' ||
        saved === 'name-desc' ||
        saved === 'path-asc' ||
        saved === 'language' ||
        saved === 'role'
      ) {
        return saved;
      }
    } catch {}
    return 'name-asc';
  });
  const [collapsedFolders, setCollapsedFolders] = useState<Set<string>>(() => new Set());

  const handleSetDisplayMode = (mode: DomainUnitDisplayMode) => {
    setDisplayMode(mode);
    setSelectionAnchor(null);
    try {
      localStorage.setItem('ce_domain_id_display_mode', mode);
    } catch {}
  };

  const handleSetSortMode = (mode: DomainUnitSortMode) => {
    setSortMode(mode);
    setSelectionAnchor(null);
    try {
      localStorage.setItem('ce_domain_id_sort_mode', mode);
    } catch {}
  };

  const toggleFolderCollapse = (collapseId: string) => {
    setCollapsedFolders((prev) => {
      const next = new Set(prev);
      if (next.has(collapseId)) next.delete(collapseId);
      else next.add(collapseId);
      return next;
    });
  };

  useEffect(() => {
    const handleKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setOpenIconPickerIdx(null);
        setSelectedUnits((prev) => (prev.size > 0 ? new Map() : prev));
        setSelectionAnchor(null);
      }
    };
    window.addEventListener('keydown', handleKey);
    return () => window.removeEventListener('keydown', handleKey);
  }, []);

  useEffect(() => {
    if (openIconPickerIdx === null) return;
    const handleClose = () => setOpenIconPickerIdx(null);
    window.addEventListener('click', handleClose);
    return () => window.removeEventListener('click', handleClose);
  }, [openIconPickerIdx]);

  const [aiSettings, setAiSettings] = useState<AiSettings | null>(null);
  const [builtinModels, setBuiltinModels] = useState<ModelDescriptor[]>([]);
  const [externalModels, setExternalModels] = useState<ModelDescriptor[]>([]);
  const [selectedModelKey, setSelectedModelKey] = useState<string>('');
  const [customHint, setCustomHint] = useState<string>('');
  const [showPayloadPreview, setShowPayloadPreview] = useState<boolean>(false);

  // Live run state
  const [isRunning, setIsRunning] = useState<boolean>(false);
  const [runStage, setRunStage] = useState<'idle' | 'prompt_built' | 'calling_llm' | 'validating' | 'done' | 'error' | 'cancelled'>('idle');
  const [runMessage, setRunMessage] = useState<string>('');
  const [runError, setRunError] = useState<string | null>(null);
  const [rawModelOutput, setRawModelOutput] = useState<string>('');
  const [showRawOutput, setShowRawOutput] = useState<boolean>(false);
  const [elapsedMs, setElapsedMs] = useState<number>(0);

  const requestInit = useCallback(() => {
    setIsLoadingInit(true);
    vscode?.postMessage({ type: 'DOMAIN_ID_INIT' });
  }, [vscode]);

  useEffect(() => {
    requestInit();
  }, [requestInit]);

  // Live elapsed timer while LLM call is running
  useEffect(() => {
    if (!isRunning) return;
    const t0 = Date.now();
    setElapsedMs(0);
    const id = window.setInterval(() => {
      setElapsedMs(Date.now() - t0);
    }, 150);
    return () => window.clearInterval(id);
  }, [isRunning]);

  // Build unified model choices
  const modelOptions = useMemo<ModelOption[]>(() => {
    const opts: ModelOption[] = [];
    for (const m of builtinModels) {
      const hasVendorInName = m.name.toLowerCase().includes(m.vendor.toLowerCase());
      opts.push({
        key: `builtin:${m.id}`,
        label: hasVendorInName ? m.name : `${m.name} (${m.vendor})`,
        rawName: m.name,
        group: 'builtin',
        provider: 'builtin',
        modelId: m.id,
        vendor: m.vendor,
      });
    }
    if (aiSettings?.provider === 'openai' && aiSettings.endpoint) {
      const configuredId = aiSettings.model || externalModels[0]?.id || 'default';
      opts.push({
        key: `openai:${configuredId}`,
        label: `${configuredId} (Endpoint: ${aiSettings.endpoint})`,
        rawName: configuredId,
        group: 'endpoint',
        provider: 'openai',
        modelId: configuredId,
        vendor: `Endpoint: ${aiSettings.endpoint}`,
        endpoint: aiSettings.endpoint,
        apiKey: aiSettings.apiKey,
      });
    }
    for (const ext of externalModels) {
      const k = `openai:${ext.id}`;
      if (!opts.some((o) => o.key === k)) {
        opts.push({
          key: k,
          label: `${ext.name} (${ext.description || 'External Endpoint'})`,
          rawName: ext.name,
          group: 'endpoint',
          provider: 'openai',
          modelId: ext.id,
          vendor: ext.description || ext.vendor,
          endpoint: aiSettings?.endpoint,
          apiKey: aiSettings?.apiKey,
        });
      }
    }
    return opts;
  }, [builtinModels, externalModels, aiSettings]);

  const modelFamilies = useMemo(
    () => groupModelsByReasoningEffort(modelOptions),
    [modelOptions]
  );

  const activeSelection = useMemo(() => {
    for (const fam of modelFamilies) {
      const hit = fam.variants.find((v) => v.key === selectedModelKey);
      if (hit) {
        return { family: fam, variant: hit };
      }
    }
    if (modelFamilies.length > 0) {
      const firstFam = modelFamilies[0];
      return { family: firstFam, variant: resolveBestEffortVariant(firstFam) };
    }
    return null;
  }, [modelFamilies, selectedModelKey]);

  const handleFamilyChange = (nextFamilyKey: string) => {
    const targetFam = modelFamilies.find((f) => f.familyKey === nextFamilyKey);
    if (!targetFam) return;
    const prevEffort: ReasoningEffortKey | undefined = activeSelection?.variant.effort;
    const chosenVariant = resolveBestEffortVariant(targetFam, prevEffort);
    setSelectedModelKey(chosenVariant.key);
  };

  const handleEffortChange = (nextVariantKey: string) => {
    setSelectedModelKey(nextVariantKey);
  };

  // Keep selectedModelKey defaulted to user's preferred model or first available
  useEffect(() => {
    if (modelOptions.length === 0) {
      setSelectedModelKey('');
      return;
    }
    if (selectedModelKey && modelOptions.some((o) => o.key === selectedModelKey)) {
      return;
    }
    if (aiSettings?.provider === 'openai' && aiSettings.model) {
      const hit = modelOptions.find((o) => o.provider === 'openai' && o.modelId === aiSettings.model);
      if (hit) {
        setSelectedModelKey(hit.key);
        return;
      }
    }
    if (aiSettings?.model) {
      const hit = modelOptions.find((o) => o.modelId === aiSettings.model);
      if (hit) {
        setSelectedModelKey(hit.key);
        return;
      }
    }
    setSelectedModelKey(modelOptions[0].key);
  }, [modelOptions, aiSettings, selectedModelKey]);

  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      const msg = event.data;
      if (!msg || typeof msg !== 'object') return;

      switch (msg.type) {
        case 'DOMAIN_ID_STATE': {
          setIsLoadingInit(false);
          setSkeleton(msg.skeleton || null);
          setPayloadJson(msg.payloadJson || '');
          setFullPromptText(msg.fullPromptText || '');
          setPayloadKb(msg.payloadKb || '0.0');
          const incomingSaved: DomainsFileDto = msg.savedConfig || { domains: [], overrides: {} };
          setSavedConfig(incomingSaved);
          setWorkingDomains(incomingSaved.domains || []);
          setWorkingModelLabel(incomingSaved.model);
          setIsDirty(false);
          setIsAiDraft(false);
          if (msg.aiSettings) setAiSettings(msg.aiSettings);
          if (Array.isArray(msg.builtinModels)) setBuiltinModels(msg.builtinModels);
          if (Array.isArray(msg.externalModels)) setExternalModels(msg.externalModels);
          break;
        }

        case 'DOMAIN_ID_PROGRESS': {
          setRunStage(msg.stage || 'calling_llm');
          setRunMessage(msg.message || '');
          break;
        }

        case 'DOMAIN_ID_RESULT': {
          setIsRunning(false);
          if (msg.cancelled) {
            setRunStage('cancelled');
            setRunMessage('Identification cancelled by user.');
            return;
          }
          if (msg.error) {
            setRunStage('error');
            setRunMessage('');
            setRunError(msg.error);
            if (msg.rawResponse) setRawModelOutput(msg.rawResponse);
            return;
          }
          const draft: DomainsFileDto = msg.draftConfig;
          setRunStage('done');
          setElapsedMs(msg.elapsedMs || elapsedMs);
          setRawModelOutput(msg.rawResponse || '');
          setRunError(null);
          if (draft && Array.isArray(draft.domains)) {
            setWorkingDomains(draft.domains);
            setWorkingModelLabel(draft.model);
            setIsDirty(true);
            setIsAiDraft(true);
            setRunMessage(
              `Identified ${draft.domains.length} domains in ${((msg.elapsedMs || 0) / 1000).toFixed(1)}s. Review below and click Save.`
            );
          }
          break;
        }

        case 'DOMAIN_ID_SAVED': {
          setIsSaving(false);
          const updated: DomainsFileDto = msg.savedConfig || { domains: workingDomains, overrides: {} };
          setSavedConfig(updated);
          setWorkingDomains(updated.domains || []);
          setWorkingModelLabel(updated.model);
          setIsDirty(false);
          setIsAiDraft(false);
          setSaveToast(`Saved ${updated.domains.length} domains to .ce/domains.json`);
          window.setTimeout(() => setSaveToast(null), 3500);
          break;
        }
      }
    };

    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, [elapsedMs, workingDomains]);

  const nonTestProjects = useMemo(
    () => (skeleton?.projects || []).filter((p) => !p.isTest),
    [skeleton]
  );

  const projectMetaMap = useMemo(() => {
    const m = new Map<string, SkeletonProjectDto>();
    for (const p of skeleton?.projects || []) {
      m.set(p.name.toLowerCase(), p);
    }
    return m;
  }, [skeleton]);

  const totalEndpoints = useMemo(
    () => nonTestProjects.reduce((acc, p) => acc + (p.endpoints?.length || 0), 0),
    [nonTestProjects]
  );
  const totalDatabases = useMemo(
    () => nonTestProjects.reduce((acc, p) => acc + (p.databases?.length || 0), 0),
    [nonTestProjects]
  );

  const isMonolith = Boolean(skeleton?.isMonolith);

  const unassignedUnits = useMemo(() => {
    if (!skeleton) return [];
    if (isMonolith && skeleton.sourceFolders.length > 0) {
      const assignedPaths = new Set<string>();
      for (const d of workingDomains) {
        for (const p of d.paths || []) assignedPaths.add(p.toLowerCase());
      }
      return skeleton.sourceFolders
        .map((f) => f.path)
        .filter((p) => !assignedPaths.has(p.toLowerCase()));
    }
    const assignedProjs = new Set<string>();
    for (const d of workingDomains) {
      for (const p of d.projects || []) assignedProjs.add(p.toLowerCase());
    }
    return nonTestProjects
      .map((p) => p.name)
      .filter((name) => !assignedProjs.has(name.toLowerCase()));
  }, [skeleton, isMonolith, workingDomains, nonTestProjects]);

  const handleRunAi = () => {
    const chosen = modelOptions.find((o) => o.key === selectedModelKey);
    if (!chosen) return;
    setIsRunning(true);
    setRunError(null);
    setRawModelOutput('');
    setRunStage('prompt_built');
    setRunMessage('Starting domain identification...');

    vscode?.postMessage({
      type: 'DOMAIN_ID_RUN',
      customHint,
      modelLabel: `${chosen.vendor}/${chosen.modelId}`,
      overrideSettings: {
        provider: chosen.provider,
        model: chosen.modelId,
        ...(chosen.endpoint ? { endpoint: chosen.endpoint } : {}),
        ...(chosen.apiKey ? { apiKey: chosen.apiKey } : {}),
      },
    });
  };

  const handleCancelAi = () => {
    vscode?.postMessage({ type: 'DOMAIN_ID_CANCEL' });
  };

  const handleSaveDomains = () => {
    setIsSaving(true);
    vscode?.postMessage({
      type: 'DOMAIN_ID_SAVE',
      domains: workingDomains,
      model: workingModelLabel,
    });
  };

  const handleRevert = () => {
    setWorkingDomains(savedConfig.domains || []);
    setWorkingModelLabel(savedConfig.model);
    setIsDirty(false);
    setIsAiDraft(false);
  };

  const handleAddDomain = () => {
    const idx = workingDomains.length + 1;
    const next: DomainEntryDto = {
      id: `domain:custom-${Date.now()}`,
      name: `Domain${idx}`,
      displayName: `New Domain ${idx}`,
      description: '',
      codicon: 'symbol-namespace',
      color: DOMAIN_COLORS[(idx - 1) % DOMAIN_COLORS.length],
      projects: [],
      paths: [],
    };
    setWorkingDomains([...workingDomains, next]);
    setIsDirty(true);
  };

  const updateDomainField = (idx: number, patch: Partial<DomainEntryDto>) => {
    setWorkingDomains((prev) => prev.map((d, i) => (i === idx ? { ...d, ...patch } : d)));
    setIsDirty(true);
  };

  const removeDomain = (idx: number) => {
    setWorkingDomains((prev) => prev.filter((_, i) => i !== idx));
    setIsDirty(true);
  };

  const removeUnitFromDomain = (domIdx: number, unit: string, isPath: boolean) => {
    setWorkingDomains((prev) =>
      prev.map((d, i) => {
        if (i !== domIdx) return d;
        return isPath
          ? { ...d, paths: (d.paths || []).filter((p) => p !== unit) }
          : { ...d, projects: (d.projects || []).filter((p) => p !== unit) };
      })
    );
    setIsDirty(true);
  };

  const assignUnitsToDomain = (domIdx: number, items: Array<{ label: string; isPath: boolean }>) => {
    if (domIdx < 0 || items.length === 0) return;
    const labelSet = new Set(items.map((it) => it.label.toLowerCase()));
    setWorkingDomains((prev) =>
      prev.map((d, i) => {
        const cleanedProjs = (d.projects || []).filter((p) => !labelSet.has(p.toLowerCase()));
        const cleanedPaths = (d.paths || []).filter((p) => !labelSet.has(p.toLowerCase()));
        if (i !== domIdx) {
          return { ...d, projects: cleanedProjs, paths: cleanedPaths };
        }
        const addedProjs: string[] = [];
        const addedPaths: string[] = [];
        const seen = new Set<string>();
        for (const it of items) {
          const low = it.label.toLowerCase();
          if (seen.has(low)) continue;
          seen.add(low);
          if (it.isPath) addedPaths.push(it.label);
          else addedProjs.push(it.label);
        }
        return {
          ...d,
          projects: [...cleanedProjs, ...addedProjs],
          paths: [...cleanedPaths, ...addedPaths],
        };
      })
    );
    setIsDirty(true);
  };

  const assignUnitToDomain = (domIdx: number, unit: string, asPath: boolean) => {
    if (!unit || domIdx < 0) return;
    assignUnitsToDomain(domIdx, [{ label: unit, isPath: asPath }]);
  };

  const removeUnitsFromDomains = (items: Array<{ label: string; isPath: boolean }>) => {
    if (items.length === 0) return;
    const labelSet = new Set(items.map((it) => it.label.toLowerCase()));
    setWorkingDomains((prev) =>
      prev.map((d) => ({
        ...d,
        projects: (d.projects || []).filter((p) => !labelSet.has(p.toLowerCase())),
        paths: (d.paths || []).filter((p) => !labelSet.has(p.toLowerCase())),
      }))
    );
    setIsDirty(true);
  };

  const handleUnitClick = (
    e: React.MouseEvent,
    sourceDomIdx: number | null,
    list: Array<{ label: string; isPath: boolean }>,
    clickedIdx: number
  ) => {
    e.stopPropagation();
    const item = list[clickedIdx];
    if (!item) return;
    const key = makeUnitKey(sourceDomIdx, item.isPath, item.label);
    const isCtrl = e.ctrlKey || e.metaKey;
    const isShift = e.shiftKey;

    if (isShift && selectionAnchor && selectionAnchor.sourceDomIdx === sourceDomIdx) {
      const start = Math.min(selectionAnchor.index, clickedIdx);
      const end = Math.max(selectionAnchor.index, clickedIdx);
      setSelectedUnits((prev) => {
        const next = isCtrl ? new Map(prev) : new Map<string, DraggableUnit>();
        for (let i = start; i <= end; i++) {
          const u = list[i];
          if (!u) continue;
          next.set(makeUnitKey(sourceDomIdx, u.isPath, u.label), {
            label: u.label,
            isPath: u.isPath,
            sourceDomIdx,
          });
        }
        return next;
      });
      return;
    }

    if (isCtrl) {
      setSelectedUnits((prev) => {
        const next = new Map(prev);
        if (next.has(key)) next.delete(key);
        else next.set(key, { label: item.label, isPath: item.isPath, sourceDomIdx });
        return next;
      });
      setSelectionAnchor({ sourceDomIdx, index: clickedIdx });
      return;
    }

    setSelectedUnits(
      new Map([[key, { label: item.label, isPath: item.isPath, sourceDomIdx }]])
    );
    setSelectionAnchor({ sourceDomIdx, index: clickedIdx });
  };

  const startDragForUnit = (
    e: React.DragEvent,
    sourceDomIdx: number | null,
    unit: { label: string; isPath: boolean }
  ) => {
    const key = makeUnitKey(sourceDomIdx, unit.isPath, unit.label);
    let payload: DraggableUnit[];
    if (selectedUnits.has(key) && selectedUnits.size > 1) {
      payload = Array.from(selectedUnits.values());
    } else {
      const single: DraggableUnit = { label: unit.label, isPath: unit.isPath, sourceDomIdx };
      payload = [single];
      if (!selectedUnits.has(key)) {
        setSelectedUnits(new Map([[key, single]]));
      }
    }
    setDraggedUnits(payload);
    e.dataTransfer.effectAllowed = 'move';
    e.dataTransfer.setData('text/plain', payload.map((p) => p.label).join(', '));
  };

  const copyText = (text: string) => {
    vscode?.postMessage({ type: 'COPY_TO_CLIPBOARD', text });
  };

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        height: '100%',
        width: '100%',
        overflowY: 'auto',
        padding: '22px 28px 36px',
        backgroundColor: 'var(--vscode-editor-background, #1e1e1e)',
        color: 'var(--vscode-editor-foreground, #cccccc)',
        fontFamily: 'var(--vscode-font-family, system-ui, sans-serif)',
        boxSizing: 'border-box',
        gap: '18px',
      }}
    >
      {/* Top Studio Header */}
      <header
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          justifyContent: 'space-between',
          alignItems: 'flex-start',
          gap: '12px',
          paddingBottom: '14px',
          borderBottom: '1px solid var(--vscode-panel-border, #333)',
        }}
      >
        <div>
          <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
            <h2 style={{ margin: 0, fontSize: '1.3rem', fontWeight: 600, color: 'var(--vscode-foreground, #fff)', display: 'inline-flex', alignItems: 'center', gap: 8 }}>
              <SparklesIcon size={18} />
              <span>Identify Business Domains</span>
            </h2>
            <span
              style={{
                fontSize: '0.75rem',
                padding: '2px 8px',
                borderRadius: '99px',
                fontWeight: 600,
                backgroundColor:
                  savedConfig.domains.length > 0
                    ? 'rgba(46, 160, 67, 0.2)'
                    : 'rgba(210, 153, 34, 0.2)',
                color: savedConfig.domains.length > 0 ? '#73c991' : '#cca700',
                border:
                  savedConfig.domains.length > 0
                    ? '1px solid rgba(46, 160, 67, 0.45)'
                    : '1px solid rgba(210, 153, 34, 0.45)',
              }}
            >
              {savedConfig.domains.length > 0
                ? `✓ Saved: ${savedConfig.domains.length} domains (.ce/domains.json)`
                : '● Not identified yet'}
            </span>
          </div>
          <p style={{ margin: '5px 0 0', fontSize: '0.86rem', opacity: 0.82 }}>
            Connects your AI model directly to <b>CodeExplorer MCP</b> (<code>ce mcp</code>) so the agent explores architecture, clusters, contracts, and Cypher queries on demand (<b>0 JSON dump, 0 source lines</b>) and saves <code>.ce/domains.json</code>.
          </p>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
          <button
            type="button"
            onClick={() => vscode?.postMessage({ type: 'DOMAIN_ID_OPEN_FILE' })}
            style={secondaryBtnStyle}
            title="Open .ce/domains.json directly in VS Code editor"
          >
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}><FileTextIcon size={13} /><span>.ce/domains.json</span></span>
          </button>
          {savedConfig.domains.length > 0 && (
            <button
              type="button"
              onClick={onOpenArchitectureMap}
              style={secondaryBtnStyle}
              title="Open visual Architecture Map using these domains"
            >
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 5 }}><MapIcon size={13} /><span>Open Architecture Map</span></span>
            </button>
          )}
        </div>
      </header>

      {/* Step 1 & Step 2 Side-by-Side Cards */}
      <div
        style={{
          display: 'grid',
          gridTemplateColumns: 'repeat(auto-fit, minmax(340px, 1fr))',
          gap: '16px',
        }}
      >
        {/* CARD 1: CodeExplorer MCP Graph Context */}
        <section style={cardStyle}>
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '10px' }}>
            <div style={{ fontWeight: 600, fontSize: '0.94rem', color: 'var(--vscode-foreground, #fff)' }}>
              1. CodeExplorer MCP Graph Context
            </div>
            <span
              style={{
                fontSize: '0.73rem',
                padding: '2px 7px',
                borderRadius: '4px',
                backgroundColor: 'rgba(55, 148, 255, 0.16)',
                color: '#75beff',
                fontWeight: 600,
              }}
            >
              {isMonolith ? 'Monolith Mode' : 'Multi-Project Mode'} · Live MCP · {payloadKb} KB prompt
            </span>
          </div>

          {isLoadingInit ? (
            <div style={{ fontSize: '0.85rem', opacity: 0.75, padding: '12px 0' }}>
              Reading architecture metadata from CodeExplorer server...
            </div>
          ) : (
            <>
              <div style={{ display: 'grid', gridTemplateColumns: 'repeat(3, 1fr)', gap: '8px', marginBottom: '12px' }}>
                <div style={statBoxStyle}>
                  <div style={{ fontSize: '1.15rem', fontWeight: 700, color: 'var(--vscode-foreground, #fff)' }}>
                    {isMonolith && (skeleton?.sourceFolders.length || 0) > 0
                      ? skeleton?.sourceFolders.length
                      : nonTestProjects.length}
                  </div>
                  <div style={{ fontSize: '0.74rem', opacity: 0.75 }}>
                    {isMonolith && (skeleton?.sourceFolders.length || 0) > 0 ? 'Source Folders' : 'Projects / Services'}
                  </div>
                </div>
                <div style={statBoxStyle}>
                  <div style={{ fontSize: '1.15rem', fontWeight: 700, color: 'var(--vscode-foreground, #fff)' }}>
                    {skeleton?.topologicalClusters.length || 0}
                  </div>
                  <div style={{ fontSize: '0.74rem', opacity: 0.75 }}>Call-Graph Clusters</div>
                </div>
                <div style={statBoxStyle}>
                  <div style={{ fontSize: '1.15rem', fontWeight: 700, color: 'var(--vscode-foreground, #fff)' }}>
                    {totalEndpoints} / {totalDatabases}
                  </div>
                  <div style={{ fontSize: '0.74rem', opacity: 0.75 }}>APIs / Databases</div>
                </div>
              </div>

              <div style={{ fontSize: '0.78rem', opacity: 0.8, marginBottom: '6px' }}>
                Attached read-only CodeExplorer MCP tools:
              </div>
              <div
                style={{
                  display: 'flex',
                  flexWrap: 'wrap',
                  gap: '5px',
                  marginBottom: '10px',
                }}
              >
                {[
                  'get_architecture_map',
                  'get_workspace_clusters',
                  'get_service_contracts',
                  'get_project_dependencies',
                  'execute_custom_read_cypher',
                  'get_taxonomy',
                ].map((tool) => (
                  <span key={tool} style={{ ...miniChipStyle, borderColor: 'rgba(55, 148, 255, 0.35)', color: '#75beff', display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                    <SettingsIcon size={11} />
                    <span>{tool}</span>
                  </span>
                ))}
              </div>

              <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px' }}>
                <button
                  type="button"
                  onClick={() => setShowPayloadPreview((v) => !v)}
                  style={{ ...linkBtnStyle }}
                >
                  {showPayloadPreview ? '▾ Hide Agent Mission Prompt' : '▸ Inspect Exact Agent Mission Prompt'}
                </button>
                <div style={{ display: 'flex', gap: '6px' }}>
                  <button type="button" onClick={() => copyText(fullPromptText)} style={tinyBtnStyle}>
                    Copy Prompt
                  </button>
                </div>
              </div>

              {showPayloadPreview && (
                <pre
                  style={{
                    marginTop: '8px',
                    maxHeight: '210px',
                    overflow: 'auto',
                    padding: '10px',
                    borderRadius: '4px',
                    fontSize: '0.75rem',
                    lineHeight: 1.4,
                    backgroundColor: 'var(--vscode-editor-background, #161616)',
                    border: '1px solid var(--vscode-panel-border, #333)',
                    whiteSpace: 'pre-wrap',
                  }}
                >
                  {fullPromptText}
                </pre>
              )}
            </>
          )}
        </section>

        {/* CARD 2: AI Model Selection, Hint & Live Execution Pipeline */}
        <section style={cardStyle}>
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', marginBottom: '10px' }}>
            <div style={{ fontWeight: 600, fontSize: '0.94rem', color: 'var(--vscode-foreground, #fff)' }}>
              2. AI Model &amp; Identification Run
            </div>
            <div style={{ display: 'flex', gap: '6px' }}>
              <button type="button" onClick={requestInit} style={{ ...tinyBtnStyle, display: 'inline-flex', alignItems: 'center', gap: 4 }} title="Refresh available IDE models and graph skeleton">
                <RefreshCwIcon size={11} />
                <span>Refresh</span>
              </button>
              <button type="button" onClick={onOpenSettings} style={{ ...tinyBtnStyle, display: 'inline-flex', alignItems: 'center', gap: 4 }} title="Configure OpenAI / Ollama / Corporate AI endpoint">
                <SettingsIcon size={11} />
                <span>AI Settings</span>
              </button>
            </div>
          </div>

          {isLoadingInit && modelOptions.length === 0 ? (
            <div style={{ marginBottom: '10px' }}>
              <label style={fieldLabelStyle}>AI Model (IDE Built-in or Configured Endpoint):</label>
              <div
                style={{
                  ...selectInputStyle,
                  opacity: 0.78,
                  display: 'flex',
                  alignItems: 'center',
                  gap: '8px',
                }}
              >
                <span>⟳ Discovering available IDE &amp; CLI AI models...</span>
              </div>
            </div>
          ) : modelFamilies.length > 0 && activeSelection ? (
            <div
              style={{
                display: 'grid',
                gridTemplateColumns: 'minmax(190px, 1.85fr) minmax(135px, 1fr)',
                gap: '10px',
                marginBottom: '10px',
              }}
            >
              <div>
                <label style={fieldLabelStyle}>AI Model:</label>
                <select
                  value={activeSelection.family.familyKey}
                  onChange={(e) => handleFamilyChange(e.target.value)}
                  disabled={isRunning}
                  style={selectInputStyle}
                >
                  {modelFamilies.map((fam) => (
                    <option key={fam.familyKey} value={fam.familyKey}>
                      {fam.displayLabel}
                    </option>
                  ))}
                </select>
              </div>
              <div>
                <label style={fieldLabelStyle}>Thinking Level:</label>
                <select
                  value={activeSelection.variant.key}
                  onChange={(e) => handleEffortChange(e.target.value)}
                  disabled={isRunning || !activeSelection.family.hasMultipleEfforts}
                  style={{
                    ...selectInputStyle,
                    opacity: activeSelection.family.hasMultipleEfforts ? 1 : 0.65,
                  }}
                >
                  {activeSelection.family.variants.map((v) => (
                    <option key={v.key} value={v.key}>
                      {v.effortLabel}
                    </option>
                  ))}
                </select>
              </div>
            </div>
          ) : (
            <div
              style={{
                padding: '10px 12px',
                borderRadius: '5px',
                marginBottom: '10px',
                backgroundColor: 'rgba(210, 153, 34, 0.14)',
                border: '1px solid rgba(210, 153, 34, 0.4)',
                fontSize: '0.82rem',
              }}
            >
              <div style={{ fontWeight: 600, marginBottom: '4px', color: '#cca700' }}>
                No built-in IDE or local CLI AI models detected
              </div>
              <div style={{ opacity: 0.9, marginBottom: '8px' }}>
                Sign in to Antigravity (<code>agy</code>), GitHub Copilot (<code>vscode.lm</code>), Claude Code, or Codex CLI — or configure an OpenAI-compatible / Ollama endpoint in AI Settings.
              </div>
              <div style={{ display: 'flex', gap: '8px', flexWrap: 'wrap' }}>
                <button type="button" onClick={onOpenSettings} style={{ ...secondaryBtnStyle, display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                  <SettingsIcon size={13} />
                  <span>Configure AI Endpoint</span>
                </button>
                <button type="button" onClick={() => copyText(fullPromptText)} style={{ ...secondaryBtnStyle, display: 'inline-flex', alignItems: 'center', gap: 5 }}>
                  <CopyIcon size={13} />
                  <span>Copy Prompt for Agent Chat</span>
                </button>
              </div>
            </div>
          )}

          <div style={{ marginBottom: '12px' }}>
            <label style={fieldLabelStyle}>Optional Architect Instructions / Steering Hint:</label>
            <input
              type="text"
              value={customHint}
              onChange={(e) => setCustomHint(e.target.value)}
              disabled={isRunning}
              placeholder='e.g. "Group into 4–6 business domains, keep Infrastructure separate, descriptions in Russian"'
              style={textInputStyle}
            />
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: '10px' }}>
            {!isRunning ? (
              <button
                type="button"
                onClick={handleRunAi}
                disabled={isLoadingInit || modelOptions.length === 0}
                style={{
                  ...primaryBtnStyle,
                  opacity: isLoadingInit || modelOptions.length === 0 ? 0.5 : 1,
                  cursor: isLoadingInit || modelOptions.length === 0 ? 'not-allowed' : 'pointer',
                }}
              >
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                  <SparklesIcon size={14} />
                  <span>{workingDomains.length > 0 ? 'Re-Identify Domains with AI' : 'Identify Domains with AI'}</span>
                </span>
              </button>
            ) : (
              <>
                <button
                  type="button"
                  onClick={handleCancelAi}
                  style={{
                    ...secondaryBtnStyle,
                    borderColor: '#f14c4c',
                    color: '#f48771',
                  }}
                >
                  ■ Cancel ({(elapsedMs / 1000).toFixed(1)}s)
                </button>
                <button
                  type="button"
                  onClick={() => vscode?.postMessage({ type: 'DOMAIN_ID_SHOW_TERMINAL' })}
                  style={secondaryBtnStyle}
                  title="Focus the built-in VS Code Terminal tab streaming this AI run"
                >
                  &gt;_ Show Terminal
                </button>
              </>
            )}

            {runStage !== 'idle' && (
              <span style={{ fontSize: '0.82rem', opacity: 0.9 }}>{runMessage}</span>
            )}
          </div>

          {/* Transparent 3-step execution pipeline status */}
          {runStage !== 'idle' && (
            <div
              style={{
                marginTop: '12px',
                padding: '9px 11px',
                borderRadius: '5px',
                backgroundColor: 'var(--vscode-editor-background, #1a1a1a)',
                border: '1px solid var(--vscode-panel-border, #333)',
                fontSize: '0.8rem',
                display: 'flex',
                flexDirection: 'column',
                gap: '4px',
              }}
            >
              <div>
                ✓ <b>Step 1:</b> Attached CodeExplorer MCP server (6 read-only graph tools, {payloadKb} KB mission prompt)
              </div>
              <div style={{ color: runStage === 'error' ? '#f48771' : undefined }}>
                {runStage === 'calling_llm' || runStage === 'prompt_built'
                  ? `⟳ `
                  : runStage === 'error'
                    ? '✕ '
                    : runStage === 'cancelled'
                      ? '⊘ '
                      : '✓ '}
                <b>Step 2:</b> Agent exploring graph via MCP{' '}
                {isRunning ? `(${(elapsedMs / 1000).toFixed(1)}s elapsed — live in Terminal)` : elapsedMs > 0 ? `(${(elapsedMs / 1000).toFixed(1)}s)` : ''}
              </div>
              <div>
                {runStage === 'done'
                  ? `✓ `
                  : runStage === 'validating'
                    ? '⟳ '
                    : '○ '}
                <b>Step 3:</b> Validate JSON &amp; match canonical workspace modules
              </div>

              {runError && (
                <div style={{ marginTop: '6px', color: '#f48771', fontWeight: 500 }}>
                  Error: {runError}
                </div>
              )}

              {rawModelOutput && (
                <div style={{ marginTop: '4px' }}>
                  <button
                    type="button"
                    onClick={() => setShowRawOutput((v) => !v)}
                    style={linkBtnStyle}
                  >
                    {showRawOutput ? '▾ Hide Raw Model Response' : '▸ View Raw Model Response'}
                  </button>
                  {showRawOutput && (
                    <pre
                      style={{
                        marginTop: '6px',
                        maxHeight: '160px',
                        overflow: 'auto',
                        padding: '8px',
                        fontSize: '0.74rem',
                        backgroundColor: '#141414',
                        borderRadius: '4px',
                      }}
                    >
                      {rawModelOutput}
                    </pre>
                  )}
                </div>
              )}
            </div>
          )}
        </section>
      </div>

      {/* SECTION 3: Interactive Domain Cards Editor & Save Bar */}
      <section style={cardStyle}>
        <div
          style={{
            display: 'flex',
            flexWrap: 'wrap',
            justifyContent: 'space-between',
            alignItems: 'center',
            gap: '10px',
            marginBottom: '14px',
          }}
        >
          <div>
            <div style={{ display: 'flex', alignItems: 'center', gap: '8px' }}>
              <span style={{ fontWeight: 600, fontSize: '1rem', color: 'var(--vscode-foreground, #fff)' }}>
                3. Workspace Domains ({workingDomains.length})
              </span>
              {isDirty && (
                <span
                  style={{
                    fontSize: '0.74rem',
                    padding: '2px 8px',
                    borderRadius: '99px',
                    backgroundColor: 'rgba(0, 120, 212, 0.24)',
                    border: '1px solid #0078d4',
                    color: '#9cdcfe',
                    fontWeight: 600,
                  }}
                >
                  {isAiDraft ? (
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}><SparklesIcon size={11} /><span>Unsaved AI Draft — Review &amp; Save</span></span>
                  ) : (
                    '● Unsaved Edits'
                  )}
                </span>
              )}
              {saveToast && (
                <span style={{ fontSize: '0.8rem', color: '#73c991', fontWeight: 600 }}>
                  ✓ {saveToast}
                </span>
              )}
              {selectedUnits.size > 0 && (
                <span
                  style={{
                    display: 'inline-flex',
                    alignItems: 'center',
                    gap: '6px',
                    fontSize: '0.74rem',
                    padding: '2px 8px',
                    borderRadius: '99px',
                    backgroundColor: 'rgba(56, 189, 248, 0.16)',
                    border: '1px solid rgba(56, 189, 248, 0.45)',
                    color: '#7dd3fc',
                    fontWeight: 600,
                  }}
                >
                  <span>{selectedUnits.size} selected</span>
                  <button
                    type="button"
                    onClick={() => {
                      setSelectedUnits(new Map());
                      setSelectionAnchor(null);
                    }}
                    title="Clear selection (Esc)"
                    style={{
                      border: 0,
                      background: 'none',
                      color: 'inherit',
                      cursor: 'pointer',
                      padding: 0,
                      fontSize: '0.78rem',
                      lineHeight: 1,
                    }}
                  >
                    ×
                  </button>
                </span>
              )}
            </div>
            <div style={{ fontSize: '0.8rem', opacity: 0.78, marginTop: '2px' }}>
              Rename domains, edit descriptions, or drag &amp; drop modules between domains (<code>Ctrl</code> multi-select, <code>Shift</code> range) before saving to <code>.ce/domains.json</code>.
            </div>
          </div>

          <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
            {/* List / Tree display mode toggle */}
            <div
              role="group"
              aria-label="Module display mode"
              style={{
                display: 'inline-flex',
                borderRadius: '4px',
                overflow: 'hidden',
                border: '1px solid var(--vscode-panel-border, #454545)',
              }}
            >
              <button
                type="button"
                onClick={() => handleSetDisplayMode('list')}
                title="Display modules as a flat list"
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: '4px',
                  padding: '5px 9px',
                  border: 0,
                  backgroundColor:
                    displayMode === 'list'
                      ? 'rgba(56, 189, 248, 0.2)'
                      : 'var(--vscode-button-secondaryBackground, #313131)',
                  color:
                    displayMode === 'list'
                      ? '#7dd3fc'
                      : 'var(--vscode-button-secondaryForeground, #cccccc)',
                  fontSize: '0.78rem',
                  fontWeight: displayMode === 'list' ? 600 : 500,
                  cursor: 'pointer',
                }}
              >
                <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true">
                  <line x1="2.5" y1="4" x2="13.5" y2="4" />
                  <line x1="2.5" y1="8" x2="13.5" y2="8" />
                  <line x1="2.5" y1="12" x2="13.5" y2="12" />
                </svg>
                <span>List</span>
              </button>
              <button
                type="button"
                onClick={() => handleSetDisplayMode('tree')}
                title="Group modules by folder tree"
                style={{
                  display: 'inline-flex',
                  alignItems: 'center',
                  gap: '4px',
                  padding: '5px 9px',
                  border: 0,
                  borderLeft: '1px solid var(--vscode-panel-border, #454545)',
                  backgroundColor:
                    displayMode === 'tree'
                      ? 'rgba(56, 189, 248, 0.2)'
                      : 'var(--vscode-button-secondaryBackground, #313131)',
                  color:
                    displayMode === 'tree'
                      ? '#7dd3fc'
                      : 'var(--vscode-button-secondaryForeground, #cccccc)',
                  fontSize: '0.78rem',
                  fontWeight: displayMode === 'tree' ? 600 : 500,
                  cursor: 'pointer',
                }}
              >
                <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d="M2 3.5h4l1.2 1.5H14v7.5H2V3.5z" />
                </svg>
                <span>Tree</span>
              </button>
            </div>

            {/* Sort selector */}
            <select
              aria-label="Sort modules"
              title="Sort modules inside each domain"
              value={sortMode}
              onChange={(e) => handleSetSortMode(e.target.value as DomainUnitSortMode)}
              style={{
                padding: '5px 8px',
                borderRadius: '4px',
                backgroundColor: 'var(--vscode-dropdown-background, #2d2d2d)',
                color: 'var(--vscode-dropdown-foreground, #cccccc)',
                border: '1px solid var(--vscode-panel-border, #454545)',
                fontSize: '0.78rem',
                cursor: 'pointer',
              }}
            >
              <option value="name-asc">Sort: Name (A → Z)</option>
              <option value="name-desc">Sort: Name (Z → A)</option>
              <option value="path-asc">Sort: Path</option>
              <option value="language">Sort: Language</option>
              <option value="role">Sort: Role</option>
            </select>

            <button type="button" onClick={handleAddDomain} style={secondaryBtnStyle}>
              + Add Domain
            </button>
            {isDirty && (
              <button type="button" onClick={handleRevert} style={secondaryBtnStyle}>
                ↺ Revert
              </button>
            )}
            <button
              type="button"
              onClick={handleSaveDomains}
              disabled={isSaving || (workingDomains.length === 0 && savedConfig.domains.length === 0)}
              style={{
                ...primaryBtnStyle,
                backgroundColor: isDirty ? '#2ea043' : 'var(--vscode-button-background, #0e639c)',
              }}
            >
              <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
                <SaveIcon size={13} />
                <span>{isSaving ? 'Saving...' : 'Save to .ce/domains.json'}</span>
              </span>
            </button>
          </div>
        </div>

        {isLoadingInit && workingDomains.length === 0 ? (
          <div
            style={{
              padding: '24px 20px',
              textAlign: 'center',
              borderRadius: '6px',
              border: '1px dashed var(--vscode-panel-border, #444)',
              opacity: 0.78,
              fontSize: '0.88rem',
            }}
          >
            ⟳ Loading workspace domain configuration...
          </div>
        ) : workingDomains.length === 0 ? (
          <div
            style={{
              padding: '28px 20px',
              textAlign: 'center',
              borderRadius: '6px',
              border: '1px dashed var(--vscode-panel-border, #444)',
              opacity: 0.85,
            }}
          >
            <div style={{ fontSize: '1.02rem', fontWeight: 600, marginBottom: '6px' }}>
              No domains configured yet
            </div>
            <div style={{ fontSize: '0.85rem', opacity: 0.8 }}>
              Select an AI model in Step 2 and click <b>Identify Domains with AI</b> to generate a business domain map, or click <b>+ Add Domain</b> to group modules manually.
            </div>
          </div>
        ) : (
          <div
            style={{
              display: 'grid',
              gridTemplateColumns: 'repeat(auto-fill, minmax(330px, 1fr))',
              gap: '12px',
            }}
          >
            {workingDomains.map((dom, idx) => {
              const accent = dom.color || DOMAIN_COLORS[idx % DOMAIN_COLORS.length];
              const rawUnits: DomainUnitItem[] =
                isMonolith && (dom.paths?.length || 0) > 0
                  ? (dom.paths || []).map((p) => ({ label: p, isPath: true }))
                  : [
                      ...(dom.projects || []).map((p) => ({ label: p, isPath: false })),
                      ...(dom.paths || []).map((p) => ({ label: p, isPath: true })),
                    ];
              const sortedUnits = sortDomainUnits(rawUnits, sortMode, projectMetaMap);
              const domScopeKey = `dom:${dom.id || idx}`;
              const unitTree =
                displayMode === 'tree'
                  ? buildDomainUnitTree(rawUnits, sortMode, projectMetaMap)
                  : null;
              const units =
                unitTree !== null
                  ? flattenVisibleTreeUnits(unitTree, domScopeKey, collapsedFolders)
                  : sortedUnits;
              const visibleIdxByKey = new Map<string, number>();
              units.forEach((u, i) => visibleIdxByKey.set(`${u.isPath ? 'p' : 'm'}:${u.label.toLowerCase()}`, i));

              const movableCount = draggedUnits.filter((d) => d.sourceDomIdx !== idx).length;
              const isDropActive = dropTarget === idx && movableCount > 0;

              return (
                <div
                  key={dom.id || idx}
                  onClick={() => {
                    if (selectedUnits.size > 0) {
                      setSelectedUnits(new Map());
                      setSelectionAnchor(null);
                    }
                  }}
                  onDragOver={(e) => {
                    if (movableCount === 0) return;
                    e.preventDefault();
                    e.dataTransfer.dropEffect = 'move';
                    if (dropTarget !== idx) setDropTarget(idx);
                  }}
                  onDragLeave={(e) => {
                    if (!e.currentTarget.contains(e.relatedTarget as Node)) {
                      setDropTarget((prev) => (prev === idx ? null : prev));
                    }
                  }}
                  onDrop={(e) => {
                    e.preventDefault();
                    const toMove = draggedUnits.filter((d) => d.sourceDomIdx !== idx);
                    if (toMove.length > 0) {
                      assignUnitsToDomain(idx, toMove);
                    }
                    setDraggedUnits([]);
                    setDropTarget(null);
                    setSelectedUnits(new Map());
                    setSelectionAnchor(null);
                  }}
                  style={{
                    display: 'flex',
                    flexDirection: 'column',
                    gap: '8px',
                    padding: '12px 14px',
                    borderRadius: '6px',
                    backgroundColor: isDropActive
                      ? 'rgba(56, 189, 248, 0.11)'
                      : 'var(--vscode-editor-background, #1b1c1f)',
                    border: isDropActive
                      ? `1px dashed ${accent}`
                      : '1px solid var(--vscode-panel-border, #333)',
                    borderLeft: `4px solid ${accent}`,
                    boxShadow: isDropActive ? `0 0 0 1px ${accent}55` : undefined,
                    transition: 'background-color 0.12s ease, border-color 0.12s ease',
                  }}
                >
                  <div style={{ display: 'flex', alignItems: 'center', gap: '6px' }}>
                    <div
                      style={{ position: 'relative', flexShrink: 0 }}
                      onClick={(e) => e.stopPropagation()}
                    >
                      <button
                        type="button"
                        aria-label="Change domain icon"
                        title="Change domain icon"
                        onClick={() => setOpenIconPickerIdx((prev) => (prev === idx ? null : idx))}
                        style={{
                          width: '32px',
                          height: '32px',
                          padding: 0,
                          display: 'inline-flex',
                          alignItems: 'center',
                          justifyContent: 'center',
                          backgroundColor:
                            openIconPickerIdx === idx
                              ? 'rgba(56, 189, 248, 0.16)'
                              : 'var(--vscode-dropdown-background, #2d2d2d)',
                          color: accent,
                          border:
                            openIconPickerIdx === idx
                              ? `1px solid ${accent}`
                              : '1px solid var(--vscode-dropdown-border, #444)',
                          borderRadius: '4px',
                          cursor: 'pointer',
                        }}
                      >
                        <DomainIconSvg codicon={dom.codicon} size={16} color="currentColor" />
                      </button>

                      {openIconPickerIdx === idx && (
                        <div
                          role="listbox"
                          aria-label="Select domain icon"
                          style={{
                            position: 'absolute',
                            top: '36px',
                            left: 0,
                            zIndex: 50,
                            width: '190px',
                            padding: '4px',
                            borderRadius: '6px',
                            backgroundColor: 'var(--vscode-menu-background, #252526)',
                            border: '1px solid var(--vscode-menu-border, #454545)',
                            boxShadow: '0 8px 24px rgba(0, 0, 0, 0.45)',
                            display: 'flex',
                            flexDirection: 'column',
                            gap: '2px',
                          }}
                        >
                          {CODICON_OPTIONS.map((c) => {
                            const selected = (dom.codicon || 'symbol-namespace') === c.id;
                            return (
                              <button
                                key={c.id}
                                type="button"
                                role="option"
                                aria-selected={selected}
                                onClick={() => {
                                  updateDomainField(idx, { codicon: c.id, icon: undefined });
                                  setOpenIconPickerIdx(null);
                                }}
                                style={{
                                  display: 'flex',
                                  alignItems: 'center',
                                  gap: '8px',
                                  width: '100%',
                                  padding: '5px 8px',
                                  border: 0,
                                  borderRadius: '4px',
                                  backgroundColor: selected
                                    ? 'var(--vscode-list-activeSelectionBackground, #094771)'
                                    : 'transparent',
                                  color: selected
                                    ? 'var(--vscode-list-activeSelectionForeground, #ffffff)'
                                    : 'var(--vscode-menu-foreground, #cccccc)',
                                  fontSize: '0.8rem',
                                  textAlign: 'left',
                                  cursor: 'pointer',
                                }}
                              >
                                <DomainIconSvg
                                  codicon={c.id}
                                  size={14}
                                  color={selected ? '#ffffff' : accent}
                                />
                                <span>{c.label}</span>
                              </button>
                            );
                          })}
                        </div>
                      )}
                    </div>

                    <input
                      type="text"
                      value={dom.displayName}
                      onChange={(e) => updateDomainField(idx, { displayName: e.target.value })}
                      placeholder="Domain Name"
                      style={{
                        ...textInputStyle,
                        fontWeight: 600,
                        fontSize: '0.92rem',
                        flex: '1 1 auto',
                        minWidth: 0,
                      }}
                    />

                    <span
                      title={`${units.length} assigned module(s)`}
                      style={{
                        fontSize: '0.73rem',
                        fontWeight: 600,
                        padding: '2px 6px',
                        borderRadius: '99px',
                        backgroundColor: 'rgba(255,255,255,0.07)',
                        color: 'var(--vscode-descriptionForeground, #9ca3af)',
                        flexShrink: 0,
                      }}
                    >
                      {units.length}
                    </span>

                    <button
                      type="button"
                      onClick={() => removeDomain(idx)}
                      title="Remove domain (its modules move to Unassigned)"
                      style={{
                        ...tinyBtnStyle,
                        color: '#f48771',
                        flexShrink: 0,
                      }}
                    >
                      ✕
                    </button>
                  </div>

                  <input
                    type="text"
                    value={dom.description || ''}
                    onChange={(e) => updateDomainField(idx, { description: e.target.value })}
                    placeholder="Short description of domain responsibility..."
                    style={{
                      ...textInputStyle,
                      fontSize: '0.8rem',
                      opacity: 0.9,
                    }}
                  />

                  <div
                    style={{
                      display: 'flex',
                      flexDirection: 'column',
                      gap: '3px',
                      minHeight: '28px',
                    }}
                  >
                    {rawUnits.length === 0 && !isDropActive && (
                      <span style={{ fontSize: '0.77rem', opacity: 0.6, fontStyle: 'italic' }}>
                        No modules assigned yet — drag modules here
                      </span>
                    )}
                    {isDropActive && (
                      <span
                        style={{
                          fontSize: '0.75rem',
                          color: '#7dd3fc',
                          fontWeight: 600,
                          width: '100%',
                          marginBottom: '2px',
                        }}
                      >
                        {movableCount > 1
                          ? `↓ Drop ${movableCount} modules to move here`
                          : `↓ Drop “${draggedUnits.find((d) => d.sourceDomIdx !== idx)?.label}” to move here`}
                      </span>
                    )}
                    {(() => {
                      const renderUnitRow = (u: DomainUnitItem, depth = 0) => {
                        const meta = !u.isPath ? projectMetaMap.get(u.label.toLowerCase()) : undefined;
                        const tipParts = [u.label, 'Click to select · Ctrl+Click multi-select · Shift+Click range · Drag to move'];
                        if (meta?.path) tipParts.push(`Path: ${meta.path}`);
                        if (meta?.language) tipParts.push(`Language: ${meta.language}`);
                        if (meta?.role) tipParts.push(`Role: ${meta.role}`);
                        if (meta?.endpoints?.length) tipParts.push(`Endpoints: ${meta.endpoints.join(', ')}`);
                        if (meta?.databases?.length) tipParts.push(`Databases: ${meta.databases.join(', ')}`);
                        const uKey = makeUnitKey(idx, u.isPath, u.label);
                        const uIdx = visibleIdxByKey.get(`${u.isPath ? 'p' : 'm'}:${u.label.toLowerCase()}`) ?? 0;
                        const isSelected = selectedUnits.has(uKey);
                        const isBeingDragged = draggedUnits.some(
                          (d) => d.sourceDomIdx === idx && d.label.toLowerCase() === u.label.toLowerCase()
                        );
                        const secondaryTag =
                          sortMode === 'role'
                            ? meta?.role || meta?.language
                            : meta?.language || meta?.role;

                        return (
                          <div
                            key={`${u.isPath ? 'p' : 'm'}:${u.label}`}
                            draggable
                            onClick={(e) => handleUnitClick(e, idx, units, uIdx)}
                            onDragStart={(e) => startDragForUnit(e, idx, u)}
                            onDragEnd={() => {
                              setDraggedUnits([]);
                              setDropTarget(null);
                            }}
                            title={tipParts.join('\n')}
                            style={{
                              display: 'flex',
                              alignItems: 'center',
                              gap: '6px',
                              padding: '3px 7px',
                              marginLeft: depth > 0 ? `${depth * 14}px` : undefined,
                              borderRadius: '4px',
                              fontSize: '0.78rem',
                              backgroundColor: isSelected
                                ? 'rgba(56, 189, 248, 0.22)'
                                : 'rgba(255,255,255,0.045)',
                              border: isSelected
                                ? '1px solid #38bdf8'
                                : '1px solid rgba(255,255,255,0.08)',
                              color: isSelected ? '#e0f2fe' : undefined,
                              cursor: 'grab',
                              opacity: isBeingDragged ? 0.45 : 1,
                              userSelect: 'none',
                            }}
                          >
                            <span aria-hidden="true" style={{ opacity: 0.42, fontSize: '0.7rem', letterSpacing: '-1px', flexShrink: 0 }}>
                              ⋮⋮
                            </span>
                            <DomainIconSvg codicon={dom.codicon} size={12} color={isSelected ? '#7dd3fc' : accent} />
                            <span
                              style={{
                                flex: '1 1 auto',
                                minWidth: 0,
                                overflow: 'hidden',
                                textOverflow: 'ellipsis',
                                whiteSpace: 'nowrap',
                              }}
                            >
                              {u.label}
                            </span>
                            {secondaryTag && (
                              <span style={{ opacity: 0.58, fontSize: '0.7rem', flexShrink: 0 }}>
                                {secondaryTag}
                              </span>
                            )}
                            <button
                              type="button"
                              onClick={(e) => {
                                e.stopPropagation();
                                removeUnitFromDomain(idx, u.label, u.isPath);
                              }}
                              title="Unassign from this domain"
                              style={{
                                border: 0,
                                background: 'none',
                                color: 'inherit',
                                opacity: 0.65,
                                cursor: 'pointer',
                                padding: '0 2px',
                                fontSize: '0.8rem',
                                flexShrink: 0,
                              }}
                            >
                              ×
                            </button>
                          </div>
                        );
                      };

                      const renderFolderNode = (folder: DomainUnitFolderNode, depth: number): React.ReactNode => {
                        const collapseId = `${domScopeKey}:${folder.key}`;
                        const isCollapsed = collapsedFolders.has(collapseId);
                        return (
                          <React.Fragment key={collapseId}>
                            <div
                              draggable
                              onClick={(e) => {
                                e.stopPropagation();
                                toggleFolderCollapse(collapseId);
                              }}
                              onDragStart={(e) => {
                                e.stopPropagation();
                                const items: DraggableUnit[] = folder.allUnits.map((u) => ({
                                  label: u.label,
                                  isPath: u.isPath,
                                  sourceDomIdx: idx,
                                }));
                                setDraggedUnits(items);
                                e.dataTransfer.effectAllowed = 'move';
                                e.dataTransfer.setData('text/plain', items.map((i) => i.label).join(', '));
                              }}
                              onDragEnd={() => {
                                setDraggedUnits([]);
                                setDropTarget(null);
                              }}
                              title={`${folder.fullPath} (${folder.allUnits.length} modules) — Click to expand/collapse · Drag folder to move all modules`}
                              style={{
                                display: 'flex',
                                alignItems: 'center',
                                gap: '5px',
                                padding: '2px 6px',
                                marginLeft: depth > 0 ? `${depth * 14}px` : undefined,
                                borderRadius: '4px',
                                fontSize: '0.76rem',
                                color: 'var(--vscode-descriptionForeground, #9ca3af)',
                                backgroundColor: 'rgba(255,255,255,0.025)',
                                cursor: 'pointer',
                                userSelect: 'none',
                              }}
                            >
                              <span aria-hidden="true" style={{ width: '10px', textAlign: 'center', fontSize: '0.7rem' }}>
                                {isCollapsed ? '▸' : '▾'}
                              </span>
                              <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" style={{ flexShrink: 0, opacity: 0.85 }}>
                                <path d="M2 3.5h4l1.2 1.5H14v7.5H2V3.5z" />
                              </svg>
                              <span
                                style={{
                                  flex: '1 1 auto',
                                  minWidth: 0,
                                  overflow: 'hidden',
                                  textOverflow: 'ellipsis',
                                  whiteSpace: 'nowrap',
                                  fontWeight: 500,
                                }}
                              >
                                {folder.name}
                              </span>
                              <span style={{ opacity: 0.65, fontSize: '0.7rem', flexShrink: 0 }}>
                                {folder.allUnits.length}
                              </span>
                            </div>
                            {!isCollapsed && (
                              <>
                                {folder.folders.map((ch) => renderFolderNode(ch, depth + 1))}
                                {folder.units.map((u) => renderUnitRow(u, depth + 1))}
                              </>
                            )}
                          </React.Fragment>
                        );
                      };

                      if (unitTree) {
                        return (
                          <>
                            {unitTree.rootFolders.map((f) => renderFolderNode(f, 0))}
                            {unitTree.rootUnits.map((u) => renderUnitRow(u, 0))}
                          </>
                        );
                      }
                      return sortedUnits.map((u) => renderUnitRow(u, 0));
                    })()}
                  </div>

                  {unassignedUnits.length > 0 && (
                    <div style={{ marginTop: 'auto', paddingTop: '4px' }}>
                      <select
                        value=""
                        onChange={(e) => {
                          if (!e.target.value) return;
                          assignUnitToDomain(
                            idx,
                            e.target.value,
                            isMonolith && (skeleton?.sourceFolders.length || 0) > 0
                          );
                        }}
                        style={{
                          ...selectInputStyle,
                          padding: '4px 8px',
                          fontSize: '0.77rem',
                          opacity: 0.85,
                        }}
                      >
                        <option value="">+ Add unassigned module ({unassignedUnits.length} available)...</option>
                        {unassignedUnits.map((u) => (
                          <option key={u} value={u}>
                            {u}
                          </option>
                        ))}
                      </select>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}

        {/* Unassigned Pool Footer (also acts as a drop zone to unassign dragged modules) */}
        {(() => {
          const unassignable = draggedUnits.filter((d) => d.sourceDomIdx !== null);
          const asPath = isMonolith && (skeleton?.sourceFolders.length || 0) > 0;
          const rawUnassigned: DomainUnitItem[] = unassignedUnits.map((label) => ({ label, isPath: asPath }));
          const sortedUnassigned = sortDomainUnits(rawUnassigned, sortMode, projectMetaMap);
          const unassignedScopeKey = 'unassigned';
          const unassignedTree =
            displayMode === 'tree'
              ? buildDomainUnitTree(rawUnassigned, sortMode, projectMetaMap)
              : null;
          const unassignedList =
            unassignedTree !== null
              ? flattenVisibleTreeUnits(unassignedTree, unassignedScopeKey, collapsedFolders)
              : sortedUnassigned;
          const unassignedIdxByKey = new Map<string, number>();
          unassignedList.forEach((u, i) =>
            unassignedIdxByKey.set(`${u.isPath ? 'p' : 'm'}:${u.label.toLowerCase()}`, i)
          );
          if (workingDomains.length === 0 || (unassignedUnits.length === 0 && unassignable.length === 0)) {
            return null;
          }

          const renderUnassignedRow = (u: DomainUnitItem, depth = 0) => {
            const uKey = makeUnitKey(null, u.isPath, u.label);
            const uIdx = unassignedIdxByKey.get(`${u.isPath ? 'p' : 'm'}:${u.label.toLowerCase()}`) ?? 0;
            const isSelected = selectedUnits.has(uKey);
            const isBeingDragged = draggedUnits.some(
              (d) => d.sourceDomIdx === null && d.label.toLowerCase() === u.label.toLowerCase()
            );
            const meta = !u.isPath ? projectMetaMap.get(u.label.toLowerCase()) : undefined;
            const secondaryTag =
              sortMode === 'role' ? meta?.role || meta?.language : meta?.language || meta?.role;

            return (
              <div
                key={u.label}
                draggable
                onClick={(e) => handleUnitClick(e, null, unassignedList, uIdx)}
                onDragStart={(e) => startDragForUnit(e, null, u)}
                onDragEnd={() => {
                  setDraggedUnits([]);
                  setDropTarget(null);
                }}
                title="Click to select · Ctrl+Click multi-select · Shift+Click range · Drag onto a domain card"
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: '6px',
                  padding: '3px 8px',
                  marginLeft: depth > 0 ? `${depth * 14}px` : undefined,
                  borderRadius: '4px',
                  backgroundColor: isSelected
                    ? 'rgba(56, 189, 248, 0.22)'
                    : 'var(--vscode-editor-background, #1e1e1e)',
                  border: isSelected
                    ? '1px solid #38bdf8'
                    : '1px solid var(--vscode-panel-border, #3c3c3c)',
                  color: isSelected ? '#e0f2fe' : undefined,
                  fontSize: '0.78rem',
                  cursor: 'grab',
                  opacity: isBeingDragged ? 0.45 : 1,
                  userSelect: 'none',
                }}
              >
                <span aria-hidden="true" style={{ opacity: 0.45, fontSize: '0.7rem', letterSpacing: '-1px', flexShrink: 0 }}>
                  ⋮⋮
                </span>
                <span
                  style={{
                    flex: '1 1 auto',
                    minWidth: 0,
                    overflow: 'hidden',
                    textOverflow: 'ellipsis',
                    whiteSpace: 'nowrap',
                  }}
                >
                  {u.label}
                </span>
                {secondaryTag && (
                  <span style={{ opacity: 0.58, fontSize: '0.7rem', flexShrink: 0 }}>
                    {secondaryTag}
                  </span>
                )}
                <select
                  value=""
                  onClick={(e) => e.stopPropagation()}
                  onChange={(e) => {
                    const targetIdx = Number(e.target.value);
                    if (!Number.isNaN(targetIdx)) {
                      assignUnitToDomain(targetIdx, u.label, u.isPath);
                    }
                  }}
                  style={{
                    backgroundColor: 'var(--vscode-dropdown-background, #2d2d2d)',
                    color: 'var(--vscode-dropdown-foreground, #ccc)',
                    border: '1px solid var(--vscode-dropdown-border, #454545)',
                    borderRadius: '3px',
                    fontSize: '0.73rem',
                    padding: '1px 4px',
                    flexShrink: 0,
                  }}
                >
                  <option value="">Assign to...</option>
                  {workingDomains.map((d, dIdx) => (
                    <option key={d.id || dIdx} value={dIdx}>
                      {d.displayName}
                    </option>
                  ))}
                </select>
              </div>
            );
          };

          const renderUnassignedFolder = (folder: DomainUnitFolderNode, depth: number): React.ReactNode => {
            const collapseId = `${unassignedScopeKey}:${folder.key}`;
            const isCollapsed = collapsedFolders.has(collapseId);
            return (
              <React.Fragment key={collapseId}>
                <div
                  draggable
                  onClick={(e) => {
                    e.stopPropagation();
                    toggleFolderCollapse(collapseId);
                  }}
                  onDragStart={(e) => {
                    e.stopPropagation();
                    const items: DraggableUnit[] = folder.allUnits.map((u) => ({
                      label: u.label,
                      isPath: u.isPath,
                      sourceDomIdx: null,
                    }));
                    setDraggedUnits(items);
                    e.dataTransfer.effectAllowed = 'move';
                    e.dataTransfer.setData('text/plain', items.map((i) => i.label).join(', '));
                  }}
                  onDragEnd={() => {
                    setDraggedUnits([]);
                    setDropTarget(null);
                  }}
                  title={`${folder.fullPath} (${folder.allUnits.length} modules) — Click to expand/collapse · Drag folder onto a domain`}
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: '5px',
                    padding: '2px 6px',
                    marginLeft: depth > 0 ? `${depth * 14}px` : undefined,
                    borderRadius: '4px',
                    fontSize: '0.76rem',
                    color: '#e3b341',
                    backgroundColor: 'rgba(210, 153, 34, 0.08)',
                    cursor: 'pointer',
                    userSelect: 'none',
                  }}
                >
                  <span aria-hidden="true" style={{ width: '10px', textAlign: 'center', fontSize: '0.7rem' }}>
                    {isCollapsed ? '▸' : '▾'}
                  </span>
                  <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" style={{ flexShrink: 0 }}>
                    <path d="M2 3.5h4l1.2 1.5H14v7.5H2V3.5z" />
                  </svg>
                  <span style={{ flex: '1 1 auto', minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', fontWeight: 500 }}>
                    {folder.name}
                  </span>
                  <span style={{ opacity: 0.75, fontSize: '0.7rem', flexShrink: 0 }}>
                    {folder.allUnits.length}
                  </span>
                </div>
                {!isCollapsed && (
                  <>
                    {folder.folders.map((ch) => renderUnassignedFolder(ch, depth + 1))}
                    {folder.units.map((u) => renderUnassignedRow(u, depth + 1))}
                  </>
                )}
              </React.Fragment>
            );
          };

          return (
            <div
              onClick={() => {
                if (selectedUnits.size > 0) {
                  setSelectedUnits(new Map());
                  setSelectionAnchor(null);
                }
              }}
              onDragOver={(e) => {
                if (unassignable.length === 0) return;
                e.preventDefault();
                e.dataTransfer.dropEffect = 'move';
                if (dropTarget !== 'unassigned') setDropTarget('unassigned');
              }}
              onDragLeave={(e) => {
                if (!e.currentTarget.contains(e.relatedTarget as Node)) {
                  setDropTarget((prev) => (prev === 'unassigned' ? null : prev));
                }
              }}
              onDrop={(e) => {
                e.preventDefault();
                if (unassignable.length > 0) {
                  removeUnitsFromDomains(unassignable);
                }
                setDraggedUnits([]);
                setDropTarget(null);
                setSelectedUnits(new Map());
                setSelectionAnchor(null);
              }}
              style={{
                marginTop: '16px',
                padding: '12px 14px',
                borderRadius: '6px',
                backgroundColor:
                  dropTarget === 'unassigned'
                    ? 'rgba(210, 153, 34, 0.22)'
                    : 'rgba(210, 153, 34, 0.1)',
                border:
                  dropTarget === 'unassigned'
                    ? '1px dashed #e3b341'
                    : '1px solid rgba(210, 153, 34, 0.35)',
                transition: 'background-color 0.12s ease, border-color 0.12s ease',
              }}
            >
              <div style={{ fontSize: '0.84rem', fontWeight: 600, color: '#cca700', marginBottom: '8px' }}>
                Unassigned Workspace Modules ({unassignedUnits.length})
                {dropTarget === 'unassigned' && unassignable.length > 0 && (
                  <span style={{ marginLeft: '8px', fontWeight: 500, color: '#facc15' }}>
                    {unassignable.length > 1
                      ? `— Drop ${unassignable.length} modules here to unassign`
                      : `— Drop “${unassignable[0].label}” here to unassign`}
                  </span>
                )}
              </div>
              <div style={{ display: 'flex', flexDirection: 'column', gap: '4px' }}>
                {unassignedUnits.length === 0 && (
                  <span style={{ fontSize: '0.77rem', opacity: 0.75, fontStyle: 'italic' }}>
                    Drop modules here to unassign them from their domains
                  </span>
                )}
                {unassignedTree ? (
                  <>
                    {unassignedTree.rootFolders.map((f) => renderUnassignedFolder(f, 0))}
                    {unassignedTree.rootUnits.map((u) => renderUnassignedRow(u, 0))}
                  </>
                ) : (
                  sortedUnassigned.map((u) => renderUnassignedRow(u, 0))
                )}
              </div>
            </div>
          );
        })()}
      </section>
    </div>
  );
};

const cardStyle: React.CSSProperties = {
  backgroundColor: 'var(--vscode-sideBar-background, #252526)',
  border: '1px solid var(--vscode-panel-border, #333)',
  borderRadius: '7px',
  padding: '16px 18px',
};

const statBoxStyle: React.CSSProperties = {
  padding: '8px 10px',
  borderRadius: '5px',
  backgroundColor: 'var(--vscode-editor-background, #1e1e1e)',
  border: '1px solid var(--vscode-panel-border, #333)',
  textAlign: 'center',
};

const miniChipStyle: React.CSSProperties = {
  fontSize: '0.73rem',
  padding: '1px 6px',
  borderRadius: '3px',
  backgroundColor: 'rgba(255,255,255,0.06)',
  border: '1px solid rgba(255,255,255,0.1)',
};

const fieldLabelStyle: React.CSSProperties = {
  display: 'block',
  fontSize: '0.79rem',
  fontWeight: 600,
  marginBottom: '5px',
};

const textInputStyle: React.CSSProperties = {
  width: '100%',
  padding: '6px 9px',
  backgroundColor: 'var(--vscode-input-background, #3c3c3c)',
  color: 'var(--vscode-input-foreground, #fff)',
  border: '1px solid var(--vscode-input-border, #555)',
  borderRadius: '4px',
  fontSize: '0.84rem',
  boxSizing: 'border-box',
};

const selectInputStyle: React.CSSProperties = {
  width: '100%',
  padding: '6px 9px',
  backgroundColor: 'var(--vscode-dropdown-background, #3c3c3c)',
  color: 'var(--vscode-dropdown-foreground, #fff)',
  border: '1px solid var(--vscode-dropdown-border, #555)',
  borderRadius: '4px',
  fontSize: '0.84rem',
  boxSizing: 'border-box',
};

const primaryBtnStyle: React.CSSProperties = {
  padding: '7px 14px',
  borderRadius: '4px',
  border: 0,
  backgroundColor: 'var(--vscode-button-background, #0e639c)',
  color: 'var(--vscode-button-foreground, #ffffff)',
  fontWeight: 600,
  fontSize: '0.84rem',
  cursor: 'pointer',
};

const secondaryBtnStyle: React.CSSProperties = {
  padding: '6px 11px',
  borderRadius: '4px',
  border: '1px solid var(--vscode-panel-border, #454545)',
  backgroundColor: 'var(--vscode-button-secondaryBackground, #313131)',
  color: 'var(--vscode-button-secondaryForeground, #cccccc)',
  fontWeight: 500,
  fontSize: '0.82rem',
  cursor: 'pointer',
};

const tinyBtnStyle: React.CSSProperties = {
  padding: '3px 8px',
  borderRadius: '4px',
  border: '1px solid var(--vscode-panel-border, #454545)',
  backgroundColor: 'transparent',
  color: 'var(--vscode-foreground, #cccccc)',
  fontSize: '0.75rem',
  cursor: 'pointer',
};

const linkBtnStyle: React.CSSProperties = {
  padding: 0,
  border: 0,
  background: 'none',
  color: 'var(--vscode-textLink-foreground, #3794ff)',
  fontSize: '0.78rem',
  cursor: 'pointer',
};
