/**
 * Pure, browser-safe virtual module renderers and `moonproof.toml` helpers for
 * `virtual:moonproof/network` and `virtual:moonproof/dev-wallet`.
 *
 * Shared between `@moonproof/unplugin/vite` and browser playgrounds so dApps
 * see the exact same virtual module exports declared in
 * `@moonproof/unplugin/client` whether built with Vite or run in-browser.
 */

export const VIRTUAL_NETWORK_ID = "virtual:moonproof/network";
export const RESOLVED_NETWORK_ID = `\0${VIRTUAL_NETWORK_ID}`;
export const VIRTUAL_DEV_WALLET_ID = "virtual:moonproof/dev-wallet";
export const RESOLVED_DEV_WALLET_ID = `\0${VIRTUAL_DEV_WALLET_ID}`;

export interface MidnightNetworkEntry {
  readonly id: string;
  readonly networkId: string;
  readonly chainKind: string;
  readonly nodeWs: string;
  readonly indexerHttp: string;
  readonly proofServerUrl: string;
  readonly local: boolean;
  readonly contracts: Readonly<Record<string, string>>;
}

export interface MoonproofNetworkOverride {
  readonly node_ws?: string;
  readonly indexer_http?: string;
  readonly proof_server_url?: string;
  readonly chain_kind?: string;
}

export interface MoonproofAccountEntry {
  readonly mnemonic?: string;
  readonly mnemonic_env?: string;
  readonly wallet?: string;
}

export interface ParsedMoonproofManifest {
  readonly defaultNetwork: string;
  readonly projectName?: string;
  readonly networks: Readonly<Record<string, MoonproofNetworkOverride>>;
  readonly contracts: Readonly<Record<string, { readonly source?: string; readonly outputDir?: string }>>;
  readonly accounts: Readonly<Record<string, MoonproofAccountEntry>>;
}

export interface PublicDevAccountInput {
  readonly name: string;
  readonly unshieldedAddress?: string;
  readonly shieldedAddress?: string;
  readonly coinPublicKey?: string;
  /** Ignored and stripped by `toPublicDevAccounts` so secrets never leak. */
  readonly secret?: string;
  readonly mnemonic?: string;
  readonly seed?: string;
}

export interface PublicDevAccountRecord {
  readonly name: string;
  readonly unshieldedAddress: string;
  readonly shieldedAddress?: string;
  readonly coinPublicKey?: string;
}

export interface DevWalletAccountInput {
  readonly name: string;
  readonly kind: "seed" | "mnemonic";
  readonly secret: string;
  readonly unshieldedAddress?: string;
  readonly shieldedAddress?: string;
  readonly coinPublicKey?: string;
}

export interface RenderVirtualNetworkOptions {
  /** Active mode (`"dev"` or `"prod"`). In `"prod"`, dev accounts are always omitted. */
  readonly mode: "dev" | "prod";
  /** Active network id (defaults to `manifest.defaultNetwork` or `"localdev"`). */
  readonly network?: string;
  /** Parsed `moonproof.toml` manifest, when present. */
  readonly manifest?: ParsedMoonproofManifest;
  /** Deployed contract addresses by contract name. */
  readonly contracts?: Readonly<Record<string, string>>;
  /** Public development accounts exposed only in `"dev"` mode. */
  readonly accounts?: readonly PublicDevAccountInput[];
}

export interface RenderVirtualDevWalletOptions {
  /** Active mode (`"dev"` or `"prod"`). In `"prod"`, always renders the empty stub with zero secrets. */
  readonly mode: "dev" | "prod";
  /** Development accounts with secrets, emitted ONLY in `"dev"` mode. */
  readonly devAccounts?: readonly DevWalletAccountInput[];
  readonly networkId?: string;
  readonly proofServerUrl?: string;
}

/** Built-in Midnight network presets matching `moonproof.toml` defaults. */
export const DEFAULT_MIDNIGHT_NETWORKS: Readonly<Record<string, Omit<MidnightNetworkEntry, "contracts">>> = {
  simulator: {
    id: "simulator",
    networkId: "undeployed",
    chainKind: "simulator",
    nodeWs: "",
    indexerHttp: "",
    proofServerUrl: "",
    local: true,
  },
  localdev: {
    id: "localdev",
    networkId: "undeployed",
    chainKind: "localdev",
    nodeWs: "ws://127.0.0.1:9944",
    indexerHttp: "http://127.0.0.1:8088/api/v4/graphql",
    proofServerUrl: "http://127.0.0.1:6300",
    local: true,
  },
  preview: {
    id: "preview",
    networkId: "preview",
    chainKind: "preview",
    nodeWs: "wss://rpc.preview.midnight.network",
    indexerHttp: "https://indexer.preview.midnight.network/api/v4/graphql",
    proofServerUrl: "https://proof-server.preview.midnight.network",
    local: false,
  },
  preprod: {
    id: "preprod",
    networkId: "preprod",
    chainKind: "preprod",
    nodeWs: "wss://rpc.midnight-preprod.blockfrost.io",
    indexerHttp: "https://midnight-preprod.blockfrost.io/api/v0",
    proofServerUrl: "https://proof-server.preprod.midnight.network",
    local: false,
  },
  mainnet: {
    id: "mainnet",
    networkId: "mainnet",
    chainKind: "mainnet",
    nodeWs: "wss://rpc.midnight-mainnet.blockfrost.io",
    indexerHttp: "https://midnight-mainnet.blockfrost.io/api/v0",
    proofServerUrl: "http://127.0.0.1:6300",
    local: false,
  },
};

function stripTomlComment(line: string): string {
  let inSingle = false;
  let inDouble = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (ch === "\\" && inDouble) {
      i += 1;
      continue;
    }
    if (ch === '"' && !inSingle) inDouble = !inDouble;
    else if (ch === "'" && !inDouble) inSingle = !inSingle;
    else if (ch === "#" && !inSingle && !inDouble) return line.slice(0, i);
  }
  return line;
}

function unquoteTomlString(raw: string): string | undefined {
  const trimmed = raw.trim();
  if (trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2) {
    try {
      return JSON.parse(trimmed) as string;
    } catch {
      return trimmed.slice(1, -1);
    }
  }
  if (trimmed.startsWith("'") && trimmed.endsWith("'") && trimmed.length >= 2) {
    return trimmed.slice(1, -1);
  }
  return undefined;
}

/**
 * Browser-safe parser for the subset of `moonproof.toml` relevant to bundler
 * virtual modules: `default_network`, `[project]`, `[networks.<name>]`,
 * `[contracts.<name>]`, and `[accounts.<name>]`.
 */
export function parseMoonproofToml(source: string): ParsedMoonproofManifest {
  let defaultNetwork = "localdev";
  let projectName: string | undefined;
  const networks: Record<string, Record<string, string>> = {};
  const contracts: Record<string, { source?: string; outputDir?: string }> = {};
  const accounts: Record<string, Record<string, string>> = {};

  let section = "";
  for (const rawLine of source.split(/\r?\n/)) {
    const line = stripTomlComment(rawLine).trim();
    if (line === "") continue;

    if (line.startsWith("[[")) {
      section = "";
      continue;
    }
    if (line.startsWith("[") && line.endsWith("]")) {
      section = line.slice(1, -1).trim();
      continue;
    }

    const eq = line.indexOf("=");
    if (eq < 0) continue;
    const key = line.slice(0, eq).trim();
    const val = unquoteTomlString(line.slice(eq + 1));
    if (val === undefined) continue;

    if (section === "" && key === "default_network") {
      defaultNetwork = val;
    } else if (section === "project" && key === "name") {
      projectName = val;
    } else if (section.startsWith("networks.")) {
      const name = section.slice("networks.".length).trim();
      if (name !== "" && !name.includes(".")) {
        networks[name] ??= {};
        networks[name][key] = val;
      }
    } else if (section.startsWith("contracts.")) {
      const name = section.slice("contracts.".length).trim();
      if (name !== "" && !name.includes(".")) {
        contracts[name] ??= {};
        if (key === "source") contracts[name].source = val;
        else if (key === "output_dir") contracts[name].outputDir = val;
      }
    } else if (section.startsWith("accounts.")) {
      const name = section.slice("accounts.".length).trim();
      if (name !== "" && !name.includes(".")) {
        accounts[name] ??= {};
        accounts[name][key] = val;
      }
    }
  }

  return {
    defaultNetwork,
    ...(projectName === undefined ? {} : { projectName }),
    networks: networks as Readonly<Record<string, MoonproofNetworkOverride>>,
    contracts,
    accounts: accounts as Readonly<Record<string, MoonproofAccountEntry>>,
  };
}

/**
 * Normalizes development accounts to their public-only representation,
 * strictly dropping any `secret`, `mnemonic`, or `seed` fields.
 */
export function toPublicDevAccounts(
  accounts: readonly PublicDevAccountInput[],
): PublicDevAccountRecord[] {
  return accounts.map((a) => ({
    name: a.name,
    unshieldedAddress: a.unshieldedAddress ?? "",
    ...(a.shieldedAddress === undefined ? {} : { shieldedAddress: a.shieldedAddress }),
    ...(a.coinPublicKey === undefined ? {} : { coinPublicKey: a.coinPublicKey }),
  }));
}

function networkIdFor(id: string, chainKind: string): string {
  if (chainKind === "localdev" || chainKind === "simulator" || id === "localdev" || id === "simulator") {
    return "undeployed";
  }
  return chainKind || id;
}

/** Resolves all configured networks from defaults + `moonproof.toml` overrides. */
export function resolveMidnightNetworks(
  manifest?: ParsedMoonproofManifest,
  contracts: Readonly<Record<string, string>> = {},
): Record<string, MidnightNetworkEntry> {
  const out: Record<string, MidnightNetworkEntry> = {};
  for (const [id, preset] of Object.entries(DEFAULT_MIDNIGHT_NETWORKS)) {
    out[id] = { ...preset, contracts };
  }
  for (const [id, override] of Object.entries(manifest?.networks ?? {})) {
    const base = out[id];
    const chainKind = override.chain_kind ?? base?.chainKind ?? id;
    const local = chainKind === "localdev" || chainKind === "simulator";
    out[id] = {
      id,
      networkId: networkIdFor(id, chainKind),
      chainKind,
      nodeWs: override.node_ws ?? base?.nodeWs ?? "",
      indexerHttp: override.indexer_http ?? base?.indexerHttp ?? "",
      proofServerUrl: override.proof_server_url ?? base?.proofServerUrl ?? "http://127.0.0.1:6300",
      local,
      contracts,
    };
  }
  return out;
}

/**
 * Renders the ESM source for `virtual:moonproof/network` matching
 * `@moonproof/unplugin/client`.
 */
export function renderVirtualNetworkSource(opts: RenderVirtualNetworkOptions): string {
  const contracts = opts.contracts ?? {};
  const allNetworks = resolveMidnightNetworks(opts.manifest, contracts);
  const selectedId = opts.network ?? opts.manifest?.defaultNetwork ?? "localdev";
  const selected: MidnightNetworkEntry = allNetworks[selectedId] ?? {
    id: selectedId,
    networkId: networkIdFor(selectedId, selectedId),
    chainKind: selectedId,
    nodeWs: "",
    indexerHttp: "",
    proofServerUrl: "http://127.0.0.1:6300",
    local: selectedId === "localdev" || selectedId === "simulator",
    contracts,
  };
  allNetworks[selectedId] = selected;

  const publicAccounts = opts.mode === "dev" ? toPublicDevAccounts(opts.accounts ?? []) : [];

  return [
    `export const defaultNetwork = ${JSON.stringify(selectedId)};`,
    `export const contracts = ${JSON.stringify(contracts)};`,
    `export const networks = ${JSON.stringify(allNetworks)};`,
    `export const network = networks[${JSON.stringify(selectedId)}];`,
    `export const accounts = ${JSON.stringify(publicAccounts)};`,
    "",
  ].join("\n");
}

/**
 * Renders the empty, browser-safe stub for `virtual:moonproof/dev-wallet`
 * with zero development secret keys embedded.
 */
export function renderVirtualDevWalletStub(
  opts: { readonly networkId?: string; readonly proofServerUrl?: string } = {},
): string {
  return [
    `"use client";`,
    `export const devAccounts = [];`,
    `export const devNetworkId = ${JSON.stringify(opts.networkId ?? "")};`,
    `export const devProofServerUrl = ${JSON.stringify(opts.proofServerUrl ?? "")};`,
    `export function mountDevWallet() {}`,
    `export function MoonproofDevWallet() { return null; }`,
    "",
  ].join("\n");
}

/**
 * Renders `virtual:moonproof/dev-wallet`. In `"prod"` mode, ALWAYS delegates
 * to `renderVirtualDevWalletStub()` so dev secrets are never emitted into
 * production bundles.
 */
export function renderVirtualDevWalletSource(opts: RenderVirtualDevWalletOptions): string {
  if (opts.mode !== "dev") {
    return renderVirtualDevWalletStub({
      networkId: opts.networkId,
      proofServerUrl: opts.proofServerUrl,
    });
  }
  const accounts = (opts.devAccounts ?? []).map((a) => ({
    name: a.name,
    kind: a.kind,
    secret: a.secret,
    ...(a.unshieldedAddress === undefined ? {} : { unshieldedAddress: a.unshieldedAddress }),
    ...(a.shieldedAddress === undefined ? {} : { shieldedAddress: a.shieldedAddress }),
    ...(a.coinPublicKey === undefined ? {} : { coinPublicKey: a.coinPublicKey }),
  }));
  return [
    `"use client";`,
    `export const devAccounts = ${JSON.stringify(accounts)};`,
    `export const devNetworkId = ${JSON.stringify(opts.networkId ?? "undeployed")};`,
    `export const devProofServerUrl = ${JSON.stringify(opts.proofServerUrl ?? "http://127.0.0.1:6300")};`,
    `export function mountDevWallet() {}`,
    `export function MoonproofDevWallet() { return null; }`,
    "",
  ].join("\n");
}
