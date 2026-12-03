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
    note: 'macOS & Linux binary with SHA-256 verification and bundled proof server. Zero Node.js required.',
  },
  {
    id: 'cargo',
    label: 'cargo',
    command: 'cargo install --path crates/cli --locked',
    note: 'Build the single native binary directly from a local Rust checkout.',
  },
  {
    id: 'bun',
    label: 'bun / npm',
    command: 'bun add -d @moonproof/node @moonproof/test',
    note: 'Install the NAPI simulator addon, typed TypeScript bindings, and Foundry test matchers.',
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
    id: 'invariants',
    label: 'Foundry Invariants',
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
        text: '▸ Coverage  circuits 100% (4/4) · branches 100% (8/8)',
        tone: 'accent',
      },
      {
        text: '▸ Privacy   PASS · 0 secret leaks across 18 transcripts',
        tone: 'pass',
      },
    ],
  },
  {
    id: 'zkir',
    label: 'Live ZKIR Check',
    filename: 'tests/zkir_verify.rs',
    language: 'rust',
    code: `use std::path::Path;
use moonproof_testkit::{Artifact, Chain, RuntimeValue, Witnesses};

#[tokio::test]
async fn verifies_zkir_v32_constraints_in_process() -> moonproof_testkit::Result<()> {
    let chain = Chain::simulator().with_zkir_check(true);
    let alice = chain.account("alice");
    let art = Artifact::from_dir("vault", Path::new("managed/vault"))?;
    let vault = chain
        .deploy(
            &art,
            RuntimeValue::Bytes(owner_id.to_vec()),
            Witnesses::none(),
            RuntimeValue::Null,
            &alice,
        )
        .await?;

    let (outcome, diffs) = chain
        .call_with_diff(vault, "deposit", RuntimeValue::Int(25), &alice)
        .await?;

    assert!(outcome.zkir_reports.iter().all(|r| r.passed));
    assert_eq!(diffs[0].diff.changes[0].field, "total");
    Ok(())
}`,
    terminalCmd: 'moonproof test -vv',
    terminalLines: [
      {
        text: '✓ deposit  MoonIr -> ZKIR v3.2 compiled & verified (k=13, 5,812 rows)',
        tone: 'pass',
      },
      {
        text: '▸ StateDiff  vault.total: 0 -> 25 (modified)',
        tone: 'accent',
      },
      {
        text: '▸ Optimizer  ECDSA k-reduction active (-1 full bit of k)',
        tone: 'muted',
      },
    ],
  },
  {
    id: 'audit',
    label: 'Privacy Audit',
    filename: 'contracts/vault.compact',
    language: 'compact',
    code: `pragma language_version >= 0.28;
import CompactStandardLibrary;

export ledger total: Counter;
export ledger ownerCommit: Bytes<32>;
witness wit_guard_sk(): Bytes<32>;

export circuit deposit(amount: Uint<16>): [] {
  const sk = wit_guard_sk();
  // Safe: one-way persistentHash before public assert
  assert(persistentHash<Bytes<32>>(sk) == ownerCommit, "unauthorized");
  total.increment(disclose(amount));
}`,
    terminalCmd: 'moonproof audit --fail-on medium --format sarif --out audit.sarif',
    terminalLines: [
      {
        text: '✓ MP001–MP005 static MoonIr taint analysis clean (0 findings)',
        tone: 'pass',
      },
      {
        text: '▸ Analyzed  1 contract · 3 circuits · 1 witness · SARIF 2.1.0 written',
        tone: 'accent',
      },
      {
        text: '▸ Format    contract.mpir (MoonIr v3) · 4ms total',
        tone: 'muted',
      },
    ],
  },
  {
    id: 'cli',
    label: 'CLI & Prover',
    filename: 'Terminal Workflow',
    language: 'bash',
    code: `# Verify contract DAG, manifest schema, and MP001–MP005 rules
moonproof check --json

# Check Halo2 k, 5D block budgets, and .moonproof-profile gates
moonproof profile --check

# Start native HTTP proof server (11 routes, Ledger 9)
moonproof prove serve --bind 0.0.0.0:6300 --max-concurrent 8

# Deploy contract DAG with crash-safe resume journal
moonproof deploy --network preprod`,
    terminalCmd: 'moonproof profile --check',
    terminalLines: [
      {
        text: '  deposit   k=13  rows=5,812 / 8,192    71% ok',
        tone: 'pass',
      },
      {
        text: '  withdraw  k=14  rows=14,190 / 16,384  87% k-cliff warning',
        tone: 'warn',
      },
      {
        text: '✓ Matches .moonproof-profile · 5D block budgets PASS',
        tone: 'accent',
      },
    ],
  },
];

export const PROOF_METRICS: ProofMetric[] = [
  {
    value: '32 / 1',
    label: 'Commands · Binary',
    detail:
      'Build, test, audit, profile, deploy, LSP, MCP, and proof server in one Rust binary.',
  },
  {
    value: '19× / 7.6×',
    label: 'MoonVM Speedup',
    detail:
      'Register bytecode runs read circuits 19× faster and constructors 7.6× faster than AST.',
  },
  {
    value: '16 / 16',
    label: 'ZKIR v3.2 Parity',
    detail:
      'Direct MoonIr to ZKIR v3.2 compiler with 3-way differential conformance across fixtures.',
  },
  {
    value: '9',
    label: 'Foundry Languages',
    detail:
      'Idiomatic simulator, scoped witnesses, and invariant fuzzing across 9 host ecosystems.',
  },
  {
    value: '100%',
    label: 'Agent secure_pass@1',
    detail:
      'MCP + Compact Skills lift first-shot pass rate from 55.6% to 100.0% in 43% less time.',
  },
];

export const WORKFLOW_SURFACES: WorkflowSurface[] = [
  {
    id: 'foundry',
    eyebrow: '01 · Foundry Simulator',
    title: 'In-process Ledger 9 simulation & invariant fuzzing',
    tagline: 'Snapshots, cheatcodes, state diffs, and counterexample shrinking.',
    description:
      'Run full Midnight contract suites without Docker or proof-server latency. Time-travel with warp, impersonate accounts with prank, scope witness overrides, inspect field-level state diffs, and shrink failing invariant sequences automatically.',
    highlights: [
      'Millisecond execution over contract.mpir or lifted stock compactc output',
      'Built-in cheatcodes: snapshot/revert, warp, deal, prank, scoped witnesses',
      'Stateful invariant fuzzing with delta-debugging shrinking and failure diffs',
      'Optional live ZKIR v3.2 constraint checking per transaction',
    ],
    cliCommand: 'moonproof test --coverage --privacy-audit=fail -vv',
    links: [
      { label: 'Foundry Simulator Guide', href: '/guides/foundry-simulator' },
      { label: 'Testing & Coverage', href: '/guides/testing-and-coverage' },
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
        id: 'foundry-ts',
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
        id: 'foundry-rs',
        label: 'Rust',
        filename: 'tests/vault.rs',
        language: 'rust',
        code: `let chain = Chain::simulator().with_zkir_check(true);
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

let (outcome, diffs) = chain
    .call_with_diff(vault, "deposit", RuntimeValue::Int(25), &alice)
    .await?;

assert!(
    !outcome.zkir_reports.is_empty()
        && outcome.zkir_reports.iter().all(|r| r.passed)
);
assert_eq!(diffs[0].diff.changes[0].field, "total");`,
        cliCommand: 'cargo test --test vault',
      },
    ],
  },
  {
    id: 'zkir-vm',
    eyebrow: '02 · Direct ZKIR & MoonVM',
    title: 'Register bytecode VM & direct MoonIr to ZKIR v3.2',
    tagline: '19× faster reads, 7.6× faster constructors, -1 bit of Halo2 k.',
    description:
      'Moonproof compiles contract.mpir (MoonIr v3) into MoonVM register bytecode for rapid bit-identical simulation and compiles directly to ZKIR v3.2 with a Halo2 k-reducing optimizer pass.',
    highlights: [
      '19× faster read circuits and 7.6× faster constructors vs. AST interpreter',
      '16/16 Compact fixture parity verified via 3-way differential conformance',
      'Halo2 k-reducing optimizer cuts -1 full bit of k on ECDSA circuits, halving proving time',
      'Works with both contract.mpir and lifted stock contract/index.js',
    ],
    cliCommand: 'moonproof profile --check --json',
    links: [
      { label: 'Architecture & Conformance', href: '/reference/architecture' },
      { label: 'Circuit & DUST Profiling', href: '/guides/profiling' },
    ],
    filename: 'moonproof.toml',
    language: 'toml',
    code: `[toolchain]
compactc = "0.36.1-runtime-ir.1"
ir_source = "auto" # loads contract.mpir or lifts contract/index.js

[audit]
fail_on = "medium"

[test]
chain = "simulator"
coverage_min = 80.0
privacy_audit = "fail"

[contracts.vault]
source = "contracts/vault.compact"
output_dir = "managed/vault"`,
  },
  {
    id: 'privacy',
    eyebrow: '03 · Privacy Auditor',
    title: 'Static MoonIr taint analysis & dynamic transcript checks',
    tagline: 'MP001–MP005 static rules, SARIF 2.1.0, and live secret scanners.',
    description:
      'Detect accidental secret leaks before proving keys are ever generated. Moonproof runs inter-procedural fixed-point taint analysis over MoonIr and inspects every simulated transaction transcript for raw witness exposure.',
    highlights: [
      'MP001–MP005 catch direct leaks, derived leaks, control-flow leaks, weak salts, and unconstrained witnesses',
      'SARIF 2.1.0 output integrates directly with GitHub Code Scanning and CI gates',
      'Inline diagnostics in VS Code and Zed via moonproof lsp',
      'Dynamic privacy scanner runs automatically inside moonproof test',
    ],
    cliCommand: 'moonproof audit --fail-on medium --format sarif --out audit.sarif',
    links: [
      { label: 'Privacy Auditing Guide', href: '/guides/privacy-auditing' },
      { label: 'Editor & LSP Setup', href: '/guides/editor-and-lsp' },
    ],
    filename: 'ci/privacy-gate.sh',
    language: 'bash',
    code: `# Static MoonIr taint audit with SARIF export for GitHub Security tab
moonproof audit --fail-on medium --format sarif --out moonproof-audit.sarif

# Dynamic transcript privacy audit during Foundry simulation
moonproof test --privacy-audit=fail --coverage

# Machine-readable JSON output for custom policy checks
moonproof audit --json`,
  },
  {
    id: 'cli-pkg',
    eyebrow: '04 · Native CLI & Packages',
    title: 'Node-free Compact packages, DAG deployer & proof server',
    tagline: '32 commands, SHA-256 lockfiles, and 11 HTTP proof-server routes.',
    description:
      'Replace ad-hoc shell scripts and Node wrappers with one deterministic CLI. Pin Compact libraries in moonproof.lock, generate typed bindings for 9 languages, deploy DAGs with crash-safe journals, and run a native Halo2 proof server.',
    highlights: [
      'Pin Git, path, or npm tarball Compact libraries with SHA-256 moonproof.lock',
      'Automatic COMPACT_PATH wiring without node_modules bloat',
      'Sans-I/O DAG deployer with @contract:<name> sentinels and resumable journals',
      'Built-in HTTP proof server exposing all 11 standard Midnight prover routes',
    ],
    cliCommand: 'moonproof pkg install --locked && moonproof build',
    links: [
      { label: 'Compact Package Manager', href: '/guides/package-manager' },
      { label: 'CLI Reference', href: '/reference/cli' },
      { label: 'HTTP Proof Server API', href: '/reference/proof-server' },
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

[[codegen.targets]]
lang = "python"
out = "py/contracts"

[contracts.vault]
source = "contracts/vault.compact"
depends_on = ["token"]`,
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
    dslFeature: 'Fluent invariants(chain) builder + expect() Foundry matchers',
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
    badge: 'txWithDiff() · ZKIR v3.2',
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
    badge: 'MoonIr Taint · SARIF 2.1.0',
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
    id: 'moonvm',
    title: 'MoonVM Bytecode',
    badge: '19× / 7.6×',
    description:
      'Register bytecode VM compiled from contract.mpir for fast, bit-identical simulation across reads and constructors.',
    href: '/reference/architecture',
    icon: 'vm',
  },
  {
    id: 'zkir',
    title: 'Direct ZKIR v3.2',
    badge: '16/16 parity',
    description:
      'Compiles MoonIr directly to ZKIR v3.2 with a Halo2 k-reducing optimizer that drops ECDSA circuits by a full bit of k.',
    href: '/reference/architecture',
    icon: 'zkir',
  },
  {
    id: 'simworld',
    title: 'SimWorld Engine',
    badge: 'Ledger 9',
    description:
      'Zero-Docker in-process simulator with snapshots, warp, deal, prank, scoped witnesses, and cross-contract state diffs.',
    href: '/guides/foundry-simulator',
    icon: 'sim',
  },
  {
    id: 'shrinking',
    title: 'Invariant Shrinking',
    badge: '9 Languages',
    description:
      'Stateful invariant fuzzing with deterministic seeds and delta-debugging that reduces failing traces to minimal call sequences.',
    href: '/guides/foundry-simulator',
    icon: 'shrink',
  },
  {
    id: 'privacy',
    title: 'Privacy Auditor',
    badge: 'MP001–MP005',
    description:
      'Inter-procedural MoonIr taint analysis and dynamic transcript scanning with SARIF 2.1.0 output and LSP inline warnings.',
    href: '/guides/privacy-auditing',
    icon: 'shield',
  },
  {
    id: 'profiler',
    title: '5D Circuit Profiler',
    badge: 'k-cliff CI',
    description:
      'Measures Halo2 k, row utilization, 85% k-cliff alerts, 5D block budgets, DUST fees, and .moonproof-profile CI regression gates.',
    href: '/guides/profiling',
    icon: 'gauge',
  },
  {
    id: 'pkg',
    title: 'Compact Pkg Manager',
    badge: 'Zero Node',
    description:
      'Pins Git, path, or npm tarball Compact libraries in SHA-256 moonproof.lock with automatic COMPACT_PATH wiring.',
    href: '/guides/package-manager',
    icon: 'pkg',
  },
  {
    id: 'wallet',
    title: 'Wallet & Playground',
    badge: 'WASM + HTTP',
    description:
      'Universal keystore and wallet CLI, 11-route native HTTP proof server, and browser WASM runtime for web playgrounds.',
    href: '/guides/wallets-and-networks',
    icon: 'wallet',
  },
];

export const WHY_MOONPROOF_POINTS: Array<{
  num: string;
  title: string;
  detail: string;
}> = [
  {
    num: '01',
    title: 'One engine, zero drift across 9 languages',
    detail:
      'Rust, TypeScript, Python, Go, Kotlin, Swift, C#, Ruby, and Dart all drive the same SimWorld and InvariantDriver core.',
  },
  {
    num: '02',
    title: '3-way differential conformance on 16 fixtures',
    detail:
      'Direct contract.mpir, lifted stock contract/index.js, and MoonVM bytecode are continuously cross-checked against upstream runtime behavior.',
  },
  {
    num: '03',
    title: 'Catch privacy leaks before generating keys',
    detail:
      'Static MP001–MP005 taint analysis and dynamic transcript audits run in milliseconds during local development and CI.',
  },
  {
    num: '04',
    title: 'Smaller circuits and deterministic CI budgets',
    detail:
      'The direct ZKIR v3.2 compiler reduces ECDSA Halo2 k by a full bit, while .moonproof-profile blocks silent k-cliff regressions.',
  },
  {
    num: '05',
    title: 'Built for AI coding agents out of the box',
    detail:
      'Strict --json stdout, 6 native MCP tools, Compact Agent Skills, and /llms-full.txt lift agent secure_pass@1 from 55.6% to 100.0%.',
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
