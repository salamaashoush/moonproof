import { type IslandOptions, emeraldTheme, indigoTheme, neutralTheme, violetTheme, zincTheme } from "@barqjs/arc";
import { type WalletTheme, walletIsland as kitIsland } from "@barqjs/arc-wallet";

import { type WalletThemePresetName, type WalletUiTheme, createWalletTheme } from "./theme.ts";

declare const __MOONPROOF_WALLET_UI_CSS__: string | undefined;

const BASES = { neutral: neutralTheme, zinc: zincTheme } as const;
const ACCENTS = { indigo: indigoTheme, emerald: emeraldTheme, violet: violetTheme, neutral: undefined } as const;

/** A preset's names as the palettes they stand for. */
export function walletTheme(input: WalletUiTheme | WalletThemePresetName | undefined): WalletTheme {
  const { base, accent, preset: _, ...rest } = createWalletTheme(input);
  const palette = ACCENTS[accent];
  return { ...rest, base: BASES[base], ...(palette === undefined ? {} : { accent: palette }) };
}

/** What a mounted part's props carry for its island. */
export interface Themed {
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

/**
 * The package's own build declares `__MOONPROOF_WALLET_UI_CSS__` as its
 * compiled stylesheet, for pages without barq's styles; under a barq page it
 * is undeclared and the island mirrors the page's styles.
 */
export function walletIsland<P extends Themed>(): IslandOptions<P> {
  return kitIsland<P>({
    ...(typeof __MOONPROOF_WALLET_UI_CSS__ === "string" ? { styles: __MOONPROOF_WALLET_UI_CSS__ } : {}),
    theme: (props) => walletTheme(props.theme),
  });
}
