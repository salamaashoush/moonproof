import type { VirtualFsTree } from "@barqjs/arc-workbench";
import type { Files } from "./protocol.ts";

export const ROOT_URI = "file:///workspace/";
export const SHARE_KEY = "moonproof";
export const CONTRACT_TAB_PREFIX = "contract://";

export function uriOf(path: string): string {
  const clean = path.replace(/^\/+/, "");
  return `${ROOT_URI}${clean}`;
}

export function pathOf(uri: string): string {
  return uri.startsWith(ROOT_URI) ? uri.slice(ROOT_URI.length) : uri;
}

export function isCompact(path: string): boolean {
  return path.endsWith(".compact");
}

export function isTsTest(path: string): boolean {
  return /\.test\.(ts|tsx|js)$/.test(path);
}

export function isContractTab(uri: string): boolean {
  return uri.startsWith(CONTRACT_TAB_PREFIX);
}

export function contractTabUri(contractName: string, address?: string): string {
  return address
    ? `${CONTRACT_TAB_PREFIX}${contractName}@${address}`
    : `${CONTRACT_TAB_PREFIX}${contractName}`;
}

export function parseContractTab(uri: string): { contractName: string; address?: string } | undefined {
  if (!uri.startsWith(CONTRACT_TAB_PREFIX)) return undefined;
  const rest = uri.slice(CONTRACT_TAB_PREFIX.length);
  const at = rest.indexOf("@");
  if (at === -1) return { contractName: rest };
  return { contractName: rest.slice(0, at), address: rest.slice(at + 1) };
}

export function languageOf(path: string): string {
  if (path.endsWith(".compact")) return "compact";
  if (path.endsWith(".toml")) return "toml";
  if (path.endsWith(".tsx")) return "typescript";
  if (path.endsWith(".ts")) return "typescript";
  if (path.endsWith(".jsx") || path.endsWith(".js") || path.endsWith(".mjs")) return "javascript";
  if (path.endsWith(".json") || path.endsWith(".zkir")) return "json";
  if (path.endsWith(".md")) return "markdown";
  if (path.endsWith(".css")) return "css";
  if (path.endsWith(".rs")) return "rust";
  if (path.endsWith(".py")) return "python";
  if (path.endsWith(".go")) return "go";
  if (path.endsWith(".kt")) return "kotlin";
  if (path.endsWith(".swift")) return "swift";
  if (path.endsWith(".cs")) return "csharp";
  if (path.endsWith(".rb")) return "ruby";
  if (path.endsWith(".dart")) return "dart";
  return "plaintext";
}

export function appEntryOf(files: Files): string | undefined {
  const candidates = ["src/App.tsx", "src/App.jsx", "app/App.tsx", "App.tsx"];
  return candidates.find((c) => typeof files[c] === "string");
}

export function filesToTree(files: Files): VirtualFsTree {
  const root: VirtualFsTree = {};
  for (const filePath of Object.keys(files).sort()) {
    const parts = filePath.replace(/^\/+/, "").split("/").filter(Boolean);
    if (parts.length === 0) continue;
    let cursor = root;
    for (let i = 0; i < parts.length - 1; i++) {
      const seg = parts[i]!;
      const existing = cursor[seg];
      if (typeof existing !== "object" || existing === null) {
        cursor[seg] = {};
      }
      cursor = cursor[seg] as VirtualFsTree;
    }
    cursor[parts[parts.length - 1]!] = files[filePath] ?? "";
  }
  return root;
}

/** Infer primary contract name for a `.compact` file path (`contracts/counter.compact` -> `counter`). */
export function contractNameFromPath(path: string): string | undefined {
  if (!isCompact(path)) return undefined;
  const base = path.split("/").pop() ?? "";
  return base.slice(0, -".compact".length) || undefined;
}
