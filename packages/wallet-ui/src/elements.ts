/**
 * Framework-agnostic entry point for `@moonproof/wallet-ui`: bundles the Shadow
 * DOM mounters (`mountConnectDialog`, `mountAccountPicker`) and theme helpers
 * so React, Next.js, Vue, Svelte, or plain HTML apps can use them without a
 * Barq compiler.
 */
export type { AccountPickerProps } from "./account-picker.tsx";
export type { ConnectDialogProps } from "./connect-dialog.tsx";
export {
  type MountHandle,
  mountAccountPicker,
  mountConnectDialog,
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
