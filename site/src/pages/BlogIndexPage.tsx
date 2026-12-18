import React, { useEffect, useMemo, useState } from 'react';
import {
  BLOG_POSTS,
  BLOG_SECTIONS,
  BLOG_SECTION_ROUTE_BY_ID,
  type BlogSectionId,
} from '../generated/blogData';
import { XRaySubmitForm } from '../components/XRaySubmitForm';

type SectionFilter = 'all' | BlogSectionId;

export interface BlogIndexPageProps {
  initialSection?: SectionFilter;
}

function readLegacyQuerySection(): BlogSectionId | null {
  if (typeof window === 'undefined') return null;
  const param = new URLSearchParams(window.location.search).get('section');
  if (param === 'engineering' || param === 'architecture-x-ray') {
    return param;
  }
  if (param === 'x-ray' || param === 'xray') {
    return 'architecture-x-ray';
  }
  return null;
}

export const BlogIndexPage: React.FC<BlogIndexPageProps> = ({ initialSection = 'all' }) => {
  const [activeSection, setActiveSection] = useState<SectionFilter>(initialSection);

  useEffect(() => {
    const legacy = initialSection === 'all' ? readLegacyQuerySection() : null;
    if (legacy) {
      setActiveSection(legacy);
      if (typeof window !== 'undefined') {
        const targetRoute = BLOG_SECTION_ROUTE_BY_ID[legacy];
        window.history.replaceState({}, '', `${targetRoute}${window.location.hash}`);
      }
      return;
    }
    setActiveSection(initialSection);
  }, [initialSection]);

  const counts = useMemo(() => {
    const map: Record<SectionFilter, number> = {
      all: BLOG_POSTS.length,
      engineering: 0,
      'architecture-x-ray': 0,
    };
    for (const p of BLOG_POSTS) {
      map[p.section] = (map[p.section] || 0) + 1;
    }
    return map;
  }, []);

  const filteredPosts = useMemo(
    () =>
      activeSection === 'all'
        ? BLOG_POSTS
        : BLOG_POSTS.filter((p) => p.section === activeSection),
    [activeSection],
  );

  const activeSectionMeta = useMemo(
    () => BLOG_SECTIONS.find((s) => s.id === activeSection) || null,
    [activeSection],
  );

  return (
    <main id="main-content" className="page-blog">
      <section className="blog-index-hero">
        <div className="wrap">
          <div className="blog-index-head">
            <div>
              <h1 className="blog-index-title">Blog</h1>
              <p className="blog-index-lede">
                Field notes on architecture governance, coding agents, and Architecture X-Ray
                teardowns of real open-source codebases.
              </p>
            </div>
            <div className="blog-index-actions">
              <a href="#submit-repo" className="btn btn-primary blog-submit-cta">
                Submit a repo
              </a>
              <a href="/rss.xml" className="btn blog-rss-btn">
                RSS Feed
              </a>
            </div>
          </div>

          <div className="blog-section-tabs" role="tablist" aria-label="Blog sections">
            <a
              href="/blog"
              role="tab"
              aria-selected={activeSection === 'all'}
              className="blog-section-tab"
            >
              <span>All</span>
              <span className="blog-section-count">{counts.all}</span>
            </a>
            {BLOG_SECTIONS.map((sec) => (
              <a
                key={sec.id}
                href={sec.routePath}
                role="tab"
                aria-selected={activeSection === sec.id}
                className="blog-section-tab"
              >
                <span>{sec.label}</span>
                <span className="blog-section-count">{counts[sec.id]}</span>
              </a>
            ))}
          </div>

          {activeSectionMeta && (
            <div className="blog-section-banner">
              <p className="blog-section-banner-title">{activeSectionMeta.label}</p>
              <p className="blog-section-banner-desc">{activeSectionMeta.description}</p>
            </div>
          )}

          {activeSection === 'architecture-x-ray' && (
            <XRaySubmitForm sourcePage="/blog/x-ray" compact />
          )}

          {filteredPosts.length === 0 ? (
            <div className="blog-empty-card">
              <h2 className="blog-empty-title">First Architecture X-Ray issues in progress</h2>
              <p className="blog-empty-desc">
                Each teardown indexes a real open-source repository locally with CodeExplorer to
                map its services, queues, database tables, and hidden cross-module coupling.
                Subscribe via RSS to get the first issue when it drops.
              </p>
              <div className="blog-empty-actions">
                <a href="/rss.xml" className="btn">
                  Subscribe via RSS
                </a>
                <a href="/blog" className="link-quiet">
                  View all articles
                </a>
              </div>
            </div>
          ) : (
            <div className="blog-list">
              {filteredPosts.map((post) => (
                <article key={post.slug} className="blog-card">
                  <div className="blog-card-meta">
                    <span
                      className={`blog-card-section ${
                        post.section === 'architecture-x-ray' ? 'blog-card-section--xray' : ''
                      }`}
                    >
                      {post.sectionLabel}
                    </span>
                    {post.repo && <span className="blog-card-repo">{post.repo}</span>}
                    <span className="blog-meta-sep" aria-hidden="true" />
                    <time dateTime={post.date}>{post.dateDisplay}</time>
                    <span className="blog-meta-sep" aria-hidden="true" />
                    <span>{post.readingMinutes} min read</span>
                    {post.tags.length > 0 && (
                      <div className="blog-tags" aria-label="Post tags">
                        {post.tags.map((tag) => (
                          <span key={tag} className="blog-tag">
                            {tag}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>
                  <h2 className="blog-card-title">
                    <a href={post.routePath}>{post.title}</a>
                  </h2>
                  <p className="blog-card-desc">{post.description}</p>
                  <a href={post.routePath} className="link-quiet blog-card-link">
                    Read article
                  </a>
                </article>
              ))}
            </div>
          )}

          {activeSection !== 'architecture-x-ray' && (
            <XRaySubmitForm sourcePage={activeSectionMeta?.routePath ?? '/blog'} />
          )}
        </div>
      </section>
    </main>
  );
};
