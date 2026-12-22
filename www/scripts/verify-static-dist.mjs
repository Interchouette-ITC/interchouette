#!/usr/bin/env node
/**
 * Assert production static publish layout after `npm run build`.
 * Fail CI if prerender / public assets expected by the host are missing,
 * or if HTML packing / hydration markers are wrong.
 */
import { access, constants, readFile } from 'node:fs/promises';
import { join } from 'node:path';

const root = join(process.cwd(), 'dist', 'interchouette', 'browser');

const required = [
  'index.html',
  'CV/index.html',
  'CV.html',
  'privacy/index.html',
  'privacy.html',
  'terms/index.html',
  'terms.html',
  'news/index.html',
  'news.html',
  'archive/index.html',
  'archive.html',
  'about/index.html',
  'about.html',
  'account/index.html',
  'account.html',
  'gis-signin/index.html',
  'gis-signin.html',
  '_redirects',
  'sitemap.xml',
  'llms.txt',
  '.well-known/mcp.json',
  'fonts/fontawesome-subset.woff2',
  'workers/cold-start.js',
  'fonts/montserrat-latin-700.woff2',
  'fonts/montserrat-latin-400.woff2',
  'img/avatar-1x.webp',
  'img/avatar-244.webp',
  'img/avatar-340.webp',
  'img/avatar-2x.webp',
  'CV/Gregory_Roussac.pdf',
];

const htmlPages = [
  'index.html',
  'CV/index.html',
  'CV.html',
  'privacy/index.html',
  'privacy.html',
  'terms/index.html',
  'terms.html',
  'news/index.html',
  'news.html',
  'archive/index.html',
  'archive.html',
  'about/index.html',
  'about.html',
  'account/index.html',
  'account.html',
  'gis-signin/index.html',
  'gis-signin.html',
];

async function mustExist(rel) {
  const full = join(root, rel);
  try {
    await access(full, constants.R_OK);
  } catch {
    console.error(`missing publish file: ${rel}`);
    process.exitCode = 1;
  }
}

async function mustBePacked(rel) {
  const html = await readFile(join(root, rel), 'utf8');
  if (!html.includes('<!--nghm-->')) {
    console.error(`missing Angular hydration marker <!--nghm-->: ${rel}`);
    process.exitCode = 1;
  }
  const head = html.match(/<head\b[^>]*>([\s\S]*?)<\/head>/i);
  if (head && /\n\s{2,}</.test(head[1])) {
    console.error(`<head> still pretty-printed (run pack after build): ${rel}`);
    process.exitCode = 1;
  }
  const ld = html.match(
    /<script\b[^>]*\btype=["']application\/ld\+json["'][^>]*>([\s\S]*?)<\/script>/i,
  );
  if (ld && /\n/.test(ld[1])) {
    console.error(`JSON-LD still pretty-printed: ${rel}`);
    process.exitCode = 1;
  }
}

const MCP_ENDPOINT = 'https://mcp.interchouette.net/';

async function mustDiscoverMcp() {
  const card = JSON.parse(await readFile(join(root, '.well-known/mcp.json'), 'utf8'));
  if (card?.transport?.type !== 'streamable-http') {
    console.error('mcp.json transport.type must be streamable-http');
    process.exitCode = 1;
  }
  if (card?.transport?.endpoint !== MCP_ENDPOINT) {
    console.error(`mcp.json transport.endpoint must be ${MCP_ENDPOINT}`);
    process.exitCode = 1;
  }
  if (!card?.serverInfo?.name) {
    console.error('mcp.json missing serverInfo.name');
    process.exitCode = 1;
  }

  const llms = await readFile(join(root, 'llms.txt'), 'utf8');
  if (!llms.includes(MCP_ENDPOINT) || !llms.includes('streamable-http')) {
    console.error('llms.txt must advertise MCP endpoint and streamable-http');
    process.exitCode = 1;
  }
  if (!llms.includes('get_remote_mcp')) {
    console.error('llms.txt must mention WebMCP get_remote_mcp');
    process.exitCode = 1;
  }
  if (!llms.includes('list_knowledge_topics')) {
    console.error('llms.txt must mention WebMCP list_knowledge_topics');
    process.exitCode = 1;
  }
  if (!llms.includes('play_radio')) {
    console.error('llms.txt must mention WebMCP play_radio');
    process.exitCode = 1;
  }
  if (!llms.includes('list_knowledge_index')) {
    console.error('llms.txt must mention remote list_knowledge_index');
    process.exitCode = 1;
  }
  if (
    typeof card?.instructions === 'string' &&
    !card.instructions.includes('list_knowledge_index')
  ) {
    console.error('mcp.json instructions must mention list_knowledge_index');
    process.exitCode = 1;
  }

  const index = await readFile(join(root, 'index.html'), 'utf8');
  if (!index.includes(`href="${MCP_ENDPOINT}"`) && !index.includes(`href='${MCP_ENDPOINT}'`)) {
    console.error('index.html must link rel=alternate to MCP endpoint');
    process.exitCode = 1;
  }
  if (!index.includes('/.well-known/mcp.json') || !index.includes('/llms.txt')) {
    console.error('index.html must describe llms.txt and /.well-known/mcp.json');
    process.exitCode = 1;
  }
}

await Promise.all(required.map(mustExist));

const archiveWeeksPath = join(process.cwd(), 'public', 'archive-weeks.json');
try {
  const weekIds = JSON.parse(await readFile(archiveWeeksPath, 'utf8'));
  if (Array.isArray(weekIds)) {
    const redirects = await readFile(join(root, '_redirects'), 'utf8');
    for (const weekId of weekIds) {
      if (typeof weekId === 'string' && /^20\d{2}-W\d{2}$/.test(weekId)) {
        await mustExist(`archive/${weekId}/index.html`);
        await mustExist(`archive/${weekId}.html`);
        const rule = `/archive/${weekId}  /archive/${weekId}.html  200`;
        if (!redirects.includes(rule)) {
          console.error(`missing _redirects rule for archive week: ${weekId}`);
          process.exitCode = 1;
        }
      }
    }
  }
} catch {
  console.warn('verify-static-dist: skip archive week paths (no archive-weeks.json)');
}

async function mustPublishLegalIds() {
  const index = await readFile(join(root, 'index.html'), 'utf8');
  if (!index.includes('88373479') || !index.includes('NL004592435B52')) {
    console.error('index.html must publish KvK and VAT identifiers');
    process.exitCode = 1;
  }
  if (!index.includes('"legalName"') || !index.includes('Hilversum')) {
    console.error('index.html Organization JSON-LD must include legalName and Hilversum');
    process.exitCode = 1;
  }
  const ld = index.match(
    /<script\b[^>]*\btype=["']application\/ld\+json["'][^>]*>([\s\S]*?)<\/script>/i,
  );
  try {
    const data = JSON.parse(ld?.[1] ?? '');
    const org = (data['@graph'] || []).find(
      (node) => node['@id'] === 'https://interchouette.net/#org',
    );
    if (
      org?.email !== 'contact@interchouette.net' ||
      org?.contactPoint?.email !== 'contact@interchouette.net'
    ) {
      console.error('index.html Organization JSON-LD must publish the contact email');
      process.exitCode = 1;
    }
  } catch {
    console.error('index.html Organization JSON-LD must be valid JSON with a contact email');
    process.exitCode = 1;
  }

  const terms = await readFile(join(root, 'terms/index.html'), 'utf8');
  if (!terms.includes('88373479') || !terms.includes('NL004592435B52')) {
    console.error('terms HTML must publish KvK and VAT identifiers');
    process.exitCode = 1;
  }
  if (!terms.includes('mailto:contact@interchouette.net')) {
    console.error('terms HTML must publish the contact mailto');
    process.exitCode = 1;
  }

  const privacy = await readFile(join(root, 'privacy/index.html'), 'utf8');
  if (!privacy.includes('mailto:contact@interchouette.net')) {
    console.error('privacy HTML must publish the contact mailto');
    process.exitCode = 1;
  }

  const about = await readFile(join(root, 'about/index.html'), 'utf8');
  if (!about.includes('88373479') || !about.includes('NL004592435B52')) {
    console.error('about HTML must publish KvK and VAT identifiers');
    process.exitCode = 1;
  }

  const privateNeedles = [
    Buffer.from('526f7a656e737472616174', 'hex').toString('utf8'),
    Buffer.from('313231344252', 'hex').toString('utf8'),
  ];
  for (const rel of htmlPages) {
    const html = await readFile(join(root, rel), 'utf8');
    for (const needle of privateNeedles) {
      if (html.includes(needle)) {
        console.error(`generated HTML must not publish a private street or postcode: ${rel}`);
        process.exitCode = 1;
      }
    }
  }
}

await Promise.all(htmlPages.map(mustBePacked));
await mustDiscoverMcp();
await mustPublishLegalIds();
if (process.exitCode) {
  console.error(`static publish check failed under ${root}`);
  process.exit(process.exitCode);
}
console.log(`static publish ok (${required.length} paths + MCP discovery under ${root})`);
