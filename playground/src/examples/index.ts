import { EXAMPLE_EXTRA_FILES, EXAMPLE_PROJECTS, EXAMPLE_SOURCES } from "./example-sources.ts";

export interface ExampleWorkspace {
  readonly id: string;
  readonly name: string;
  readonly category: "Starter" | "Privacy & Audit" | "ZSwap & DeFi" | "ZK Cryptography" | "Advanced";
  readonly description: string;
  /** Primary file opened in Monaco on load. */
  readonly entry: string;
  /** Bundled compiled contract names to auto-register in the WASM simulator. */
  readonly contracts: readonly string[];
  /** Default contract to auto-deploy on workspace load. */
  readonly autoDeploy?: {
    readonly contract: string;
    readonly args?: readonly unknown[];
    readonly privateState?: unknown;
    readonly witnesses?: Readonly<Record<string, unknown>>;
  };
  /** Virtual workspace files (path -> UTF-8 source). */
  readonly files: Readonly<Record<string, string>>;
}

const REGISTRY_TEST_TS = `import { test, expect } from "@moonproof/test";

test("advances ledger round and exposes witness return value (MP001)", async ({ deploy }) => {
  const secret = 987654n;
  const registry = await deploy("registry", {
    witnesses: {
      localCount: (ps: unknown) => ({ observed: secret, next: ps }),
    },
  });

  const receipt = await registry.tx.incrementBy(5);
  expect(await registry.ledger.round()).toBe(5n);
  expect(receipt.result).toBe(secret);

  // Real @moonproof/test privacy matcher: detects secret in public output
  await expect(receipt).toExpose(secret);
});
`;

const TIMELOCK_TEST_TS = `import { test, expect } from "@moonproof/test";

test("reverts before unlockAt and opens after chain.advance()", async ({ deploy, chain }) => {
  const unlockAt = (await chain.now()) + 3600;
  const timelock = await deploy("timelock", {
    args: unlockAt,
    witnesses: {
      nextNonce: (ps: unknown) => ({ observed: 42n, next: ps }),
    },
  });

  // Before unlockAt -> circuit assert fails with "still locked"
  await expect(timelock.open()).toRevert("still locked");

  // Advance simulator block clock by 2 hours
  await chain.advance(7200);
  await timelock.open();
  expect(await timelock.ledger.opened()).toBe(1n);
});
`;

const MEMBERS_TEST_TS = `import { test, expect } from "@moonproof/test";

test("inserts a member leaf into MerkleTree<10, Bytes<32>>", async ({ deploy }) => {
  const members = await deploy("members");
  const leaf = new Uint8Array(32).fill(0x11);

  const receipt = await members.tx.join(leaf);
  expect(receipt.blockHeight).toBeGreaterThan(0);

  const state = await members.state();
  expect(state.members).toBeDefined();
});
`;

const PREDICATE_TEST_TS = `import { test, expect } from "@moonproof/test";

test("deploys predicate_registry and attests age >= 18 without disclosing age", async ({ deploy }) => {
  const initialOwner = {
    is_left: true,
    left: new Uint8Array(32).fill(0x01),
    right: { bytes: new Uint8Array(32) },
  };
  const rootHash = new Uint8Array(32).fill(0xab);

  const registry = await deploy("predicate_registry", {
    args: initialOwner,
    witnesses: {
      ageValue: (ps: unknown) => ({ observed: 25n, next: ps }),
    },
  });

  expect(await registry.isPaused()).toBe(false);

  // Proves age >= 18 using private witness without revealing 25 on-chain
  await registry.attestAgeGte(rootHash, 18);
  expect(await registry.ledger.attestCount()).toBe(1n);

  // Threshold 30 fails assertion ("age below threshold")
  await expect(registry.attestAgeGte(rootHash, 30)).toRevert("age below threshold");
});
`;

export const EXAMPLES: readonly ExampleWorkspace[] = [
  {
    id: "counter",
    name: "Counter dApp",
    category: "Starter",
    description:
      "The project `moonproof init --template react` makes: a Compact counter, its @moonproof/test suite, and a React dApp on @moonproof/wasm and @moonproof/react.",
    entry: "contracts/counter.compact",
    contracts: ["counter"],
    autoDeploy: { contract: "counter" },
    files: EXAMPLE_PROJECTS.counter!,
  },
  {
    id: "privacy-audit",
    name: "Privacy Audit Lab (MP001)",
    category: "Privacy & Audit",
    description:
      "Real inter-procedural static (MP001–MP005) and dynamic toExpose() witness leak detection on a contract that discloses a witness directly.",
    entry: "contracts/registry.compact",
    contracts: ["registry"],
    autoDeploy: {
      contract: "registry",
      witnesses: { localCount: 987654 },
    },
    files: {
      "contracts/registry.compact": EXAMPLE_SOURCES.registry!,
      "moonproof.toml": `[project]
name = "privacy-audit-lab"
language = "typescript"

[audit]
fail_on = "medium"

[contracts.registry]
source = "contracts/registry.compact"
`,
      "tests/registry.test.ts": REGISTRY_TEST_TS,
    },
  },
  {
    id: "timelock",
    name: "Timelock & Time Travel",
    category: "Starter",
    description:
      "Constructor arguments, witness initialization, and blockTimeGte assertions tested with chain.advance() and expect().toRevert().",
    entry: "contracts/timelock.compact",
    contracts: ["timelock"],
    autoDeploy: {
      contract: "timelock",
      args: [1_770_003_600],
      witnesses: { nextNonce: 42 },
    },
    files: {
      "contracts/timelock.compact": EXAMPLE_SOURCES.timelock!,
      "moonproof.toml": `[project]
name = "timelock"
language = "typescript"

[contracts.timelock]
source = "contracts/timelock.compact"
`,
      "tests/timelock.test.ts": TIMELOCK_TEST_TS,
    },
  },
  {
    id: "predicate-registry",
    name: "ZK Predicate Registry (12 Circuits)",
    category: "ZK Cryptography",
    description:
      "Production-scale ZK identity attestation contract (age, KYC, nationality, residency, personhood) showcasing Halo2 ZKIR k/row profiling & 9-language codegen.",
    entry: "contracts/predicate_registry.compact",
    contracts: ["predicate_registry"],
    files: {
      "contracts/predicate_registry.compact": EXAMPLE_SOURCES.predicate_registry!,
      ...(EXAMPLE_EXTRA_FILES.predicate_registry ?? {}),
      "moonproof.toml": `[project]
name = "predicate-registry"
language = "typescript"

[contracts.predicate_registry]
source = "contracts/predicate_registry.compact"
`,
      "tests/predicate_registry.test.ts": PREDICATE_TEST_TS,
    },
  },
  {
    id: "members",
    name: "MerkleTree Membership",
    category: "ZK Cryptography",
    description:
      "Anonymous set membership using Midnight's native MerkleTree<10, Bytes<32>> ledger ADT and MerkleTreePath witness verification.",
    entry: "contracts/members.compact",
    contracts: ["members"],
    autoDeploy: { contract: "members" },
    files: {
      "contracts/members.compact": EXAMPLE_SOURCES.members!,
      "moonproof.toml": `[project]
name = "members"
language = "typescript"

[contracts.members]
source = "contracts/members.compact"
`,
      "tests/members.test.ts": MEMBERS_TEST_TS,
    },
  },
  {
    id: "mint",
    name: "Shielded Token Mint (ZSwap)",
    category: "ZSwap & DeFi",
    description:
      "Mints shielded ZSwap coins with per-contract color derivation using mintShieldedToken and kernel shielded outputs.",
    entry: "contracts/mint.compact",
    contracts: ["mint"],
    autoDeploy: { contract: "mint" },
    files: {
      "contracts/mint.compact": EXAMPLE_SOURCES.mint!,
      "moonproof.toml": `[project]
name = "shielded-mint"
language = "typescript"

[contracts.mint]
source = "contracts/mint.compact"
`,
    },
  },
  {
    id: "vault",
    name: "Shielded Coin Vault",
    category: "ZSwap & DeFi",
    description:
      "Contract-owned shielded coin custody using receiveShielded and sendShielded with QualifiedShieldedCoinInfo.",
    entry: "contracts/vault.compact",
    contracts: ["vault"],
    autoDeploy: { contract: "vault" },
    files: {
      "contracts/vault.compact": EXAMPLE_SOURCES.vault!,
      "moonproof.toml": `[project]
name = "shielded-vault"
language = "typescript"

[contracts.vault]
source = "contracts/vault.compact"
`,
    },
  },
  {
    id: "composition",
    name: "Cross-Contract Composition",
    category: "Advanced",
    description:
      "Multi-contract workspace pairing adder.compact and adder_caller.compact to inspect cross-contract deployment and typed SDK surfaces.",
    entry: "contracts/adder_caller.compact",
    contracts: ["adder", "adder_caller"],
    autoDeploy: { contract: "adder" },
    files: {
      "contracts/adder_caller.compact": EXAMPLE_SOURCES.adder_caller!,
      "contracts/adder.compact": EXAMPLE_SOURCES.adder!,
      "moonproof.toml": `[project]
name = "composition"
language = "typescript"

[contracts.adder]
source = "contracts/adder.compact"

[contracts.adder_caller]
source = "contracts/adder_caller.compact"
`,
    },
  },
  {
    id: "schnorr-gate",
    name: "Schnorr Signature Gate",
    category: "ZK Cryptography",
    description:
      "Verifies elliptic-curve Schnorr signatures inside a Compact ZK circuit before updating contract state.",
    entry: "contracts/schnorr_gate.compact",
    contracts: ["schnorr_gate"],
    files: {
      "contracts/schnorr_gate.compact": EXAMPLE_SOURCES.schnorr_gate!,
      "moonproof.toml": `[project]
name = "schnorr-gate"
language = "typescript"

[contracts.schnorr_gate]
source = "contracts/schnorr_gate.compact"
`,
    },
  },
];

export const DEFAULT_EXAMPLE = EXAMPLES[0]!;
