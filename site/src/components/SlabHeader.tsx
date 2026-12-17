import React, { useEffect, useState } from 'react';

export interface SlabHeaderProps {
  currentRoute: string;
}

const HOME_ROUTE = '/';
const ARCH_ROUTE = '/architectures';
const ONT_ROUTE = '/ontology';
const BENCH_ROUTE = '/benchmarks';
const BENCH_PREFIX = '/benchmarks/';
const BLOG_ROUTE = '/blog';
const BLOG_PREFIX = '/blog/';
const DEFAULT_VERSION = 'v2.3.2';
const VERSION_JSON_URL = '/version.json';
const VERSION_PREFIX = 'v';
const FOOTER_VER_ID = 'footerCeVersion';
const NO_CACHE_OPTIONS: RequestInit = { cache: 'no-cache' };

function parseSemVerTuple(ver: string): [number, number, number] {
  const clean = ver.startsWith(VERSION_PREFIX) ? ver.slice(1) : ver;
  const parts = clean.split('.').map((n) => parseInt(n, 10) || 0);
  return [parts[0] || 0, parts[1] || 0, parts[2] || 0];
}

function isNewerOrEqualSemVer(candidate: string, baseline: string): boolean {
  const [cMaj, cMin, cPat] = parseSemVerTuple(candidate);
  const [bMaj, bMin, bPat] = parseSemVerTuple(baseline);
  if (cMaj !== bMaj) return cMaj > bMaj;
  if (cMin !== bMin) return cMin > bMin;
  return cPat >= bPat;
}

export const SlabHeader: React.FC<SlabHeaderProps> = ({ currentRoute }) => {
  const [releaseVersion, setReleaseVersion] = useState<string>(DEFAULT_VERSION);
  const [isScrolled, setIsScrolled] = useState<boolean>(false);
  const [menuOpen, setMenuOpen] = useState<boolean>(false);

  useEffect(() => {
    setMenuOpen(false);
  }, [currentRoute]);

  useEffect(() => {
    if (!menuOpen) return undefined;
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === 'Escape') {
        setMenuOpen(false);
      }
    };
    const onResize = (): void => {
      if (window.innerWidth > 780) {
        setMenuOpen(false);
      }
    };
    const prevOverflow = document.body.style.overflow;
    document.body.style.overflow = 'hidden';
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('resize', onResize);
    return () => {
      document.body.style.overflow = prevOverflow;
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('resize', onResize);
    };
  }, [menuOpen]);

  useEffect(() => {
    const onScroll = (): void => {
      setIsScrolled(window.scrollY > 8);
    };
    window.addEventListener('scroll', onScroll, { passive: true });
    onScroll();
    return () => window.removeEventListener('scroll', onScroll);
  }, []);

  useEffect(() => {
    fetch(VERSION_JSON_URL, NO_CACHE_OPTIONS)
      .then((r) => (r.ok ? r.json() : null))
      .then((data: { tag_name?: string; version?: string } | null) => {
        const rawVer = data && (data.tag_name || data.version);
        if (rawVer) {
          const v = rawVer.startsWith(VERSION_PREFIX) ? rawVer : `${VERSION_PREFIX}${rawVer}`;
          if (isNewerOrEqualSemVer(v, DEFAULT_VERSION)) {
            setReleaseVersion(v);
            const footerVer = document.getElementById(FOOTER_VER_ID);
            if (footerVer) {
              footerVer.textContent = v;
            }
          }
        }
      })
      .catch(() => {
        // Keep static default version when version.json is unavailable
      });
  }, [currentRoute]);

  const isHome = currentRoute === HOME_ROUTE;
  const isArch = currentRoute === ARCH_ROUTE;
  const isOnt = currentRoute === ONT_ROUTE;
  const isBench = currentRoute === BENCH_ROUTE || currentRoute.startsWith(BENCH_PREFIX);
  const isBlog = currentRoute === BLOG_ROUTE || currentRoute.startsWith(BLOG_PREFIX);

  const queryHref = isHome ? '#playground' : '/#playground';
  const gatesHref = isHome ? '#gates' : '/#gates';
  const installHref = isHome ? '#install' : '/#install';

  return (
    <>
      <a className="skip-link" href="#main-content">
        Skip to content
      </a>
      <header className={`site-nav${isScrolled || menuOpen ? ' is-scrolled' : ''}`}>
        <div className="wrap nav-bar">
          <a href="/" className="wordmark" aria-label="CodeExplorer home" onClick={() => setMenuOpen(false)}>
            <svg className="wordmark-glyph" viewBox="0 0 32 32" aria-hidden="true">
              <circle
                cx="16"
                cy="16"
                r="13"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeDasharray="2 3"
              />
              <circle
                cx="16"
                cy="16"
                r="7.5"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                opacity=".55"
              />
              <circle cx="16" cy="16" r="3" fill="var(--signal)" />
              <circle cx="27.2" cy="9.5" r="2" fill="var(--svc)" />
              <circle cx="6" cy="22" r="2" fill="var(--db)" />
            </svg>
            <span>CodeExplorer</span>
          </a>

          <nav aria-label="Primary">
            <ul className="nav-links">
              <li className="nav-anchor-item">
                <a href={queryHref}>Query</a>
              </li>
              <li className="nav-anchor-item">
                <a href={gatesHref}>Gates</a>
              </li>
              <li>
                <a href="/architectures" aria-current={isArch ? 'page' : undefined}>
                  Architectures
                </a>
              </li>
              <li>
                <a href="/ontology" aria-current={isOnt ? 'page' : undefined}>
                  Ontology
                </a>
              </li>
              <li>
                <a href="/benchmarks" aria-current={isBench ? 'page' : undefined}>
                  Benchmarks
                </a>
              </li>
              <li>
                <a href="/blog" aria-current={isBlog ? 'page' : undefined}>
                  Blog
                </a>
              </li>
            </ul>
          </nav>

          <div className="nav-actions">
            <div className="nav-meta">
              <a
                href="https://github.com/vmikhailov/code-explorer"
                target="_blank"
                rel="noopener"
                className="nav-icon-link"
                aria-label="CodeExplorer on GitHub"
                title="GitHub"
              >
                <svg className="nav-github-icon" viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M12 .5C5.65.5.5 5.65.5 12c0 5.08 3.29 9.39 7.86 10.91.58.11.79-.25.79-.56 0-.28-.01-1.02-.02-2-3.2.7-3.87-1.54-3.87-1.54-.52-1.33-1.28-1.69-1.28-1.69-1.05-.72.08-.7.08-.7 1.16.08 1.77 1.19 1.77 1.19 1.03 1.76 2.7 1.25 3.36.96.1-.75.4-1.25.73-1.54-2.55-.29-5.24-1.28-5.24-5.69 0-1.26.45-2.29 1.19-3.09-.12-.29-.52-1.46.11-3.05 0 0 .97-.31 3.18 1.18a11.06 11.06 0 0 1 5.79 0c2.21-1.49 3.18-1.18 3.18-1.18.63 1.59.23 2.76.11 3.05.74.8 1.19 1.83 1.19 3.09 0 4.42-2.69 5.39-5.26 5.68.41.36.78 1.06.78 2.14 0 1.55-.01 2.79-.01 3.17 0 .31.21.68.8.56A11.51 11.51 0 0 0 23.5 12C23.5 5.65 18.35.5 12 .5Z" />
                </svg>
              </a>
              <a
                href="https://github.com/vmikhailov/code-explorer/releases/latest"
                target="_blank"
                rel="noopener"
                className="nav-version"
                id="heroReleaseBadge"
                aria-label="Latest CodeExplorer release"
              >
                {releaseVersion}
              </a>
            </div>
            <a href={installHref} className="btn btn--primary btn--sm" onClick={() => setMenuOpen(false)}>
              Install
            </a>
            <button
              type="button"
              className="nav-burger"
              aria-label={menuOpen ? 'Close navigation menu' : 'Open navigation menu'}
              aria-expanded={menuOpen}
              aria-controls="mobile-nav-drawer"
              onClick={() => setMenuOpen((prev) => !prev)}
            >
              <svg className="nav-burger-icon" viewBox="0 0 24 24" aria-hidden="true">
                {menuOpen ? (
                  <path
                    d="M6 6L18 18M18 6L6 18"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                  />
                ) : (
                  <path
                    d="M4 7H20M4 12H20M4 17H20"
                    stroke="currentColor"
                    strokeWidth="2"
                    strokeLinecap="round"
                  />
                )}
              </svg>
            </button>
          </div>
        </div>
      </header>

      {menuOpen && (
        <div
          id="mobile-nav-drawer"
          className="mobile-nav-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label="Mobile navigation"
          onClick={(e) => {
            if (e.target === e.currentTarget) {
              setMenuOpen(false);
            }
          }}
        >
          <nav className="mobile-nav-panel" aria-label="Mobile primary">
            <ul className="mobile-nav-links">
              <li>
                <a href={queryHref} onClick={() => setMenuOpen(false)}>
                  Query
                </a>
              </li>
              <li>
                <a href={gatesHref} onClick={() => setMenuOpen(false)}>
                  Gates
                </a>
              </li>
              <li>
                <a
                  href="/architectures"
                  aria-current={isArch ? 'page' : undefined}
                  onClick={() => setMenuOpen(false)}
                >
                  Architectures
                </a>
              </li>
              <li>
                <a
                  href="/ontology"
                  aria-current={isOnt ? 'page' : undefined}
                  onClick={() => setMenuOpen(false)}
                >
                  Ontology
                </a>
              </li>
              <li>
                <a
                  href="/benchmarks"
                  aria-current={isBench ? 'page' : undefined}
                  onClick={() => setMenuOpen(false)}
                >
                  Benchmarks
                </a>
              </li>
              <li>
                <a
                  href="/blog"
                  aria-current={isBlog ? 'page' : undefined}
                  onClick={() => setMenuOpen(false)}
                >
                  Blog
                </a>
              </li>
            </ul>
            <div className="mobile-nav-foot">
              <a
                href="https://github.com/vmikhailov/code-explorer"
                target="_blank"
                rel="noopener"
                onClick={() => setMenuOpen(false)}
              >
                GitHub
              </a>
              <a
                href="https://github.com/vmikhailov/code-explorer/releases/latest"
                target="_blank"
                rel="noopener"
                className="mobile-nav-ver"
                onClick={() => setMenuOpen(false)}
              >
                {releaseVersion}
              </a>
              <a href="/rss.xml" onClick={() => setMenuOpen(false)}>
                RSS Feed
              </a>
            </div>
          </nav>
        </div>
      )}
    </>
  );
};
