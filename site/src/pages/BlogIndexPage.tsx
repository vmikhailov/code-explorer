import React, { useEffect, useMemo, useState } from 'react';
import { BLOG_POSTS, BLOG_SECTIONS, type BlogSectionId } from '../generated/blogData';
import { XRaySubmitForm } from '../components/XRaySubmitForm';

type SectionFilter = 'all' | BlogSectionId;

function readInitialSection(): SectionFilter {
  if (typeof window === 'undefined') return 'all';
  const param = new URLSearchParams(window.location.search).get('section');
  if (param === 'engineering' || param === 'architecture-x-ray') {
    return param;
  }
  return 'all';
}

export const BlogIndexPage: React.FC = () => {
  const [activeSection, setActiveSection] = useState<SectionFilter>('all');

  useEffect(() => {
    setActiveSection(readInitialSection());
    const onPopState = () => setActiveSection(readInitialSection());
    window.addEventListener('popstate', onPopState);
    return () => window.removeEventListener('popstate', onPopState);
  }, []);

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

  const selectSection = (next: SectionFilter) => {
    setActiveSection(next);
    if (typeof window !== 'undefined') {
      const url = new URL(window.location.href);
      if (next === 'all') {
        url.searchParams.delete('section');
      } else {
        url.searchParams.set('section', next);
      }
      window.history.replaceState({}, '', `${url.pathname}${url.search}`);
    }
  };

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
            <button
              type="button"
              role="tab"
              aria-selected={activeSection === 'all'}
              className="blog-section-tab"
              onClick={() => selectSection('all')}
            >
              <span>All</span>
              <span className="blog-section-count">{counts.all}</span>
            </button>
            {BLOG_SECTIONS.map((sec) => (
              <button
                key={sec.id}
                type="button"
                role="tab"
                aria-selected={activeSection === sec.id}
                className="blog-section-tab"
                onClick={() => selectSection(sec.id)}
              >
                <span>{sec.label}</span>
                <span className="blog-section-count">{counts[sec.id]}</span>
              </button>
            ))}
          </div>

          {activeSectionMeta && (
            <div className="blog-section-banner">
              <p className="blog-section-banner-title">{activeSectionMeta.label}</p>
              <p className="blog-section-banner-desc">{activeSectionMeta.description}</p>
            </div>
          )}

          {activeSection === 'architecture-x-ray' && (
            <XRaySubmitForm sourcePage="/blog?section=architecture-x-ray" compact />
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
                <button
                  type="button"
                  className="link-quiet"
                  onClick={() => selectSection('all')}
                >
                  View all articles
                </button>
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
            <XRaySubmitForm sourcePage="/blog" />
          )}
        </div>
      </section>
    </main>
  );
};
