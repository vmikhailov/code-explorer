#!/usr/bin/env node
/**
 * Markdown blog builder for code-explorer.app:
 * - Parses site/content/blog/*.md with `marked` (full GFM at build time, 0 KB client parser)
 * - Supports fenced ```mermaid diagrams (lazy-rendered on client) + YAML/Cypher/bash highlighting
 * - Inserts <wbr> break points into long identifiers/URLs (>30 chars) to prevent mobile overflow
 * - Generates site/src/generated/blogData.ts, site/rss.xml, and updates site/sitemap.xml
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Marked } from 'marked';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const siteDir = path.resolve(__dirname, '..');
const blogContentDir = path.join(siteDir, 'content', 'blog');
const outBlogDataPath = path.join(siteDir, 'src', 'generated', 'blogData.ts');
const outRssPath = path.join(siteDir, 'rss.xml');
const sitemapPath = path.join(siteDir, 'sitemap.xml');

const SITE_ORIGIN = 'https://code-explorer.app';
const DEFAULT_OG_IMAGE = `${SITE_ORIGIN}/icon-512.png`;
const LONG_TOKEN_THRESHOLD = 30;
const PUNCT_BREAK_CHARS = new Set(['/', '.', '-', '_', ':', '?', '&', '=', '@', ',']);

function escapeHtml(str) {
  return String(str ?? '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}

function escapeAttr(str) {
  return escapeHtml(str).replace(/"/g, '&quot;');
}

function escapeXml(str) {
  return escapeAttr(str).replace(/'/g, '&apos;');
}

function slugifyHeading(text) {
  return String(text || '')
    .replace(/<[^>]+>/g, '')
    .replace(/`[^`]*`/g, (m) => m.slice(1, -1))
    .toLowerCase()
    .replace(/[^a-z0-9\s-]/g, '')
    .trim()
    .replace(/\s+/g, '-')
    .replace(/-+/g, '-');
}

function breakLongTokenHtml(rawText, maxChunk = LONG_TOKEN_THRESHOLD) {
  return String(rawText).replace(/\S{31,}/g, (token) => {
    const chars = Array.from(token);
    const out = [];
    let start = 0;
    while (start < chars.length) {
      if (chars.length - start <= maxChunk) {
        out.push(escapeHtml(chars.slice(start).join('')));
        break;
      }
      let cut = -1;
      const limit = Math.min(chars.length - 1, start + maxChunk);
      for (let i = limit - 1; i >= start + 10; i -= 1) {
        if (PUNCT_BREAK_CHARS.has(chars[i])) {
          cut = i + 1;
          break;
        }
      }
      if (cut === -1) {
        // Also allow breaking at CamelCase boundaries inside long class/method names
        for (let i = limit - 1; i >= start + 10; i -= 1) {
          if (/[a-z]/.test(chars[i - 1]) && /[A-Z]/.test(chars[i])) {
            cut = i;
            break;
          }
        }
      }
      if (cut === -1) {
        cut = start + maxChunk;
      }
      out.push(escapeHtml(chars.slice(start, cut).join('')));
      out.push('<wbr>');
      start = cut;
    }
    return out.join('');
  });
}

function parseFrontmatter(raw) {
  const normalized = raw.replace(/\r\n/g, '\n');
  if (!normalized.startsWith('---\n')) {
    return { meta: {}, body: normalized };
  }
  const endIdx = normalized.indexOf('\n---\n', 4);
  if (endIdx === -1) {
    return { meta: {}, body: normalized };
  }
  const fmBlock = normalized.slice(4, endIdx);
  const body = normalized.slice(endIdx + 5).trim();
  const meta = {};
  for (const line of fmBlock.split('\n')) {
    const m = line.match(/^([a-zA-Z0-9_-]+):\s*(.*)$/);
    if (!m) continue;
    const key = m[1].trim();
    let val = m[2].trim();
    if (val.startsWith('"') && val.endsWith('"')) {
      val = val.slice(1, -1).replace(/\\(["\\])/g, '$1');
    } else if (val.startsWith("'") && val.endsWith("'")) {
      val = val.slice(1, -1).replace(/''/g, "'");
    }
    meta[key] = val;
  }
  return { meta, body };
}

function highlightCode(code, lang) {
  const escaped = escapeHtml(code);
  const l = (lang || '').toLowerCase();

  if (l === 'bash' || l === 'sh' || l === 'shell') {
    return escaped
      .split('\n')
      .map((line) => {
        if (/^\s*#/.test(line)) return `<span class="syn-cmt">${line}</span>`;
        if (/^\s*\$\s/.test(line)) {
          return line.replace(/^(\s*\$)(.*)$/, '<span class="syn-cmt">$1</span>$2');
        }
        if (/^pass\b/.test(line)) {
          return line.replace(/^pass/, '<span class="ok">pass</span>');
        }
        if (/^fail\b/.test(line)) {
          return line.replace(/^fail/, '<span class="bad">fail</span>');
        }
        if (/\[NEW\]/.test(line)) {
          return line.replace(/\[NEW\]/g, '<span class="bad">[NEW]</span>');
        }
        if (/Exit 1\./.test(line)) {
          return `<span class="bad">${line}</span>`;
        }
        return line;
      })
      .join('\n');
  }

  if (l === 'yaml' || l === 'yml' || l === 'cypher') {
    const cypherKeywords =
      /\b(MATCH|OPTIONAL MATCH|WHERE|AND|OR|NOT|RETURN|DISTINCT|STARTS WITH|ENDS WITH|CONTAINS|ORDER BY|LIMIT|AS|WITH)\b/g;
    return escaped
      .split('\n')
      .map((line) => {
        if (/^\s*#/.test(line)) return `<span class="syn-cmt">${line}</span>`;
        if (l !== 'cypher' && /^([a-zA-Z0-9_-]+:)(\s*)(.*)$/.test(line)) {
          return line.replace(/^([a-zA-Z0-9_-]+:)(\s*)(.*)$/, (_, k, sp, rest) => {
            if (rest === '|' || rest === '|-') {
              return `<span class="syn-kw">${k}</span>${sp}<span class="syn-cmt">${rest}</span>`;
            }
            if (/^(true|false|\d+)$/.test(rest)) {
              return `<span class="syn-kw">${k}</span>${sp}<span class="syn-num">${rest}</span>`;
            }
            return `<span class="syn-kw">${k}</span>${sp}<span class="syn-str">${rest}</span>`;
          });
        }
        return line
          .replace(/'([^']*)'/g, "<span class=\"syn-str\">'$1'</span>")
          .replace(cypherKeywords, '<span class="syn-kw">$1</span>')
          .replace(/\b(split|coalesce|length|count)\b(?=\()/g, '<span class="syn-fn">$1</span>');
      })
      .join('\n');
  }

  return escaped;
}

function createMarkdownRenderer() {
  const marked = new Marked({
    gfm: true,
    breaks: false,
  });

  marked.use({
    renderer: {
      heading({ tokens, depth }) {
        const inner = this.parser.parseInline(tokens);
        const id = slugifyHeading(inner);
        return `<h${depth} id="${escapeAttr(id)}">${inner}</h${depth}>\n`;
      },
      code({ text, lang }) {
        const cleanLang = (lang || '').trim().split(/\s+/)[0].toLowerCase();
        if (cleanLang === 'ce-graph') {
          let parsed;
          try {
            parsed = JSON.parse(text);
          } catch (err) {
            throw new Error(`Invalid ce-graph JSON block: ${err.message}`);
          }
          const compactJson = JSON.stringify(parsed);
          const title = escapeHtml(parsed.title || 'Architecture graph');
          return [
            `<figure class="blog-ce-graph" data-ce-graph="${escapeAttr(compactJson)}">`,
            `  <div class="ce-graph-head"><span class="ce-graph-title">${title}</span></div>`,
            '  <div class="ce-graph-stage"><pre class="ce-graph-fallback"><code>' +
              escapeHtml(text) +
              '</code></pre></div>',
            '</figure>\n',
          ].join('\n');
        }
        if (cleanLang === 'mermaid') {
          return [
            '<figure class="blog-mermaid" data-mermaid="true">',
            '  <div class="blog-mermaid-head">',
            '    <span>architecture diagram</span>',
            '    <span class="blog-mermaid-hint">Click to expand</span>',
            '  </div>',
            '  <div class="blog-mermaid-stage">',
            `    <pre class="blog-mermaid-source">${escapeHtml(text)}</pre>`,
            '  </div>',
            '</figure>\n',
          ].join('\n');
        }
        const codeHtml = highlightCode(text, cleanLang);
        const langBadge = cleanLang
          ? `<div class="blog-code-head"><span>${escapeHtml(cleanLang)}</span></div>`
          : '';
        return `<div class="blog-code">${langBadge}<pre class="code"><code>${codeHtml}</code></pre></div>\n`;
      },
      codespan({ text }) {
        const safe = /\S{31,}/.test(text) ? breakLongTokenHtml(text) : escapeHtml(text);
        return `<code>${safe}</code>`;
      },
      blockquote({ tokens }) {
        const inner = this.parser.parse(tokens);
        return `<blockquote class="blog-callout">${inner}</blockquote>\n`;
      },
      hr() {
        return '<hr class="blog-rule" />\n';
      },
      link({ href, title, tokens }) {
        const cleanHref = String(href || '').trim();
        const inner = this.parser.parseInline(tokens);
        const isExternal = /^https?:\/\//i.test(cleanHref);
        const titleAttr = title ? ` title="${escapeAttr(title)}"` : '';
        const extAttr = isExternal ? ' target="_blank" rel="noopener"' : '';
        return `<a href="${escapeAttr(cleanHref)}"${titleAttr}${extAttr}>${inner}</a>`;
      },
      table(token) {
        let headCells = '';
        const headerLabels = [];
        for (let i = 0; i < token.header.length; i += 1) {
          const cell = token.header[i];
          const align = token.align[i] || 'left';
          const headHtml = this.parser.parseInline(cell.tokens);
          const plainLabel = headHtml.replace(/<[^>]+>/g, '').replace(/\s+/g, ' ').trim();
          headerLabels.push(plainLabel);
          headCells += `<th style="text-align:${align}">${headHtml}</th>`;
        }
        let bodyRows = '';
        for (const row of token.rows) {
          let rowCells = '';
          for (let i = 0; i < row.length; i += 1) {
            const cell = row[i];
            const align = token.align[i] || 'left';
            const labelAttr = headerLabels[i] ? ` data-label="${escapeAttr(headerLabels[i])}"` : '';
            rowCells += `<td style="text-align:${align}"${labelAttr}><span class="blog-table-val">${this.parser.parseInline(cell.tokens)}</span></td>`;
          }
          bodyRows += `<tr>${rowCells}</tr>\n`;
        }
        return `<div class="blog-table-wrap"><table class="blog-table" data-cols="${token.header.length}"><thead><tr>${headCells}</tr></thead><tbody>\n${bodyRows}</tbody></table></div>\n`;
      },
    },
  });

  return marked;
}

const markdownEngine = createMarkdownRenderer();

function estimateReadingMinutes(md) {
  const words = md
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/[^a-zA-Z0-9\s]/g, ' ')
    .split(/\s+/)
    .filter(Boolean).length;
  return Math.max(1, Math.round(words / 220));
}

function formatHumanDate(isoDate) {
  const d = new Date(`${isoDate}T00:00:00Z`);
  if (Number.isNaN(d.getTime())) return isoDate;
  return d.toLocaleDateString('en-US', {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
    timeZone: 'UTC',
  });
}

function formatRfc822(isoDate) {
  const d = new Date(`${isoDate}T12:00:00Z`);
  return Number.isNaN(d.getTime()) ? new Date().toUTCString() : d.toUTCString();
}

function extractToc(md) {
  const toc = [];
  const tokens = markdownEngine.lexer(md);
  for (const tok of tokens) {
    if (tok.type === 'heading' && tok.depth === 2) {
      const plain = String(tok.text || '')
        .replace(/`([^`]+)`/g, '$1')
        .replace(/\*\*([^*]+)\*\*/g, '$1')
        .replace(/\*([^*]+)\*/g, '$1')
        .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
        .trim();
      toc.push({
        id: slugifyHeading(plain),
        text: plain,
        level: tok.depth,
      });
    }
  }
  return toc;
}

const SECTION_DEFS = [
  {
    id: 'engineering',
    routePath: '/blog/engineering',
    label: 'Engineering',
    description:
      'Field notes on architecture governance, coding agents, and brownfield benchmarks.',
  },
  {
    id: 'architecture-x-ray',
    routePath: '/blog/x-ray',
    label: 'Architecture X-Ray',
    description:
      'Static graph teardowns of popular open-source repositories: services, queues, database tables, and hidden coupling extracted straight from source code.',
  },
];

const SECTION_BY_ID = Object.fromEntries(SECTION_DEFS.map((s) => [s.id, s]));

function normalizeSection(raw) {
  const key = String(raw || '')
    .trim()
    .toLowerCase()
    .replace(/\s+/g, '-');
  if (key === 'architecture-x-ray' || key === 'x-ray' || key === 'xray') {
    return 'architecture-x-ray';
  }
  return 'engineering';
}

function loadPosts() {
  if (!fs.existsSync(blogContentDir)) return [];
  const files = fs.readdirSync(blogContentDir).filter((f) => f.endsWith('.md'));
  const posts = [];

  for (const file of files) {
    const raw = fs.readFileSync(path.join(blogContentDir, file), 'utf8');
    const { meta, body } = parseFrontmatter(raw);
    if (String(meta.draft || '').toLowerCase() === 'true') continue;

    const slug = meta.slug || file.replace(/\.md$/, '');
    const title = meta.title || slug;
    const description = meta.description || '';
    const date = meta.date || '2026-12-17';
    const author = meta.author || 'Viacheslav Mikhailov';
    const section = normalizeSection(meta.section);
    const sectionLabel = SECTION_BY_ID[section].label;
    const repo = meta.repo ? String(meta.repo).trim() : '';
    const repoUrl = meta.repo_url
      ? String(meta.repo_url).trim()
      : repo
        ? `https://github.com/${repo}`
        : '';
    const stack = String(meta.stack || '')
      .split(',')
      .map((s) => s.trim())
      .filter(Boolean);
    const tags = String(meta.tags || '')
      .split(',')
      .map((t) => t.trim())
      .filter(Boolean);
    const ogImage = meta.og_image || DEFAULT_OG_IMAGE;
    const coverImage = meta.cover_image ? String(meta.cover_image).trim() : '';
    const scanCommit = meta.scan_commit ? String(meta.scan_commit).trim() : '';
    const scanLoc = meta.scan_loc ? String(meta.scan_loc).trim() : '';
    const scanFiles = meta.scan_files ? String(meta.scan_files).trim() : '';
    const scanProjects = meta.scan_projects ? String(meta.scan_projects).trim() : '';
    const scanTime = meta.scan_time ? String(meta.scan_time).trim() : '';
    const scanGraph = meta.scan_graph ? String(meta.scan_graph).trim() : '';
    const findings = String(meta.findings || '')
      .split('|')
      .map((item) => item.trim())
      .filter(Boolean)
      .map((item) => {
        const idx = item.indexOf(':');
        if (idx > 0 && idx < 48) {
          return {
            label: item.slice(0, idx).trim(),
            detail: item.slice(idx + 1).trim(),
          };
        }
        return { label: 'Finding', detail: item };
      });
    const xraySummary =
      scanCommit || scanLoc || scanTime || findings.length > 0
        ? {
            commit: scanCommit || undefined,
            commitUrl:
              scanCommit && repoUrl ? `${repoUrl}/tree/${scanCommit}` : undefined,
            loc: scanLoc || undefined,
            files: scanFiles || undefined,
            projects: scanProjects || undefined,
            scanTime: scanTime || undefined,
            graph: scanGraph || undefined,
            findings,
          }
        : undefined;
    const readingMinutes = meta.reading_time
      ? parseInt(meta.reading_time, 10) || estimateReadingMinutes(body)
      : estimateReadingMinutes(body);

    const bodyHtml = String(markdownEngine.parse(body)).trim();
    const hasMermaid = bodyHtml.includes('data-mermaid="true"');
    const hasCeGraph = bodyHtml.includes('data-ce-graph=');
    const toc = extractToc(body);

    const cleanXRaySlug = slug.replace(/^x-ray\//, '').replace(/-architecture-xray$/, '');
    const routePath =
      section === 'architecture-x-ray'
        ? `/blog/x-ray/${cleanXRaySlug}`
        : `/blog/engineering/${slug}`;

    posts.push({
      slug: section === 'architecture-x-ray' ? cleanXRaySlug : slug,
      routePath,
      section,
      sectionLabel,
      repo: repo || undefined,
      repoUrl: repoUrl || undefined,
      stack,
      title,
      description,
      date,
      dateDisplay: formatHumanDate(date),
      author,
      tags,
      ogImage,
      coverImage: coverImage || undefined,
      xraySummary,
      readingMinutes,
      hasMermaid,
      hasCeGraph,
      toc,
      bodyHtml,
    });
  }

  posts.sort((a, b) => b.date.localeCompare(a.date) || a.slug.localeCompare(b.slug));
  return posts;
}

const SUBMIT_ROUTE_META = {
  routePath: '/blog/submit',
  pageKind: 'blog-index',
  title: 'Submit a Repo for Architecture X-Ray | CodeExplorer (ce)',
  description:
    'Nominate a public GitHub or GitLab repository for an Architecture X-Ray teardown with CodeExplorer.',
  canonical: `${SITE_ORIGIN}/blog/submit`,
  ogUrl: `${SITE_ORIGIN}/blog/submit`,
  ogTitle: 'Submit a Repo for Architecture X-Ray — CodeExplorer',
  ogDescription:
    'Nominate a public GitHub or GitLab repository for an Architecture X-Ray teardown with CodeExplorer.',
  twitterTitle: 'Submit a Repo for Architecture X-Ray — CodeExplorer',
  twitterDescription:
    'Nominate a public GitHub or GitLab repository for an Architecture X-Ray teardown with CodeExplorer.',
  ogType: 'website',
  ogImage: DEFAULT_OG_IMAGE,
  mainHtml: '',
};

function writeBlogDataTs(posts) {
  const routesObj = {
    '/blog': {
      routePath: '/blog',
      pageKind: 'blog-index',
      title: 'Blog | CodeExplorer (ce)',
      description:
        'Engineering notes on architecture governance, coding agents, deterministic CI gates, and real-world brownfield benchmarks.',
      canonical: `${SITE_ORIGIN}/blog`,
      ogUrl: `${SITE_ORIGIN}/blog`,
      ogTitle: 'CodeExplorer Engineering Blog',
      ogDescription:
        'Engineering notes on architecture governance, coding agents, deterministic CI gates, and real-world brownfield benchmarks.',
      ogType: 'website',
      ogImage: DEFAULT_OG_IMAGE,
      mainHtml: '',
    },
    '/blog/submit': SUBMIT_ROUTE_META,
  };

  for (const sec of SECTION_DEFS) {
    routesObj[sec.routePath] = {
      routePath: sec.routePath,
      pageKind: 'blog-index',
      title: `${sec.label} | CodeExplorer (ce)`,
      description: sec.description,
      canonical: `${SITE_ORIGIN}${sec.routePath}`,
      ogUrl: `${SITE_ORIGIN}${sec.routePath}`,
      ogTitle: `${sec.label} — CodeExplorer Blog`,
      ogDescription: sec.description,
      twitterTitle: `${sec.label} — CodeExplorer Blog`,
      twitterDescription: sec.description,
      ogType: 'website',
      ogImage: DEFAULT_OG_IMAGE,
      mainHtml: '',
    };
  }

  for (const post of posts) {
    routesObj[post.routePath] = {
      routePath: post.routePath,
      pageKind: 'blog-post',
      title: `${post.title} | CodeExplorer`,
      description: post.description,
      canonical: `${SITE_ORIGIN}${post.routePath}`,
      ogUrl: `${SITE_ORIGIN}${post.routePath}`,
      ogTitle: post.title,
      ogDescription: post.description,
      twitterTitle: post.title,
      twitterDescription: post.description,
      ogType: 'article',
      ogImage: post.ogImage,
      publishedTime: post.date,
      mainHtml: '',
    };
  }

  const ts = `// Auto-generated by site/scripts/sync-blog.mjs from site/content/blog/*.md
import type { RouteEntry } from './routesData';

export type BlogSectionId = 'engineering' | 'architecture-x-ray';

export interface BlogSectionMeta {
  id: BlogSectionId;
  routePath: string;
  label: string;
  description: string;
}

export interface BlogTocItem {
  id: string;
  text: string;
  level: number;
}

export interface XRayFindingItem {
  label: string;
  detail: string;
}

export interface XRayScanSummary {
  commit?: string;
  commitUrl?: string;
  loc?: string;
  files?: string;
  projects?: string;
  scanTime?: string;
  graph?: string;
  findings: XRayFindingItem[];
}

export interface BlogPost {
  slug: string;
  routePath: string;
  section: BlogSectionId;
  sectionLabel: string;
  repo?: string;
  repoUrl?: string;
  stack: string[];
  title: string;
  description: string;
  date: string;
  dateDisplay: string;
  author: string;
  tags: string[];
  ogImage: string;
  coverImage?: string;
  xraySummary?: XRayScanSummary;
  readingMinutes: number;
  hasMermaid: boolean;
  hasCeGraph: boolean;
  toc: BlogTocItem[];
  bodyHtml: string;
}

export interface BlogRouteEntry extends RouteEntry {
  ogType?: 'website' | 'article';
  ogImage?: string;
  publishedTime?: string;
}

export const BLOG_SECTIONS: BlogSectionMeta[] = ${JSON.stringify(SECTION_DEFS, null, 2)};

export const BLOG_SECTION_BY_ROUTE: Record<string, BlogSectionId> = Object.fromEntries(
  BLOG_SECTIONS.map((sec) => [sec.routePath, sec.id]),
);

export const BLOG_SECTION_ROUTE_BY_ID: Record<BlogSectionId, string> = Object.fromEntries(
  BLOG_SECTIONS.map((sec) => [sec.id, sec.routePath]),
) as Record<BlogSectionId, string>;

export const BLOG_POSTS: BlogPost[] = ${JSON.stringify(posts, null, 2)};

export const BLOG_POSTS_BY_ROUTE: Record<string, BlogPost> = Object.fromEntries(
  BLOG_POSTS.map((post) => [post.routePath, post]),
);

export const BLOG_ROUTES_DATA: Record<string, BlogRouteEntry> = ${JSON.stringify(routesObj, null, 2)} as unknown as Record<string, BlogRouteEntry>;
`;

  fs.writeFileSync(outBlogDataPath, ts, 'utf8');
}

function writeRss(posts) {
  const itemsXml = posts
    .map(
      (post) => `    <item>
      <title>${escapeXml(post.title)}</title>
      <link>${escapeXml(`${SITE_ORIGIN}${post.routePath}`)}</link>
      <guid isPermaLink="true">${escapeXml(`${SITE_ORIGIN}${post.routePath}`)}</guid>
      <pubDate>${escapeXml(formatRfc822(post.date))}</pubDate>
      <description>${escapeXml(post.description)}</description>
    </item>`,
    )
    .join('\n');

  const rss = `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
  <channel>
    <title>CodeExplorer Blog</title>
    <link>${SITE_ORIGIN}/blog</link>
    <description>Engineering notes on architecture governance, coding agents, deterministic CI gates, and real-world brownfield benchmarks.</description>
    <language>en-us</language>
    <atom:link href="${SITE_ORIGIN}/rss.xml" rel="self" type="application/rss+xml" />
${itemsXml}
  </channel>
</rss>
`;
  fs.writeFileSync(outRssPath, rss, 'utf8');
}

function syncSitemap(posts) {
  if (!fs.existsSync(sitemapPath)) return;
  const existing = fs.readFileSync(sitemapPath, 'utf8');
  const locMatches = [...existing.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1].trim());
  const nonBlogLocs = locMatches.filter(
    (u) => u !== `${SITE_ORIGIN}/blog` && !u.startsWith(`${SITE_ORIGIN}/blog/`),
  );

  const blogLocs = [
    `${SITE_ORIGIN}/blog`,
    ...SECTION_DEFS.map((s) => `${SITE_ORIGIN}${s.routePath}`),
    `${SITE_ORIGIN}/blog/submit`,
    ...posts.map((p) => `${SITE_ORIGIN}${p.routePath}`),
  ];
  const privacyIdx = nonBlogLocs.indexOf(`${SITE_ORIGIN}/privacy`);
  const merged =
    privacyIdx >= 0
      ? [...nonBlogLocs.slice(0, privacyIdx), ...blogLocs, ...nonBlogLocs.slice(privacyIdx)]
      : [...nonBlogLocs, ...blogLocs];

  const xml = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${merged.map((loc) => `  <url>\n    <loc>${escapeXml(loc)}</loc>\n  </url>`).join('\n')}
</urlset>
`;
  fs.writeFileSync(sitemapPath, xml, 'utf8');
}

const posts = loadPosts();
writeBlogDataTs(posts);
writeRss(posts);
syncSitemap(posts);
console.log(`Synced ${posts.length} blog post(s) with marked -> blogData.ts, rss.xml, sitemap.xml.`);
