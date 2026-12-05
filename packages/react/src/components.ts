import {
  type CSSProperties,
  Fragment,
  type ReactElement,
  type ReactNode,
  createElement,
  useCallback,
  useEffect,
  useRef,
} from "react";
import type {
  MidnightWalletAdapter,
  MidnightWalletAddresses,
  MidnightWalletBalances,
} from "@moonproof/wallet";
import {
  type ConnectButtonProps as WalletButtonProps,
  type ConnectDialogProps,
  type MountHandle,
  type WalletThemePresetName,
  type WalletUiBranding,
  type WalletUiTheme,
  mountConnectButton,
  mountConnectDialog,
} from "@moonproof/wallet-ui";

import { useMoonproof } from "./context.js";
import { useBalances, useWallet } from "./hooks.js";

let nextModalHostSeq = 0;

function useModalHostId(): string {
  const idRef = useRef<string | null>(null);
  if (idRef.current === null) {
    idRef.current = `mp-modal-host-${++nextModalHostSeq}`;
  }
  return idRef.current;
}

export interface ConnectModalProps {
  readonly open?: boolean;
  readonly onOpenChange?: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  readonly networkId?: string;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  readonly branding?: WalletUiBranding;
}

function ShadowConnectDialog(props: {
  readonly registry: ReturnType<typeof useMoonproof>["registry"];
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: ((walletId: string) => void) | undefined;
  readonly theme?: WalletUiTheme | WalletThemePresetName | undefined;
  readonly branding?: WalletUiBranding | undefined;
}): ReactElement {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const handleRef = useRef<MountHandle<ConnectDialogProps> | null>(null);

  useEffect(() => {
    const el = hostRef.current;
    if (el === null) return;
    const handle = mountConnectDialog(el, {
      registry: props.registry,
      networkId: props.networkId,
      open: props.open,
      onOpenChange: props.onOpenChange,
      ...(props.onConnected !== undefined ? { onConnected: props.onConnected } : {}),
      ...(props.branding !== undefined ? { branding: props.branding } : {}),
      ...(props.theme !== undefined ? { theme: props.theme } : {}),
    });
    handleRef.current = handle;
    return () => {
      handle();
      handleRef.current = null;
    };
  }, [props.registry]);

  useEffect(() => {
    handleRef.current?.update({
      networkId: props.networkId,
      open: props.open,
      onOpenChange: props.onOpenChange,
      ...(props.onConnected !== undefined ? { onConnected: props.onConnected } : {}),
      ...(props.branding !== undefined ? { branding: props.branding } : {}),
      ...(props.theme !== undefined ? { theme: props.theme } : {}),
    });
  }, [
    props.networkId,
    props.open,
    props.onOpenChange,
    props.onConnected,
    props.branding,
    props.theme,
  ]);

  return createElement("div", { ref: hostRef, style: { display: "contents" } });
}

/**
 * Declarative React wrapper around `@moonproof/wallet-ui`'s Shadow DOM
 * `ConnectDialog`.
 *
 * When rendered uncontrolled (`open` omitted), claims primary modal ownership
 * inside `<MoonproofProvider>` so any sibling `<ConnectButton>` instances do
 * not mount duplicate stacked modals.
 */
export function ConnectModal(props: ConnectModalProps): ReactElement {
  const {
    registry,
    networkId: ctxNetworkId,
    theme: ctxTheme,
    branding: ctxBranding,
    connectModalOpen,
    setConnectModalOpen,
    activeModalHostId,
    registerModalHost,
  } = useMoonproof();
  const hostId = useModalHostId();
  const isControlled = props.open !== undefined;

  useEffect(() => {
    if (isControlled) return;
    return registerModalHost(hostId, "modal");
  }, [isControlled, hostId, registerModalHost]);

  const networkId = props.networkId ?? ctxNetworkId;
  const theme = props.theme ?? ctxTheme;
  const branding = props.branding ?? ctxBranding;
  const isOpen =
    props.open !== undefined ? props.open : activeModalHostId === hostId && connectModalOpen;
  const onOpenChange = props.onOpenChange ?? setConnectModalOpen;

  return createElement(ShadowConnectDialog, {
    registry,
    networkId,
    open: isOpen,
    onOpenChange,
    onConnected: props.onConnected,
    theme,
    branding,
  });
}

export interface ConnectButtonRenderProps {
  readonly wallet: MidnightWalletAdapter | null;
  readonly addresses: MidnightWalletAddresses | null;
  readonly address: string | null;
  readonly balances: MidnightWalletBalances | null;
  readonly formattedNight: string;
  readonly formattedDust: string;
  readonly isConnected: boolean;
  readonly isConnecting: boolean;
  readonly connectModalOpen: boolean;
  readonly openConnectModal: () => void;
  readonly closeConnectModal: () => void;
  readonly disconnect: () => Promise<void>;
}

export interface ConnectButtonProps {
  readonly networkId?: string;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  readonly branding?: WalletUiBranding;
  readonly className?: string;
  readonly style?: CSSProperties;
  /** Optional render-prop escape hatch for building a custom button while using `<ConnectModal>`. */
  readonly children?: (state: ConnectButtonRenderProps) => ReactNode;
}

/**
 * Drop-in Midnight wallet connect & connected-account button.
 *
 * - Without `children`: renders `@moonproof/wallet-ui`'s themed Shadow DOM
 *   `ConnectButton` + `ConnectDialog` with live NIGHT/DUST balances and
 *   Midnight Bech32m addresses.
 * - With a `children` render prop: lets you render any custom React button
 *   while calling `openConnectModal()` to open the wallet picker.
 */
export function ConnectButton(props: ConnectButtonProps): ReactElement {
  const {
    registry,
    networkId: ctxNetworkId,
    theme: ctxTheme,
    branding: ctxBranding,
    connectModalOpen,
    setConnectModalOpen,
    activeModalHostId,
    registerModalHost,
  } = useMoonproof();
  const { wallet, addresses, address, isConnected, isConnecting, disconnect } = useWallet();
  const { balances, formattedNight, formattedDust } = useBalances();
  const hostId = useModalHostId();
  const isControlled = props.connectOpen !== undefined;

  useEffect(() => {
    if (isControlled) return;
    return registerModalHost(hostId, "button");
  }, [isControlled, hostId, registerModalHost]);

  const networkId = props.networkId ?? ctxNetworkId;
  const theme = props.theme ?? ctxTheme;
  const branding = props.branding ?? ctxBranding;
  const logicalOpen = props.connectOpen !== undefined ? props.connectOpen : connectModalOpen;
  const ownsModal = isControlled || activeModalHostId === hostId;
  const modalOpen =
    props.connectOpen !== undefined
      ? props.connectOpen
      : activeModalHostId === hostId && connectModalOpen;
  const { onConnectOpenChange } = props;
  const setOpen = useCallback(
    (next: boolean): void => {
      if (!isControlled) setConnectModalOpen(next);
      onConnectOpenChange?.(next);
    },
    [isControlled, setConnectModalOpen, onConnectOpenChange],
  );

  if (typeof props.children === "function") {
    return createElement(
      Fragment,
      null,
      props.children({
        wallet,
        addresses,
        address,
        balances,
        formattedNight,
        formattedDust,
        isConnected,
        isConnecting,
        connectModalOpen: logicalOpen,
        openConnectModal: () => setOpen(true),
        closeConnectModal: () => setOpen(false),
        disconnect,
      }),
      ownsModal
        ? createElement(ShadowConnectDialog, {
            registry,
            networkId,
            open: modalOpen,
            onOpenChange: setOpen,
            theme,
            branding,
          })
        : null,
    );
  }

  return createElement(ShadowConnectButton, {
    registry,
    networkId,
    connectOpen: modalOpen,
    onConnectOpenChange: setOpen,
    theme,
    branding,
    className: props.className,
    style: props.style,
  });
}

function ShadowConnectButton(props: {
  readonly registry: ReturnType<typeof useMoonproof>["registry"];
  readonly networkId: string;
  readonly connectOpen: boolean;
  readonly onConnectOpenChange: (open: boolean) => void;
  readonly theme?: WalletUiTheme | WalletThemePresetName | undefined;
  readonly branding?: WalletUiBranding | undefined;
  readonly className?: string | undefined;
  readonly style?: CSSProperties | undefined;
}): ReactElement {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const handleRef = useRef<MountHandle<WalletButtonProps> | null>(null);

  useEffect(() => {
    const el = hostRef.current;
    if (el === null) return;
    const handle = mountConnectButton(el, {
      registry: props.registry,
      networkId: props.networkId,
      connectOpen: props.connectOpen,
      onConnectOpenChange: props.onConnectOpenChange,
      ...(props.branding !== undefined ? { branding: props.branding } : {}),
      ...(props.theme !== undefined ? { theme: props.theme } : {}),
    });
    handleRef.current = handle;
    return () => {
      handle();
      handleRef.current = null;
    };
  }, [props.registry]);

  useEffect(() => {
    handleRef.current?.update({
      networkId: props.networkId,
      connectOpen: props.connectOpen,
      onConnectOpenChange: props.onConnectOpenChange,
      ...(props.branding !== undefined ? { branding: props.branding } : {}),
      ...(props.theme !== undefined ? { theme: props.theme } : {}),
    });
  }, [
    props.networkId,
    props.connectOpen,
    props.onConnectOpenChange,
    props.branding,
    props.theme,
  ]);

  return createElement("div", {
    ref: hostRef,
    className: props.className,
    style: { display: "inline-flex", ...props.style },
  });
}
