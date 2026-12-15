import React from 'react';

export type CloudIconKind =
  | 'internet'
  | 'cloudflare'
  | 'kv'
  | 'k8s'
  | 'ingress'
  | 'pod'
  | 'docker'
  | 'postgres'
  | 'redis'
  | 'storage'
  | 'secret'
  | 's3'
  | 'queue'
  | 'cloud'
  | 'server'
  | 'terraform';

export interface CloudServiceIconProps {
  kind: string;
  size?: number;
  style?: React.CSSProperties;
}

/**
 * Provider-specific crisp outline SVG icons for Cloud Deployment Map
 * (Kubernetes, Docker, Cloudflare, RDS/Postgres, Redis, S3/R2, SQS, Ingress, Secrets, Terraform).
 */
export const CloudServiceIcon: React.FC<CloudServiceIconProps> = ({
  kind,
  size = 18,
  style,
}) => {
  const common: React.SVGProps<SVGSVGElement> = {
    width: size,
    height: size,
    viewBox: '0 0 24 24',
    fill: 'none',
    stroke: 'currentColor',
    strokeWidth: 1.75,
    strokeLinecap: 'round',
    strokeLinejoin: 'round',
    style: { display: 'inline-block', verticalAlign: 'middle', flexShrink: 0, ...style },
  };

  switch (kind) {
    case 'internet':
      return (
        <svg {...common}>
          <circle cx="12" cy="12" r="9.5" />
          <path d="M2.5 12h19" />
          <path d="M12 2.5a14 14 0 0 1 3.8 9.5A14 14 0 0 1 12 21.5a14 14 0 0 1-3.8-9.5A14 14 0 0 1 12 2.5Z" />
        </svg>
      );
    case 'cloudflare':
      return (
        <svg {...common}>
          <path d="M17.5 19H7a5 5 0 0 1-.8-9.93A6.5 6.5 0 0 1 18.8 11h.2a4 4 0 0 1-1.5 8Z" />
          <path d="M11 13.5 14 11l-1 3.5h2.5L12 18l1-3.5h-2Z" />
        </svg>
      );
    case 'kv':
      return (
        <svg {...common}>
          <rect x="3" y="4" width="18" height="6" rx="1.5" />
          <rect x="3" y="14" width="18" height="6" rx="1.5" />
          <path d="M7 7h.01M11 7h6M7 17h.01M11 17h6" />
        </svg>
      );
    case 'k8s':
      return (
        <svg {...common}>
          <polygon points="12 2 20.5 6.8 20.5 17.2 12 22 3.5 17.2 3.5 6.8" />
          <circle cx="12" cy="12" r="3" />
          <path d="M12 2v7M20.5 6.8l-6 3.5M20.5 17.2l-6-3.5M12 22v-7M3.5 17.2l6-3.5M3.5 6.8l6 3.5" />
        </svg>
      );
    case 'ingress':
      return (
        <svg {...common}>
          <path d="M3 12h6" />
          <path d="m7 9 3 3-3 3" />
          <rect x="11" y="4" width="10" height="6" rx="1.5" />
          <rect x="11" y="14" width="10" height="6" rx="1.5" />
          <path d="M10 12h1" />
        </svg>
      );
    case 'pod':
      return (
        <svg {...common}>
          <path d="m12 2 8.5 4.9v10.2L12 22l-8.5-4.9V6.9L12 2Z" />
          <path d="m3.5 6.9 8.5 5 8.5-5" />
          <path d="M12 22V11.9" />
        </svg>
      );
    case 'docker':
      return (
        <svg {...common}>
          <rect x="4" y="9" width="4" height="3.5" rx=".5" />
          <rect x="9" y="9" width="4" height="3.5" rx=".5" />
          <rect x="14" y="9" width="4" height="3.5" rx=".5" />
          <rect x="9" y="4.5" width="4" height="3.5" rx=".5" />
          <path d="M2 14.5c1.5 3.5 5 5.5 10 5.5 6.5 0 9.5-3.2 10-7.5-1.4-.3-2.5-.1-3.3.5-.6-1.2-1.8-1.7-1.8-1.7" />
        </svg>
      );
    case 'postgres':
      return (
        <svg {...common}>
          <ellipse cx="12" cy="5.5" rx="8" ry="3" />
          <path d="M4 5.5v13c0 1.66 3.58 3 8 3s8-1.34 8-3v-13" />
          <path d="M4 12c0 1.66 3.58 3 8 3s8-1.34 8-3" />
        </svg>
      );
    case 'redis':
      return (
        <svg {...common}>
          <polygon points="12 3 21 7.5 12 12 3 7.5" />
          <polyline points="3 12 12 16.5 21 12" />
          <polyline points="3 16.5 12 21 21 16.5" />
        </svg>
      );
    case 'storage':
      return (
        <svg {...common}>
          <rect x="3" y="4" width="18" height="16" rx="2" />
          <path d="M3 10h18" />
          <path d="M7 15h4" />
          <circle cx="17" cy="15" r="1" />
        </svg>
      );
    case 'secret':
      return (
        <svg {...common}>
          <rect x="5" y="11" width="14" height="9" rx="2" />
          <path d="M8 11V7a4 4 0 0 1 8 0v4" />
          <circle cx="12" cy="15.5" r="1" />
        </svg>
      );
    case 's3':
      return (
        <svg {...common}>
          <path d="M5 7c0-1.7 3.1-3 7-3s7 1.3 7 3l-1.5 11.5c-.2 1.4-2.6 2.5-5.5 2.5s-5.3-1.1-5.5-2.5L5 7Z" />
          <path d="M5 7c0 1.7 3.1 3 7 3s7-1.3 7-3" />
        </svg>
      );
    case 'queue':
      return (
        <svg {...common}>
          <rect x="3" y="5" width="4" height="14" rx="1" />
          <rect x="10" y="5" width="4" height="14" rx="1" />
          <path d="M17 12h4" />
          <path d="m19 9 3 3-3 3" />
        </svg>
      );
    case 'terraform':
      return (
        <svg {...common}>
          <polygon points="3 4 9 7.5 9 14.5 3 11" />
          <polygon points="10.5 8.5 16.5 12 16.5 19 10.5 15.5" />
          <polygon points="10.5 1 16.5 4.5 16.5 10.5 10.5 7" />
          <polygon points="18 8.5 21 6.8 21 13.8 18 15.5" />
        </svg>
      );
    case 'cloud':
      return (
        <svg {...common}>
          <path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z" />
        </svg>
      );
    default:
      return (
        <svg {...common}>
          <rect x="2" y="2" width="20" height="8" rx="2" />
          <rect x="2" y="14" width="20" height="8" rx="2" />
          <line x1="6" y1="6" x2="6.01" y2="6" />
          <line x1="6" y1="18" x2="6.01" y2="18" />
        </svg>
      );
  }
};
