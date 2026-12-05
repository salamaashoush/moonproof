import { dustText as exactDust, nightText as exactNight } from "@moonproof/wallet";

/** A NIGHT balance as its decimal text, exactly: STARs on a live network, whole units on the simulator. */
export function nightText(raw: bigint, networkId: string | null): string {
  return networkId === "simulator" ? raw.toString() : exactNight(raw);
}

/** A DUST balance as its decimal text, exactly: SPECKs on a live network, whole units on the simulator. */
export function dustText(raw: bigint, networkId: string | null): string {
  return networkId === "simulator" ? raw.toString() : exactDust(raw);
}
