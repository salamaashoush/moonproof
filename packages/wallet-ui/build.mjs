// Builds `@moonproof/wallet-ui` framework-agnostic Shadow DOM bundle into
// `packages/wallet-ui/dist` so React, Next.js, Vite, and Vanilla Midnight dApps
// can import `@moonproof/wallet-ui` without needing a Barq compiler. The
// directory holds `elements.js` and the chunks it shares or loads on demand
// (the phone sheet, the QR code), which sit beside it.

import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../..");
const playgroundNodeModules = join(repoRoot, "playground", "node_modules");

const { build } = await import(
  pathToFileURL(join(playgroundNodeModules, "vite", "dist", "node", "index.js")).href
);
const barqMod = await import(
  pathToFileURL(join(playgroundNodeModules, "@barqjs", "vite", "dist", "index.js")).href
);
const barq = barqMod.default ?? barqMod.barq;

const dist = join(here, "dist");
rmSync(dist, { recursive: true, force: true });

const playgroundImporter = join(repoRoot, "playground", "src", "main.tsx");

function resolveFromPlayground() {
  return {
    name: "moonproof-wallet-ui:resolve-from-playground",
    enforce: "pre",
    async resolveId(source, importer, opts) {
      if (!importer || source.startsWith(".") || source.startsWith("/") || source.startsWith("\0")) {
        return null;
      }
      if (source === "@moonproof/wallet" || source === "@moonproof/sdk" || source === "@moonproof/sdk/wallet") {
        return null;
      }
      if (source.startsWith("@barqjs/")) {
        return this.resolve(source, playgroundImporter, { ...opts, skipSelf: true });
      }
      const direct = await this.resolve(source, importer, { ...opts, skipSelf: true });
      if (direct && !direct.id.includes("__vite-optional-peer-dep:")) return direct;
      return this.resolve(source, playgroundImporter, { ...opts, skipSelf: true });
    },
  };
}

await build({
  configFile: false,
  root: join(repoRoot, "playground"),
  // The playground's `public/` holds its Linux images, which are not the package's.
  publicDir: false,
  plugins: [barq(), resolveFromPlayground()],
  build: {
    outDir: dist,
    emptyOutDir: true,
    target: "es2022",
    minify: true,
    cssCodeSplit: false,
    lib: {
      entry: join(here, "src", "elements.ts"),
      formats: ["es"],
      fileName: () => "elements.js",
      cssFileName: "styles",
    },
    rollupOptions: {
      external: ["@moonproof/wallet", "@moonproof/sdk", "@moonproof/sdk/wallet"],
    },
  },
});

// The compiled stylesheet becomes the `__MOONPROOF_WALLET_UI_CSS__` constant
// `island.ts` reads, so the bundle styles its own shadow roots. Declared once
// rather than substituted: each substitution would carry the whole sheet again.
const compiledCss = readFileSync(join(dist, "styles.css"), "utf8");
const elementsPath = join(dist, "elements.js");
const elementsJs = readFileSync(elementsPath, "utf8");
writeFileSync(
  elementsPath,
  `const __MOONPROOF_WALLET_UI_CSS__ = ${JSON.stringify(compiledCss)};\n${elementsJs}`,
);

const dts = `import type { MidnightWalletRegistry } from "@moonproof/wallet";

export type MountHandle<P> = (() => void) & {
  update(next: Partial<P>): void;
};

export type WalletThemePresetName = "midnight" | "default" | "violet" | "emerald" | "minimal";
export type WalletThemeMode = "auto" | "light" | "dark";
export type WalletRadiusPreset = "none" | "sm" | "md" | "lg" | "full" | (string & {});
export type WalletBase = "neutral" | "zinc";
export type WalletAccent = "indigo" | "violet" | "emerald" | "neutral";

export interface WalletUiTheme {
  readonly preset?: WalletThemePresetName;
  readonly mode?: WalletThemeMode;
  readonly base?: WalletBase;
  readonly accent?: WalletAccent;
  readonly accentColor?: string;
  readonly accentForeground?: string;
  readonly radius?: WalletRadiusPreset;
  readonly density?: "compact" | "comfortable";
  readonly fontFamily?: string;
  readonly monoFontFamily?: string;
  readonly numericFontFamily?: string;
  readonly tokens?: {
    readonly light?: Readonly<Record<string, string>>;
    readonly dark?: Readonly<Record<string, string>>;
  };
}

export type ResolvedWalletTheme = WalletUiTheme &
  Required<Pick<WalletUiTheme, "preset" | "mode" | "base" | "accent" | "radius" | "density">>;

export interface WalletUiBranding {
  readonly appName?: string;
  readonly appIcon?: string;
  readonly title?: string;
  readonly description?: string;
  readonly connectLabel?: string;
  readonly disclaimer?: string;
  readonly learnMoreUrl?: string;
  readonly showBalance?: boolean;
  readonly showNetwork?: boolean;
  readonly walletDescriptions?: Readonly<Record<string, string>>;
  readonly walletIcons?: Readonly<Record<string, string>>;
}

export interface ConnectDialogProps {
  readonly registry: MidnightWalletRegistry;
  readonly networkId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly onConnected?: (walletId: string) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

export interface ConnectButtonProps {
  readonly registry: MidnightWalletRegistry;
  readonly networkId: string;
  readonly connectOpen?: boolean;
  readonly onConnectOpenChange?: (open: boolean) => void;
  readonly branding?: WalletUiBranding;
  readonly theme?: WalletUiTheme | WalletThemePresetName;
}

export declare const WALLET_THEME_PRESETS: Readonly<Record<WalletThemePresetName, WalletUiTheme>>;
export declare function createWalletTheme(input?: WalletUiTheme | WalletThemePresetName): ResolvedWalletTheme;
export declare function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): MountHandle<ConnectDialogProps>;
export declare function mountConnectButton(
  container: HTMLElement | undefined,
  props: ConnectButtonProps,
): MountHandle<ConnectButtonProps>;
/** Registers \`<moonproof-connect-button>\` and \`<moonproof-connect-dialog>\`, which take their props through \`props\`. */
export declare function registerWalletElements(): void;
export declare function ConnectDialog(props: ConnectDialogProps): any;
export declare function ConnectButton(props: ConnectButtonProps): any;
`;

writeFileSync(join(dist, "elements.d.ts"), dts);
console.log("Built @moonproof/wallet-ui into packages/wallet-ui/dist");
