import type { ProvingKeyMaterial } from "@midnightntwrk/midnight-js-protocol/v9";
import { ZKConfigRegistry, zkConfigToProvingKeyMaterial } from "@midnightntwrk/midnight-js-types";
import type { KeyMaterialSource } from "./types.js";
import type { KeyMaterialProvider } from "./wallet/types.js";

/**
 * Resolves a preimage's key location to the proving keys to send with it.
 *
 * A contract key location (`contract:<address>/<circuit>?vk=<hash>`)
 * resolves through a {@link ZKConfigRegistry}, which picks the source whose
 * verifier key matches the deployed one and throws when none does. A
 * protocol built-in (`midnight/...`) resolves to `undefined`: the prover
 * holds those keys. Any other location is refused, as midnight-js refuses
 * it: a bare circuit id cannot tell two contracts' circuits apart.
 */
export function keyMaterialResolver(
  source: KeyMaterialSource | undefined,
): (keyLocation: string) => Promise<ProvingKeyMaterial | undefined> {
  if (source === undefined) {
    return async () => undefined;
  }
  const registry =
    source instanceof ZKConfigRegistry ? source : new ZKConfigRegistry([source]);
  return async (keyLocation) => {
    const resolved = await registry.resolveKeyLocation(keyLocation);
    if (resolved !== undefined) {
      return zkConfigToProvingKeyMaterial(resolved);
    }
    if (keyLocation.startsWith("midnight/")) {
      return undefined;
    }
    throw new Error(
      `key location '${keyLocation}' is neither a contract key location ` +
        "(contract:<address>/<circuit>?vk=<hash>) nor a built-in",
    );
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
