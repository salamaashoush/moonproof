/**
 * Built-in Monaco language services (TypeScript, JavaScript, JSON, CSS, HTML),
 * backed by `@barqjs/arc-monaco`'s incremental `createTypeScriptService`.
 *
 * Supplies Vite-bundled Monaco worker entrypoints, workspace `@moonproof/*` +
 * React + Vite `.d.ts` libraries from `virtual:moonproof/type-libs`, and the
 * `moonproof`/`moonproof/test` path overlay derived from `tsconfig.json`, while
 * returning `TypeScriptService` so `preview.onDeclarations` can stream unpacked
 * npm `.d.ts` declarations directly into Monaco IntelliSense.
 */
import { type TypeScriptService, createTypeScriptService, parseJsonc } from "@barqjs/arc-monaco";
import type { VirtualFs } from "@barqjs/arc-workbench";
import * as monaco from "monaco-editor";

import { ROOT_URI } from "./workspace.ts";

// Each `new Worker(new URL(…, import.meta.url))` is written out whole so Vite
// emits dedicated worker bundles rather than plain asset URLs.
function workerFor(label: string): Worker {
  switch (label) {
    case "typescript":
    case "javascript":
      return new Worker(new URL("../worker/typescript.worker.ts", import.meta.url), { type: "module" });
    case "json":
      return new Worker(new URL("../worker/json.worker.ts", import.meta.url), { type: "module" });
    case "css":
    case "scss":
    case "less":
      return new Worker(new URL("../worker/css.worker.ts", import.meta.url), { type: "module" });
    case "html":
    case "handlebars":
    case "razor":
      return new Worker(new URL("../worker/html.worker.ts", import.meta.url), { type: "module" });
    default:
      return new Worker(new URL("../worker/editor.worker.ts", import.meta.url), { type: "module" });
  }
}

/**
 * The `moonproof` and `moonproof/test` declarations where the project's
 * tsconfig maps them, copied from `@moonproof/node`'s as `moonproof build`
 * copies them from the one a project installed: the playground's
 * declarations are that installed package.
 */
const MODULE_FILES = ["index.d.ts", "indexer.d.ts", "moonproof.d.ts", "test.d.ts"];

export function moduleDeclarations(
  tsconfig: string | undefined,
  declarations: Readonly<Record<string, string>>,
): Record<string, string> {
  let paths: Record<string, unknown> = {};
  try {
    paths =
      (parseJsonc(tsconfig ?? "{}") as { compilerOptions?: { paths?: Record<string, unknown> } } | null)
        ?.compilerOptions?.paths ?? {};
  } catch {
    return {};
  }
  const target = (paths["moonproof/test"] as unknown[] | undefined)?.[0];
  if (typeof target !== "string" || !target.includes("/")) return {};
  const cleaned = target.replace(/^\.\//, "");
  const folder = cleaned.slice(0, cleaned.lastIndexOf("/"));
  const out: Record<string, string> = {};
  for (const file of MODULE_FILES) {
    const text = declarations[`node_modules/@moonproof/node/${file}`];
    if (text !== undefined) out[`${folder}/${file}`] = text;
  }
  return out;
}

/**
 * Serves TypeScript, JavaScript, and JSON language intelligence over `fs`
 * using `@barqjs/arc-monaco`'s incremental TypeScript service.
 */
export function serveTypeScript(fs: VirtualFs): TypeScriptService {
  const service = createTypeScriptService({
    monaco,
    fs,
    rootUri: ROOT_URI,
    workerFor,
    // Only what an editor shows is checked: a read-only view's model can be
    // gone before the worker answers for it.
    onlyVisible: true,
  });

  let baseDeclarations: Readonly<Record<string, string>> = {};
  let disposed = false;

  function syncOverlay(): void {
    if (disposed) return;
    const overlay = moduleDeclarations(fs.read("tsconfig.json"), baseDeclarations);
    if (Object.keys(overlay).length > 0) {
      service.addDeclarations(overlay);
    }
  }

  const stopTsConfigWatch = fs.onChange((change) => {
    if (change.kind === "load" || change.path === "tsconfig.json" || change.to === "tsconfig.json") {
      syncOverlay();
    }
  });

  void import("virtual:moonproof/type-libs").then(({ default: libs }) => {
    if (disposed) return;
    baseDeclarations = libs;
    service.addDeclarations({
      ...libs,
      ...moduleDeclarations(fs.read("tsconfig.json"), libs),
    });
  });

  return {
    addDeclarations: (decls) => {
      if (!disposed) service.addDeclarations(decls);
    },
    sync: () => {
      if (!disposed) {
        syncOverlay();
        service.sync();
      }
    },
    dispose: () => {
      if (disposed) return;
      disposed = true;
      stopTsConfigWatch();
      service.dispose();
    },
  };
}
