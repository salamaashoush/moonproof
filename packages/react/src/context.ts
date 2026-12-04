import {
  type ReactElement,
  type ReactNode,
  createContext,
  createElement,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  type MidnightWalletAdapter,
  MidnightWalletRegistry,
  type MidnightWalletRegistryOptions,
} from "@moonproof/wallet";
import type {
  WalletThemePresetName,
  WalletUiBranding,
  WalletUiTheme,
} from "@moonproof/wallet-ui";

export type ConnectModalHostKind = "modal" | "button";

interface ModalHostEntry {
  readonly id: string;
  readonly kind: ConnectModalHostKind;
}

export interface MoonproofContextValue {
  readonly networkId: string;
  readonly registry: MidnightWalletRegistry;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  readonly branding?: WalletUiBranding;
  readonly connectModalOpen: boolean;
  readonly openConnectModal: () => void;
  readonly closeConnectModal: () => void;
  readonly setConnectModalOpen: (open: boolean) => void;
  /** ID of the single component that currently owns rendering the shared connect modal. */
  readonly activeModalHostId: string | null;
  /** Register an uncontrolled modal host (`"modal"` takes priority over `"button"`). */
  readonly registerModalHost: (id: string, kind: ConnectModalHostKind) => () => void;
}

const MoonproofContext = createContext<MoonproofContextValue | null>(null);

export interface MoonproofProviderProps {
  /** Target Midnight network ID (e.g. `"undeployed"`, `"preview"`, `"preprod"`, `"mainnet"`, `"simulator"`). */
  readonly networkId?: string;
  /** Optional pre-created `MidnightWalletRegistry`; defaults to auto-discovering `window.midnight` + built-ins. */
  readonly registry?: MidnightWalletRegistry;
  /** Extra wallet adapters registered when `registry` is omitted. */
  readonly wallets?: readonly MidnightWalletAdapter[];
  /** Options forwarded to `new MidnightWalletRegistry(...)` when `registry` is omitted. */
  readonly registryOptions?: MidnightWalletRegistryOptions;
  /** Automatically reconnect the last chosen wallet on mount (defaults to `false`). */
  readonly autoReconnect?: boolean;
  /** Theme preset or custom token overrides inherited by `<ConnectButton>` and `<ConnectModal>`. */
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  /** Branding/copy overrides inherited by `<ConnectButton>` and `<ConnectModal>`. */
  readonly branding?: WalletUiBranding;
  readonly children: ReactNode;
}

/**
 * Root React provider for Midnight dApps. Supplies `MidnightWalletRegistry`,
 * active `networkId`, wallet modal controls, and shared wallet-ui `theme`/`branding`.
 */
export function MoonproofProvider(props: MoonproofProviderProps): ReactElement {
  const {
    networkId = "undeployed",
    registry: providedRegistry,
    wallets,
    registryOptions,
    autoReconnect = false,
    theme,
    branding,
    children,
  } = props;

  const [connectModalOpen, setConnectModalOpen] = useState(false);
  const [modalHosts, setModalHosts] = useState<readonly ModalHostEntry[]>([]);

  const registerModalHost = useCallback((id: string, kind: ConnectModalHostKind): (() => void) => {
    setModalHosts((prev) => {
      if (prev.some((entry) => entry.id === id)) return prev;
      return [...prev, { id, kind }];
    });
    return () => {
      setModalHosts((prev) => {
        if (!prev.some((entry) => entry.id === id)) return prev;
        return prev.filter((entry) => entry.id !== id);
      });
    };
  }, []);

  const activeModalHostId = useMemo(() => {
    const explicitModal = modalHosts.find((entry) => entry.kind === "modal");
    if (explicitModal !== undefined) return explicitModal.id;
    return modalHosts[0]?.id ?? null;
  }, [modalHosts]);

  const ownedRegistryRef = useRef<MidnightWalletRegistry | null>(null);
  const registry = useMemo(() => {
    if (providedRegistry !== undefined) return providedRegistry;
    if (ownedRegistryRef.current === null) {
      ownedRegistryRef.current = new MidnightWalletRegistry(wallets ?? [], registryOptions);
    }
    return ownedRegistryRef.current;
  }, [providedRegistry]);

  useEffect(() => {
    if (!autoReconnect) return;
    void registry.reconnect(networkId).catch(() => {});
  }, [autoReconnect, registry, networkId]);

  const openConnectModal = useCallback(() => setConnectModalOpen(true), []);
  const closeConnectModal = useCallback(() => setConnectModalOpen(false), []);

  const value = useMemo<MoonproofContextValue>(
    () => ({
      networkId,
      registry,
      ...(theme !== undefined ? { theme } : {}),
      ...(branding !== undefined ? { branding } : {}),
      connectModalOpen,
      openConnectModal,
      closeConnectModal,
      setConnectModalOpen,
      activeModalHostId,
      registerModalHost,
    }),
    [
      networkId,
      registry,
      theme,
      branding,
      connectModalOpen,
      openConnectModal,
      closeConnectModal,
      activeModalHostId,
      registerModalHost,
    ],
  );

  return createElement(MoonproofContext.Provider, { value }, children);
}

/** Access the active `<MoonproofProvider>` context. */
export function useMoonproof(): MoonproofContextValue {
  const ctx = useContext(MoonproofContext);
  if (ctx === null) {
    throw new Error("useMoonproof() must be used inside a <MoonproofProvider>");
  }
  return ctx;
}
