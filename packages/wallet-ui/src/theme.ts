import { arcThemeCss } from "@barqjs/arc/theme";

export type WalletThemePresetName =
  | "midnight"
  | "default"
  | "violet"
  | "emerald"
  | "minimal";

export type WalletThemeMode = "auto" | "light" | "dark";
export type WalletRadiusPreset = "none" | "sm" | "md" | "lg" | "full" | (string & {});

export interface WalletUiTheme {
  readonly preset?: WalletThemePresetName;
  readonly mode?: WalletThemeMode;
  readonly base?: string;
  readonly accent?: string;
  readonly accentColor?: string;
  readonly accentForeground?: string;
  readonly surface?: "solid" | "glass";
  readonly radius?: WalletRadiusPreset;
  readonly density?: "compact" | "comfortable";
  readonly fontFamily?: string;
  readonly monoFontFamily?: string;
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
  readonly triggerVariant?: "pill" | "rounded" | "minimal";
  readonly showBalance?: boolean;
  readonly showAvatar?: boolean;
  readonly showNetwork?: boolean;
  readonly walletDescriptions?: Readonly<Record<string, string>>;
  readonly walletIcons?: Readonly<Record<string, string>>;
}

const RADIUS_MAP: Readonly<Record<string, string>> = {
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
    surface: "glass",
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
  default: {
    preset: "default",
    mode: "auto",
    base: "neutral",
    accent: "indigo",
    radius: "0.5rem",
    surface: "solid",
    density: "compact",
  },
  violet: {
    preset: "violet",
    mode: "auto",
    base: "zinc",
    accent: "violet",
    accentColor: "#7c3aed",
    accentForeground: "#ffffff",
    radius: "0.625rem",
    surface: "solid",
    density: "compact",
  },
  emerald: {
    preset: "emerald",
    mode: "auto",
    base: "neutral",
    accent: "emerald",
    radius: "0.5rem",
    surface: "solid",
    density: "compact",
  },
  minimal: {
    preset: "minimal",
    mode: "auto",
    base: "neutral",
    accent: "neutral",
    radius: "0.375rem",
    surface: "solid",
    density: "compact",
  },
};

export interface ResolvedWalletTheme {
  readonly mode: WalletThemeMode;
  readonly base: string;
  readonly accent: string;
  readonly accentColor?: string;
  readonly accentForeground?: string;
  readonly surface: "solid" | "glass";
  readonly radius: string;
  readonly density: "compact" | "comfortable";
  readonly fontFamily?: string;
  readonly monoFontFamily?: string;
  readonly tokens: {
    readonly light: Readonly<Record<string, string>>;
    readonly dark: Readonly<Record<string, string>>;
  };
}

export function createWalletTheme(
  input?: WalletUiTheme | WalletThemePresetName,
): ResolvedWalletTheme {
  const cfg: WalletUiTheme =
    typeof input === "string" ? { preset: input } : (input ?? { preset: "midnight" });
  const preset = WALLET_THEME_PRESETS[cfg.preset ?? "midnight"] ?? WALLET_THEME_PRESETS.midnight;
  const rawRadius = cfg.radius ?? preset.radius ?? "0.625rem";
  const radius = RADIUS_MAP[rawRadius] ?? rawRadius;

  return {
    mode: cfg.mode ?? preset.mode ?? "auto",
    base: cfg.base ?? preset.base ?? "neutral",
    accent: cfg.accent ?? preset.accent ?? "indigo",
    accentColor: cfg.accentColor ?? preset.accentColor,
    accentForeground: cfg.accentForeground ?? preset.accentForeground,
    surface: cfg.surface ?? preset.surface ?? "solid",
    radius,
    density: cfg.density ?? preset.density ?? "compact",
    fontFamily: cfg.fontFamily ?? preset.fontFamily,
    monoFontFamily: cfg.monoFontFamily ?? preset.monoFontFamily,
    tokens: {
      light: {
        ...(preset.tokens?.light ?? {}),
        ...(cfg.tokens?.light ?? {}),
      },
      dark: {
        ...(preset.tokens?.dark ?? {}),
        ...(cfg.tokens?.dark ?? {}),
      },
    },
  };
}

export function buildWalletThemeCss(
  theme: ResolvedWalletTheme,
  rootSelector = ":host, .moonproof-wallet-root",
): string {
  const extraLight: Record<string, string> = {
    "text-sm": "0.8125rem",
    "text-sm--line-height": "calc(1.125 / 0.8125)",
    ...theme.tokens.light,
  };
  const extraDark: Record<string, string> = {
    ...theme.tokens.dark,
  };

  if (theme.accentColor) {
    extraLight.primary = theme.accentColor;
    extraDark.primary = theme.accentColor;
    extraLight.ring = theme.accentColor;
    extraDark.ring = theme.accentColor;
  }
  if (theme.accentForeground) {
    extraLight["primary-foreground"] = theme.accentForeground;
    extraDark["primary-foreground"] = theme.accentForeground;
  }

  const baseCss = arcThemeCss({
    base: theme.base as never,
    accent: theme.accent as never,
    radius: theme.radius,
    tokens: {
      light: extraLight,
      dark: extraDark,
    },
  } as never);

  const fontOverride = [
    theme.fontFamily ? `--font-sans: ${theme.fontFamily};` : "",
    theme.monoFontFamily ? `--font-mono: ${theme.monoFontFamily};` : "",
  ]
    .filter(Boolean)
    .join(" ");

  const rewritten = baseCss.replace(/:root\b/g, rootSelector);
  return `${rewritten}
${rootSelector} {
  font-family: var(--font-sans, ui-sans-serif, system-ui, -apple-system, sans-serif);
  color: var(--foreground);
  box-sizing: border-box;
  ${fontOverride}
}
${rootSelector} *, ${rootSelector} *::before, ${rootSelector} *::after {
  box-sizing: border-box;
}`;
}
