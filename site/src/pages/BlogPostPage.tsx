import React, { useEffect, useRef } from 'react';
import { BLOG_POSTS_BY_ROUTE } from '../generated/blogData';
import { renderBlogMermaidBlocks } from '../utils/mermaidRenderer';

export interface BlogPostPageProps {
  routePath: string;
}

export const BlogPostPage: React.FC<BlogPostPageProps> = ({ routePath }) => {
  const post = BLOG_POSTS_BY_ROUTE[routePath];
  const proseRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!post?.hasMermaid || !proseRef.current) return;
    renderBlogMermaidBlocks(proseRef.current).catch(() => {
      // Fall back silently to readable Mermaid source block
    });
  }, [post]);

  if (!post) {
    return (
      <main id="main-content" className="page-blog">
        <div className="wrap blog-shell">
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
        <div className="wrap blog-shell">
          <nav className="blog-crumb" aria-label="Breadcrumb">
            <a href="/blog">Blog</a>
            <span aria-hidden="true">/</span>
            <time dateTime={post.date}>{post.dateDisplay}</time>
          </nav>

          <header className="blog-header">
            <h1 className="blog-title">{post.title}</h1>
            <p className="blog-subtitle">{post.description}</p>
            <div className="blog-byline">
              <span>{post.author}</span>
              <time dateTime={post.date}>{post.dateDisplay}</time>
              <span>{post.readingMinutes} min read</span>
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
          </header>

          <div
            ref={proseRef}
            className="blog-prose"
            dangerouslySetInnerHTML={{ __html: post.bodyHtml }}
          />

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
              <a href="/benchmarks/08-multi-task-architecture-suite-on-twenty" className="link-quiet">
                Case Study 08
              </a>
              <a href="/rss.xml" className="link-quiet">
                RSS
              </a>
            </div>
          </footer>
        </div>
      </article>
    </main>
  );
};
