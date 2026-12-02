/**
 * Real Midnight network client for the Playground:
 * - Sends real GraphQL queries (`BlockQuery`, `ContractActionQuery`, `CurrentEpochInfoQuery`)
 *   to Midnight Indexer v4 endpoints (`localdev`, `preview`, `preprod`, `mainnet`, or custom).
 * - Connects to real Midnight browser wallets exposed on `window.midnight`
 *   (`@midnight-ntwrk/dapp-connector-api` v4.1 — Lace Midnight, Moonproof Wallet, etc.).
 * - Never fakes remote heights, balances, or deployments when offline/disconnected.
 */

export interface RemoteNetworkTarget {
  readonly kind: "remote";
  readonly id: "localdev" | "preview" | "preprod" | "mainnet" | "custom";
  readonly label: string;
  readonly networkId: string;
  readonly indexerUrl: string;
  readonly nodeWsUrl: string;
  readonly proofServerUrl?: string;
  readonly faucetUrl?: string;
  readonly requiresProjectId?: boolean;
}

export type NetworkTarget =
  | {
      readonly kind: "local";
      readonly id: "local-sim";
      readonly label: "Local Simulator";
      readonly networkId: "undeployed";
    }
  | RemoteNetworkTarget;

export const NETWORK_PRESETS: readonly NetworkTarget[] = [
  {
    kind: "local",
    id: "local-sim",
    label: "Local Simulator",
    networkId: "undeployed",
  },
  {
    kind: "remote",
    id: "localdev",
    label: "Local Dev Harness",
    networkId: "undeployed",
    indexerUrl: "http://127.0.0.1:8088/api/v4/graphql",
    nodeWsUrl: "ws://127.0.0.1:9944",
    proofServerUrl: "http://127.0.0.1:6300",
  },
  {
    kind: "remote",
    id: "preview",
    label: "Midnight Preview",
    networkId: "preview",
    indexerUrl: "https://indexer.preview.midnight.network/api/v4/graphql",
    nodeWsUrl: "wss://rpc.preview.midnight.network",
    proofServerUrl: "https://proof-server.preview.midnight.network",
    faucetUrl: "https://faucet.preview.midnight.network/",
  },
  {
    kind: "remote",
    id: "preprod",
    label: "Midnight Preprod",
    networkId: "preprod",
    indexerUrl: "https://midnight-preprod.blockfrost.io/api/v0",
    nodeWsUrl: "wss://rpc.midnight-preprod.blockfrost.io",
    proofServerUrl: "https://proof-server.preprod.midnight.network",
    faucetUrl: "https://faucet.preprod.midnight.network/",
    requiresProjectId: true,
  },
  {
    kind: "remote",
    id: "mainnet",
    label: "Midnight Mainnet",
    networkId: "mainnet",
    indexerUrl: "https://midnight-mainnet.blockfrost.io/api/v0",
    nodeWsUrl: "wss://rpc.midnight-mainnet.blockfrost.io",
    proofServerUrl: "http://127.0.0.1:6300",
    requiresProjectId: true,
  },
];

export interface RemoteNetworkStatus {
  readonly targetId: string;
  readonly indexerUrl: string;
  readonly state: "connecting" | "connected" | "needs-key" | "error";
  readonly blockHeight?: number;
  readonly blockHash?: string;
  readonly blockTimeSecs?: number;
  readonly protocolVersion?: number;
  readonly latencyMs?: number;
  readonly error?: string;
  readonly checkedAt: number;
}

export interface RemoteContractAction {
  readonly typename: string;
  readonly address: string;
  readonly stateHex: string;
  readonly zswapStateHex: string;
  readonly txHash?: string;
  readonly entryPoint?: string;
  readonly unshieldedBalances: readonly { readonly tokenType: string; readonly amount: string }[];
}

export interface DiscoveredMidnightWallet {
  readonly key: string;
  readonly name: string;
  readonly rdns: string;
  readonly apiVersion: string;
}

export interface ConnectedRemoteWallet {
  readonly key: string;
  readonly name: string;
  readonly networkId: string;
  readonly unshieldedAddress: string;
  readonly shieldedAddress: string;
  readonly coinPublicKey: string;
  readonly nightBalance: bigint;
  readonly dustBalance: bigint;
  readonly api: Record<string, unknown>;
}

const BLOCK_QUERY = `query BlockQuery {
  block {
    hash
    height
    protocolVersion
    timestamp
  }
}`;

const CONTRACT_ACTION_QUERY = `query ContractActionQuery($address: HexEncoded!) {
  contractAction(address: $address) {
    __typename
    address
    state
    zswapState
    transaction {
      __typename
      hash
    }
    unshieldedBalances {
      tokenType
      amount
    }
    ... on ContractCall {
      entryPoint
    }
  }
}`;

const BLOCKFROST_KEY_PREFIX = "moonproof.blockfrost.";

export function getBlockfrostProjectId(networkId: string): string {
  try {
    return sessionStorage.getItem(BLOCKFROST_KEY_PREFIX + networkId) ?? "";
  } catch {
    return "";
  }
}

export function setBlockfrostProjectId(networkId: string, projectId: string): void {
  try {
    const clean = projectId.trim();
    if (clean) sessionStorage.setItem(BLOCKFROST_KEY_PREFIX + networkId, clean);
    else sessionStorage.removeItem(BLOCKFROST_KEY_PREFIX + networkId);
  } catch {
    // Ignore storage errors
  }
}

async function postGraphql<T>(
  indexerUrl: string,
  query: string,
  variables?: Record<string, unknown>,
  signal?: AbortSignal,
  projectId?: string,
): Promise<{ data: T; latencyMs: number }> {
  const t0 = performance.now();
  const headers: Record<string, string> = {
    "content-type": "application/json",
    accept: "application/json",
  };
  if (projectId && projectId.trim()) {
    headers.project_id = projectId.trim();
  }
  const res = await fetch(indexerUrl, {
    method: "POST",
    headers,
    body: JSON.stringify(variables ? { query, variables } : { query }),
    signal,
  });

  const latencyMs = Math.max(1, Math.round(performance.now() - t0));
  if (!res.ok) {
    const body = await res.text().catch(() => "");
    throw new Error(`HTTP ${res.status} ${res.statusText}${body ? `: ${body.slice(0, 140)}` : ""}`);
  }
  const json = (await res.json()) as {
    data?: T;
    errors?: Array<{ message?: string }>;
  };
  if (json.errors && json.errors.length > 0) {
    throw new Error(json.errors.map((e) => e.message ?? "GraphQL error").join("; "));
  }
  if (!json.data) {
    throw new Error("Indexer returned empty GraphQL payload");
  }
  return { data: json.data, latencyMs };
}

/**
 * Send a real GraphQL `BlockQuery` to the selected Midnight Indexer to verify
 * connectivity and fetch live chain head height, hash, timestamp, and latency.
 */
export async function probeRemoteNetwork(
  target: RemoteNetworkTarget,
  signal?: AbortSignal,
): Promise<RemoteNetworkStatus> {
  const projectId = target.requiresProjectId ? getBlockfrostProjectId(target.networkId) : undefined;
  if (target.requiresProjectId && !projectId) {
    return {
      targetId: target.id,
      indexerUrl: target.indexerUrl,
      state: "needs-key",
      error: `${target.label} is hosted on Blockfrost and requires a Blockfrost project_id API key.`,
      checkedAt: Date.now(),
    };
  }
  try {
    const { data, latencyMs } = await postGraphql<{
      block?: {
        hash?: string;
        height?: number;
        protocolVersion?: number;
        timestamp?: number | string;
      } | null;
    }>(target.indexerUrl, BLOCK_QUERY, undefined, signal, projectId);

    const b = data.block;
    if (!b || typeof b.height !== "number") {
      return {
        targetId: target.id,
        indexerUrl: target.indexerUrl,
        state: "error",
        latencyMs,
        error: "Indexer responded, but returned no block head.",
        checkedAt: Date.now(),
      };
    }

    const rawTs = typeof b.timestamp === "string" ? Number(b.timestamp) : b.timestamp;
    const blockTimeSecs =
      typeof rawTs === "number" && Number.isFinite(rawTs)
        ? rawTs > 10_000_000_000
          ? Math.floor(rawTs / 1000)
          : Math.floor(rawTs)
        : Math.floor(Date.now() / 1000);

    return {
      targetId: target.id,
      indexerUrl: target.indexerUrl,
      state: "connected",
      blockHeight: b.height,
      blockHash: b.hash,
      blockTimeSecs,
      protocolVersion: b.protocolVersion,
      latencyMs,
      checkedAt: Date.now(),
    };
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return {
      targetId: target.id,
      indexerUrl: target.indexerUrl,
      state: "error",
      error: msg,
      checkedAt: Date.now(),
    };
  }
}

/**
 * Query a live deployed contract's latest on-chain state & unshielded balances
 * from the active Midnight Indexer via `ContractActionQuery`.
 */
export async function queryRemoteContractAction(
  indexerUrl: string,
  address: string,
  networkId?: string,
): Promise<RemoteContractAction | null> {
  const clean = address.trim().replace(/^0x/i, "");
  const projectId = networkId ? getBlockfrostProjectId(networkId) : undefined;
  const { data } = await postGraphql<{
    contractAction?: {
      __typename?: string;
      address?: string;
      state?: string;
      zswapState?: string;
      transaction?: { hash?: string };
      entryPoint?: string;
      unshieldedBalances?: Array<{ tokenType?: string; amount?: string }>;
    } | null;
  }>(indexerUrl, CONTRACT_ACTION_QUERY, { address: clean }, undefined, projectId);

  const action = data.contractAction;
  if (!action) return null;

  return {
    typename: action.__typename ?? "ContractAction",
    address: action.address ?? clean,
    stateHex: action.state ?? "",
    zswapStateHex: action.zswapState ?? "",
    txHash: action.transaction?.hash,
    entryPoint: action.entryPoint,
    unshieldedBalances: (action.unshieldedBalances ?? []).map((b) => ({
      tokenType: b.tokenType ?? "",
      amount: b.amount ?? "0",
    })),
  };
}

/** Discover real Midnight wallets injected on `window.midnight` (Lace Midnight, Moonproof, etc.). */
export function discoverBrowserWallets(): DiscoveredMidnightWallet[] {
  const win = globalThis as unknown as {
    midnight?: Record<
      string,
      {
        name?: string;
        rdns?: string;
        apiVersion?: string;
        __playgroundShim?: boolean;
        connect?: (networkId: string) => Promise<Record<string, unknown>>;
      }
    >;
  };
  if (!win.midnight || typeof win.midnight !== "object") return [];

  const found: DiscoveredMidnightWallet[] = [];
  for (const [key, entry] of Object.entries(win.midnight)) {
    if (!entry || typeof entry !== "object" || typeof entry.connect !== "function") continue;
    if (entry.__playgroundShim || key === "moonproof-playground" || entry.rdns === "com.moonproof.playground") continue;
    found.push({
      key,
      name: entry.name ?? key,
      rdns: entry.rdns ?? key,
      apiVersion: entry.apiVersion ?? "4.x",
    });
  }
  return found;
}

/** Connect to a real injected Midnight browser wallet (`window.midnight[key]`). */
export async function connectBrowserWallet(
  key: string,
  networkId: string,
): Promise<ConnectedRemoteWallet> {
  const win = globalThis as unknown as {
    midnight?: Record<
      string,
      {
        name?: string;
        connect: (networkId: string) => Promise<Record<string, unknown>>;
      }
    >;
  };
  const provider = win.midnight?.[key];
  if (!provider || typeof provider.connect !== "function") {
    throw new Error(`Midnight wallet "${key}" is not installed on window.midnight.`);
  }

  const api = await provider.connect(networkId);
  const getUnshielded = api.getUnshieldedAddress as
    | (() => Promise<{ unshieldedAddress: string } | string>)
    | undefined;
  const getShielded = api.getShieldedAddresses as
    | (() => Promise<{ shieldedAddress?: string; shieldedCoinPublicKey?: string }>)
    | undefined;
  const getBalances = api.getUnshieldedBalances as
    | (() => Promise<Record<string, bigint | string>>)
    | undefined;
  const getDust = api.getDustBalance as
    | (() => Promise<{ balance?: bigint | string }>)
    | undefined;

  const rawUnshielded = getUnshielded ? await getUnshielded() : "";
  const unshieldedAddress =
    typeof rawUnshielded === "string"
      ? rawUnshielded
      : rawUnshielded?.unshieldedAddress ?? "";
  const shielded = getShielded ? await getShielded() : {};
  const balances = getBalances ? await getBalances().catch(() => ({})) : {};
  const nightRaw = (balances as Record<string, bigint | string>)["0".repeat(64)] ?? 0n;
  const dustRaw = getDust ? (await getDust().catch(() => ({ balance: 0n }))).balance ?? 0n : 0n;

  return {
    key,
    name: provider.name ?? key,
    networkId,
    unshieldedAddress,
    shieldedAddress: shielded.shieldedAddress ?? "",
    coinPublicKey: shielded.shieldedCoinPublicKey ?? "",
    nightBalance: BigInt(nightRaw),
    dustBalance: BigInt(dustRaw),
    api,
  };
}
