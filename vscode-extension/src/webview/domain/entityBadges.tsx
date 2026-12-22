import React from 'react';
import { EntityKind, NodeContentMode } from './types';
import {
  ENTITY_ICON_SPECS,
  EntityBadgeSpec,
  HEXAGON_ASPECT_RATIO,
  HEXAGON_OUTER_PATH,
  HEXAGON_VIEWBOX_HEIGHT,
  HEXAGON_VIEWBOX_WIDTH,
  NodeShape,
  getEntityIconSpec,
  resolveEntityKind,
} from './iconRegistry';

export { HEXAGON_ASPECT_RATIO };

export type { NodeShape };
export type EntityBadgeMeta = EntityBadgeSpec;
export const ENTITY_BADGES: Record<string, EntityBadgeMeta> = ENTITY_ICON_SPECS;
export { resolveEntityKind };

export function getEntityBadgeMeta(kind: EntityKind | string): EntityBadgeMeta {
  return getEntityIconSpec(kind);
}

const BADGE_SVG_CACHE = new Map<string, string>();

export interface NodeBadgeOptions {
  isGroup?: boolean;
  count?: number;
  contentMode?: NodeContentMode;
  metricText?: string;
}

/**
 * Returns a Data URI for the graph node badge containing the white vector icon
 * and optional code or metric text. Cached for fast Cytoscape rendering.
 * Defaults to `contentMode: 'icon'` (clean centered vector icon without 3-letter acronym).
 *
 * Collapsed clusters / groups (`isGroup: true` or `kind: 'Group'`) render a flat-top
 * dashed hexagonal inner contour matching Cytoscape's `round-hexagon` shape and a high-contrast
 * dark pill behind the `×N` member count so clusters stand out immediately from single nodes.
 */
export function getNodeBadgeSvgDataUri(
  kind: EntityKind | string,
  options?: NodeBadgeOptions
): string {
  const isGroup = Boolean(options?.isGroup);
  const count = options?.count;
  const contentMode: NodeContentMode = options?.contentMode ?? 'icon';
  const metricText = options?.metricText ?? '';
  const cacheKey = `${kind}:${contentMode}:${isGroup ? `grp:${count ?? ''}` : 'single'}:${metricText}`;
  const cached = BADGE_SVG_CACHE.get(cacheKey);
  if (cached) return cached;

  const meta = getEntityBadgeMeta(kind);
  const isHex = isGroup || meta.shape === 'round-hexagon';

  const vbW = isHex ? HEXAGON_VIEWBOX_WIDTH : 64;
  const vbH = isHex ? HEXAGON_VIEWBOX_HEIGHT : 64;
  const cx = vbW / 2;

  let rawSvg: string;
  if (contentMode === 'code') {
    const centerText = isGroup && count && count > 0 ? `×${count}` : meta.code;
    const len = centerText.length;
    const fontSize = len <= 2 ? '18' : len === 3 ? '16' : len === 4 ? '13.5' : '11.5';
    const letterSpacing = len <= 2 ? '0.8' : len === 3 ? '0.6' : '0.3';
    rawSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${vbW} ${vbH}" width="${vbW}" height="${vbH}"><text x="${cx}" y="32.5" text-anchor="middle" dominant-baseline="central" fill="rgba(255, 255, 255, 0.96)" font-family="system-ui, -apple-system, Segoe UI, Roboto, sans-serif" font-size="${fontSize}" font-weight="600" letter-spacing="${letterSpacing}">${centerText}</text></svg>`;
  } else {
    let bottomText = '';
    if (contentMode === 'icon-code') {
      bottomText = isGroup && count && count > 0 ? `${meta.code} ×${count}` : meta.code;
    } else if (contentMode === 'metric') {
      if (isGroup && count && count > 0) {
        bottomText = `×${count}`;
      } else {
        bottomText = metricText;
      }
    } else {
      // 'icon' mode ("Icon Only"): pure centered icon with no metric or ×N count badge
      bottomText = '';
    }

    if (!bottomText) {
      const iconScale = isHex ? 1.04 : 1.16;
      rawSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${vbW} ${vbH}" width="${vbW}" height="${vbH}"><g transform="translate(${cx}, 32) scale(${iconScale}) translate(-32, -24.5)" stroke="#ffffff" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" fill="none" opacity="0.92">${meta.rawIconSvg.trim()}</g></svg>`;
    } else if (isGroup) {
      const fontSize = bottomText.length > 5 ? '8.6' : '10.2';
      const letterSpacing = bottomText.length > 5 ? '0.2' : '0.4';
      const pillW = Math.min(40, Math.max(24, Math.round(bottomText.length * 5.6 + 10)));
      const pillX = ((vbW - pillW) / 2).toFixed(1);
      rawSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${vbW} ${vbH}" width="${vbW}" height="${vbH}"><g transform="translate(${cx}, 23) scale(0.86) translate(-32, -24.5)" stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none" opacity="0.92">${meta.rawIconSvg.trim()}</g><rect x="${pillX}" y="39" width="${pillW}" height="12.5" rx="6.25" fill="rgba(9, 13, 22, 0.56)" /><text x="${cx}" y="48.2" text-anchor="middle" fill="rgba(255, 255, 255, 0.92)" font-family="system-ui, -apple-system, Segoe UI, Roboto, sans-serif" font-size="${fontSize}" font-weight="500" letter-spacing="${letterSpacing}">${bottomText}</text></svg>`;
    } else {
      const fontSize = bottomText.length > 5 ? '9.2' : '10.8';
      const letterSpacing = bottomText.length > 5 ? '0.3' : '0.5';
      const iconTranslate = isHex ? ` transform="translate(${cx - 32}, 0)"` : '';
      rawSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${vbW} ${vbH}" width="${vbW}" height="${vbH}"><g${iconTranslate} stroke="#ffffff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none" opacity="0.92">${meta.rawIconSvg.trim()}</g><text x="${cx}" y="50" text-anchor="middle" fill="rgba(255, 255, 255, 0.92)" font-family="system-ui, -apple-system, Segoe UI, Roboto, sans-serif" font-size="${fontSize}" font-weight="500" letter-spacing="${letterSpacing}">${bottomText}</text></svg>`;
    }
  }

  const uri = `data:image/svg+xml;utf8,${encodeURIComponent(rawSvg.replace(/\s+/g, ' '))}`;
  BADGE_SVG_CACHE.set(cacheKey, uri);
  return uri;
}

export interface EntityNodeBadgeProps {
  kind: EntityKind | string;
  size?: number;
  showCode?: boolean;
  isGroup?: boolean;
  className?: string;
  style?: React.CSSProperties;
  title?: string;
}

/**
 * Renders the node badge matching the global 3-shape ontology grammar:
 * - Circle (`ellipse`) for single code / workload / logical entities
 * - Rounded square (`round-rectangle`) for data stores, brokers, external & filesystem entities
 * - Rounded hexagon (`round-hexagon`) for clusters and collapsed groups
 */
export const EntityNodeBadge: React.FC<EntityNodeBadgeProps> = ({
  kind,
  size = 24,
  showCode = false,
  isGroup = false,
  className,
  style,
  title,
}) => {
  const meta = getEntityBadgeMeta(kind);
  const effectiveShape: NodeShape = isGroup ? 'round-hexagon' : meta.shape;
  const tooltip = title ?? `${meta.label} (${meta.code})`;

  if (effectiveShape === 'round-hexagon') {
    const strokeW = size <= 18 ? 4 : size >= 36 ? 3 : 3.5;
    const hexBorder = isGroup ? '#cbd5e1' : meta.borderColor;
    return (
      <span
        className={className}
        title={tooltip}
        style={{
          width: size,
          height: size,
          minWidth: size,
          display: 'inline-flex',
          alignItems: 'center',
          justifyContent: 'center',
          flexShrink: 0,
          lineHeight: 1,
          userSelect: 'none',
          ...style,
        }}
      >
        <svg viewBox="0 0 74 64" width={size} height={size} style={{ display: 'block' }}>
          <path d={HEXAGON_OUTER_PATH} fill={meta.bgColor} stroke={hexBorder} strokeWidth={strokeW} />
          <g
            transform={
              showCode
                ? 'translate(37, 23) scale(0.86) translate(-32, -24.5)'
                : 'translate(37, 32) scale(1.04) translate(-32, -24.5)'
            }
            stroke="#ffffff"
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
            fill="none"
            opacity="0.92"
            dangerouslySetInnerHTML={{ __html: meta.rawIconSvg }}
          />
          {showCode && (
            <text
              x="37"
              y="50"
              textAnchor="middle"
              fill="#ffffff"
              fontFamily="system-ui, -apple-system, Segoe UI, Roboto, sans-serif"
              fontSize="11"
              fontWeight="800"
              letterSpacing="0.6"
            >
              {meta.code}
            </text>
          )}
        </svg>
      </span>
    );
  }

  const borderWidth = size <= 18 ? 1 : size >= 36 ? 2 : 1.5;
  const borderRadius = effectiveShape === 'round-rectangle' ? Math.max(4, Math.round(size * 0.22)) : '50%';

  return (
    <span
      className={className}
      title={tooltip}
      style={{
        width: size,
        height: size,
        minWidth: size,
        borderRadius,
        backgroundColor: meta.bgColor,
        border: `${borderWidth}px solid ${meta.borderColor}`,
        display: 'inline-flex',
        alignItems: 'center',
        justifyContent: 'center',
        flexShrink: 0,
        boxSizing: 'border-box',
        overflow: 'hidden',
        lineHeight: 1,
        userSelect: 'none',
        ...style,
      }}
    >
      {showCode ? (
        <svg viewBox="0 0 64 64" width="100%" height="100%" style={{ display: 'block' }}>
          <g
            stroke="#ffffff"
            strokeWidth="2.4"
            strokeLinecap="round"
            strokeLinejoin="round"
            fill="none"
            opacity="0.95"
            dangerouslySetInnerHTML={{ __html: meta.rawIconSvg }}
          />
          <text
            x="32"
            y="50"
            textAnchor="middle"
            fill="#ffffff"
            fontFamily="system-ui, -apple-system, Segoe UI, Roboto, sans-serif"
            fontSize="11.5"
            fontWeight="800"
            letterSpacing="0.8"
          >
            {meta.code}
          </text>
        </svg>
      ) : (
        <svg viewBox="14 6 36 36" width="68%" height="68%" style={{ display: 'block' }}>
          <g
            stroke="#ffffff"
            strokeWidth="2.4"
            strokeLinecap="round"
            strokeLinejoin="round"
            fill="none"
            opacity="0.95"
            dangerouslySetInnerHTML={{ __html: meta.rawIconSvg }}
          />
        </svg>
      )}
    </span>
  );
};

export interface EntityCodeBadgeProps {
  kind: EntityKind | string;
  className?: string;
  style?: React.CSSProperties;
}

/**
 * Compact pill badge showing the 3-letter code (`SVC`, `APP`, `DB`, etc.) in the entity's theme color.
 */
export const EntityCodeBadge: React.FC<EntityCodeBadgeProps> = ({ kind, className, style }) => {
  const meta = getEntityBadgeMeta(kind);
  return (
    <span
      className={className}
      style={{
        display: 'inline-block',
        fontSize: '9px',
        fontWeight: 700,
        padding: '1px 5px',
        borderRadius: 4,
        backgroundColor: meta.bgColor,
        color: '#ffffff',
        letterSpacing: '0.4px',
        lineHeight: 1.2,
        flexShrink: 0,
        userSelect: 'none',
        ...style,
      }}
    >
      {meta.code}
    </span>
  );
};
