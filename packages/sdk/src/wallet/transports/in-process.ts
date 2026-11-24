/**
 * In-process transport — the wallet runs inside the dApp's own Node or
 * Bun process through `@moonproof/node-wallet`'s `ConnectedWallet`. No
 * wallet app, no approval prompts: the process holding the seed is
 * the one asking, so every call goes straight through.
 */

import { createRequire } from "node:module";

import type {
  ConnectedWallet,
  DappHistoryEntry,
  NetworkConfig,
} from "@moonproof/node-wallet";

import { LocalProofProvider } from "../../local-provider.js";
import type {
  ConnectedConfiguration,
  ConnectionStatus,
  DesiredInput,
  DesiredOutput,
  HistoryEntry,
  InProcessWalletOptions,
  KeyMaterialProvider,
  ProvingProvider,
  SignDataOptions,
  Signature,
  TokenType,
  WalletMethodName,
  WalletTransport,
} from "../types.js";

type NodeWallet = typeof import("@moonproof/node-wallet");

// `@moonproof/node-wallet` ships its N-API entry as CommonJS only.
function nodeWallet(): NodeWallet {
  return createRequire(import.meta.url)("@moonproof/node-wallet") as NodeWallet;
}

export class InProcessTransport implements WalletTransport {
  readonly name = "in-process" as const;
  #closed = false;

  private constructor(private readonly wallet: ConnectedWallet) {}

  /** Open the wallet `options` describe and sync it from genesis. */
  static async open(options: InProcessWalletOptions): Promise<InProcessTransport> {
    const nw = nodeWallet();
    const network: NetworkConfig | null =
      typeof options.network === "string"
        ? nw.networkPreset(options.network)
        : options.network;
    if (network === null) {
      throw new Error(`unknown network preset "${String(options.network)}"`);
    }
    const wallet = await nw.ConnectedWallet.open({
      network,
      seedHex: options.seedHex,
      mnemonic: options.mnemonic,
      mnemonicPassphrase: options.mnemonicPassphrase,
      proofServerUrl: options.proofServerUrl,
    });
    return new InProcessTransport(wallet);
  }

  /** Fold what the chain did since the last sync into the wallet. */
  async sync(): Promise<void> {
    await this.wallet.sync();
  }

  async close(): Promise<void> {
    this.#closed = true;
  }

  async getConfiguration(): Promise<ConnectedConfiguration> {
    const c = this.wallet.getConfiguration();
    return {
      indexerUri: c.indexerUri,
      indexerWsUri: c.indexerWsUri,
      ...(c.proverServerUri !== undefined && c.proverServerUri !== null
        ? { proverServerUri: c.proverServerUri }
        : {}),
      substrateNodeUri: c.substrateNodeUri,
      networkId: c.networkId,
    };
  }

  async getConnectionStatus(): Promise<ConnectionStatus> {
    if (this.#closed) return { status: "disconnected" };
    return { status: "connected", networkId: this.wallet.getConfiguration().networkId };
  }

  async getShieldedBalances(): Promise<Record<TokenType, bigint>> {
    return toBigints(await this.wallet.getShieldedBalances());
  }

  async getUnshieldedBalances(): Promise<Record<TokenType, bigint>> {
    return toBigints(await this.wallet.getUnshieldedBalances());
  }

  async getDustBalance(): Promise<{ cap: bigint; balance: bigint }> {
    const d = await this.wallet.getDustBalance();
    return { cap: BigInt(d.cap), balance: BigInt(d.balance) };
  }

  async getShieldedAddresses(): Promise<{
    shieldedAddress: string;
    shieldedCoinPublicKey: string;
    shieldedEncryptionPublicKey: string;
  }> {
    return this.wallet.getShieldedAddresses();
  }

  async getUnshieldedAddress(): Promise<{ unshieldedAddress: string }> {
    return { unshieldedAddress: this.wallet.getUnshieldedAddress() };
  }

  async getDustAddress(): Promise<{ dustAddress: string }> {
    return { dustAddress: this.wallet.getDustAddress() };
  }

  async getTxHistory(pageNumber: number, pageSize: number): Promise<HistoryEntry[]> {
    const page = await this.wallet.getTxHistory(pageNumber, pageSize);
    return page.map(toHistoryEntry);
  }

  async hintUsage(_methodNames: WalletMethodName[]): Promise<void> {
    // Nothing to ask: the process that holds the seed is the dApp.
  }

  async makeTransfer(
    desiredOutputs: DesiredOutput[],
    options: { payFees?: boolean } = {},
  ): Promise<{ tx: string }> {
    const tx = await this.wallet.makeTransfer(
      desiredOutputs.map(encodeOutput),
      options.payFees ?? true,
    );
    return { tx };
  }

  async makeIntent(
    desiredInputs: DesiredInput[],
    desiredOutputs: DesiredOutput[],
    options: { intentId: number | "random"; payFees: boolean },
  ): Promise<{ tx: string }> {
    const tx = await this.wallet.makeIntent(
      desiredInputs.map((i) => ({ kind: i.kind, type: i.type, value: i.value.toString() })),
      desiredOutputs.map(encodeOutput),
      { intentId: options.intentId, payFees: options.payFees },
    );
    return { tx };
  }

  async balanceUnsealedTransaction(
    tx: string,
    options: { payFees?: boolean } = {},
  ): Promise<{ tx: string }> {
    return {
      tx: await this.wallet.balanceUnsealedTransaction(tx, options.payFees ?? true),
    };
  }

  async balanceSealedTransaction(
    tx: string,
    options: { payFees?: boolean } = {},
  ): Promise<{ tx: string }> {
    return {
      tx: await this.wallet.balanceSealedTransaction(tx, options.payFees ?? true),
    };
  }

  async signData(data: string, options: SignDataOptions): Promise<Signature> {
    const s = this.wallet.signData(data, options);
    return {
      data: s.data,
      signature: s.signature,
      verifyingKey: s.verifyingKey,
      scheme: s.scheme as Signature["scheme"],
    };
  }

  async submitTransaction(tx: string): Promise<void> {
    await this.wallet.submitTransaction(tx);
  }

  async getProvingProvider(km: KeyMaterialProvider): Promise<ProvingProvider> {
    const prover = new LocalProofProvider({ keyMaterialProvider: km });
    return {
      check: (preimage, keyLocation) => prover.check(preimage, keyLocation),
      prove: (preimage, keyLocation, overwriteBindingInput) =>
        prover.prove(preimage, keyLocation, overwriteBindingInput),
    };
  }
}

function toBigints(raw: Record<string, string>): Record<TokenType, bigint> {
  const out: Record<TokenType, bigint> = {};
  for (const [token, value] of Object.entries(raw)) out[token] = BigInt(value);
  return out;
}

function encodeOutput(o: DesiredOutput): {
  kind: string;
  type: string;
  value: string;
  recipient: string;
} {
  return { kind: o.kind, type: o.type, value: o.value.toString(), recipient: o.recipient };
}

function toHistoryEntry(e: DappHistoryEntry): HistoryEntry {
  const { status, executionStatus } = e.txStatus;
  switch (status) {
    case "finalized":
    case "confirmed": {
      const segments: Record<number, "Success" | "Failure"> = {};
      for (const [segment, outcome] of Object.entries(executionStatus ?? {})) {
        segments[Number(segment)] = outcome as "Success" | "Failure";
      }
      return { txHash: e.txHash, txStatus: { status, executionStatus: segments } };
    }
    case "pending":
    case "discarded":
      return { txHash: e.txHash, txStatus: { status } };
    default:
      throw new Error(`unknown transaction status "${status}"`);
  }
}
