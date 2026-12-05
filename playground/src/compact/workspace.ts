export const ROOT_URI = "file:///workspace/";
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

/** Whether a workspace is a dApp the preview runs: its page is `index.html`, as on a dev server. */
export function hasApp(paths: readonly string[]): boolean {
  return paths.includes("index.html");
}

/** Infer primary contract name for a `.compact` file path (`contracts/counter.compact` -> `counter`). */
export function contractNameFromPath(path: string): string | undefined {
  if (!isCompact(path)) return undefined;
  const base = path.split("/").pop() ?? "";
  return base.slice(0, -".compact".length) || undefined;
}
