import { ArcProvider } from "@barqjs/arc";
import { withPortalTarget } from "@barqjs/aria/overlays";
import { type Child, createEffect, createSignal } from "@barqjs/core";
import { mirrorDocumentStyles } from "@barqjs/css";
import { render } from "@barqjs/web";

import { AccountPicker, type AccountPickerProps } from "./account-picker.tsx";
import { ConnectDialog, type ConnectDialogProps } from "./connect-dialog.tsx";
import {
  type WalletThemeMode,
  type WalletThemePresetName,
  type WalletUiTheme,
  buildWalletThemeCss,
  createWalletTheme,
} from "./theme.ts";

export type MountHandle<P> = (() => void) & {
  update(next: Partial<P>): void;
};

type ThemeInput = WalletUiTheme | WalletThemePresetName | undefined;

function detectDark(doc: Document, win: Window | null): boolean {
  const el = doc.documentElement;
  if (el.classList.contains("dark") || el.dataset.theme === "dark") return true;
  if (el.classList.contains("light") || el.dataset.theme === "light") return false;
  return win?.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
}

function syncDarkMode(
  shell: HTMLElement,
  doc: Document,
  getMode: () => WalletThemeMode,
): { apply: () => void; stop: () => void } {
  const win = doc.defaultView;
  const apply = (): void => {
    const mode = getMode();
    const isDark = mode === "dark" ? true : mode === "light" ? false : detectDark(doc, win);
    shell.classList.toggle("dark", isDark);
  };
  apply();

  const cleanups: (() => void)[] = [];
  if (typeof MutationObserver !== "undefined") {
    const observer = new MutationObserver(apply);
    observer.observe(doc.documentElement, {
      attributes: true,
      attributeFilter: ["class", "data-theme"],
    });
    cleanups.push(() => observer.disconnect());
  }
  const mq = win?.matchMedia?.("(prefers-color-scheme: dark)");
  if (mq !== undefined) {
    mq.addEventListener("change", apply);
    cleanups.push(() => mq.removeEventListener("change", apply));
  }
  return {
    apply,
    stop: () => {
      for (const stop of cleanups) stop();
    },
  };
}

function mountInShadow<P extends { readonly theme?: ThemeInput }>(
  container: HTMLElement | undefined,
  initialProps: P,
  content: (props: () => P) => Child,
): MountHandle<P> {
  const created = container === undefined;
  const host = container ?? document.createElement("div");
  const doc = host.ownerDocument;
  if (created) doc.body.append(host);

  const root = host.shadowRoot ?? host.attachShadow({ mode: "open" });

  const bundledCss = (globalThis as { __MOONPROOF_WALLET_UI_CSS__?: string })
    .__MOONPROOF_WALLET_UI_CSS__;
  let bundledStyleEl: HTMLStyleElement | undefined;
  let stopMirror: (() => void) | undefined;

  if (typeof bundledCss === "string" && bundledCss.length > 0) {
    bundledStyleEl = doc.createElement("style");
    bundledStyleEl.dataset.moonproofWalletUi = "styles";
    bundledStyleEl.textContent = bundledCss;
    root.append(bundledStyleEl);
  } else {
    stopMirror = mirrorDocumentStyles(root);
  }

  const themeStyleEl = doc.createElement("style");
  themeStyleEl.dataset.moonproofWalletUi = "theme";
  root.append(themeStyleEl);

  const shell = doc.createElement("div");
  shell.className = "moonproof-wallet-root";

  const view = doc.createElement("div");
  view.style.display = "contents";
  const overlays = doc.createElement("div");
  shell.append(view, overlays);
  root.append(shell);

  const [props, setProps] = createSignal<P>(initialProps);

  let currentMode: WalletThemeMode = "dark";
  const darkSync = syncDarkMode(shell, doc, () => currentMode);

  function applyTheme(input: ThemeInput): void {
    const resolved = createWalletTheme(input);
    currentMode = resolved.mode;
    shell.dataset.density = resolved.density;
    shell.dataset.surface = resolved.surface;
    themeStyleEl.textContent = buildWalletThemeCss(resolved, ":host, .moonproof-wallet-root");
    darkSync.apply();
  }

  applyTheme(initialProps.theme);

  const dispose = render(
    () => {
      createEffect(
        () => props().theme,
        (nextTheme) => applyTheme(nextTheme),
      );
      return withPortalTarget(
        () => overlays,
        () => <ArcProvider colorScheme={false}>{content(props)}</ArcProvider>,
      ) as never;
    },
    view,
  );

  const unmount = (() => {
    dispose();
    darkSync.stop();
    stopMirror?.();
    bundledStyleEl?.remove();
    themeStyleEl.remove();
    shell.remove();
    if (created) host.remove();
  }) as MountHandle<P>;

  unmount.update = (next: Partial<P>): void => {
    setProps((prev) => ({ ...prev, ...next }));
  };

  return unmount;
}

/** Mounts the Midnight wallet connect modal inside an isolated shadow root. */
export function mountConnectDialog(
  container: HTMLElement | undefined,
  props: ConnectDialogProps,
): MountHandle<ConnectDialogProps> {
  return mountInShadow(container, props, (p) => (
    <ConnectDialog
      registry={p().registry}
      networkId={p().networkId}
      open={p().open}
      onOpenChange={p().onOpenChange}
      onConnected={p().onConnected}
      branding={p().branding}
      theme={p().theme}
    />
  ));
}

/** Mounts the Midnight wallet connect button & connected account popover inside an isolated shadow root. */
export function mountAccountPicker(
  container: HTMLElement | undefined,
  props: AccountPickerProps,
): MountHandle<AccountPickerProps> {
  return mountInShadow(container, props, (p) => (
    <AccountPicker
      registry={p().registry}
      networkId={p().networkId}
      connectOpen={p().connectOpen}
      onConnectOpenChange={p().onConnectOpenChange}
      branding={p().branding}
      theme={p().theme}
    />
  ));
}
