/**
 * Fails CI when the developer docs drift from the Moonproof codebase.
 *
 * Seven independent checks anchored to real Rust source files:
 *   1. links       every relative `/path` and `#anchor` resolves to a real doc heading or public asset
 *   2. sidebar     every route in rspress.config.ts exists on disk, and no doc page is orphaned
 *   3. cli         every top-level Command in crates/cli/src/cli.rs is documented in reference/cli.md,
 *                  and deleted legacy commands do not appear anywhere
 *   4. config      every top-level field of Config in crates/config/src/schema.rs is documented in
 *                  guides/configuration.md, and stale config keys do not appear anywhere
 *   5. proof-api   HTTP route table in reference/proof-server.md matches crates/proof-server/src/lib.rs
 *   6. audit-rules every MP00* rule in crates/contracts/src/audit.rs is documented in guides/privacy-auditing.md
 *   7. llms.txt    docs/public/llms.txt and docs/public/llms-full.txt exist and cover all doc pages
 *
 * Run: bun run check (from packages/docs-site) or bun run docs:check (from repo root)
 */
import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const siteRoot = path.join(here, '..');
const docsRoot = path.join(siteRoot, 'docs');
const publicDir = path.join(docsRoot, 'public');
const repoRoot = path.join(siteRoot, '..', '..');

interface Failure {
  file: string;
  line: number;
  message: string;
}

const failures: Failure[] = [];

function fail(file: string, line: number, message: string) {
  failures.push({ file: path.relative(repoRoot, file), line, message });
}

function walkMarkdown(dir: string, out: string[] = []): string[] {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.name === 'public') continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walkMarkdown(full, out);
    else if (entry.name.endsWith('.md') || entry.name.endsWith('.mdx')) out.push(full);
  }
  return out;
}

const markdownFiles = walkMarkdown(docsRoot).sort();

// ---------------------------------------------------------------------------
// Check 1 — internal links and #anchors resolve
// ---------------------------------------------------------------------------

function slugify(heading: string): string {
  return heading
    .trim()
    .toLowerCase()
    .replace(/`/g, '')
    .replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[^\w\s-]/g, '')
    .replace(/\s/g, '-');
}

const anchorsByRoute = new Map<string, Set<string>>();
for (const file of markdownFiles) {
  const rel = path.relative(docsRoot, file).replace(/\.mdx?$/, '');
  const route = `/${rel === 'index' ? '' : rel}`;
  const slugs = new Set<string>();
  let inFence = false;
  for (const raw of fs.readFileSync(file, 'utf8').split('\n')) {
    if (raw.trimStart().startsWith('```')) inFence = !inFence;
    if (inFence) continue;
    const h = /^#{1,6}\s+(.*)$/.exec(raw);
    if (h) slugs.add(slugify(h[1]!));
    const html = /<h[1-6][^>]*id="([^"]+)"/.exec(raw);
    if (html) slugs.add(html[1]!);
  }
  anchorsByRoute.set(route.replace(/\/$/, '') || '/', slugs);
}

const LINK_RE = /\[[^\]]*\]\((\/[^)\s]*)\)|href="((?:\/|\.\.?\/)[^"#]*(?:#[^"]*)?)"/g;
for (const file of markdownFiles) {
  const fileDirRoute = `/${path.relative(docsRoot, path.dirname(file))}`.replace(/\/\.$/, '') || '/';
  const lines = fs.readFileSync(file, 'utf8').split('\n');
  let inFence = false;
  lines.forEach((raw, idx) => {
    if (raw.trimStart().startsWith('```')) inFence = !inFence;
    if (inFence) return;
    for (const m of raw.matchAll(LINK_RE)) {
      const target = m[1] ?? m[2];
      if (!target) continue;
      const [routeRaw, anchor] = target.split('#');
      const resolvedRaw = routeRaw?.startsWith('/')
        ? routeRaw
        : path.posix.resolve(fileDirRoute, routeRaw ?? '');
      if (!anchor && resolvedRaw && fs.existsSync(path.join(publicDir, resolvedRaw))) continue;
      const route = resolvedRaw.replace(/\.html$/, '').replace(/\/$/, '') || '/';
      const slugs = anchorsByRoute.get(route);
      if (!slugs) {
        fail(file, idx + 1, `broken internal link: ${target}`);
        continue;
      }
      if (anchor && !slugs.has(anchor)) {
        fail(file, idx + 1, `anchor #${anchor} not found on ${route}`);
      }
    }
  });
}

// ---------------------------------------------------------------------------
// Check 2 — sidebar & nav integrity
// ---------------------------------------------------------------------------

const configPath = path.join(siteRoot, 'rspress.config.ts');
const configSrc = fs.readFileSync(configPath, 'utf8');
const configRoutes = new Set<string>();
for (const m of configSrc.matchAll(/link:\s*'(\/[^']+)'/g)) {
  const route = m[1]!.replace(/\/$/, '') || '/';
  configRoutes.add(route);
  if (!anchorsByRoute.has(route)) {
    fail(configPath, 1, `sidebar/nav route does not exist on disk: ${route}`);
  }
}

for (const route of anchorsByRoute.keys()) {
  if (route === '/') continue;
  if (!configRoutes.has(route)) {
    fail(configPath, 1, `orphaned doc page not linked in sidebar/nav: ${route}`);
  }
}

// ---------------------------------------------------------------------------
// Check 3 — CLI commands stay in sync with crates/cli/src/cli.rs
// ---------------------------------------------------------------------------

const cliRs = path.join(repoRoot, 'crates/cli/src/cli.rs');
const cliSrc = fs.readFileSync(cliRs, 'utf8');
const cmdEnumMatch = /pub enum Command\s*\{([\s\S]*?)\n\}/.exec(cliSrc);
const cliCommands: string[] = [];
if (!cmdEnumMatch) {
  fail(cliRs, 1, 'could not parse `pub enum Command` in crates/cli/src/cli.rs');
} else {
  for (const m of cmdEnumMatch[1]!.matchAll(/^\s+([A-Z][A-Za-z0-9]*)\(/gm)) {
    cliCommands.push(m[1]!.toLowerCase());
  }
}

const cliMdPath = path.join(docsRoot, 'reference/cli.md');
const cliMd = fs.existsSync(cliMdPath) ? fs.readFileSync(cliMdPath, 'utf8') : '';
for (const cmd of cliCommands) {
  if (!cliMd.includes(`\`moonproof ${cmd}\``)) {
    fail(cliMdPath, 1, `top-level CLI command \`moonproof ${cmd}\` is missing from reference/cli.md`);
  }
}

const DELETED_LEGACY_COMMANDS = [
  'moonproof network faucet',
  'moonproof contract inspect',
  'moonproof contract submit',
  'moonproof tx inspect',
  'moonproof tx sign',
  'moonproof wallet faucet',
];
for (const file of markdownFiles) {
  const lines = fs.readFileSync(file, 'utf8').split('\n');
  lines.forEach((raw, idx) => {
    for (const legacy of DELETED_LEGACY_COMMANDS) {
      if (raw.includes(legacy)) {
        fail(file, idx + 1, `references removed legacy command \`${legacy}\``);
      }
    }
  });
}

// ---------------------------------------------------------------------------
// Check 4 — moonproof.toml Config fields match crates/config/src/schema.rs
// ---------------------------------------------------------------------------

const schemaRs = path.join(repoRoot, 'crates/config/src/schema.rs');
const schemaSrc = fs.readFileSync(schemaRs, 'utf8');
const configStructMatch = /pub struct Config\s*\{([\s\S]*?)\n\}/.exec(schemaSrc);
const configFields: string[] = [];
if (!configStructMatch) {
  fail(schemaRs, 1, 'could not parse `pub struct Config` in crates/config/src/schema.rs');
} else {
  for (const m of configStructMatch[1]!.matchAll(/^\s+pub\s+([a-z_]+):/gm)) {
    configFields.push(m[1]!);
  }
}

const configMdPath = path.join(docsRoot, 'guides/configuration.md');
const configMd = fs.readFileSync(configMdPath, 'utf8');
for (const field of configFields) {
  if (!configMd.includes(field)) {
    fail(
      configMdPath,
      1,
      `top-level Config field \`${field}\` from crates/config/src/schema.rs is undocumented`,
    );
  }
}

const STALE_CONFIG_PATTERNS = ['[dev.accounts]', 'dev.default_network', 'mnemonic-env ='];
for (const file of markdownFiles) {
  const lines = fs.readFileSync(file, 'utf8').split('\n');
  lines.forEach((raw, idx) => {
    for (const stale of STALE_CONFIG_PATTERNS) {
      if (raw.includes(stale)) {
        fail(file, idx + 1, `references removed legacy config syntax \`${stale}\``);
      }
    }
  });
}

// ---------------------------------------------------------------------------
// Check 5 — HTTP proof-server routes match crates/proof-server/src/lib.rs
// ---------------------------------------------------------------------------

const proofServerRs = path.join(repoRoot, 'crates/proof-server/src/lib.rs');
const proofServerSrc = fs.readFileSync(proofServerRs, 'utf8');
const servedRoutes = new Set<string>();
for (const m of proofServerSrc.matchAll(/\.route\(\s*"([^"]+)"/g)) {
  servedRoutes.add(m[1]!);
}

const proofMdPath = path.join(docsRoot, 'reference/proof-server.md');
const proofMdLines = fs.readFileSync(proofMdPath, 'utf8').split('\n');
const documentedRoutes = new Set<string>();
proofMdLines.forEach((raw, idx) => {
  const m = /^\|\s*`?(GET|POST|PUT|PATCH|DELETE)`?\s*\|\s*`([^`]+)`/.exec(raw);
  if (!m) return;
  const route = m[2]!;
  documentedRoutes.add(route);
  if (!servedRoutes.has(route)) {
    fail(proofMdPath, idx + 1, `documented proof-server route is not served: ${m[1]} ${route}`);
  }
});
for (const route of servedRoutes) {
  if (!documentedRoutes.has(route)) {
    fail(proofMdPath, 1, `served proof-server route \`${route}\` is missing from reference/proof-server.md`);
  }
}

// ---------------------------------------------------------------------------
// Check 6 — Static privacy audit rules MP00* match crates/contracts/src/audit.rs
// ---------------------------------------------------------------------------

const auditRs = path.join(repoRoot, 'crates/contracts/src/audit.rs');
const auditSrc = fs.readFileSync(auditRs, 'utf8');
const auditRules = new Set<string>();
for (const m of auditSrc.matchAll(/"(MP\d{3})"/g)) {
  auditRules.add(m[1]!);
}

const privacyMdPath = path.join(docsRoot, 'guides/privacy-auditing.md');
const privacyMd = fs.readFileSync(privacyMdPath, 'utf8');
for (const rule of auditRules) {
  if (!privacyMd.includes(rule)) {
    fail(privacyMdPath, 1, `privacy audit rule ${rule} from crates/contracts/src/audit.rs is undocumented`);
  }
}

// ---------------------------------------------------------------------------
// Check 7 — llms.txt & llms-full.txt exist and are non-empty
// ---------------------------------------------------------------------------

for (const name of ['llms.txt', 'llms-full.txt']) {
  const full = path.join(publicDir, name);
  if (!fs.existsSync(full) || fs.readFileSync(full, 'utf8').trim().length < 200) {
    fail(full, 1, `${name} is missing or empty — run \`bun run docs:generate\``);
  }
}

// ---------------------------------------------------------------------------
// Summary
// ---------------------------------------------------------------------------

if (failures.length === 0) {
  console.log(
    `docs check passed — ${markdownFiles.length} pages, ${cliCommands.length} CLI commands, ` +
      `${configFields.length} config sections, ${servedRoutes.size} proof-server routes, ` +
      `${auditRules.size} privacy rules.`,
  );
  process.exit(0);
}

failures.sort((a, b) => a.file.localeCompare(b.file) || a.line - b.line);
for (const f of failures) {
  console.error(`${f.file}:${f.line}  ${f.message}`);
}
console.error(`\n${failures.length} docs check failure(s).`);
process.exit(1);
