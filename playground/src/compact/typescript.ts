/**
 * TypeScript in the editor: Monaco's own TypeScript worker over the
 * workspace's code, with the workspace's `tsconfig.json` and the type
 * declarations of the packages a project `moonproof init` makes imports,
 * laid out as an installed project has them under `node_modules/`.
 *
 * The workspace's files are extra libraries at the URIs the editor opens
 * them under, so a file that is not open still types the files that import
 * it; an open file's model takes its place in the worker.
 */
import type { VirtualFs } from "@barqjs/arc-workbench";
import * as monaco from "monaco-editor";

import { ROOT_URI } from "./workspace.ts";

// Set before any editor starts: arc-monaco leaves a worker that does nothing
// in place only where the page has not named its own.
self.MonacoEnvironment = {
  getWorker: (_id: string, label: string) =>
    label === "typescript" || label === "javascript"
      ? new Worker(new URL("../worker/typescript.worker.ts", import.meta.url), { type: "module" })
      : new Worker(new URL("../worker/editor.worker.ts", import.meta.url), { type: "module" }),
};

const ts = monaco.typescript;

/** `compilerOptions` of a `tsconfig.json` as the worker takes them: enum values, `lib` as file names. */
function compilerOptions(tsconfig: string | undefined): monaco.typescript.CompilerOptions {
  const defaults: monaco.typescript.CompilerOptions = {
    target: ts.ScriptTarget.ESNext,
    module: ts.ModuleKind.ESNext,
    // TypeScript's `bundler`, which Monaco's enum does not name.
    moduleResolution: 100 as monaco.typescript.ModuleResolutionKind,
    jsx: ts.JsxEmit.ReactJSX,
    strict: true,
    skipLibCheck: true,
    allowImportingTsExtensions: true,
    noEmit: true,
    isolatedModules: true,
    esModuleInterop: true,
  };
  let given: Record<string, unknown> = {};
  try {
    given = (JSON.parse(tsconfig ?? "{}") as { compilerOptions?: Record<string, unknown> }).compilerOptions ?? {};
  } catch {
    return defaults;
  }
  const out: monaco.typescript.CompilerOptions = { ...defaults };
  for (const [key, value] of Object.entries(given)) {
    if (key === "target" || key === "module" || key === "moduleResolution" || key === "jsx" || key === "lib") continue;
    out[key] = value as monaco.typescript.CompilerOptions[string];
  }
  const jsx: Record<string, monaco.typescript.JsxEmit> = {
    preserve: ts.JsxEmit.Preserve,
    react: ts.JsxEmit.React,
    "react-jsx": ts.JsxEmit.ReactJSX,
    "react-jsxdev": ts.JsxEmit.ReactJSXDev,
    "react-native": ts.JsxEmit.ReactNative,
  };
  if (typeof given.jsx === "string" && jsx[given.jsx.toLowerCase()] !== undefined) out.jsx = jsx[given.jsx.toLowerCase()];
  const resolution: Record<string, number> = { classic: 1, node: 2, node10: 2, node16: 3, nodenext: 99, bundler: 100 };
  if (typeof given.moduleResolution === "string") {
    const kind = resolution[given.moduleResolution.toLowerCase()];
    if (kind !== undefined) out.moduleResolution = kind as monaco.typescript.ModuleResolutionKind;
  }
  if (Array.isArray(given.lib)) out.lib = given.lib.map((one) => `lib.${String(one).toLowerCase()}.d.ts`);
  // `paths` resolve against the project, which is the workspace's root.
  out.baseUrl = ROOT_URI;
  return out;
}

/**
 * The `moonproof` and `moonproof/test` declarations where the project's
 * tsconfig maps them, copied from `@moonproof/node`'s as `moonproof build`
 * copies them from the one a project installed: the playground's
 * declarations are that installed package.
 */
const MODULE_FILES = ["index.d.ts", "indexer.d.ts", "moonproof.d.ts", "test.d.ts"];

function moduleDeclarations(
  tsconfig: string | undefined,
  declarations: Readonly<Record<string, string>>,
): Record<string, string> {
  let paths: Record<string, unknown> = {};
  try {
    paths =
      (JSON.parse(tsconfig ?? "{}") as { compilerOptions?: { paths?: Record<string, unknown> } }).compilerOptions
        ?.paths ?? {};
  } catch {
    return {};
  }
  const target = (paths["moonproof/test"] as unknown[] | undefined)?.[0];
  if (typeof target !== "string" || !target.includes("/")) return {};
  const folder = target.replace(/^\.\//, "").slice(0, target.replace(/^\.\//, "").lastIndexOf("/"));
  const out: Record<string, string> = {};
  for (const file of MODULE_FILES) {
    const text = declarations[`node_modules/@moonproof/node/${file}`];
    if (text !== undefined) out[`${folder}/${file}`] = text;
  }
  return out;
}

function isCode(path: string): boolean {
  return /\.(?:ts|tsx|mts|cts|js|jsx|mjs)$/.test(path);
}

/**
 * Serves TypeScript over `fs` until the returned function is called: the
 * compiler options follow `tsconfig.json`, and the workspace's code and the
 * type declarations follow every change.
 */
export function serveTypeScript(fs: VirtualFs): () => void {
  let declarations: Readonly<Record<string, string>> = {};
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;

  function sync(): void {
    if (stopped) return;
    ts.typescriptDefaults.setCompilerOptions(compilerOptions(fs.read("tsconfig.json")));
    const libs: { content: string; filePath: string }[] = [];
    const tsconfig = fs.read("tsconfig.json");
    const provided = { ...declarations, ...moduleDeclarations(tsconfig, declarations) };
    for (const [path, content] of Object.entries(provided)) {
      if (!fs.exists(path)) libs.push({ content, filePath: `${ROOT_URI}${path}` });
    }
    for (const path of fs.files()) {
      if (!isCode(path) && path !== "package.json") continue;
      const content = fs.read(path);
      if (content !== undefined) libs.push({ content, filePath: `${ROOT_URI}${path}` });
    }
    ts.typescriptDefaults.setExtraLibs(libs);
  }

  ts.typescriptDefaults.setEagerModelSync(true);
  sync();
  const stop = fs.onChange(() => {
    if (timer !== undefined) clearTimeout(timer);
    timer = setTimeout(sync, 300);
  });
  void import("virtual:moonproof/type-libs").then(({ default: libs }) => {
    declarations = libs;
    sync();
  });
  return () => {
    stopped = true;
    if (timer !== undefined) clearTimeout(timer);
    stop();
  };
}
