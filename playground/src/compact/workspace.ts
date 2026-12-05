export const ROOT_URI = "file:///workspace/";
export const CONTRACT_TAB_PREFIX = "contract://";
export const ANALYSIS_TAB_PREFIX = "analysis://";

/** The project's manifest, at the workspace's root. */
export const MANIFEST = "moonproof.toml";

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

/** The editor tab of a contract's analysis report. */
export function analysisTabUri(contractName: string): string {
  return `${ANALYSIS_TAB_PREFIX}${contractName}`;
}

/** The contract an analysis report's tab is about. */
export function parseAnalysisTab(uri: string): string | undefined {
  return uri.startsWith(ANALYSIS_TAB_PREFIX) ? uri.slice(ANALYSIS_TAB_PREFIX.length) : undefined;
}

/** Infer primary contract name for a `.compact` file path (`contracts/counter.compact` -> `counter`). */
export function contractNameFromPath(path: string): string | undefined {
  if (!isCompact(path)) return undefined;
  const base = path.split("/").pop() ?? "";
  return base.slice(0, -".compact".length) || undefined;
}
