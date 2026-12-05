function decimalText(units: bigint, places: number): string {
  const sign = units < 0n ? "-" : "";
  const digits = (units < 0n ? -units : units).toString().padStart(places + 1, "0");
  const fraction = digits.slice(-places).replace(/0+$/, "");
  return `${sign}${digits.slice(0, -places)}${fraction === "" ? "" : `.${fraction}`}`;
}

/** A NIGHT balance as its decimal text, exactly: STARs on a live network, whole units on the simulator. */
export function nightText(raw: bigint, networkId: string | null): string {
  return networkId === "simulator" ? raw.toString() : decimalText(raw, 6);
}

/** A DUST balance as its decimal text, exactly: SPECKs on a live network, whole units on the simulator. */
export function dustText(raw: bigint, networkId: string | null): string {
  return networkId === "simulator" ? raw.toString() : decimalText(raw, 15);
}
