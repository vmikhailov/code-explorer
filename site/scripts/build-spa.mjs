import fs from 'node:fs';
import path from 'node:path';
import { execSync } from 'node:child_process';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const siteDir = path.resolve(__dirname, '..');
const repoRoot = path.resolve(siteDir, '..');

function escapeAttr(str) {
  return String(str || '')
    .replace(/&/g, '&amp;')
    .replace(/"/g, '&quot;');
}

function escapeHtml(str) {
  return String(str || '')
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;');
}

console.log('0. Syncing Ontology SPA data from proto/ontology-schema.json...');
execSync('node scripts/sync-ontology-site.mjs', { cwd: repoRoot, stdio: 'inherit' });

console.log('0b. Syncing Markdown blog posts, RSS feed, and sitemap...');
execSync('node scripts/sync-blog.mjs', { cwd: siteDir, stdio: 'inherit' });

console.log('1. Building Vite client bundle...');
execSync('npx vite build', { cwd: siteDir, stdio: 'inherit' });

console.log('2. Building Vite SSR bundle...');
execSync('npx vite build --ssr src/entry-server.tsx --outDir .prerender', {
  cwd: siteDir,
  stdio: 'inherit',
});

const distAssetsDir = path.join(siteDir, 'dist', 'assets');
const assetFiles = fs.readdirSync(distAssetsDir);
const cssFile = assetFiles.find((f) => f.endsWith('.css'));
const jsFile = assetFiles.find((f) => f.endsWith('.js'));

if (!cssFile || !jsFile) {
  throw new Error(`Missing built assets in ${distAssetsDir}: ${assetFiles.join(', ')}`);
}

const outAssetsDir = path.join(siteDir, 'assets');
fs.rmSync(outAssetsDir, { recursive: true, force: true });
fs.mkdirSync(outAssetsDir, { recursive: true });

const hallmarkStamp = [
  '/* Hallmark · theme: Console · modern-minimal · dark · restrained · host-grotesk + atkinson-hyperlegible-mono · hero: stage · nav: slab · footer: mast · job: try · redesign: full */',
  '/* Pre-emit critique: Console (graphite) theme. Two fonts: Host Grotesk for display, body, labels, and controls; Atkinson Hyperlegible Mono for code, timings, tabular figures, and diffs. Warm graphite surfaces oklch(17%/21%/13.5% 0.008 250) with 1px rules oklch(31% 0.01 250) and amber signal oklch(82% 0.15 80). */',
  '/* Hallmark · waive 38iii · one accented phrase in the hero h1 · highlights the AI agent audience once in the hero */',
].join('\n');

const rawCss = fs.readFileSync(path.join(distAssetsDir, cssFile), 'utf8');
fs.writeFileSync(
  path.join(outAssetsDir, cssFile),
  `${hallmarkStamp}\n${rawCss}`,
  'utf8',
);
for (const file of assetFiles) {
  if (file === cssFile) continue;
  fs.copyFileSync(
    path.join(distAssetsDir, file),
    path.join(outAssetsDir, file),
  );
}

console.log(`3. Writing prerendered HTML pages with ${cssFile} and ${jsFile}...`);
const ssrModuleUrl = pathToFileURL(
  path.join(siteDir, '.prerender', 'entry-server.js'),
).href;
const { renderRoute, ROUTES_DATA, BLOG_POSTS, BLOG_SECTIONS } = await import(ssrModuleUrl);

function buildHtmlDocument(routePath, meta, appHtml) {
  const ogType = meta.ogType || 'website';
  const ogImage = meta.ogImage || 'https://code-explorer.app/icon-512.png';
  const isSquareIcon = ogImage.endsWith('/icon-512.png');
  const twitterCard = isSquareIcon ? 'summary' : 'summary_large_image';
  const imageDimsMeta = isSquareIcon
    ? '\n  <meta property="og:image:width" content="512">\n  <meta property="og:image:height" content="512">'
    : '';
  const publishedMeta = meta.publishedTime
    ? `\n  <meta property="article:published_time" content="${escapeAttr(meta.publishedTime)}">`
    : '';

  return `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>${escapeHtml(meta.title)}</title>
  <meta name="description" content="${escapeAttr(meta.description)}">
  <meta name="author" content="CodeExplorer">
  <meta name="robots" content="index, follow">
  <meta name="theme-color" content="#090D18">
  <link rel="canonical" href="${escapeAttr(meta.canonical)}">
  <link rel="alternate" type="application/rss+xml" title="CodeExplorer Blog" href="/rss.xml">
  <link rel="icon" type="image/svg+xml" href="/favicon.svg">
  <link rel="icon" type="image/png" sizes="512x512" href="/icon-512.png">
  <link rel="apple-touch-icon" href="/icon-512.png">

  <meta property="og:type" content="${escapeAttr(ogType)}">
  <meta property="og:site_name" content="CodeExplorer">
  <meta property="og:title" content="${escapeAttr(meta.ogTitle || meta.title)}">
  <meta property="og:description" content="${escapeAttr(meta.ogDescription || meta.description)}">
  <meta property="og:url" content="${escapeAttr(meta.canonical)}">
  <meta property="og:image" content="${escapeAttr(ogImage)}">${imageDimsMeta}${publishedMeta}

  <meta name="twitter:card" content="${twitterCard}">
  <meta name="twitter:title" content="${escapeAttr(meta.twitterTitle || meta.ogTitle || meta.title)}">
  <meta name="twitter:description" content="${escapeAttr(meta.twitterDescription || meta.ogDescription || meta.description)}">
  <meta name="twitter:image" content="${escapeAttr(ogImage)}">

  <link rel="stylesheet" href="/fonts/fonts.css?v=1">
  <link rel="stylesheet" href="/assets/${cssFile}">
</head>
<body>
  <div id="root" data-prerendered="${escapeAttr(routePath)}">${appHtml}</div>
  <script type="module" src="/assets/${jsFile}"></script>
</body>
</html>
`;
}

// 3a. Root SPA entry
const rootMeta = ROUTES_DATA['/'];
fs.writeFileSync(
  path.join(siteDir, 'index.html'),
  buildHtmlDocument('/', rootMeta, renderRoute('/')),
  'utf8',
);

// 3b. Prerendered /blog and /blog/<slug> pages for instant SEO & social previews
const blogOutDir = path.join(siteDir, 'blog');
fs.rmSync(blogOutDir, { recursive: true, force: true });
fs.mkdirSync(blogOutDir, { recursive: true });

const blogIndexMeta = ROUTES_DATA['/blog'];
fs.writeFileSync(
  path.join(blogOutDir, 'index.html'),
  buildHtmlDocument('/blog', blogIndexMeta, renderRoute('/blog')),
  'utf8',
);

for (const sec of BLOG_SECTIONS) {
  const relSegments = sec.routePath.replace(/^\/blog\//, '').split('/').filter(Boolean);
  const secDir = path.join(blogOutDir, ...relSegments);
  fs.mkdirSync(secDir, { recursive: true });
  const secMeta = ROUTES_DATA[sec.routePath];
  fs.writeFileSync(
    path.join(secDir, 'index.html'),
    buildHtmlDocument(sec.routePath, secMeta, renderRoute(sec.routePath)),
    'utf8',
  );
}

const blogSubmitDir = path.join(blogOutDir, 'submit');
fs.mkdirSync(blogSubmitDir, { recursive: true });
fs.writeFileSync(
  path.join(blogSubmitDir, 'index.html'),
  buildHtmlDocument('/blog/submit', ROUTES_DATA['/blog/submit'], renderRoute('/blog/submit')),
  'utf8',
);

for (const post of BLOG_POSTS) {
  const relSegments = post.routePath.replace(/^\/blog\//, '').split('/').filter(Boolean);
  const postDir = path.join(blogOutDir, ...relSegments);
  fs.mkdirSync(postDir, { recursive: true });
  const postMeta = ROUTES_DATA[post.routePath];
  fs.writeFileSync(
    path.join(postDir, 'index.html'),
    buildHtmlDocument(post.routePath, postMeta, renderRoute(post.routePath)),
    'utf8',
  );
}

// Temporary redirect for the HN submission URL (item 50951434)
const hnLegacyTarget = '/blog/engineering/prevent-ai-from-ruining-your-codebase';
const hnLegacyMeta = ROUTES_DATA[hnLegacyTarget];
if (hnLegacyMeta) {
  const hnLegacyDir = path.join(blogOutDir, 'prevent-ai-from-ruining-your-codebase');
  fs.mkdirSync(hnLegacyDir, { recursive: true });
  const redirectHtml = `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <title>${escapeHtml(hnLegacyMeta.title)}</title>
  <link rel="canonical" href="${escapeAttr(hnLegacyMeta.canonical)}">
  <meta http-equiv="refresh" content="0;url=${escapeAttr(hnLegacyTarget)}">
  <script>window.location.replace(${JSON.stringify(hnLegacyTarget)} + window.location.hash);</script>
</head>
<body>
  <p>Redirecting to <a href="${escapeAttr(hnLegacyTarget)}">${escapeHtml(hnLegacyMeta.title)}</a>...</p>
</body>
</html>
`;
  fs.writeFileSync(path.join(hnLegacyDir, 'index.html'), redirectHtml, 'utf8');
}

fs.rmSync(path.join(siteDir, 'dist'), { recursive: true, force: true });
fs.rmSync(path.join(siteDir, '.prerender'), { recursive: true, force: true });
console.log(`4. Build complete (site/index.html, site/blog/* [${BLOG_POSTS.length} post(s)], site/rss.xml, site/assets/*).`);
