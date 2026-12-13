import React from 'react';
import { EntityKind, NodeContentMode } from './types';
import {
  ENTITY_ICON_SPECS,
  EntityBadgeSpec,
  HEXAGON_ASPECT_RATIO,
  HEXAGON_INNER_DASHED_PATH,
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
  const clusterRing = isHex
    ? `<path d="${HEXAGON_INNER_DASHED_PATH}" fill="none" stroke="rgba(255,255,255,0.68)" stroke-width="1.65" stroke-dasharray="4 2" />`
    : '';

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
    // 'icon' mode: clean centered icon, only show ×N badge if it's a collapsed group
    if (isGroup && count && count > 0) {
      bottomText = `×${count}`;
    }
  }

  const vbW = isHex ? HEXAGON_VIEWBOX_WIDTH : 64;
  const vbH = isHex ? HEXAGON_VIEWBOX_HEIGHT : 64;
  const cx = vbW / 2;

  let rawSvg: string;
  if (!bottomText) {
    const iconScale = isHex ? 1.12 : 1.26;
    rawSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${vbW} ${vbH}" width="${vbW}" height="${vbH}">${clusterRing}<g transform="translate(${cx}, 32) scale(${iconScale}) translate(-32, -24.5)" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" fill="none" opacity="0.96">${meta.rawIconSvg.trim()}</g></svg>`;
  } else if (isGroup) {
    const fontSize = bottomText.length > 5 ? '8.8' : '10.8';
    const letterSpacing = bottomText.length > 5 ? '0.3' : '0.6';
    const pillW = Math.min(42, Math.max(25, Math.round(bottomText.length * 6.0 + 10)));
    const pillX = ((vbW - pillW) / 2).toFixed(1);
    rawSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${vbW} ${vbH}" width="${vbW}" height="${vbH}">${clusterRing}<g transform="translate(${cx}, 22.5) scale(0.92) translate(-32, -24.5)" stroke="#ffffff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" fill="none" opacity="0.97">${meta.rawIconSvg.trim()}</g><rect x="${pillX}" y="38.5" width="${pillW}" height="13.5" rx="6.75" fill="rgba(9, 13, 22, 0.80)" stroke="rgba(255, 255, 255, 0.52)" stroke-width="1" /><text x="${cx}" y="48.5" text-anchor="middle" fill="#ffffff" font-family="system-ui, -apple-system, Segoe UI, Roboto, sans-serif" font-size="${fontSize}" font-weight="800" letter-spacing="${letterSpacing}">${bottomText}</text></svg>`;
  } else {
    const fontSize = bottomText.length > 5 ? '9.5' : '11.5';
    const letterSpacing = bottomText.length > 5 ? '0.4' : '0.8';
    const iconTranslate = isHex ? ` transform="translate(${cx - 32}, 0)"` : '';
    rawSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${vbW} ${vbH}" width="${vbW}" height="${vbH}">${clusterRing}<g${iconTranslate} stroke="#ffffff" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round" fill="none" opacity="0.95">${meta.rawIconSvg.trim()}</g><text x="${cx}" y="50" text-anchor="middle" fill="#ffffff" font-family="system-ui, -apple-system, Segoe UI, Roboto, sans-serif" font-size="${fontSize}" font-weight="800" letter-spacing="${letterSpacing}">${bottomText}</text></svg>`;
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
          <path
            d={HEXAGON_INNER_DASHED_PATH}
            fill="none"
            stroke="rgba(255,255,255,0.62)"
            strokeWidth={size <= 20 ? 2.1 : 1.65}
            strokeDasharray="4 2"
          />
          <g
            transform={
              showCode
                ? 'translate(37, 22.5) scale(0.92) translate(-32, -24.5)'
                : 'translate(37, 32) scale(1.12) translate(-32, -24.5)'
            }
            stroke="#ffffff"
            strokeWidth="2.5"
            strokeLinecap="round"
            strokeLinejoin="round"
            fill="none"
            opacity="0.96"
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
