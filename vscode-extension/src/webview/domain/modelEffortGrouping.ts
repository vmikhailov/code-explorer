export type ReasoningEffortKey = 'default' | 'low' | 'medium' | 'high' | 'xhigh' | 'max';

export interface EffortGroupableInput {
  key: string;
  modelId: string;
  rawName: string;
  vendor: string;
  provider: string;
}

export interface EffortVariantEntry<T extends EffortGroupableInput> {
  effort: ReasoningEffortKey;
  effortLabel: string;
  key: string;
  item: T;
}

export interface ModelFamilyGroup<T extends EffortGroupableInput> {
  familyKey: string;
  baseName: string;
  vendor: string;
  displayLabel: string;
  variants: EffortVariantEntry<T>[];
  hasMultipleEfforts: boolean;
}

const EFFORT_RANK: Record<ReasoningEffortKey, number> = {
  low: 1,
  medium: 2,
  high: 3,
  xhigh: 4,
  max: 5,
  default: 6,
};

const EFFORT_DISPLAY_LABEL: Record<ReasoningEffortKey, string> = {
  low: 'Low (Fast)',
  medium: 'Medium (Balanced)',
  high: 'High (Deep)',
  xhigh: 'XHigh (Max)',
  max: 'Max',
  default: 'Default',
};

const PAREN_EFFORT_RE = /\s*\((low|medium|high|xhigh|max)\)\s*/i;
const AT_EFFORT_RE = /@(low|medium|high|xhigh|max)$/i;

export function parseModelBaseAndEffort(
  rawName: string,
  modelId: string
): { baseName: string; effort: ReasoningEffortKey } {
  const nameStr = String(rawName || '').trim();
  const idStr = String(modelId || '').trim();

  const parenMatch = nameStr.match(PAREN_EFFORT_RE);
  if (parenMatch) {
    const effort = parenMatch[1].toLowerCase() as ReasoningEffortKey;
    const baseName = nameStr.replace(PAREN_EFFORT_RE, ' ').replace(/\s+/g, ' ').trim();
    return { baseName: baseName || nameStr, effort };
  }

  const atMatch = idStr.match(AT_EFFORT_RE);
  if (atMatch) {
    const effort = atMatch[1].toLowerCase() as ReasoningEffortKey;
    return { baseName: nameStr || idStr.replace(AT_EFFORT_RE, ''), effort };
  }

  return { baseName: nameStr || idStr, effort: 'default' };
}

export function groupModelsByReasoningEffort<T extends EffortGroupableInput>(
  items: readonly T[]
): ModelFamilyGroup<T>[] {
  const byFamily = new Map<string, ModelFamilyGroup<T>>();

  for (const item of items) {
    const { baseName, effort } = parseModelBaseAndEffort(item.rawName, item.modelId);
    const familyKey = `${item.provider}|${item.vendor}|${baseName.toLowerCase()}`;
    let group = byFamily.get(familyKey);

    if (!group) {
      const hasVendor = baseName.toLowerCase().includes(item.vendor.toLowerCase());
      const displayLabel = hasVendor || !item.vendor ? baseName : `${baseName} (${item.vendor})`;
      group = {
        familyKey,
        baseName,
        vendor: item.vendor,
        displayLabel,
        variants: [],
        hasMultipleEfforts: false,
      };
      byFamily.set(familyKey, group);
    }

    if (!group.variants.some((v) => v.effort === effort)) {
      group.variants.push({
        effort,
        effortLabel: EFFORT_DISPLAY_LABEL[effort],
        key: item.key,
        item,
      });
    }
  }

  const groups = Array.from(byFamily.values());
  for (const g of groups) {
    g.variants.sort((a, b) => EFFORT_RANK[a.effort] - EFFORT_RANK[b.effort]);
    g.hasMultipleEfforts = g.variants.length > 1;
  }
  return groups;
}

/**
 * Picks the best matching variant in `targetGroup` when the user switches the Model dropdown,
 * preserving their chosen reasoning effort (`low`/`medium`/`high`/`xhigh`) when supported,
 * clamping `xhigh`/`max` to `high` if the new model tops out at `high`, and defaulting to `medium`.
 */
export function resolveBestEffortVariant<T extends EffortGroupableInput>(
  targetGroup: ModelFamilyGroup<T>,
  previousEffort?: ReasoningEffortKey
): EffortVariantEntry<T> {
  const variants = targetGroup.variants;
  if (variants.length === 0) {
    throw new Error('ModelFamilyGroup must contain at least one variant.');
  }

  if (previousEffort && previousEffort !== 'default') {
    const exact = variants.find((v) => v.effort === previousEffort);
    if (exact) return exact;

    if (previousEffort === 'xhigh' || previousEffort === 'max') {
      const high = variants.find((v) => v.effort === 'high');
      if (high) return high;
    }
  }

  const medium = variants.find((v) => v.effort === 'medium');
  if (medium) return medium;

  return variants[0];
}
