import React, { useEffect, useMemo, useState } from 'react';
import {
  BLOG_POSTS,
  BLOG_SECTIONS,
  type BlogSectionId,
} from '../generated/blogData';
import { XRaySubmitForm } from '../components/XRaySubmitForm';

type SectionTab = 'all' | BlogSectionId | 'submit';

export interface BlogIndexPageProps {
  initialSection?: SectionTab;
}

export const BlogIndexPage: React.FC<BlogIndexPageProps> = ({ initialSection = 'all' }) => {
  const [activeSection, setActiveSection] = useState<SectionTab>(initialSection);
  const [query, setQuery] = useState('');
  const [selectedTags, setSelectedTags] = useState<string[]>([]);

  useEffect(() => {
    setActiveSection(initialSection);
    setSelectedTags([]);
  }, [initialSection]);

  const counts = useMemo(() => {
    const map: Record<'all' | BlogSectionId, number> = {
      all: BLOG_POSTS.length,
      engineering: 0,
      'architecture-x-ray': 0,
    };
    for (const p of BLOG_POSTS) {
      map[p.section] = (map[p.section] || 0) + 1;
    }
    return map;
  }, []);

  const sectionPosts = useMemo(() => {
    if (activeSection === 'submit') return [];
    if (activeSection === 'all') return BLOG_POSTS;
    return BLOG_POSTS.filter((p) => p.section === activeSection);
  }, [activeSection]);

  const availableTags = useMemo(() => {
    const freq = new Map<string, number>();
    for (const post of sectionPosts) {
      for (const tag of post.tags) {
        if (activeSection === 'architecture-x-ray' && tag === 'architecture-x-ray') {
          continue;
        }
        freq.set(tag, (freq.get(tag) || 0) + 1);
      }
    }
    return [...freq.entries()]
      .sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]))
      .map(([tag, count]) => ({ tag, count }));
  }, [sectionPosts, activeSection]);

  const filteredPosts = useMemo(() => {
    const q = query.trim().toLowerCase();
    return sectionPosts.filter((post) => {
      if (selectedTags.length > 0) {
        const hasAll = selectedTags.every((t) => post.tags.includes(t));
        if (!hasAll) return false;
      }
      if (!q) return true;
      const haystack = [
        post.title,
        post.description,
        post.repo || '',
        post.sectionLabel,
        post.xraySummary?.commit || '',
        ...(post.xraySummary?.findings.map((f) => `${f.label} ${f.detail}`) || []),
        ...post.tags,
        ...post.stack,
      ]
        .join(' ')
        .toLowerCase();
      return haystack.includes(q);
    });
  }, [sectionPosts, selectedTags, query]);

  const activeSectionMeta = useMemo(
    () =>
      activeSection === 'all' || activeSection === 'submit'
        ? null
        : BLOG_SECTIONS.find((s) => s.id === activeSection) || null,
    [activeSection],
  );

  const toggleTag = (tag: string) => {
    setSelectedTags((prev) =>
      prev.includes(tag) ? prev.filter((t) => t !== tag) : [...prev, tag],
    );
  };

  const hasActiveFilter = query.trim().length > 0 || selectedTags.length > 0;

  const clearFilters = () => {
    setQuery('');
    setSelectedTags([]);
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
              <a href="/blog/submit" className="btn btn-primary blog-submit-cta">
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
            <a
              href="/blog/submit"
              role="tab"
              aria-selected={activeSection === 'submit'}
              className="blog-section-tab blog-section-tab--submit"
            >
              <span>Submit a repo</span>
            </a>
          </div>

          {activeSection === 'submit' ? (
            <div className="blog-submit-section">
              <XRaySubmitForm sourcePage="/blog/submit" />
            </div>
          ) : (
            <>
              {activeSectionMeta && (
                <div className="blog-section-banner">
                  <p className="blog-section-banner-title">{activeSectionMeta.label}</p>
                  <p className="blog-section-banner-desc">{activeSectionMeta.description}</p>
                </div>
              )}

              <div className="blog-filter-bar" role="search" aria-label="Filter articles">
                <div className="blog-filter-search-row">
                  <div className="blog-filter-input-wrap">
                    <input
                      type="search"
                      className="blog-filter-input"
                      placeholder="Filter by repo, language, topic, or title..."
                      aria-label="Filter articles"
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                    />
                  </div>
                  <div className="blog-filter-status">
                    <span className="blog-filter-count">
                      {hasActiveFilter
                        ? `Showing ${filteredPosts.length} of ${sectionPosts.length}`
                        : `${sectionPosts.length} ${sectionPosts.length === 1 ? 'article' : 'articles'}`}
                    </span>
                    {hasActiveFilter && (
                      <button
                        type="button"
                        className="blog-filter-clear"
                        onClick={clearFilters}
                      >
                        Clear filters
                      </button>
                    )}
                  </div>
                </div>

                {availableTags.length > 0 && (
                  <div className="blog-filter-tags" role="group" aria-label="Filter by tag">
                    {availableTags.map(({ tag, count }) => {
                      const active = selectedTags.includes(tag);
                      return (
                        <button
                          key={tag}
                          type="button"
                          className={`blog-filter-pill${active ? ' is-active' : ''}`}
                          aria-pressed={active}
                          onClick={() => toggleTag(tag)}
                        >
                          <span>{tag}</span>
                          <span className="blog-filter-pill-count">{count}</span>
                        </button>
                      );
                    })}
                  </div>
                )}
              </div>

              {filteredPosts.length === 0 ? (
                <div className="blog-empty-card">
                  <h2 className="blog-empty-title">No matching articles</h2>
                  <p className="blog-empty-desc">
                    Nothing in this section matches your current search or tag selection. Clear the
                    filters or nominate a repository for an Architecture X-Ray teardown.
                  </p>
                  <div className="blog-empty-actions">
                    <button type="button" className="btn" onClick={clearFilters}>
                      Clear filters
                    </button>
                    <a href="/blog/submit" className="link-quiet">
                      Submit a repo for X-Ray
                    </a>
                  </div>
                </div>
              ) : activeSection === 'architecture-x-ray' ? (
                <div className="xray-tile-grid">
                  {filteredPosts.map((post) => {
                    const iconSrc = post.ogImage.replace(/^https:\/\/code-explorer\.app/, '');
                    const tileTitle = post.title.replace(/^Inside\s+[^:]+:\s*/i, '');
                    const specs = [
                      post.xraySummary?.loc,
                      post.xraySummary?.files,
                      post.xraySummary?.projects,
                    ].filter(Boolean) as string[];
                    return (
                      <a key={post.slug} href={post.routePath} className="xray-tile-card">
                        <div className="xray-tile-media">
                          <img
                            src={iconSrc}
                            alt={post.title}
                            loading="lazy"
                            decoding="async"
                          />
                          {post.xraySummary?.scanTime && (
                            <span className="xray-tile-badge">{post.xraySummary.scanTime}</span>
                          )}
                        </div>
                        <div className="xray-tile-body">
                          <div className="xray-tile-meta">
                            {post.repo && <span className="xray-tile-repo">{post.repo}</span>}
                            {post.xraySummary?.commit && (
                              <span className="xray-tile-commit">@{post.xraySummary.commit}</span>
                            )}
                          </div>
                          <h2 className="xray-tile-title">{tileTitle}</h2>
                          {specs.length > 0 && (
                            <div className="xray-tile-specs">
                              {specs.map((metric) => (
                                <span key={metric} className="blog-card-spec-chip">
                                  {metric}
                                </span>
                              ))}
                            </div>
                          )}
                          <div className="xray-tile-foot">
                            <span className="xray-tile-read">{post.readingMinutes} min read</span>
                            <span className="xray-tile-cta">Read X-Ray →</span>
                          </div>
                        </div>
                      </a>
                    );
                  })}
                </div>
              ) : (
                <div className="blog-list">
                  {filteredPosts.map((post) => (
                    <article key={post.slug} className="blog-card">
                      <div className="blog-card-meta">
                        <span
                          className={`blog-card-section ${
                            post.section === 'architecture-x-ray'
                              ? 'blog-card-section--xray'
                              : ''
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
                            {post.tags.map((tag) => {
                              const active = selectedTags.includes(tag);
                              return (
                                <button
                                  key={tag}
                                  type="button"
                                  className={`blog-tag blog-tag--btn${active ? ' is-active' : ''}`}
                                  aria-pressed={active}
                                  onClick={() => toggleTag(tag)}
                                >
                                  {tag}
                                </button>
                              );
                            })}
                          </div>
                        )}
                      </div>
                      <h2 className="blog-card-title">
                        <a href={post.routePath}>{post.title}</a>
                      </h2>
                      {post.xraySummary ? (
                        <div className="blog-card-xray">
                          <div className="blog-card-specs">
                            {[
                              post.xraySummary.commit ? `@${post.xraySummary.commit}` : null,
                              post.xraySummary.loc,
                              post.xraySummary.files,
                              post.xraySummary.projects,
                              post.xraySummary.scanTime
                                ? `indexed in ${post.xraySummary.scanTime}`
                                : null,
                            ]
                              .filter(Boolean)
                              .map((metric) => (
                                <span key={metric} className="blog-card-spec-chip">
                                  {metric}
                                </span>
                              ))}
                          </div>
                          {post.xraySummary.findings.length > 0 && (
                            <dl className="blog-card-findings">
                              {post.xraySummary.findings.map((item) => (
                                <div key={item.label} className="blog-card-finding-row">
                                  <dt>{item.label}</dt>
                                  <dd>{item.detail}</dd>
                                </div>
                              ))}
                            </dl>
                          )}
                        </div>
                      ) : (
                        <p className="blog-card-desc">{post.description}</p>
                      )}
                      <a href={post.routePath} className="link-quiet blog-card-link">
                        Read article
                      </a>
                    </article>
                  ))}
                </div>
              )}
            </>
          )}
        </div>
      </section>
    </main>
  );
};
