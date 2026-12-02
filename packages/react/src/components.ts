import {
  type CSSProperties,
  Fragment,
  type ReactElement,
  type ReactNode,
  createElement,
  useEffect,
  useRef,
} from "react";
import type {
  MidnightWalletAdapter,
  MidnightWalletAddresses,
  MidnightWalletBalances,
} from "@moonproof/wallet";
import {
  type AccountPickerProps,
  type ConnectDialogProps,
  type MountHandle,
  type WalletThemePresetName,
  type WalletUiBranding,
  type WalletUiTheme,
  mountAccountPicker,
  mountConnectDialog,
} from "@moonproof/wallet-ui";

import { useMoonproof } from "./context.js";
import { useBalances, useWallet } from "./hooks.js";

export interface ConnectModalProps {
  readonly open?: boolean;
  readonly onOpenChange?: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  readonly networkId?: string;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
  readonly branding?: WalletUiBranding;
}

/**
 * Declarative React wrapper around `@moonproof/wallet-ui`'s Shadow DOM
 * `ConnectDialog`.
 */
export function ConnectModal(props: ConnectModalProps): ReactElement {
  const {
    registry,
    networkId: ctxNetworkId,
    theme: ctxTheme,
    branding: ctxBranding,
    connectModalOpen,
    setConnectModalOpen,
  } = useMoonproof();
  const hostRef = useRef<HTMLDivElement | null>(null);
  const handleRef = useRef<MountHandle<ConnectDialogProps> | null>(null);

  const networkId = props.networkId ?? ctxNetworkId;
  const theme = props.theme ?? ctxTheme;
  const branding = props.branding ?? ctxBranding;
  const isOpen = props.open ?? connectModalOpen;
  const onOpenChange = props.onOpenChange ?? setConnectModalOpen;

  useEffect(() => {
    const el = hostRef.current;
    if (el === null) return;
    const handle = mountConnectDialog(el, {
      registry,
      networkId,
      open: isOpen,
      onOpenChange,
      ...(props.onConnected !== undefined ? { onConnected: props.onConnected } : {}),
      ...(branding !== undefined ? { branding } : {}),
      ...(theme !== undefined ? { theme } : {}),
    });
    handleRef.current = handle;
    return () => {
      handle();
      handleRef.current = null;
    };
  }, [registry]);

  useEffect(() => {
    handleRef.current?.update({
      networkId,
      open: isOpen,
      onOpenChange,
      ...(props.onConnected !== undefined ? { onConnected: props.onConnected } : {}),
      ...(branding !== undefined ? { branding } : {}),
      ...(theme !== undefined ? { theme } : {}),
    });
  }, [networkId, isOpen, onOpenChange, props.onConnected, branding, theme]);

  return createElement("div", { ref: hostRef, style: { display: "contents" } });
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
 *   `AccountPicker` + `ConnectDialog` with live NIGHT/DUST balances and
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
  } = useMoonproof();
  const { wallet, addresses, address, isConnected, isConnecting, disconnect } = useWallet();
  const { balances, formattedNight, formattedDust } = useBalances();

  const networkId = props.networkId ?? ctxNetworkId;
  const theme = props.theme ?? ctxTheme;
  const branding = props.branding ?? ctxBranding;
  const isOpen = props.connectOpen ?? connectModalOpen;
  const setOpen = (next: boolean): void => {
    setConnectModalOpen(next);
    props.onConnectOpenChange?.(next);
  };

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
        connectModalOpen: isOpen,
        openConnectModal: () => setOpen(true),
        closeConnectModal: () => setOpen(false),
        disconnect,
      }),
      createElement(ConnectModal, {
        open: isOpen,
        onOpenChange: setOpen,
        networkId,
        ...(theme !== undefined ? { theme } : {}),
        ...(branding !== undefined ? { branding } : {}),
      }),
    );
  }

  return createElement(ShadowAccountPicker, {
    registry,
    networkId,
    connectOpen: isOpen,
    onConnectOpenChange: setOpen,
    theme,
    branding,
    className: props.className,
    style: props.style,
  });
}

function ShadowAccountPicker(props: {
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
  const handleRef = useRef<MountHandle<AccountPickerProps> | null>(null);

  useEffect(() => {
    const el = hostRef.current;
    if (el === null) return;
    const handle = mountAccountPicker(el, {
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
