/**
 * Framework-agnostic entry point for `@moonproof/wallet-ui`: bundles the Shadow
 * DOM mounters (`mountConnectButton`, `mountConnectDialog`), the custom
 * elements and the theme helpers, so React, Next.js, Vue, Svelte, or plain
 * HTML apps can use them without a Barq compiler.
 */
export type { ConnectButtonProps } from "./connect-button.tsx";
export type { ConnectDialogProps } from "./connect-dialog.tsx";
export {
  type MountHandle,
  mountConnectButton,
  mountConnectDialog,
  registerWalletElements,
} from "./mount.tsx";
export {
  WALLET_THEME_PRESETS,
  createWalletTheme,
  type ResolvedWalletTheme,
  type WalletAccent,
  type WalletBase,
  type WalletRadiusPreset,
  type WalletThemeMode,
  type WalletThemePresetName,
  type WalletUiBranding,
  type WalletUiTheme,
} from "./theme.ts";
