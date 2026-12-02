import { render } from "@barqjs/web";

import { App } from "./App.tsx";
import { disposePreviewBundler } from "./preview/bundler.ts";

declare global {
  interface Window {
    __MOONPROOF_PLAYGROUND_DISPOSE__?: () => void;
  }
}

// Always tear down any previous mount before mounting again (HMR or re-entry)
// so Web Workers and WASM linear memories (simulator, LSP, esbuild-wasm) never accumulate.
window.__MOONPROOF_PLAYGROUND_DISPOSE__?.();
window.__MOONPROOF_PLAYGROUND_DISPOSE__ = undefined;

const root = document.getElementById("app");
if (root === null) throw new Error("no #app in index.html");

root.replaceChildren();
document.getElementById("boot-skeleton-style")?.remove();
document.documentElement.classList.remove("boot-dark");

const disposeApp = render(() => <App />, root);

let disposed = false;
function teardown(): void {
  if (disposed) return;
  disposed = true;
  window.removeEventListener("pagehide", teardown);
  if (window.__MOONPROOF_PLAYGROUND_DISPOSE__ === teardown) {
    window.__MOONPROOF_PLAYGROUND_DISPOSE__ = undefined;
  }
  try {
    disposeApp();
  } catch {
    // Ensure remaining teardown steps still run.
  }
  try {
    disposePreviewBundler();
  } catch {
    // Ignore bundler cleanup errors.
  }
  root?.replaceChildren();
}

window.__MOONPROOF_PLAYGROUND_DISPOSE__ = teardown;
window.addEventListener("pagehide", teardown, { once: true });

if (import.meta.hot) {
  import.meta.hot.dispose(teardown);
}
