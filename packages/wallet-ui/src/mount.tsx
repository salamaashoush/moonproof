import { type IslandHandle, mountIsland } from "@barqjs/arc";

import { AccountPicker, type AccountPickerProps } from "./account-picker.tsx";
import { ConnectDialog, type ConnectDialogProps } from "./connect-dialog.tsx";
import { walletIsland } from "./island.ts";

export type MountHandle<P> = IslandHandle<P>;

/** Mounts the Midnight wallet connect dialog inside an isolated shadow root. */
export function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): MountHandle<ConnectDialogProps> {
  return mountIsland(
    container,
    props,
    (p) => (
      <ConnectDialog
        registry={p().registry}
        networkId={p().networkId}
        open={p().open}
        onOpenChange={p().onOpenChange}
        onConnected={p().onConnected}
        branding={p().branding}
        theme={p().theme}
      />
    ),
    walletIsland<ConnectDialogProps>(),
  );
}

/** Mounts the Midnight wallet connect button and connected account picker inside an isolated shadow root. */
export function mountAccountPicker(
  container: HTMLElement | undefined,
  props: AccountPickerProps,
): MountHandle<AccountPickerProps> {
  return mountIsland(
    container,
    props,
    (p) => (
      <AccountPicker
        registry={p().registry}
        networkId={p().networkId}
        connectOpen={p().connectOpen}
        onConnectOpenChange={p().onConnectOpenChange}
        branding={p().branding}
        theme={p().theme}
      />
    ),
    // `trigger` is the button either way: Connect before a wallet is, the account after.
    walletIsland<AccountPickerProps>({
      trigger: '[data-slot="wallet-account"], [data-slot="wallet-connect"]',
      popover: '[data-slot="wallet-account-content"]',
    }),
  );
}
