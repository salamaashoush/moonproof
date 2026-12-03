export type CodeLanguage =
  | 'rust'
  | 'typescript'
  | 'python'
  | 'go'
  | 'kotlin'
  | 'swift'
  | 'csharp'
  | 'ruby'
  | 'dart'
  | 'compact'
  | 'bash'
  | 'toml'
  | 'json';

export interface InstallMethod {
  id: string;
  label: string;
  command: string;
  note: string;
}

export interface TerminalOutLine {
  text: string;
  tone?: 'pass' | 'accent' | 'warn' | 'muted';
}

export interface HeroCodeTab {
  id: string;
  label: string;
  filename: string;
  language: CodeLanguage;
  code: string;
  terminalCmd: string;
  terminalLines: TerminalOutLine[];
}

export interface ProofMetric {
  value: string;
  label: string;
  detail: string;
}

export interface SurfaceCodeTab {
  id: string;
  label: string;
  filename: string;
  language: CodeLanguage;
  code: string;
  cliCommand?: string;
}

export interface WorkflowSurface {
  id: string;
  eyebrow: string;
  title: string;
  drawerTitle?: string;
  tagline: string;
  description: string;
  highlights: string[];
  cliCommand: string;
  links: Array<{ label: string; href: string }>;
  filename: string;
  language: CodeLanguage;
  code: string;
  codeTabs?: SurfaceCodeTab[];
}

export interface WalletStackTab {
  id: string;
  label: string;
  filename: string;
  language: CodeLanguage;
  badge: string;
  summary: string;
  code: string;
  docLabel: string;
  docHref: string;
}

export interface WalletAdapterItem {
  id: string;
  name: string;
  transport: string;
  primary?: boolean;
}

export interface PlaygroundShowcaseView {
  id: 'ide' | 'audit';
  label: string;
  windowTitle: string;
  statusBadge: string;
  image: string;
  alt: string;
  caption: string;
}

export interface EditorTargetItem {
  id: string;
  name: string;
  badge: string;
  description: string;
  href: string;
  linkLabel: string;
}

export interface PolyglotLangExample {
  id: string;
  name: string;
  shortTag: string;
  dslFeature: string;
  binding: string;
  installCmd: string;
  docHref: string;
  filename: string;
  language: CodeLanguage;
  code: string;
}

export interface InspectorTab {
  id: 'diffs' | 'profiler' | 'audit' | 'shrink';
  label: string;
  badge: string;
  filename: string;
  language: CodeLanguage;
  code: string;
}

export interface CapabilityItem {
  id: string;
  title: string;
  badge: string;
  description: string;
  href: string;
  icon:
    | 'vm'
    | 'zkir'
    | 'sim'
    | 'shrink'
    | 'shield'
    | 'gauge'
    | 'pkg'
    | 'wallet';
}

export interface McpSetupTab {
  id: string;
  label: string;
  filename: string;
  language: CodeLanguage;
  code: string;
}

export const INSTALL_METHODS: InstallMethod[] = [
  {
    id: 'curl',
    label: 'curl',
    command:
      'curl -sSfL https://github.com/salamaashoush/moonproof/releases/latest/download/install.sh | sh',
    note: 'macOS & Linux single binary with CLI, wallet engine, LSP, MCP, and bundled Halo2 proof server.',
  },
  {
    id: 'cargo',
    label: 'cargo',
    command: 'cargo install --path crates/cli --locked',
    note: 'Build the complete 32-command native binary directly from a local Rust checkout.',
  },
  {
    id: 'bun',
    label: 'bun / npm',
    command: 'bun add @moonproof/react @moonproof/wallet @moonproof/wallet-ui',
    note: 'Add the Midnight React hooks, 9-wallet registry, and Shadow DOM connect UI to any dApp.',
  },
  {
    id: 'brew',
    label: 'brew',
    command:
      'brew install https://github.com/salamaashoush/moonproof/releases/latest/download/moonproof.rb',
    note: 'Install via the Homebrew formula attached to every GitHub Release.',
  },
];

export const HERO_CODE_TABS: HeroCodeTab[] = [
  {
    id: 'wallet-react',
    label: 'Wallet & React',
    filename: 'src/App.tsx',
    language: 'typescript',
    code: `import {
  MoonproofProvider,
  ConnectButton,
  useWallet,
  useBalances,
} from "@moonproof/react";

function WalletStatus() {
  const { isConnected, address } = useWallet();
  const { formattedNight, formattedDust } = useBalances();

  return (
    <header>
      <ConnectButton />
      {isConnected && (
        <p>{address} · {formattedNight} · {formattedDust}</p>
      )}
    </header>
  );
}

export function App() {
  return (
    <MoonproofProvider networkId="preprod" theme="midnight">
      <WalletStatus />
    </MoonproofProvider>
  );
}`,
    terminalCmd: 'moonproof wallet serve --bind 127.0.0.1:6310',
    terminalLines: [
      {
        text: '✓ 9 Midnight wallet adapters ready (Extension, Desktop, Mobile QR, Lace + 5)',
        tone: 'pass',
      },
      {
        text: '▸ UI        Shadow DOM ConnectButton · 5 presets · CAIP-372 v4.1.0',
        tone: 'accent',
      },
      {
        text: '▸ Server    14 JSON routes on 127.0.0.1:6310 · Argon2id / AES-256-GCM',
        tone: 'muted',
      },
    ],
  },
  {
    id: 'simulator',
    label: 'Simulator',
    filename: 'tests/vault_invariants.ts',
    language: 'typescript',
    code: `import { simulator } from "@moonproof/node";
import { invariants, withWitness, expect } from "@moonproof/test";

const chain = simulator();
const vault = await chain.deploy(vaultArtifact, { args: [ownerId] });
await vault.setWitness("wit_guard_sk", ownerSk);

const report = await invariants(chain)
  .action("deposit", 3, async (seed) => {
    const amount = (seed % 10n) + 1n;
    await vault.deposit(amount);
    return \`amount=\${amount}\`;
  })
  .action("forged_deposit", 2, async (seed) => {
    await withWitness(vault, { wit_guard_sk: forgedSk }, () =>
      vault.deposit((seed % 5n) + 1n)
    );
  })
  .invariant("total_bounded", async () => {
    const total = await vault.ledger.total();
    if (total > 500n) return \`total \${total} > 500\`;
  })
  .run({ runs: 64, depth: 16, seed: 0xcafe_0001n });

await expect(report).toHoldAllInvariants();`,
    terminalCmd: 'moonproof test --coverage --privacy-audit=fail',
    terminalLines: [
      {
        text: '✓ vault_invariants  64 runs · 1,024 steps · 318 expected reverts · 38ms',
        tone: 'pass',
      },
      {
        text: '▸ MoonVM    19× faster reads · live ZKIR v3.2 check · 7-ADT state diffs',
        tone: 'accent',
      },
      {
        text: '▸ Coverage  circuits 100% (4/4) · privacy transcripts PASS',
        tone: 'pass',
      },
    ],
  },
  {
    id: 'audit-profile',
    label: 'Audit & Profile',
    filename: 'ci/security-and-budgets.sh',
    language: 'bash',
    code: `# Zero-ledger MP001–MP005 static taint analysis (14 sanitizers)
moonproof audit --fail-on medium --format sarif --out audit.sarif

# Measure Halo2 k, ZKIR opcode histogram, 5D block budgets & live DUST
moonproof profile --opcodes --network preprod

# Enforce committed .moonproof-profile baseline in CI
moonproof profile --check --json`,
    terminalCmd:
      'moonproof audit --fail-on medium --format sarif --out audit.sarif',
    terminalLines: [
      {
        text: '✓ MP001–MP005 static MoonIr taint clean (0 findings · SARIF 2.1.0)',
        tone: 'pass',
      },
      {
        text: '▸ Profile   deposit k=13 (71% ok) · ECDSA k-opt (-1 full bit of k)',
        tone: 'accent',
      },
      {
        text: '▸ Budgets   5D Ledger 9 limits PASS · preprod DUST priced live',
        tone: 'muted',
      },
    ],
  },
  {
    id: 'cli-servers',
    label: 'CLI & Servers',
    filename: 'Terminal Workflow',
    language: 'bash',
    code: `# Start zero-compose local Midnight sandbox without the 2 GiB proof container
moonproof dev start --no-proof-server

# Serve native Halo2 ProverEngine (32-circuit LRU cache, 11 routes, /ready 503)
moonproof prove serve --bind 0.0.0.0:6300 --max-concurrent 8

# Run headless continuously-synced HTTP Wallet Server (14 JSON routes)
moonproof wallet serve --bind 127.0.0.1:6310

# Deploy contract DAG with crash-safe resume journal
moonproof deploy --network preprod`,
    terminalCmd: 'moonproof prove serve --bind 0.0.0.0:6300 --max-concurrent 8',
    terminalLines: [
      {
        text: '✓ ProverEngine  32-circuit LRU cache · 11 routes on 0.0.0.0:6300',
        tone: 'pass',
      },
      {
        text: '▸ WalletHost    14 JSON routes on 127.0.0.1:6310 · Bearer auth ready',
        tone: 'accent',
      },
      {
        text: '▸ Devnet        Bollard warm-cache sandbox · Ledger 8 & 9 ready',
        tone: 'muted',
      },
    ],
  },
];

export const PROOF_METRICS: ProofMetric[] = [
  {
    value: '32 / 1',
    label: 'CLI Commands · Binary',
    detail: 'One Rust binary with wallet and prover subcommands.',
  },
  {
    value: '9 / 5',
    label: 'Wallets · SDKs · Apps',
    detail: '9 wallet adapters, 9 SDKs, 5 native platforms.',
  },
  {
    value: '19× / 7.6×',
    label: 'MoonVM · ZKIR v3.2',
    detail: '19× faster reads and -1 bit Halo2 k on ECDSA.',
  },
  {
    value: '14 / 11',
    label: 'HTTP Server Routes',
    detail: '14 wallet routes (:6310) and 11 prover routes (:6300).',
  },
  {
    value: '9 / 9',
    label: 'Agent Eval · Web IDE',
    detail: '100% secure_pass@1 with 6 MCP tools & Web IDE.',
  },
];

export const WORKFLOW_SURFACES: WorkflowSurface[] = [
  {
    id: 'wallet-stack',
    eyebrow: '01 · Wallet Stack',
    title: 'Wallets & React UI',
    drawerTitle: 'Universal wallet engine, Shadow DOM UI & HTTP server',
    tagline: '9 adapters, Shadow DOM UI & :6310 server.',
    description:
      'Ship Midnight dApps and backends on one unified wallet stack. Connect 9 wallets via CAIP-372, drop in Shadow DOM React components, run a 5-platform native wallet app, or serve 14 JSON wallet routes over HTTP.',
    highlights: [
      "Rust wallet core: Shielded ZSwap + Unshielded NIGHT + DUST, BIP44 m/44'/2400', Argon2id/AES-256-GCM",
      '@moonproof/wallet (zero node:*, 9 built-in adapters, Universal QR) + @moonproof/wallet-ui (5 themes) + @moonproof/react',
      '5-platform Desktop/Mobile Wallet app (:6301 loopback & moonproof:// deep links) + zero-key Chrome MV3 extension',
      '@moonproof/midnight-js-provider CAIP-372 v4.1.0 shim + 14-route HTTP Wallet Server (moonproof wallet serve)',
    ],
    cliCommand: 'bun add @moonproof/react @moonproof/wallet',
    links: [
      { label: 'Wallet SDK, UI & React', href: '/wallet/web-and-react' },
      { label: 'HTTP Wallet Server', href: '/wallet/wallet-server' },
      {
        label: 'Desktop/Mobile & Extension',
        href: '/wallet/desktop-mobile-and-extension',
      },
    ],
    filename: 'src/App.tsx',
    language: 'typescript',
    code: `import {
  MoonproofProvider,
  ConnectButton,
  useWallet,
  useBalances,
} from "@moonproof/react";

function WalletBar() {
  const { isConnected, address } = useWallet();
  const { formattedNight, formattedDust } = useBalances();

  return (
    <nav>
      <ConnectButton />
      {isConnected && (
        <span>{address} · {formattedNight} · {formattedDust}</span>
      )}
    </nav>
  );
}

export function App() {
  return (
    <MoonproofProvider networkId="preprod" theme="midnight">
      <WalletBar />
    </MoonproofProvider>
  );
}`,
    codeTabs: [
      {
        id: 'wallet-react-tab',
        label: 'React UI',
        filename: 'src/App.tsx',
        language: 'typescript',
        code: `import {
  MoonproofProvider,
  ConnectButton,
  useWallet,
  useBalances,
} from "@moonproof/react";

function WalletBar() {
  const { isConnected, address } = useWallet();
  const { formattedNight, formattedDust } = useBalances();

  return (
    <nav>
      <ConnectButton />
      {isConnected && (
        <span>{address} · {formattedNight} · {formattedDust}</span>
      )}
    </nav>
  );
}

export function App() {
  return (
    <MoonproofProvider networkId="preprod" theme="midnight">
      <WalletBar />
    </MoonproofProvider>
  );
}`,
        cliCommand: 'bun add @moonproof/react @moonproof/wallet',
      },
      {
        id: 'wallet-http-tab',
        label: 'HTTP Server',
        filename: 'scripts/wallet-server.sh',
        language: 'bash',
        code: `# Start continuously-synced HTTP Wallet Server (14 routes)
moonproof wallet serve --bind 127.0.0.1:6310 --token "$WALLET_TOKEN"

# Query NIGHT / DUST / shielded balances
curl -H "Authorization: Bearer $WALLET_TOKEN" http://127.0.0.1:6310/v1/balance

# Submit a transfer and wait for block inclusion
curl -X POST http://127.0.0.1:6310/v1/transfer \\
  -H "Authorization: Bearer $WALLET_TOKEN" \\
  -H "Content-Type: application/json" \\
  -d '{"to":"mn_addr_preprod1...","amount":"5000000","wait":"in-block"}'`,
        cliCommand: 'moonproof wallet serve --bind 127.0.0.1:6310',
      },
    ],
  },
  {
    id: 'playground-lsp',
    eyebrow: '02 · IDE & LSP',
    title: 'Playground & LSP',
    drawerTitle: '3-worker Browser Web Playground IDE & native editors',
    tagline: '3-worker Web IDE, VS Code & Zed.',
    description:
      'Write, simulate, audit, and preview Midnight Compact dApps directly in the browser with zero local setup—or edit locally in VS Code, Cursor, and Zed backed by the same Rust Compact language server.',
    highlights: [
      '3 dedicated Web Workers: Ledger 9 WASM Simulator, WASM Compact LSP, and off-main-thread Live Wallet',
      'Live esbuild-wasm React dApp preview, 9 built-in workspaces, and 5-tab Contract Inspector',
      '16-command WASM Console REPL, 9-language in-browser codegen, SARIF/LCOV export, and IndexedDB/ZIP/URL share',
      'moonproof lsp (20 capabilities) powering VS Code / Cursor (6 commands) and Zed (5 tasks + Tree-sitter)',
    ],
    cliCommand: 'moonproof lsp',
    links: [
      { label: 'Web Playground IDE', href: '/guides/playground' },
      { label: 'VS Code, Zed & LSP', href: '/guides/editor-and-lsp' },
    ],
    filename: 'WASM Console (16 commands)',
    language: 'bash',
    code: `# 16-command WASM Console REPL inside the browser Playground
moonproof> :deploy counter
✓ deployed counter (Ledger 9 simulator worker)

moonproof> :call increment
✓ increment() · round: 0 -> 1 · ZKIR v3.2 PASS

moonproof> :audit counter
✓ MP001–MP005 clean · 0 findings (SARIF 2.1.0 ready)

moonproof> :profile counter
▸ increment  k=6 · 31/64 rows (48.4%) · impact(3)

moonproof> :codegen ts
✓ generated typed bindings in src/generated/counter.ts`,
    codeTabs: [
      {
        id: 'playground-repl',
        label: 'Playground REPL',
        filename: 'WASM Console (16 commands)',
        language: 'bash',
        code: `# 16-command WASM Console REPL inside the browser Playground
moonproof> :deploy counter
✓ deployed counter (Ledger 9 simulator worker)

moonproof> :call increment
✓ increment() · round: 0 -> 1 · ZKIR v3.2 PASS

moonproof> :audit counter
✓ MP001–MP005 clean · 0 findings (SARIF 2.1.0 ready)

moonproof> :profile counter
▸ increment  k=6 · 31/64 rows (48.4%) · impact(3)

moonproof> :codegen ts
✓ generated typed bindings in src/generated/counter.ts`,
        cliCommand: 'bun --cwd playground dev',
      },
      {
        id: 'lsp-zed',
        label: 'LSP & Editors',
        filename: '.vscode/settings.json',
        language: 'json',
        code: `{
  "moonproof.path": "moonproof",
  "moonproof.trace.server": "off"
}`,
        cliCommand: 'moonproof lsp',
      },
    ],
  },
  {
    id: 'core-zkir-prover',
    eyebrow: '03 · Core & ZKIR',
    title: 'MoonVM & Prover',
    drawerTitle: 'MoonVM bytecode, direct ZKIR v3.2 & Halo2 ProverEngine',
    tagline: '19× reads, ZKIR v3.2 & Halo2 LRU.',
    description:
      'Moonproof compiles contract.mpir (or OXC-lifted stock compactc output) to MoonVM register-slot bytecode and directly to ZKIR v3.2, paired with a native Halo2 ProverEngine that fixes upstream 5-entry key thrashing.',
    highlights: [
      'MoonVM register-slot bytecode: 19× faster read circuits and 7.6× faster constructors vs. AST interpreter',
      'Direct MoonIr → ZKIR v3.2 compiler: 16/16 fixture parity, -1 full bit of k on ECDSA, native Ed25519',
      'Halo2 ProverEngine: 32-circuit LRU key cache, 11-route HTTP proof server with /ready 503 backpressure',
      '4 composable TS proof providers (httpClientProofProvider, localProofProvider, cliProofProvider, appProofProvider) + FallbackProofProvider',
    ],
    cliCommand: 'moonproof prove serve --bind 0.0.0.0:6300',
    links: [
      { label: 'Architecture & Conformance', href: '/reference/architecture' },
      { label: 'HTTP Proof Server API', href: '/reference/proof-server' },
    ],
    filename: 'src/proof-provider.ts',
    language: 'typescript',
    code: `import {
  createProofProvider,
  FallbackProofProvider,
  localProvingProvider,
  httpClientProvingProvider,
} from "@moonproof/sdk";

// Try native N-API prover first, fall back to HTTP proof server
export const proofProvider = createProofProvider(
  new FallbackProofProvider(
    localProvingProvider(zkConfigProvider),
    httpClientProvingProvider("http://127.0.0.1:6300", zkConfigProvider),
  ),
);`,
    codeTabs: [
      {
        id: 'prover-ts',
        label: 'TS Proof Providers',
        filename: 'src/proof-provider.ts',
        language: 'typescript',
        code: `import {
  createProofProvider,
  FallbackProofProvider,
  localProvingProvider,
  httpClientProvingProvider,
} from "@moonproof/sdk";

// Try native N-API prover first, fall back to HTTP proof server
export const proofProvider = createProofProvider(
  new FallbackProofProvider(
    localProvingProvider(zkConfigProvider),
    httpClientProvingProvider("http://127.0.0.1:6300", zkConfigProvider),
  ),
);`,
        cliCommand: 'moonproof prove serve --bind 0.0.0.0:6300',
      },
      {
        id: 'prover-config',
        label: 'moonproof.toml',
        filename: 'moonproof.toml',
        language: 'toml',
        code: `[toolchain]
compactc = "0.36.1-runtime-ir.1"
ir_source = "auto" # loads contract.mpir or OXC-lifts contract/index.js

[contracts.vault]
source = "contracts/vault.compact"
output_dir = "managed/vault"

[audit]
fail_on = "medium"`,
        cliCommand: 'moonproof build && moonproof profile --opcodes',
      },
    ],
  },
  {
    id: 'simulator-privacy',
    eyebrow: '04 · Test & Audit',
    title: 'Simulator & Audit',
    drawerTitle: 'Multi-contract simulator, privacy audit & 9-language SDKs',
    tagline: '7-ADT diffs, MP001–MP005 & 9 SDKs.',
    description:
      'Execute multi-contract SimWorld suites in milliseconds with live ZKIR v3.2 verification, layered dynamic witnesses, automatic counterexample shrinking, zero-ledger taint auditing, and idiomatic SDKs across 9 languages.',
    highlights: [
      'Multi-contract SimWorld/Chain with snapshots, warp, deal, prank, layered witnesses, and 7-ADT state diffs',
      'Stateful invariant fuzzing with delta-debugging shrinking across Rust, TS, Python, Go, Kotlin, Swift, C#, Ruby, Dart',
      'Zero-ledger MP001–MP005 static taint auditor with 14 cryptographic sanitizers and SARIF 2.1.0 export',
      '5D circuit & DUST profiler with 85% k-cliff warnings and .moonproof-profile CI regression gates',
    ],
    cliCommand: 'moonproof test --coverage --privacy-audit=fail',
    links: [
      { label: 'Circuit Simulator Guide', href: '/guides/simulator' },
      { label: 'Privacy Auditing', href: '/guides/privacy-auditing' },
      { label: '5D Profiling', href: '/guides/profiling' },
    ],
    filename: 'tests/vault.test.ts',
    language: 'typescript',
    code: `import { simulator } from "@moonproof/node";
import { withSnapshot, expect } from "@moonproof/test";

const chain = simulator();
chain.setZkirCheck(true);
const vault = await chain.deploy(vaultArt, { args: [ownerId] });

const { receipt, diffs } = await vault.txWithDiff.deposit(25n);
await expect(receipt).toPassZkirCheck();
await expect(diffs).toChangeState("total", { before: 0n, after: 25n });

await withSnapshot(chain, async () => {
  await chain.warp(3600);
  const bob = chain.account("bob");
  await expect(vault.as(bob).withdraw(25n)).toRevert("unauthorized");
});`,
    codeTabs: [
      {
        id: 'sim-ts',
        label: 'TypeScript',
        filename: 'tests/vault.test.ts',
        language: 'typescript',
        code: `import { simulator } from "@moonproof/node";
import { withSnapshot, expect } from "@moonproof/test";

const chain = simulator();
chain.setZkirCheck(true);
const vault = await chain.deploy(vaultArt, { args: [ownerId] });

const { receipt, diffs } = await vault.txWithDiff.deposit(25n);
await expect(receipt).toPassZkirCheck();
await expect(diffs).toChangeState("total", { before: 0n, after: 25n });

await withSnapshot(chain, async () => {
  await chain.warp(3600);
  const bob = chain.account("bob");
  await expect(vault.as(bob).withdraw(25n)).toRevert("unauthorized");
});`,
        cliCommand: 'moonproof test --coverage --privacy-audit=fail',
      },
      {
        id: 'sim-audit',
        label: 'Privacy & Profile',
        filename: 'ci/audit-profile.sh',
        language: 'bash',
        code: `# Zero-ledger MP001–MP005 static taint audit (SARIF 2.1.0)
moonproof audit --fail-on medium --format sarif --out audit.sarif

# 5D block budgets, ZKIR opcode breakdown & live preprod DUST pricing
moonproof profile --opcodes --network preprod

# Dynamic transcript privacy audit + LCOV branch coverage
moonproof test --privacy-audit=fail --coverage`,
        cliCommand: 'moonproof audit --fail-on medium --format sarif',
      },
    ],
  },
  {
    id: 'cli-pkg-devnet',
    eyebrow: '05 · CLI & Devnet',
    title: 'CLI, Pkg & Devnet',
    drawerTitle: '32-command CLI, Node-free packages, devnet & MCP',
    tagline: '32 commands, Bollard sandbox & MCP.',
    description:
      'One deterministic Rust binary replaces brittle scripts and Docker Compose stacks: pin Compact packages offline, launch zero-compose Bollard devnets, stream 9 Indexer v4 WebSockets, deploy contract DAGs, and drive AI coding agents via MCP.',
    highlights: [
      '32 top-level CLI commands (28 wallet + 11 prove subcommands, console, run, watch, deploy DAG + journal)',
      'Node-free moonproof pkg with offline content-addressed cache and SHA-256 moonproof.lock',
      'Zero-compose Bollard harness warm-cache sandboxes supporting Midnight Ledger 8 & Ledger 9',
      'Indexer v4 client (9 WebSocket streams + Blockfrost) + native MCP server (6 tools, 4 resources, 9/9 eval)',
    ],
    cliCommand: 'moonproof dev start --no-proof-server',
    links: [
      { label: 'CLI Reference (32 cmds)', href: '/reference/cli' },
      { label: 'Compact Package Manager', href: '/guides/package-manager' },
      { label: 'AI Agents & MCP', href: '/reference/ai-agents' },
    ],
    filename: 'moonproof.toml',
    language: 'toml',
    code: `default_network = "preprod"

[dependencies]
oz-compact = { git = "https://github.com/OpenZeppelin/compact-contracts", tag = "v0.3.0" }

[[codegen.targets]]
lang = "rust"
out = "src/contracts"

[[codegen.targets]]
lang = "ts"
out = "web/src/contracts"

[contracts.vault]
source = "contracts/vault.compact"
depends_on = ["token"]`,
    codeTabs: [
      {
        id: 'cli-pkg-toml',
        label: 'moonproof.toml',
        filename: 'moonproof.toml',
        language: 'toml',
        code: `default_network = "preprod"

[dependencies]
oz-compact = { git = "https://github.com/OpenZeppelin/compact-contracts", tag = "v0.3.0" }

[[codegen.targets]]
lang = "rust"
out = "src/contracts"

[[codegen.targets]]
lang = "ts"
out = "web/src/contracts"

[contracts.vault]
source = "contracts/vault.compact"
depends_on = ["token"]`,
        cliCommand: 'moonproof pkg install --locked && moonproof build',
      },
      {
        id: 'cli-devnet-sh',
        label: 'Devnet & Deploy',
        filename: 'scripts/devnet-deploy.sh',
        language: 'bash',
        code: `# Warm-cache Bollard sandbox (Ledger 9, skip 2 GiB proof container)
moonproof dev start --no-proof-server

# Interactive contract REPL against local devnet or simulator
moonproof console

# Resumable DAG deploy with @contract:<name> dependency wiring
moonproof deploy --network preprod`,
        cliCommand: 'moonproof dev start --no-proof-server',
      },
    ],
  },
];

export const WALLET_STACK_TABS: WalletStackTab[] = [
  {
    id: 'react-ui',
    label: 'React & UI',
    filename: 'src/App.tsx',
    language: 'typescript',
    badge: '@moonproof/react · @moonproof/wallet-ui',
    summary:
      'Shadow DOM ConnectButton, ConnectModal, and reactive hooks with 5 theme presets.',
    code: `import {
  MoonproofProvider,
  ConnectButton,
  useWallet,
  useBalances,
} from "@moonproof/react";

function AccountBanner() {
  const { isConnected, address } = useWallet();
  const { formattedNight, formattedDust } = useBalances();

  return (
    <div>
      <ConnectButton />
      {isConnected && (
        <span>{address} · {formattedNight} · {formattedDust}</span>
      )}
    </div>
  );
}

export const App = () => (
  <MoonproofProvider networkId="preprod" theme="midnight">
    <AccountBanner />
  </MoonproofProvider>
);`,
    docLabel: 'Wallet SDK, UI & React',
    docHref: '/wallet/web-and-react',
  },
  {
    id: 'headless-sdk',
    label: 'Wallet SDK',
    filename: 'src/wallet-registry.ts',
    language: 'typescript',
    badge: '@moonproof/wallet · CAIP-372 v4.1.0',
    summary:
      'Zero node:* browser discovery across 9 built-in adapters, Universal QR, and CAIP-372.',
    code: `import {
  MidnightWalletRegistry,
  createUniversalPairingSession,
} from "@moonproof/wallet";
import { mountConnectDialog } from "@moonproof/wallet-ui";
import { installWindowMidnight } from "@moonproof/midnight-js-provider";

const registry = new MidnightWalletRegistry();
const available = await registry.detect();
const pairing = createUniversalPairingSession({ networkId: "preprod" });

// Mount isolated Shadow DOM connect dialog in any framework
const unmount = mountConnectDialog(undefined, {
  registry,
  networkId: "preprod",
  open: true,
  theme: "midnight",
  onOpenChange: (open) => {
    if (!open) unmount();
  },
});

await installWindowMidnight({ networkId: "preprod" });`,
    docLabel: 'Headless Registry & CAIP-372 Shim',
    docHref: '/wallet/web-and-react',
  },
  {
    id: 'wallet-server',
    label: 'Wallet Server',
    filename: 'wallet-server.sh',
    language: 'bash',
    badge: '14 JSON Routes · :6310 · Bearer Auth',
    summary:
      'Headless continuously-synced Rust wallet daemon for issuers, bots, and backends.',
    code: `# Launch headless HTTP Wallet Server (14 routes on :6310)
moonproof wallet serve \\
  --wallet treasury \\
  --network preprod \\
  --bind 127.0.0.1:6310 \\
  --token "$MOONPROOF_WALLET_SERVER_TOKEN"

# Query NIGHT, DUST, and shielded balances
curl -H "Authorization: Bearer $MOONPROOF_WALLET_SERVER_TOKEN" \\
  http://127.0.0.1:6310/v1/balance

# Balance & seal a proven contract transaction
curl -X POST http://127.0.0.1:6310/v1/tx/balance \\
  -H "Authorization: Bearer $MOONPROOF_WALLET_SERVER_TOKEN" \\
  -H "Content-Type: application/json" \\
  -d '{"proven_tx_hex":"0x..."}'`,
    docLabel: 'HTTP Wallet Server API (14 routes)',
    docHref: '/wallet/wallet-server',
  },
  {
    id: 'apps-extension',
    label: 'App & MV3',
    filename: 'wallet-cli.sh',
    language: 'bash',
    badge: '5 Platforms · Zero-Key Chrome MV3',
    summary:
      '5-platform Flutter app with local Rust Halo2 proving + strictly zero-key MV3 relay.',
    code: `# Create BIP44 m/44'/2400' keystore (Argon2id + AES-256-GCM)
moonproof wallet new main

# Inspect derived unshielded, shielded, and DUST addresses
moonproof wallet show main

# Check live NIGHT / DUST / shielded balances on preprod
moonproof wallet balance --wallet main --network preprod

# Desktop App listens on loopback 127.0.0.1:6301 for approvals
# Chrome MV3 Extension (@moonproof/extension) relays to :6301
# -> Zero private keys stored in the browser extension
# Mobile App (iOS & Android) pairs via moonproof:// QR`,
    docLabel: 'Desktop/Mobile App & Extension',
    docHref: '/wallet/desktop-mobile-and-extension',
  },
];

export const WALLET_ADAPTERS: WalletAdapterItem[] = [
  { id: 'moonproof-ext', name: 'Moonproof Extension', transport: 'CAIP-372', primary: true },
  { id: 'moonproof-desktop', name: 'Moonproof Desktop', transport: 'Loopback :6301', primary: true },
  { id: 'moonproof-qr', name: 'Moonproof Mobile', transport: 'Universal QR', primary: true },
  { id: 'lace', name: 'Lace Midnight', transport: 'Injected' },
  { id: 'one-am', name: '1AM Wallet', transport: 'Injected' },
  { id: 'gero', name: 'GeroWallet', transport: 'Injected' },
  { id: 'eternl', name: 'Eternl', transport: 'Injected' },
  { id: 'nufi', name: 'NuFi', transport: 'Injected' },
  { id: 'ctrl', name: 'Ctrl Wallet', transport: 'Injected' },
];

export const PLAYGROUND_SHOWCASE_VIEWS: PlaygroundShowcaseView[] = [
  {
    id: 'ide',
    label: 'Live IDE & dApp Preview',
    windowTitle: 'playground.moonproof.dev · Counter + Live React dApp',
    statusBadge: '3 Web Workers · Ledger 9 WASM',
    image: '/images/playground-ide.png',
    alt: 'Moonproof Web Playground IDE showing Compact Monaco editor, live React dApp preview, MP001-MP005 audit pass, and Halo2 ZKIR profiler',
    caption:
      'Compact Monaco editor, live esbuild-wasm React dApp preview, MP001–MP005 audit pass, and Halo2 ZKIR profiler running 100% client-side.',
  },
  {
    id: 'audit',
    label: 'Live MP001 Privacy Audit',
    windowTitle: 'playground.moonproof.dev · Privacy Audit Lab (MP001)',
    statusBadge: 'Zero-Ledger Taint · SARIF 2.1.0',
    image: '/images/playground-audit.png',
    alt: 'Moonproof Web Playground showing live MP001 direct-witness-disclosure and MP005 unconstrained-witness privacy findings with remediation hints',
    caption:
      'Instant static taint analysis flags direct-witness-disclosure (MP001) and unconstrained-witness (MP005) leaks with remediation hints.',
  },
];

export const EDITOR_TARGETS: EditorTargetItem[] = [
  {
    id: 'playground',
    name: 'Browser Web Playground',
    badge: '3 Workers · WASM',
    description:
      'Monaco Compact IDE, live esbuild-wasm React preview, 16-command REPL, and 9-language codegen with zero install.',
    href: '/guides/playground',
    linkLabel: 'Web Playground Guide',
  },
  {
    id: 'vscode',
    name: 'VS Code & Cursor',
    badge: '6 Commands',
    description:
      'TextMate grammar, inline MP001–MP005 squiggles, and 6 commands: Profile, Test, Audit, Check, Format, and Restart LSP.',
    href: '/guides/editor-and-lsp',
    linkLabel: 'VS Code & Cursor Setup',
  },
  {
    id: 'zed',
    name: 'Zed + moonproof lsp',
    badge: '5 Tasks · 20 LSP',
    description:
      'Tree-sitter Compact queries, 20-capability Rust LSP, and 5 runnable tasks: profile, test, audit, check, and fmt.',
    href: '/guides/editor-and-lsp',
    linkLabel: 'Zed & LSP Reference',
  },
];

export const POLYGLOT_LANGUAGES: PolyglotLangExample[] = [
  {
    id: 'rust',
    name: 'Rust',
    shortTag: 'Native',
    dslFeature: 'Async Chain::invariants() builder + zero-copy RuntimeValue',
    binding: 'moonproof-testkit crate',
    installCmd: 'cargo add --dev moonproof-testkit',
    docHref: '/sdks/rust',
    filename: 'tests/vault_invariants.rs',
    language: 'rust',
    code: `use moonproof_testkit::{Chain, InvariantConfig, RuntimeValue, Witnesses};

let chain = Chain::simulator();
let alice = chain.account("alice");
let vault = chain
    .deploy(
        &vault_art,
        RuntimeValue::Bytes(owner_id.to_vec()),
        Witnesses::none(),
        RuntimeValue::Null,
        &alice,
    )
    .await?;
chain.set_witness(vault, "wit_guard_sk", RuntimeValue::Bytes(owner_sk)).await?;

let report = chain
    .invariants()
    .action("deposit", 3, |c, seed| async move {
        let amount = (seed % 10) + 1;
        c.call(vault, "deposit", RuntimeValue::Int(amount.into()), &alice)
            .await.map(|_| format!("amount={amount}")).map_err(|e| e.to_string())
    })
    .action("forged_deposit", 2, |c, seed| async move {
        let ws = c.snapshot_witnesses(vault).await.map_err(|e| e.to_string())?;
        c.set_witness(vault, "wit_guard_sk", RuntimeValue::Bytes(forged_sk.clone()))
            .await.map_err(|e| e.to_string())?;
        let res = c.call(vault, "deposit", RuntimeValue::Int(((seed % 5) + 1).into()), &alice).await;
        let _ = c.revert_witnesses(vault, ws).await;
        res.map(|_| "forged".into()).map_err(|e| e.to_string())
    })
    .invariant("total_bounded", |c| async move {
        match c.read(vault, "total").await.map_err(|e| e.to_string())? {
            RuntimeValue::Int(total) if total <= 500 => Ok(()),
            other => Err(format!("unexpected total {other:?}")),
        }
    })
    .run(InvariantConfig { runs: 16, depth: 8, seed: 0xCAFE_0001, ..Default::default() })
    .await?;
assert!(report.is_ok(), "{report}");`,
  },
  {
    id: 'typescript',
    name: 'TypeScript',
    shortTag: 'NAPI + WASM',
    dslFeature: 'Fluent invariants(chain) builder + expect() simulator matchers',
    binding: '@moonproof/node + @moonproof/test',
    installCmd: 'bun add -d @moonproof/node @moonproof/test',
    docHref: '/sdks/typescript',
    filename: 'tests/vault.invariants.test.ts',
    language: 'typescript',
    code: `import { simulator } from "@moonproof/node";
import { invariants, withWitness, expect } from "@moonproof/test";

const chain = simulator();
const vault = await chain.deploy(vaultArt, { args: [ownerId] });
await vault.setWitness("wit_guard_sk", ownerSk);

const report = await invariants(chain)
  .action("deposit", 3, async (seed) => {
    const amount = (seed % 10n) + 1n;
    await vault.deposit(amount);
    return \`amount=\${amount}\`;
  })
  .action("forged_deposit", 2, async (seed) => {
    const amount = (seed % 5n) + 1n;
    await withWitness(vault, { wit_guard_sk: forgedSk }, async () => {
      await vault.deposit(amount);
    });
    return \`forged=\${amount}\`;
  })
  .invariant("total_bounded", async () => {
    const total = await vault.ledger.total();
    if (total > 500n) return \`unexpected total \${total}\`;
  })
  .run({ runs: 16, depth: 8, seed: 0xcafe_0001n });

await expect(report).toHoldAllInvariants();`,
  },
  {
    id: 'python',
    name: 'Python',
    shortTag: 'UniFFI',
    dslFeature: '@suite.action / @suite.invariant decorators + context managers',
    binding: 'moonproof (PyPI wheel, ctypes)',
    installCmd: 'pip install moonproof',
    docHref: '/sdks/ffi-languages#python',
    filename: 'tests/test_vault_invariants.py',
    language: 'python',
    code: `import moonproof

chain = moonproof.simulator()
vault = chain.deploy(vault_art, args=owner_id)
vault.set_witness("wit_guard_sk", owner_sk)

suite = chain.invariants()

@suite.action(weight=3)
def deposit(seed: int) -> str:
    amount = (seed % 10) + 1
    vault.call("deposit", amount)
    return f"amount={amount}"

@suite.action(weight=2)
def forged_deposit(seed: int) -> str:
    amount = (seed % 5) + 1
    with vault.witness(wit_guard_sk=forged_sk):
        vault.call("deposit", amount)
    return f"forged={amount}"

@suite.invariant
def total_bounded() -> None:
    total = vault.read("total")
    assert total <= 500, f"unexpected total {total}"

report = suite.run(runs=16, depth=8, seed=0xCAFE_0001)
assert report.passed, report.pretty`,
  },
  {
    id: 'go',
    name: 'Go',
    shortTag: 'cgo FFI',
    dslFeature: 'Fluent Action/Invariant builder + TestingTB RequireInvariants(t, ...)',
    binding: 'github.com/salamaashoush/moonproof-go',
    installCmd: 'go get github.com/salamaashoush/moonproof-go',
    docHref: '/sdks/ffi-languages#go',
    filename: 'vault_invariants_test.go',
    language: 'go',
    code: `func TestVaultInvariants(t *testing.T) {
    chain, err := moonproof.NewSimulator()
    if err != nil { t.Fatal(err) }
    defer chain.Destroy()

    vault, _ := chain.DeployArtifactWithOptions(vaultArt, moonproof.WithArgs(moonproof.ValBytes(ownerId)))
    defer vault.Destroy()
    _ = vault.SetWitness("wit_guard_sk", moonproof.ValBytes(ownerSk))

    report, err := chain.Invariants().
        Action("deposit", 3, func(seed uint64) (string, error) {
            amount := (seed % 10) + 1
            _, callErr := vault.CallSync("deposit", []moonproof.RuntimeValue{moonproof.ValUint(amount)})
            return fmt.Sprintf("amount=%d", amount), callErr
        }).
        Action("forged_deposit", 2, func(seed uint64) (string, error) {
            return "forged", vault.WithWitness(map[string]any{"wit_guard_sk": forgedSk}, func() error {
                _, err := vault.CallSync("deposit", []moonproof.RuntimeValue{moonproof.ValUint((seed%5)+1)})
                return err
            })
        }).
        Invariant("total_bounded", func() error {
            total, err := vault.ReadInt("total")
            if err == nil && total > 500 { return fmt.Errorf("total=%d > 500", total) }
            return err
        }).
        Run(moonproof.InvariantConfig{Runs: 16, Depth: 8, Seed: 0xCAFE_0001})
    if err != nil { t.Fatal(err) }
    moonproof.RequireInvariants(t, report)
}`,
  },
  {
    id: 'kotlin',
    name: 'Kotlin',
    shortTag: 'JVM / UniFFI',
    dslFeature: '@DslMarker suspend chain.invariants { } + vault.withWitness { }',
    binding: 'io.github.salamaashoush:moonproof (Maven Central)',
    installCmd: 'implementation("io.github.salamaashoush:moonproof:0.1.0")',
    docHref: '/sdks/ffi-languages#kotlin',
    filename: 'src/test/kotlin/VaultInvariantsTest.kt',
    language: 'kotlin',
    code: `import io.moonproof.*

simulator().use { chain ->
    val vault = chain.deploy(vaultArt, account = "alice", args = ownerId)
    vault.setWitness("wit_guard_sk", ownerSk)

    val report = chain.invariants(runs = 16u, depth = 8u, seed = 0xCAFE_0001uL) {
        action("deposit", weight = 3u) { seed ->
            val amount = (seed % 10uL) + 1uL
            vault.call("deposit", amount)
            "amount=$amount"
        }
        action("forged_deposit", weight = 2u) { seed ->
            val amount = (seed % 5uL) + 1uL
            vault.withWitness("wit_guard_sk" to forgedSk) {
                vault.call("deposit", amount)
            }
            "forged=$amount"
        }
        invariant("total_bounded") {
            val total = vault.readLong("total")
            check(total in 0L..500L) { "unexpected total $total" }
        }
    }

    assertTrue(report.passed, report.pretty)
}`,
  },
  {
    id: 'swift',
    name: 'Swift',
    shortTag: 'XCFramework',
    dslFeature: '@resultBuilder Action/Invariant blocks + async/await withWitness',
    binding: 'Moonproof Swift Package (macOS & Linux)',
    installCmd:
      '.package(url: "https://github.com/salamaashoush/moonproof-swift.git", from: "0.1.0")',
    docHref: '/sdks/ffi-languages#swift',
    filename: 'Tests/VaultInvariantsTests.swift',
    language: 'swift',
    code: `import Moonproof

let chain = try simulator()
let vault = try await chain.deploy(vaultArt, args: .bytes(value: ownerId))
try await vault.setWitness("wit_guard_sk", .bytes(value: ownerSk))

let report = try await chain.invariants(runs: 16, depth: 8, seed: 0xCAFE_0001) {
    Action("deposit", weight: 3) { seed in
        let amount = Int64(seed % 10) + 1
        _ = try await vault.call("deposit", .integer(amount))
        return "amount=\\(amount)"
    }
    Action("forged_deposit", weight: 2) { seed in
        let amount = Int64(seed % 5) + 1
        try await vault.withWitness("wit_guard_sk", .bytes(value: forgedSk)) {
            _ = try await vault.call("deposit", .integer(amount))
        }
    }
    Invariant("total_bounded") {
        let total = try await vault.readInt64("total")
        try invariantAssert(total >= 0 && total <= 500, "unexpected total \\(total)")
    }
}

XCTAssertTrue(report.isOk, report.pretty)`,
  },
  {
    id: 'csharp',
    name: 'C#',
    shortTag: '.NET 8+',
    dslFeature: 'await using ScopedWitnessAsync + Task-based Invariants() builder',
    binding: 'Moonproof NuGet package (cross-RID)',
    installCmd: 'dotnet add package Moonproof',
    docHref: '/sdks/ffi-languages#c-and-net',
    filename: 'Tests/VaultInvariantsTests.cs',
    language: 'csharp',
    code: `using Moonproof;
using uniffi.moonproof;

using var chain = MoonproofSdk.Simulator();
using var vault = await chain.DeployArtifactWith(
    vaultArt, new DeployOptions(null, RuntimeValues.Bytes(ownerId), null), null);
await vault.SetWitnessAsync("wit_guard_sk", ownerSk);

var report = await chain.Invariants()
    .Action("deposit", 3, async seed => {
        var amount = (seed % 10) + 1;
        await vault.CallAsync("deposit", RuntimeValues.Int(amount));
        return $"amount={amount}";
    })
    .Action("forged_deposit", 2, async seed => {
        var amount = (seed % 5) + 1;
        await using (await vault.ScopedWitnessAsync("wit_guard_sk", forgedSk)) {
            await vault.CallAsync("deposit", RuntimeValues.Int(amount));
        }
        return $"forged={amount}";
    })
    .Invariant("total_bounded", async () => {
        var total = await vault.ReadInt64Async("total");
        if (total < 0 || total > 500) throw new InvalidOperationException($"total {total}");
    })
    .RunAsync(runs: 16, depth: 8, seed: 0xCAFE_0001);

report.EnsurePassed();`,
  },
  {
    id: 'ruby',
    name: 'Ruby',
    shortTag: 'RubyGems FFI',
    dslFeature: 'instance_eval block DSL + vault.with_witness scoped block',
    binding: 'moonproof gem (precompiled platform gems)',
    installCmd: 'gem install moonproof',
    docHref: '/sdks/ffi-languages#ruby',
    filename: 'test/vault_invariants_test.rb',
    language: 'ruby',
    code: `require "moonproof"

chain = Moonproof.simulator
vault = chain.deploy(vault_art, args: owner_id)
vault.set_witness("wit_guard_sk", owner_sk)

report = chain.invariants(runs: 16, depth: 8, seed: 0xCAFE_0001) do
  action("deposit", weight: 3) do |seed|
    amount = (seed % 10) + 1
    vault.call("deposit", amount)
    "amount=#{amount}"
  end

  action("forged_deposit", weight: 2) do |seed|
    amount = (seed % 5) + 1
    vault.with_witness(wit_guard_sk: forged_sk) do
      vault.call("deposit", amount)
    end
  end

  invariant("total_bounded") do
    total = vault.read("total")
    raise "unexpected total #{total}" if total > 500
  end
end

assert report.passed?, report.pretty`,
  },
  {
    id: 'dart',
    name: 'Dart / Flutter',
    shortTag: 'FRB Native + Web',
    dslFeature: 'Dart cascade syntax (..action ..invariant) + expectInvariantsHold',
    binding: 'moonproof_sdk (local path · Flutter Rust Bridge)',
    installCmd: 'dart pub add moonproof_sdk --path crates/flutter-sdk',
    docHref: '/sdks/dart-flutter',
    filename: 'test/vault_invariants_test.dart',
    language: 'dart',
    code: `import 'package:moonproof_sdk/moonproof_sdk.dart';

final chain = MoonproofSdk.simulatorStandalone();
final vault = await chain.deployArtifact(
  vaultArt,
  options: DeployOptions(args: ownerId),
);
await vault.setWitness('wit_guard_sk', ownerSk);

final report = await (chain.invariants()
      ..action('deposit', (seed) async {
        final amount = (seed % BigInt.from(10)) + BigInt.one;
        await vault.call('deposit', [MoonproofInt(amount.toString())]);
        return 'amount=$amount';
      }, weight: 3)
      ..action('forged_deposit', (seed) async {
        final amount = (seed % BigInt.from(5)) + BigInt.one;
        await vault.withWitness({'wit_guard_sk': forgedSk}, () async {
          await vault.call('deposit', [MoonproofInt(amount.toString())]);
        });
        return 'forged=$amount';
      }, weight: 2)
      ..invariant('total_bounded', () async {
        final total = (await vault.read('total')).toNative() as BigInt;
        return total <= BigInt.from(500);
      }))
    .run(runs: 16, depth: 8, seed: 0xCAFE0001);

expectInvariantsHold(report);`,
  },
];

export const INSPECTOR_TABS: InspectorTab[] = [
  {
    id: 'diffs',
    label: 'State Diffs',
    badge: '7-ADT txWithDiff() · ZKIR v3.2',
    filename: 'tests/state_diff.ts',
    language: 'typescript',
    code: `const chain = simulator();
chain.setZkirCheck(true);
const vault = await chain.deploy(vaultArt, { args: [ownerId] });

const before = await chain.snapshot();
const { receipt, diffs } = await vault.txWithDiff.deposit(250n);

// Exact ledger field deltas across every touched contract
await expect(diffs).toChangeState("total", {
  kind: "modified",
  before: 0n,
  after: 250n,
});
await expect(diffs).toChangeState("depositors", { kind: "added" });
await expect(receipt).toPassZkirCheck();

const allChanges = await chain.diffSince(before);`,
  },
  {
    id: 'profiler',
    label: '5D Profiler',
    badge: 'Halo2 k · 5D Budget · DUST',
    filename: 'tests/profile_gate.ts',
    language: 'typescript',
    code: `const chain = simulator();
chain.setZkirCheck(true);
const vault = await chain.deploy(vaultArt);

await vault.deposit(100n);
await vault.withdraw(50n);

// Export human table or structured JSON for CI checks
console.log(await chain.profilerTable());
const summary = await chain.profilerSummary();

for (const circuit of summary) {
  if ((circuit.halo2K ?? 0) > 14) {
    throw new Error(\`\${circuit.contract}.\${circuit.circuit} crossed k=14 budget\`);
  }
}`,
  },
  {
    id: 'audit',
    label: 'MP001–MP005 Audit',
    badge: '14 Sanitizers · SARIF 2.1.0',
    filename: 'tests/privacy_audit.rs',
    language: 'rust',
    code: `use std::path::Path;
use moonproof_testkit::{Artifact, Severity};

let art = Artifact::from_dir("leaky_vault", Path::new("managed/leaky_vault"))?;
let report = art.static_audit();

// Fail CI if any High or Medium privacy finding is present
assert!(
    report.count_at_least(Severity::Medium) == 0,
    "privacy findings detected: {:#?}",
    report.findings,
);

// Export SARIF 2.1.0 for GitHub Code Scanning
let sarif = moonproof_privacy_audit::format_sarif(&[report]);`,
  },
  {
    id: 'shrink',
    label: 'Shrunk Counterexample',
    badge: 'Delta-Debugging · Replayable Seed',
    filename: 'tests/shrink_example.rs',
    language: 'rust',
    code: `let report = chain
    .invariants()
    .action("deposit", 3, deposit_action)
    .action("withdraw", 2, withdraw_action)
    .action("noop", 2, noop_action)
    .invariant("cap_not_exceeded", check_cap)
    .run(InvariantConfig {
        runs: 32,
        depth: 16,
        seed: 0xDEAD_BEEF,
        max_shrink_steps: 64,
        ..Default::default()
    })
    .await?;

// Failure prints minimal shrunk call sequence + exact state diffs
assert!(report.is_ok(), "{report}");`,
  },
];

export const CAPABILITIES_MATRIX: CapabilityItem[] = [
  {
    id: 'wallet',
    title: 'Universal Wallet & UI',
    badge: '9 Wallets · :6310',
    description:
      'Rust wallet core, 14-route HTTP Wallet Server, 5-platform Desktop/Mobile app, zero-key Chrome MV3 extension, Shadow DOM UI, and React hooks.',
    href: '/wallet/web-and-react',
    icon: 'wallet',
  },
  {
    id: 'playground',
    title: 'Web Playground & LSP',
    badge: '3 Workers · 20 LSP',
    description:
      'Browser WASM IDE with live esbuild-wasm React previews, 16-command REPL, 9 workspaces, plus native VS Code, Cursor, and Zed extensions.',
    href: '/guides/playground',
    icon: 'sim',
  },
  {
    id: 'moonvm',
    title: 'MoonVM & Halo2 Prover',
    badge: '19× / 32-LRU',
    description:
      'Register-slot bytecode VM (19× reads, 7.6× constructors) paired with a 32-circuit LRU Halo2 ProverEngine and 11-route proof server.',
    href: '/reference/proof-server',
    icon: 'vm',
  },
  {
    id: 'zkir',
    title: 'Direct ZKIR v3.2',
    badge: '16/16 · -1 bit k',
    description:
      'Compiles MoonIr directly to ZKIR v3.2 with a Halo2 k-reducing optimizer cutting a full bit of k on ECDSA plus native Ed25519.',
    href: '/reference/architecture',
    icon: 'zkir',
  },
  {
    id: 'shrinking',
    title: 'Simulator & Invariants',
    badge: '9 Languages',
    description:
      'Zero-Docker Ledger 8 & 9 simulation with 7-ADT state diffs, layered witnesses, live ZKIR verification, and delta-debugging shrinking.',
    href: '/guides/simulator',
    icon: 'shrink',
  },
  {
    id: 'privacy',
    title: 'Privacy Auditor',
    badge: 'MP001–MP005',
    description:
      'Zero-ledger MoonIr taint analysis with 14 cryptographic sanitizers, SARIF 2.1.0 CI gates, and live transcript scanning.',
    href: '/guides/privacy-auditing',
    icon: 'shield',
  },
  {
    id: 'profiler',
    title: '5D Circuit Profiler',
    badge: 'k-cliff CI',
    description:
      'Measures Halo2 k, opcode histograms, 85% k-cliff alerts, 5D block budgets, live DUST pricing, and .moonproof-profile gates.',
    href: '/guides/profiling',
    icon: 'gauge',
  },
  {
    id: 'pkg',
    title: 'CLI, Pkg & Devnet',
    badge: '32 Cmds · Bollard',
    description:
      'Node-free Compact package manager, zero-compose Bollard devnets, Indexer v4 + Blockfrost client, DAG deployer, and MCP server.',
    href: '/guides/package-manager',
    icon: 'pkg',
  },
];

export const WHY_MOONPROOF_POINTS: Array<{
  num: string;
  title: string;
  detail: string;
}> = [
  {
    num: '01',
    title: 'Complete Midnight stack under one roof',
    detail:
      'Wallets, React UI, Desktop/Mobile apps, Chrome MV3 extension, Browser Playground IDE, Halo2 prover, simulator, and CLI all share one Rust core.',
  },
  {
    num: '02',
    title: 'High-throughput proving & smaller circuits',
    detail:
      '32-circuit LRU key caching fixes upstream 5-entry thrashing, while direct ZKIR v3.2 optimization cuts ECDSA Halo2 k by a full bit.',
  },
  {
    num: '03',
    title: 'One simulator engine across 9 languages',
    detail:
      'Rust, TypeScript, Python, Go, Kotlin, Swift, C#, Ruby, and Dart all drive the same MoonVM, SimWorld, and InvariantDriver core.',
  },
  {
    num: '04',
    title: 'Zero-ledger privacy & 5D budget gates',
    detail:
      'Static MP001–MP005 taint analysis (14 sanitizers, SARIF 2.1.0) and .moonproof-profile checks catch leaks and k-cliffs in milliseconds.',
  },
  {
    num: '05',
    title: 'Built for both browsers and AI coding agents',
    detail:
      '3-worker Web Playground IDE for instant onboarding, plus strict --json CLI, 6 MCP tools, and /llms-full.txt lifting agent secure_pass@1 to 100%.',
  },
];

export const MCP_SETUP_TABS: McpSetupTab[] = [
  {
    id: 'claude',
    label: 'Claude Code',
    filename: '.mcp.json',
    language: 'json',
    code: `{
  "mcpServers": {
    "moonproof": {
      "command": "moonproof",
      "args": ["mcp"]
    }
  }
}`,
  },
  {
    id: 'cursor',
    label: 'Cursor',
    filename: '.cursor/mcp.json',
    language: 'json',
    code: `{
  "mcpServers": {
    "moonproof": {
      "command": "moonproof",
      "args": ["mcp"]
    }
  }
}`,
  },
  {
    id: 'zed',
    label: 'Zed',
    filename: '~/.config/zed/settings.json',
    language: 'json',
    code: `{
  "context_servers": {
    "moonproof": {
      "command": {
        "path": "moonproof",
        "args": ["mcp"]
      }
    }
  }
}`,
  },
];
