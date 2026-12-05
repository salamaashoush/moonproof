/**
 * The Linux machine's images as `bun run linux:image` leaves them in
 * `public/linux/`, as file disks for a script running under Bun or Node.
 */
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import type { LinuxManifest, MachineImages } from "../src/linux/machine.ts";

const DIR = fileURLToPath(new URL("../public/linux/", import.meta.url));

export function fileImages(): MachineImages {
  const manifest = JSON.parse(readFileSync(path.join(DIR, "manifest.json"), "utf8")) as LinuxManifest;
  return {
    distro: path.join(DIR, manifest.distro.file),
    toolchain: { kind: "file", path: path.join(DIR, manifest.toolchain.file), readOnly: true },
    manifest,
  };
}
