import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import {
  type ConnectedConfiguration,
  type DetectedMidnightWallet,
  type MidnightConnectionState,
  type MidnightWalletAdapter,
  type MidnightWalletAddresses,
  type MidnightWalletBalances,
  type WalletTransport,
  formatDustAmount,
  formatNightAmount,
} from "@moonproof/wallet";

import { useMoonproof } from "./context.js";

export interface UseWalletResult {
  readonly status: MidnightConnectionState;
  readonly isConnected: boolean;
  readonly isConnecting: boolean;
  readonly wallet: MidnightWalletAdapter | null;
  readonly transport: WalletTransport | null;
  readonly networkId: string;
  readonly configuration: ConnectedConfiguration | null;
  readonly addresses: MidnightWalletAddresses | null;
  readonly address: string | null;
  readonly shieldedAddress: string | null;
  readonly dustAddress: string | null;
  readonly balances: MidnightWalletBalances | null;
  readonly accountLabel: string | null;
  readonly connect: (
    walletId: string,
    options?: { readonly networkId?: string; readonly accountId?: string; readonly label?: string },
  ) => Promise<WalletTransport>;
  readonly cancelConnect: () => void;
  readonly disconnect: () => Promise<void>;
  readonly refresh: () => Promise<void>;
  readonly openConnectModal: () => void;
}

interface RegistrySnapshot {
  readonly status: MidnightConnectionState;
  readonly wallet: MidnightWalletAdapter | null;
  readonly transport: WalletTransport | null;
  readonly networkId: string | null;
  readonly configuration: ConnectedConfiguration | null;
  readonly addresses: MidnightWalletAddresses | null;
  readonly balances: MidnightWalletBalances | null;
  readonly accountLabel: string | null;
}

/**
 * Subscribes reactively to the active Midnight wallet in `MidnightWalletRegistry`
 * via `useSyncExternalStore`.
 */
export function useWallet(): UseWalletResult {
  const { registry, networkId: defaultNetworkId, openConnectModal } = useMoonproof();
  const snapRef = useRef<RegistrySnapshot | null>(null);

  const getSnapshot = useCallback((): RegistrySnapshot => {
    const prev = snapRef.current;
    if (
      prev !== null &&
      prev.status === registry.status &&
      prev.wallet === registry.active &&
      prev.transport === registry.transport &&
      prev.networkId === registry.networkId &&
      prev.configuration === registry.configuration &&
      prev.addresses === registry.addresses &&
      prev.balances === registry.balances &&
      prev.accountLabel === registry.accountLabel
    ) {
      return prev;
    }
    const next: RegistrySnapshot = {
      status: registry.status,
      wallet: registry.active,
      transport: registry.transport,
      networkId: registry.networkId,
      configuration: registry.configuration,
      addresses: registry.addresses,
      balances: registry.balances,
      accountLabel: registry.accountLabel,
    };
    snapRef.current = next;
    return next;
  }, [registry]);

  const subscribe = useCallback(
    (onStoreChange: () => void) => registry.onChange(onStoreChange),
    [registry],
  );

  const snap = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);

  const connect = useCallback(
    (
      walletId: string,
      options?: {
        readonly networkId?: string;
        readonly accountId?: string;
        readonly label?: string;
      },
    ) =>
      registry.connect(walletId, options?.networkId ?? defaultNetworkId, {
        accountId: options?.accountId,
        label: options?.label,
      }),
    [registry, defaultNetworkId],
  );

  const cancelConnect = useCallback(() => registry.cancelConnect(), [registry]);
  const disconnect = useCallback(() => registry.disconnect(), [registry]);
  const refresh = useCallback(() => registry.refresh(), [registry]);

  return {
    status: snap.status,
    isConnected: snap.status === "connected" && snap.transport !== null,
    isConnecting: snap.status === "connecting",
    wallet: snap.wallet,
    transport: snap.transport,
    networkId: snap.networkId ?? defaultNetworkId,
    configuration: snap.configuration,
    addresses: snap.addresses,
    address: snap.addresses?.unshieldedAddress || snap.addresses?.shieldedAddress || null,
    shieldedAddress: snap.addresses?.shieldedAddress || null,
    dustAddress: snap.addresses?.dustAddress || null,
    balances: snap.balances,
    accountLabel: snap.accountLabel,
    connect,
    cancelConnect,
    disconnect,
    refresh,
    openConnectModal,
  };
}

export interface UseWalletsResult {
  readonly wallets: readonly MidnightWalletAdapter[];
  readonly detected: readonly DetectedMidnightWallet[];
  readonly isDetecting: boolean;
  readonly refresh: () => Promise<readonly DetectedMidnightWallet[]>;
}

/** Lists and probes all registered + discovered Midnight wallet adapters. */
export function useWallets(): UseWalletsResult {
  const { registry } = useMoonproof();
  const [wallets, setWallets] = useState<readonly MidnightWalletAdapter[]>(() => registry.wallets);
  const [detected, setDetected] = useState<readonly DetectedMidnightWallet[]>([]);
  const [isDetecting, setIsDetecting] = useState(true);

  const refresh = useCallback(async (): Promise<readonly DetectedMidnightWallet[]> => {
    setIsDetecting(true);
    try {
      const list = await registry.detect();
      setWallets(registry.wallets);
      setDetected(list);
      return list;
    } finally {
      setIsDetecting(false);
    }
  }, [registry]);

  useEffect(() => {
    void refresh();
    return registry.onChange(() => {
      if (registry.wallets.length !== wallets.length) {
        void refresh();
      }
    });
  }, [registry, refresh]);

  return { wallets, detected, isDetecting, refresh };
}

export interface UseBalancesResult {
  readonly balances: MidnightWalletBalances | null;
  readonly night: bigint;
  readonly dust: bigint;
  readonly dustCap: bigint;
  readonly formattedNight: string;
  readonly formattedDust: string;
  readonly refresh: () => Promise<void>;
}

/** Reactive NIGHT & DUST balances for the active Midnight wallet. */
export function useBalances(): UseBalancesResult {
  const { balances, networkId, refresh } = useWallet();
  const night = balances?.night ?? 0n;
  const dust = balances?.dust ?? 0n;
  const dustCap = balances?.dustCap ?? 0n;

  return {
    balances,
    night,
    dust,
    dustCap,
    formattedNight: formatNightAmount(night, networkId),
    formattedDust: formatDustAmount(dust, networkId),
    refresh,
  };
}
