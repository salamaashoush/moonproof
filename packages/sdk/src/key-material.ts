import type { ProvingKeyMaterial } from "@midnightntwrk/midnight-js-protocol/v9";
import {
  PROVIDER_ERROR_CODES,
  ZKConfigRegistry,
  zkConfigToProvingKeyMaterial,
} from "@midnightntwrk/midnight-js-types";
import type { KeyMaterialSource } from "./types.js";
import type { KeyMaterialProvider } from "./wallet/types.js";

/**
 * Resolves a preimage's key location to the proving keys to send with it.
 *
 * A contract key location (`contract:<address>/<circuit>?vk=<hash>`)
 * resolves through a {@link ZKConfigRegistry}, which picks the source whose
 * verifier key matches the deployed one and throws when none does. A
 * protocol built-in (`midnight/...`) resolves to `undefined`: the prover
 * holds those keys. A single provider also answers a bare circuit id.
 */
export function keyMaterialResolver(
  source: KeyMaterialSource | undefined,
): (keyLocation: string) => Promise<ProvingKeyMaterial | undefined> {
  if (source === undefined) {
    return async () => undefined;
  }
  const registry =
    source instanceof ZKConfigRegistry ? source : new ZKConfigRegistry([source]);
  const flat = source instanceof ZKConfigRegistry ? undefined : source;
  return async (keyLocation) => {
    const resolved = await registry.resolveKeyLocation(keyLocation);
    if (resolved !== undefined) {
      return zkConfigToProvingKeyMaterial(resolved);
    }
    if (flat === undefined || keyLocation.startsWith("midnight/")) {
      return undefined;
    }
    try {
      return zkConfigToProvingKeyMaterial(await flat.get(keyLocation));
    } catch (error) {
      // Absence is an answer; a tampered artifact or an unreachable
      // artifact source is not, and must not be sent on as "no keys".
      if (isBlocking(error)) throw error;
      return undefined;
    }
  };
}

/**
 * Resolves a preimage's key location through a dApp connector
 * `KeyMaterialProvider`. A protocol built-in (`midnight/...`) resolves
 * to `undefined`: the prover holds those keys.
 */
export function keyMaterialFromProvider(
  provider: KeyMaterialProvider,
): (keyLocation: string) => Promise<ProvingKeyMaterial | undefined> {
  return async (keyLocation) => {
    if (keyLocation.startsWith("midnight/")) {
      return undefined;
    }
    const [proverKey, verifierKey, ir] = await Promise.all([
      provider.getProverKey(keyLocation),
      provider.getVerifierKey(keyLocation),
      provider.getZKIR(keyLocation),
    ]);
    return { proverKey, verifierKey, ir };
  };
}

function isBlocking(error: unknown): boolean {
  if (typeof error !== "object" || error === null) return false;
  const { code, category } = error as { code?: unknown; category?: unknown };
  return (
    category === "INTEGRITY" ||
    code === PROVIDER_ERROR_CODES.ZK_ARTIFACT_FETCH_FAILED
  );
}
