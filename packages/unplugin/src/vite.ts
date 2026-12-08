import { existsSync, readFileSync } from "node:fs";
import path from "node:path";

import {
  type DevWalletAccountInput,
  type ParsedMoonproofManifest,
  type PublicDevAccountInput,
  RESOLVED_DEV_WALLET_ID,
  RESOLVED_NETWORK_ID,
  VIRTUAL_DEV_WALLET_ID,
  VIRTUAL_NETWORK_ID,
  parseMoonproofToml,
  renderVirtualDevWalletSource,
  renderVirtualNetworkSource,
  resolveMidnightNetworks,
} from "./render.js";
import { type OutputFile, scanOutputsForDevSecrets } from "./scan.js";

export interface MoonproofPluginOptions {
  /** Project root holding `moonproof.toml`. Defaults to Vite's `root` or `process.cwd()`. */
  readonly root?: string;
  /** Override active network from `moonproof.toml` (e.g. `"localdev"`, `"preview"`, `"preprod"`, `"mainnet"`). */
  readonly network?: string;
  /** Disable automatic dev-wallet module script injection in serve mode. */
  readonly devWallet?: boolean;
  /** Additional development secrets (seeds or mnemonics) to forbid in production builds. */
  readonly devSecrets?: readonly string[];
}

interface DevStateJson {
  readonly contracts?: Record<string, string>;
  readonly accounts?: readonly DevWalletAccountInput[];
  readonly networkId?: string;
  readonly proofServerUrl?: string;
}

interface ViteUserConfigLike {
  readonly root?: string;
  readonly build?: { readonly target?: unknown };
}

interface ViteConfigLike {
  build?: { target: string };
  optimizeDeps: { exclude: string[] };
}

interface ViteEnvironmentLike {
  readonly mode?: string;
}

export interface VitePluginLike {
  readonly name: string;
  readonly enforce?: "pre" | "post";
  config?: (config: ViteUserConfigLike, env: { command: string; mode: string }) => ViteConfigLike;
  configResolved?: (config: { root?: string; command?: string }) => void;
  resolveId?: (id: string) => string | undefined;
  load?: (this: { environment?: ViteEnvironmentLike }, id: string) => string | undefined;
  writeBundle?: (
    outputOptions: { dir?: string },
    bundle: Record<string, { type: string; fileName: string; code?: string; source?: string | Uint8Array }>,
  ) => void;
}

function readManifest(root: string): ParsedMoonproofManifest | undefined {
  const file = path.join(root, "moonproof.toml");
  if (!existsSync(file)) return undefined;
  return parseMoonproofToml(readFileSync(file, "utf8"));
}

function readDevState(root: string): DevStateJson | undefined {
  const file = path.join(root, ".moonproof", "dev.json");
  if (!existsSync(file)) return undefined;
  try {
    return JSON.parse(readFileSync(file, "utf8")) as DevStateJson;
  } catch {
    return undefined;
  }
}

function collectDevSecrets(
  manifest: ParsedMoonproofManifest | undefined,
  devState: DevStateJson | undefined,
  extra: readonly string[] | undefined,
): string[] {
  const secrets: string[] = [...(extra ?? [])];
  for (const acct of Object.values(manifest?.accounts ?? {})) {
    if (acct.mnemonic) secrets.push(acct.mnemonic);
  }
  for (const acct of devState?.accounts ?? []) {
    if (acct.secret) secrets.push(acct.secret);
  }
  return secrets;
}

/**
 * Vite plugin for Midnight Compact projects (`@moonproof/unplugin/vite`).
 *
 * - Provides `virtual:moonproof/network` and `virtual:moonproof/dev-wallet`
 *   derived from `moonproof.toml` (and `.moonproof/dev.json` in dev mode).
 * - Excludes `@moonproof/wasm` from `optimizeDeps` so its `.wasm` URL resolves cleanly.
 * - Never emits development secrets in production mode and scans every emitted
 *   production asset in `writeBundle` to fail fast on any leaked dev secret.
 */
export function moonproof(options: MoonproofPluginOptions = {}): VitePluginLike {
  if (process.env.VITEST) {
    return { name: "moonproof:inert-under-vitest" };
  }

  let root = options.root ?? process.cwd();
  let isServe = false;

  return {
    name: "moonproof",
    enforce: "pre",

    config(userConfig, env) {
      isServe = env.command === "serve";
      if (userConfig.root !== undefined && options.root === undefined) {
        root = userConfig.root;
      }
      return {
        ...(userConfig.build?.target === undefined && { build: { target: "es2022" } }),
        optimizeDeps: { exclude: ["@moonproof/wasm"] },
      };
    },

    configResolved(config) {
      if (config.root && options.root === undefined) {
        root = config.root;
      }
      if (config.command) {
        isServe = config.command === "serve";
      }
    },

    resolveId(id) {
      if (id === VIRTUAL_NETWORK_ID) return RESOLVED_NETWORK_ID;
      if (id === VIRTUAL_DEV_WALLET_ID) return RESOLVED_DEV_WALLET_ID;
      return undefined;
    },

    load(id) {
      const mode: "dev" | "prod" =
        this?.environment?.mode !== undefined
          ? this.environment.mode === "dev"
            ? "dev"
            : "prod"
          : isServe
            ? "dev"
            : "prod";

      if (id === RESOLVED_NETWORK_ID) {
        const manifest = readManifest(root);
        const devState = mode === "dev" ? readDevState(root) : undefined;
        const accounts: readonly PublicDevAccountInput[] =
          mode === "dev"
            ? (devState?.accounts ?? []).map((a) => ({
                name: a.name,
                unshieldedAddress: a.unshieldedAddress,
                shieldedAddress: a.shieldedAddress,
                coinPublicKey: a.coinPublicKey,
              }))
            : [];
        return renderVirtualNetworkSource({
          mode,
          ...(options.network === undefined ? {} : { network: options.network }),
          manifest,
          contracts: devState?.contracts ?? {},
          accounts,
        });
      }

      if (id === RESOLVED_DEV_WALLET_ID) {
        const manifest = readManifest(root);
        const devState = mode === "dev" ? readDevState(root) : undefined;
        const resolvedNetworks = resolveMidnightNetworks(manifest);
        const selectedId = options.network ?? manifest?.defaultNetwork ?? "localdev";
        const selected = resolvedNetworks[selectedId];
        return renderVirtualDevWalletSource({
          mode: mode === "dev" && options.devWallet !== false ? "dev" : "prod",
          devAccounts: mode === "dev" ? devState?.accounts : undefined,
          networkId: devState?.networkId ?? selected?.networkId ?? "undeployed",
          proofServerUrl: devState?.proofServerUrl ?? selected?.proofServerUrl ?? "http://127.0.0.1:6300",
        });
      }

      return undefined;
    },

    writeBundle(_outputOptions, bundle) {
      if (isServe) return;
      const manifest = readManifest(root);
      const devState = readDevState(root);
      const secrets = collectDevSecrets(manifest, devState, options.devSecrets);
      const outputs: OutputFile[] = [];
      for (const [fileName, asset] of Object.entries(bundle)) {
        if (asset.type === "chunk" && typeof asset.code === "string") {
          outputs.push({ file: asset.fileName ?? fileName, content: asset.code });
        } else if (asset.type === "asset") {
          outputs.push({ file: asset.fileName ?? fileName, content: asset.source ?? "" });
        }
      }
      scanOutputsForDevSecrets(outputs, secrets);
    },
  };
}
