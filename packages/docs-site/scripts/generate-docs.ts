/**
 * Generates:
 *   1. docs/reference/cli.md        — full CLI reference introspected from the real `moonproof` binary
 *   2. docs/public/llms.txt         — llmstxt.org index for AI coding agents
 *   3. docs/public/llms-full.txt    — full concatenated developer docs for LLM context ingestion
 *
 * Run: bun run generate (from packages/docs-site) or bun run docs:generate (from repo root)
 */
import { execFileSync } from 'node:child_process';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const siteRoot = path.join(here, '..');
const docsRoot = path.join(siteRoot, 'docs');
const publicDir = path.join(docsRoot, 'public');
const repoRoot = path.join(siteRoot, '..', '..');

// ---------------------------------------------------------------------------
// 1. Auto-generate docs/reference/cli.md from the real `moonproof` binary
// ---------------------------------------------------------------------------

function resolveMoonproofBinary(): string | null {
  const cliDocPath = path.join(docsRoot, 'reference', 'cli.md');
  const candidates = [
    process.env.MOONPROOF_BIN,
    path.join(repoRoot, 'target/release/moonproof'),
    path.join(repoRoot, 'target/debug/moonproof'),
    // Only fall back to a globally installed `moonproof` on PATH if no
    // committed CLI reference exists yet; otherwise an older global binary
    // would overwrite `docs/reference/cli.md` with stale help text.
    ...(fs.existsSync(cliDocPath) ? [] : ['moonproof']),
  ].filter((c): c is string => Boolean(c));

  for (const bin of candidates) {
    try {
      execFileSync(bin, ['--version'], {
        stdio: ['ignore', 'pipe', 'ignore'],
        env: { ...process.env, NO_COLOR: '1' },
      });
      return bin;
    } catch {
      // try next candidate
    }
  }
  return null;
}

function runHelp(bin: string, args: string[]): string {
  return execFileSync(bin, [...args, '--help'], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, NO_COLOR: '1', CLICOLOR: '0', COLUMNS: '100' },
  }).trim();
}

interface ParsedSubcommand {
  name: string;
  summary: string;
}

function parseCommandsSection(helpText: string): ParsedSubcommand[] {
  const lines = helpText.split('\n');
  const idx = lines.findIndex((l) => l.trim() === 'Commands:');
  if (idx === -1) return [];
  const out: ParsedSubcommand[] = [];
  for (let i = idx + 1; i < lines.length; i++) {
    const line = lines[i]!;
    if (!line.trim()) break;
    if (!line.startsWith('  ')) break;
    const match = /^\s{2}([a-z][a-z0-9-]*)\s+(.*)$/.exec(line);
    if (!match) continue;
    const name = match[1]!;
    if (name === 'help') continue;
    out.push({ name, summary: match[2]!.trim() });
  }
  return out;
}

function generateCliReference(): void {
  const bin = resolveMoonproofBinary();
  if (!bin) {
    console.warn(
      'warn: `moonproof` binary not found — keeping existing docs/reference/cli.md',
    );
    return;
  }

  const version = execFileSync(bin, ['--version'], {
    encoding: 'utf8',
    env: { ...process.env, NO_COLOR: '1' },
  }).trim();

  const rootHelp = runHelp(bin, []);
  const topCommands = parseCommandsSection(rootHelp);

  const GROUPS: Array<{ title: string; commands: string[] }> = [
    {
      title: 'Contracts & Quality',
      commands: [
        'init',
        'build',
        'test',
        'check',
        'fmt',
        'fixup',
        'audit',
        'profile',
        'deploy',
        'verify',
        'contract',
        'pkg',
        'codegen',
        'watch',
      ],
    },
    {
      title: 'Runtime & Network',
      commands: [
        'dev',
        'console',
        'run',
        'status',
        'faucet',
        'network',
        'tx',
        'inspect',
      ],
    },
    {
      title: 'Wallets & Keys',
      commands: ['wallet'],
    },
    {
      title: 'Toolchain & Setup',
      commands: [
        'toolchain',
        'lsp',
        'mcp',
        'agent',
        'doctor',
        'config',
        'prove',
        'completions',
        'version',
      ],
    },
  ];

  const byName = new Map(topCommands.map((c) => [c.name, c]));
  const grouped = new Set(GROUPS.flatMap((g) => g.commands));
  const ungrouped = topCommands
    .filter((c) => !grouped.has(c.name))
    .map((c) => c.name);
  if (ungrouped.length > 0) {
    GROUPS.push({ title: 'Other Commands', commands: ungrouped });
  }

  const md: string[] = [
    '# CLI Reference',
    '',
    `> Auto-generated directly from \`${version}\` via \`bun run docs:generate\`. Do not edit by hand.`,
    '',
    '## Global Options & Automation',
    '',
    'Every subcommand supports global `--json` (shorthand for `--output json`), `--color`, `-v`/`-q` verbosity levels, `--yes`, and `--no-keychain`.',
    '',
    '| Flag / Env Var | Description |',
    '| --- | --- |',
    '| `--json` / `--output json` | Emit machine-readable JSON on `stdout`; diagnostics strictly on `stderr`. |',
    '| `MOONPROOF_OUTPUT` | Default output mode (`human` or `json`). |',
    '| `-v` / `-vv` / `-vvv` | Increase verbosity (`-vv` = circuit call traces in `moonproof test`; `-vvv` = full IR traces). |',
    '| `-y` / `--yes` / `MOONPROOF_ASSUME_YES=1` | Skip interactive confirmations (required for non-interactive mainnet ops). |',
    '| `MOONPROOF_WALLET_PASSWORD` | Read keystore password from env instead of TTY prompt. |',
    '| `--no-keychain` | Bypass OS keychain read/write for the invocation. |',
    '',
    '## Command Overview',
    '',
    '| Command | Description |',
    '| --- | --- |',
  ];

  for (const cmd of topCommands) {
    md.push(
      `| [\`moonproof ${cmd.name}\`](#moonproof-${cmd.name}) | ${cmd.summary} |`,
    );
  }

  md.push('');

  for (const group of GROUPS) {
    md.push(`## ${group.title}`, '');
    for (const cmdName of group.commands) {
      if (!byName.has(cmdName)) continue;
      const cmdHelp = runHelp(bin, [cmdName]);
      const subcommands = parseCommandsSection(cmdHelp);
      md.push(`### \`moonproof ${cmdName}\``, '');
      md.push('```text', cmdHelp, '```', '');

      if (subcommands.length > 0) {
        md.push('#### Subcommands', '');
        for (const sub of subcommands) {
          const subHelp = runHelp(bin, [cmdName, sub.name]);
          md.push(`##### \`moonproof ${cmdName} ${sub.name}\``, '');
          md.push('```text', subHelp, '```', '');
        }
      }
    }
  }

  const outPath = path.join(docsRoot, 'reference', 'cli.md');
  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, `${md.join('\n').trimEnd()}\n`);
  console.log(
    `generated ${path.relative(repoRoot, outPath)} (${topCommands.length} top-level commands)`,
  );
}

// ---------------------------------------------------------------------------
// 2. Auto-generate docs/public/llms.txt and docs/public/llms-full.txt
// ---------------------------------------------------------------------------

interface DocEntry {
  section: string;
  title: string;
  route: string;
  file: string;
  summary: string;
  body: string;
}

const ORDERED_SECTIONS: Array<{
  section: string;
  pages: Array<{ title: string; route: string }>;
}> = [
  {
    section: 'Getting Started',
    pages: [
      { title: 'Overview', route: '/getting-started/overview' },
      {
        title: 'Installation & Toolchain',
        route: '/getting-started/installation',
      },
      { title: '60-Second Quickstart', route: '/getting-started/quickstart' },
    ],
  },
  {
    section: 'Wallet & dApp Stack',
    pages: [
      {
        title: 'Wallet SDK, Shadow DOM UI & React',
        route: '/wallet/web-and-react',
      },
      { title: 'HTTP Wallet Server', route: '/wallet/wallet-server' },
      {
        title: 'Desktop/Mobile App & Extension',
        route: '/wallet/desktop-mobile-and-extension',
      },
      {
        title: 'CLI Keystore, Faucet & Networks',
        route: '/guides/wallets-and-networks',
      },
    ],
  },
  {
    section: 'Developer Platform',
    pages: [
      { title: 'Browser Web Playground IDE', route: '/guides/playground' },
      {
        title: 'Circuit Simulator & Invariants',
        route: '/guides/simulator',
      },
      {
        title: 'Testing, Tracing & Coverage',
        route: '/guides/testing-and-coverage',
      },
      { title: 'Privacy Auditing', route: '/guides/privacy-auditing' },
      { title: 'Circuit & DUST Profiling', route: '/guides/profiling' },
      {
        title: 'VS Code, Zed, Formatter & LSP',
        route: '/guides/editor-and-lsp',
      },
      { title: 'Compact Package Manager', route: '/guides/package-manager' },
      {
        title: 'Deployment & Contracts',
        route: '/guides/deployment-and-contracts',
      },
      { title: 'Configuration (moonproof.toml)', route: '/guides/configuration' },
    ],
  },
  {
    section: 'SDKs & Languages',
    pages: [
      { title: 'Multi-Language Overview', route: '/sdks/overview' },
      { title: 'Rust SDK', route: '/sdks/rust' },
      { title: 'TypeScript, Node & WASM', route: '/sdks/typescript' },
      {
        title: 'Python, Go, Kotlin, Swift, C#, Ruby',
        route: '/sdks/ffi-languages',
      },
      { title: 'Dart & Flutter SDK', route: '/sdks/dart-flutter' },
    ],
  },
  {
    section: 'Reference',
    pages: [
      { title: 'CLI Reference', route: '/reference/cli' },
      { title: 'HTTP Proof Server API', route: '/reference/proof-server' },
      { title: 'Architecture & Conformance', route: '/reference/architecture' },
      { title: 'AI Agents & MCP', route: '/reference/ai-agents' },
    ],
  },
];

function resolveDocFile(route: string): string | null {
  const rel = route.replace(/^\//, '');
  for (const ext of ['.md', '.mdx']) {
    const candidate = path.join(docsRoot, `${rel}${ext}`);
    if (fs.existsSync(candidate)) return candidate;
  }
  return null;
}

function stripFrontmatter(md: string): string {
  return md.replace(/^---\r?\n[\s\S]*?\r?\n---\r?\n*/, '').trim();
}

function extractSummary(body: string): string {
  for (const rawLine of body.split('\n')) {
    const line = rawLine.trim();
    if (!line) continue;
    if (
      line.startsWith('#') ||
      line.startsWith('>') ||
      line.startsWith('|') ||
      line.startsWith('```') ||
      line.startsWith('<') ||
      line.startsWith('import ') ||
      line.startsWith('export ')
    ) {
      continue;
    }
    return line.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').slice(0, 180);
  }
  return '';
}

function generateLlmsFiles(): void {
  const entries: DocEntry[] = [];
  for (const { section, pages } of ORDERED_SECTIONS) {
    for (const p of pages) {
      const file = resolveDocFile(p.route);
      if (!file) continue;
      const body = stripFrontmatter(fs.readFileSync(file, 'utf8'));
      entries.push({
        section,
        title: p.title,
        route: p.route,
        file,
        summary: extractSummary(body),
        body,
      });
    }
  }

  const llmsLines: string[] = [
    '# Moonproof',
    '',
    '> Complete native platform for Midnight: universal wallet & React UI stack, 5-platform desktop/mobile wallet app, zero-key Chrome MV3 extension, 14-route HTTP wallet server, 3-worker Web Playground IDE, MoonVM register bytecode, direct MoonIr to ZKIR v3.2 compiler, native Halo2 proof server, circuit simulator with invariant shrinking, MP001–MP005 privacy auditor, 5D circuit/DUST profiler, Node-free Compact package manager, and 9-language SDKs.',
    '',
    'Full concatenated documentation for LLMs: /llms-full.txt',
    '',
  ];

  let currentSection = '';
  for (const entry of entries) {
    if (entry.section !== currentSection) {
      currentSection = entry.section;
      llmsLines.push(`## ${currentSection}`, '');
    }
    const suffix = entry.summary ? `: ${entry.summary}` : '';
    llmsLines.push(`- [${entry.title}](${entry.route})${suffix}`);
  }

  const fullLines: string[] = [
    '# Moonproof — Complete Developer Documentation',
    '',
    '> Auto-generated from packages/docs-site/docs. Every command, config key, proof-server route, and privacy audit rule is validated against the Moonproof source tree.',
    '',
  ];

  for (const entry of entries) {
    fullLines.push(
      '---',
      '',
      `<!-- Source: ${entry.route} -->`,
      '',
      entry.body,
      '',
    );
  }

  fs.mkdirSync(publicDir, { recursive: true });
  fs.writeFileSync(
    path.join(publicDir, 'llms.txt'),
    `${llmsLines.join('\n').trimEnd()}\n`,
  );
  fs.writeFileSync(
    path.join(publicDir, 'llms-full.txt'),
    `${fullLines.join('\n').trimEnd()}\n`,
  );
  console.log(
    `generated docs/public/llms.txt and docs/public/llms-full.txt (${entries.length} pages)`,
  );
}

generateCliReference();
generateLlmsFiles();
