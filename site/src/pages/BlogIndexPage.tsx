import React from 'react';
import { BLOG_POSTS } from '../generated/blogData';

export const BlogIndexPage: React.FC = () => (
  <main id="main-content" className="page-blog">
    <section className="blog-index-hero">
      <div className="wrap blog-shell">
        <div className="blog-index-head">
          <div>
            <h1 className="blog-index-title">Blog</h1>
            <p className="blog-index-lede">
              Field notes on architecture governance, coding agents, and brownfield benchmarks.
            </p>
          </div>
          <a href="/rss.xml" className="btn blog-rss-btn">
            RSS Feed
          </a>
        </div>

        <div className="blog-list">
          {BLOG_POSTS.map((post) => (
            <article key={post.slug} className="blog-card">
              <div className="blog-card-meta">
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
      </div>
    </section>
  </main>
);
