export type WalletThemePresetName =
  | "midnight"
  | "default"
  | "violet"
  | "emerald"
  | "minimal";

export type WalletThemeMode = "auto" | "light" | "dark";
export type WalletRadiusPreset = "none" | "sm" | "md" | "lg" | "full" | (string & {});
export type WalletBase = "neutral" | "zinc";
export type WalletAccent = "indigo" | "violet" | "emerald" | "neutral";

/**
 * A preset name's starting point with overrides. The palettes are the few
 * the presets name, so a page carries no others.
 */
export interface WalletUiTheme {
  readonly preset?: WalletThemePresetName;
  /** Light, dark, or `"auto"` to follow the page and the system. */
  readonly mode?: WalletThemeMode;
  readonly base?: WalletBase;
  readonly accent?: WalletAccent;
  /** Any CSS colour, over `accent`. */
  readonly accentColor?: string;
  readonly accentForeground?: string;
  readonly radius?: WalletRadiusPreset;
  readonly density?: "compact" | "comfortable";
  readonly fontFamily?: string;
  readonly monoFontFamily?: string;
  /** Design tokens by name, without the leading `--`. */
  readonly tokens?: {
    readonly light?: Readonly<Record<string, string>>;
    readonly dark?: Readonly<Record<string, string>>;
  };
}

export interface WalletUiBranding {
  readonly appName?: string;
  readonly appIcon?: string;
  readonly title?: string;
  readonly description?: string;
  readonly connectLabel?: string;
  readonly disclaimer?: string;
  readonly learnMoreUrl?: string;
  /** The NIGHT balance beside the account's name. @default true */
  readonly showBalance?: boolean;
  /** The network in the connect dialog's description. @default true */
  readonly showNetwork?: boolean;
  readonly walletDescriptions?: Readonly<Record<string, string>>;
  readonly walletIcons?: Readonly<Record<string, string>>;
}

const RADIUS: Readonly<Record<string, string>> = {
  none: "0rem",
  sm: "0.25rem",
  md: "0.5rem",
  lg: "0.75rem",
  full: "1rem",
};

export const WALLET_THEME_PRESETS: Readonly<Record<WalletThemePresetName, WalletUiTheme>> = {
  midnight: {
    preset: "midnight",
    mode: "dark",
    base: "neutral",
    accent: "indigo",
    accentColor: "#6366f1",
    accentForeground: "#ffffff",
    radius: "0.625rem",
    density: "compact",
    tokens: {
      dark: {
        background: "#0a0c14",
        popover: "#101320",
        card: "#101320",
        border: "#22273a",
        muted: "#161a2b",
        secondary: "#161a2b",
        accent: "#1d2238",
      },
    },
  },
  default: { preset: "default", mode: "auto", base: "neutral", accent: "indigo", radius: "0.5rem", density: "compact" },
  violet: {
    preset: "violet",
    mode: "auto",
    base: "zinc",
    accent: "violet",
    accentColor: "#7c3aed",
    accentForeground: "#ffffff",
    radius: "0.625rem",
    density: "compact",
  },
  emerald: { preset: "emerald", mode: "auto", base: "neutral", accent: "emerald", radius: "0.5rem", density: "compact" },
  minimal: { preset: "minimal", mode: "auto", base: "neutral", accent: "neutral", radius: "0.375rem", density: "compact" },
};

export type ResolvedWalletTheme = WalletUiTheme &
  Required<Pick<WalletUiTheme, "preset" | "mode" | "base" | "accent" | "radius" | "density">>;

/** A preset name or a partial theme, resolved over its preset into a whole theme. */
export function createWalletTheme(input?: WalletUiTheme | WalletThemePresetName): ResolvedWalletTheme {
  const partial = typeof input === "string" ? WALLET_THEME_PRESETS[input] : (input ?? {});
  const preset = WALLET_THEME_PRESETS[partial.preset ?? "midnight"];
  const radius = partial.radius ?? preset.radius ?? "0.625rem";
  return {
    ...preset,
    ...partial,
    preset: partial.preset ?? "midnight",
    mode: partial.mode ?? preset.mode ?? "auto",
    base: partial.base ?? preset.base ?? "neutral",
    accent: partial.accent ?? preset.accent ?? "indigo",
    radius: RADIUS[radius] ?? radius,
    density: partial.density ?? preset.density ?? "compact",
    tokens: {
      light: { ...preset.tokens?.light, ...partial.tokens?.light },
      dark: { ...preset.tokens?.dark, ...partial.tokens?.dark },
    },
  };
}
