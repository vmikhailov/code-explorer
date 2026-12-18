import React, { useEffect, useRef } from 'react';
import { BLOG_POSTS_BY_ROUTE, BLOG_SECTION_ROUTE_BY_ID } from '../generated/blogData';
import { renderBlogMermaidBlocks } from '../utils/mermaidRenderer';
import { renderBlogCeGraphs } from '../utils/ceGraphRenderer';
import { XRaySubmitForm } from '../components/XRaySubmitForm';

export interface BlogPostPageProps {
  routePath: string;
}

export const BlogPostPage: React.FC<BlogPostPageProps> = ({ routePath }) => {
  const post = BLOG_POSTS_BY_ROUTE[routePath];
  const proseRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!post || !proseRef.current) return;
    if (post.hasCeGraph) {
      renderBlogCeGraphs(proseRef.current);
    }
    if (post.hasMermaid) {
      renderBlogMermaidBlocks(proseRef.current).catch(() => {
        // Fall back silently to readable Mermaid source block
      });
    }
  }, [post]);

  if (!post) {
    return (
      <main id="main-content" className="page-blog">
        <div className="wrap">
          <h1>Article not found</h1>
          <p>
            <a href="/blog">Back to all articles</a>
          </p>
        </div>
      </main>
    );
  }

  return (
    <main id="main-content" className="page-blog">
      <article className="blog-article">
        <div className="wrap">
          <div className="blog-layout">
            <div className="blog-main">
              <nav className="blog-crumb" aria-label="Breadcrumb">
                <a href="/blog">Blog</a>
                <span aria-hidden="true">/</span>
                <a href={BLOG_SECTION_ROUTE_BY_ID[post.section]}>{post.sectionLabel}</a>
                <span aria-hidden="true">/</span>
                <time dateTime={post.date}>{post.dateDisplay}</time>
              </nav>

              <header className="blog-header">
                <h1 className="blog-title">{post.title}</h1>
                {!post.xraySummary && <p className="blog-subtitle">{post.description}</p>}
                <div className="blog-byline">
                  <span>{post.author}</span>
                  <time dateTime={post.date}>{post.dateDisplay}</time>
                  <span>{post.readingMinutes} min read</span>
                  {post.repo && post.repoUrl && (
                    <a href={post.repoUrl} target="_blank" rel="noopener">
                      {post.repo}
                    </a>
                  )}
                </div>
                {post.tags.length > 0 && (
                  <div className="blog-tags blog-tags--header" aria-label="Article tags">
                    {post.tags.map((tag) => (
                      <span key={tag} className="blog-tag">
                        {tag}
                      </span>
                    ))}
                  </div>
                )}
                {post.xraySummary && (
                  <section className="xray-summary" aria-label="Automated scan summary">
                    <div className="xray-summary-head">
                      <span className="xray-summary-kicker">ce scan summary</span>
                      {post.xraySummary.commit &&
                        (post.xraySummary.commitUrl ? (
                          <a
                            href={post.xraySummary.commitUrl}
                            target="_blank"
                            rel="noopener"
                            className="xray-summary-commit"
                          >
                            @{post.xraySummary.commit}
                          </a>
                        ) : (
                          <span className="xray-summary-commit">@{post.xraySummary.commit}</span>
                        ))}
                    </div>
                    <dl className="xray-summary-specs">
                      {post.repo && (
                        <div className="xray-summary-spec">
                          <dt>Target</dt>
                          <dd>
                            {post.repoUrl ? (
                              <a href={post.repoUrl} target="_blank" rel="noopener">
                                {post.repo}
                              </a>
                            ) : (
                              post.repo
                            )}
                          </dd>
                        </div>
                      )}
                      {(post.xraySummary.loc ||
                        post.xraySummary.files ||
                        post.xraySummary.projects) && (
                        <div className="xray-summary-spec">
                          <dt>Codebase</dt>
                          <dd>
                            {[
                              post.xraySummary.loc,
                              post.xraySummary.files,
                              post.xraySummary.projects,
                            ]
                              .filter(Boolean)
                              .join(' · ')}
                          </dd>
                        </div>
                      )}
                      {post.xraySummary.graph && (
                        <div className="xray-summary-spec">
                          <dt>Graph</dt>
                          <dd>{post.xraySummary.graph}</dd>
                        </div>
                      )}
                      {post.xraySummary.scanTime && (
                        <div className="xray-summary-spec">
                          <dt>Index time</dt>
                          <dd>{post.xraySummary.scanTime}</dd>
                        </div>
                      )}
                    </dl>
                    {post.xraySummary.findings.length > 0 && (
                      <table className="xray-summary-table">
                        <tbody>
                          {post.xraySummary.findings.map((item) => (
                            <tr key={item.label}>
                              <th scope="row">{item.label}</th>
                              <td>{item.detail}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    )}
                  </section>
                )}
              </header>

              {post.coverImage && (
                <figure className="blog-cover">
                  <img
                    src={post.coverImage}
                    alt={post.title}
                    loading="eager"
                    decoding="async"
                  />
                </figure>
              )}

              <div
                ref={proseRef}
                className="blog-prose"
                dangerouslySetInnerHTML={{ __html: post.bodyHtml }}
              />

              {post.section === 'architecture-x-ray' && (
                <XRaySubmitForm sourcePage={post.routePath} compact />
              )}

              <footer className="blog-post-footer">
                <a href="/blog" className="link-quiet">
                  All articles
                </a>
                <div className="blog-post-footer-links">
                  <a
                    href="https://github.com/vmikhailov/code-explorer"
                    target="_blank"
                    rel="noopener"
                    className="link-quiet"
                  >
                    GitHub repository
                  </a>
                  {post.repo && post.repoUrl ? (
                    <a href={post.repoUrl} target="_blank" rel="noopener" className="link-quiet">
                      Target repo ({post.repo})
                    </a>
                  ) : (
                    <a href="/benchmarks/08-multi-task-architecture-suite-on-twenty" className="link-quiet">
                      Case Study 08
                    </a>
                  )}
                  <a href="/rss.xml" className="link-quiet">
                    RSS
                  </a>
                </div>
              </footer>
            </div>

            {post.toc.length > 0 && (
              <aside className="blog-toc" aria-label="On this page">
                <p className="blog-toc-title">On this page</p>
                <ol className="blog-toc-list">
                  {post.toc.map((item) => (
                    <li key={item.id}>
                      <a href={`#${item.id}`}>{item.text}</a>
                    </li>
                  ))}
                </ol>
                <div className="blog-toc-links">
                  {post.repo && post.repoUrl ? (
                    <a href={post.repoUrl} target="_blank" rel="noopener">
                      Target repo ({post.repo})
                    </a>
                  ) : (
                    <a href="/benchmarks/08-multi-task-architecture-suite-on-twenty">
                      Benchmark data (Case 08)
                    </a>
                  )}
                  <a
                    href="https://github.com/vmikhailov/code-explorer"
                    target="_blank"
                    rel="noopener"
                  >
                    CodeExplorer on GitHub
                  </a>
                  {post.section === 'architecture-x-ray' && (
                    <a href="#submit-repo">Submit a repo for X-Ray</a>
                  )}
                  <a href="/rss.xml">Subscribe via RSS</a>
                </div>
              </aside>
            )}
          </div>
        </div>
      </article>
    </main>
  );
};
