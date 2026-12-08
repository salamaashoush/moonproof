declare module "virtual:moonproof/network" {
  export interface MidnightNetworkConfig {
    /** Preset or custom network key from `moonproof.toml` (e.g. `"localdev"`, `"preview"`, `"preprod"`, `"mainnet"`). */
    readonly id: string;
    /** Midnight network identifier passed to wallets and SDKs (e.g. `"undeployed"`, `"preview"`, `"preprod"`, `"mainnet"`). */
    readonly networkId: string;
    /** Chain kind declared in `moonproof.toml` (`"localdev"`, `"preview"`, `"preprod"`, `"mainnet"`, `"simulator"`). */
    readonly chainKind: string;
    /** Midnight node WebSocket endpoint (`node_ws`). */
    readonly nodeWs: string;
    /** Midnight indexer GraphQL HTTP endpoint (`indexer_http`). */
    readonly indexerHttp: string;
    /** Proof server HTTP endpoint (`proof_server_url`). */
    readonly proofServerUrl: string;
    /** True for local simulator or localdev harness networks. */
    readonly local: boolean;
    /** Deployed contract addresses keyed by contract name from `moonproof.toml`. */
    readonly contracts: Readonly<Record<string, string>>;
  }

  export interface PublicDevAccount {
    readonly name: string;
    readonly unshieldedAddress: string;
    readonly shieldedAddress?: string;
    readonly coinPublicKey?: string;
  }

  export const network: MidnightNetworkConfig;
  export const networks: Readonly<Record<string, MidnightNetworkConfig>>;
  export const defaultNetwork: string;
  export const contracts: Readonly<Record<string, string>>;
  export const accounts: readonly PublicDevAccount[];
}

declare module "virtual:moonproof/dev-wallet" {
  export interface DevWalletAccountEntry {
    readonly name: string;
    readonly kind: "seed" | "mnemonic";
    readonly secret: string;
    readonly unshieldedAddress?: string;
    readonly shieldedAddress?: string;
    readonly coinPublicKey?: string;
  }

  export const devAccounts: readonly DevWalletAccountEntry[];
  export const devNetworkId: string;
  export const devProofServerUrl: string;
  export function mountDevWallet(): void;
  export function MoonproofDevWallet(): null;
}
