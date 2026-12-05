/**
 * Builds the files the playground's Linux machine boots from into
 * `playground/public/linux/`:
 *
 * - the Alpine root image unkernel publishes for its release, served as is
 *   and read with range requests;
 * - `toolchain-<hash>.img`, a read-only ext4 disk labelled `moonproof`
 *   that the guest mounts at `/opt/moonproof`: `bin/moonproof` (static
 *   aarch64 musl) and the official compactc release laid out as a
 *   `COMPACT_DIR` (`compact/versions/<version>/<triple>/`, `active-version`),
 *   less `zkir-v3`: it only generates proving keys, which take minutes in the
 *   emulated machine, so the playground builds with `--skip-zk`, and leaving
 *   it out keeps the disk under the 100 MB a static host serves in one file;
 * - `manifest.json`, naming both files with their sizes, SHA-256 digests and
 *   the versions inside.
 *
 * Needs `cargo zigbuild` (to build moonproof for aarch64 musl), `mke2fs`
 * with `-d` (e2fsprogs 1.43 or later) and a network for the downloads,
 * which are cached under `target/linux-image/`.
 *
 *   bun run linux:image [--moonproof <path to an aarch64 musl moonproof>]
 */
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { fetchDistro } from "unkernel/node";

const TRIPLE = "aarch64-unknown-linux-musl";
const PLAYGROUND = fileURLToPath(new URL("..", import.meta.url));
const REPO = path.resolve(PLAYGROUND, "..");
const CACHE = path.join(REPO, "target/linux-image");
const OUT = path.join(PLAYGROUND, "public/linux");

function arg(name: string): string | undefined {
  const i = process.argv.indexOf(name);
  return i >= 0 ? process.argv[i + 1] : undefined;
}

function run(cmd: string, args: string[], cwd = REPO): string {
  return execFileSync(cmd, args, { cwd, stdio: ["ignore", "pipe", "inherit"] }).toString();
}

function sha256(file: string): string {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

/** The compactc release moonproof's lifter is checked against. */
function supportedCompactc(): string {
  const src = readFileSync(path.join(REPO, "crates/compactc-runner/src/lib.rs"), "utf8");
  const m = /pub const SUPPORTED_COMPACTC: &str = "([^"]+)"/.exec(src);
  if (!m) throw new Error("SUPPORTED_COMPACTC not found in crates/compactc-runner/src/lib.rs");
  return m[1];
}

function moonproofBinary(): string {
  const given = arg("--moonproof");
  if (given) return path.resolve(given);
  console.log(`building moonproof for ${TRIPLE}`);
  run("cargo", ["zigbuild", "--release", "-p", "moonproof-cli", "--target", TRIPLE]);
  return path.join(REPO, `target/${TRIPLE}/release/moonproof`);
}

async function compactcRelease(version: string): Promise<string> {
  const name = `compactc_v${version}_${TRIPLE}.zip`;
  const zip = path.join(CACHE, name);
  if (!existsSync(zip)) {
    const url = `https://github.com/LFDT-Minokawa/compact/releases/download/compactc-v${version}/${name}`;
    console.log(`downloading ${url}`);
    const res = await fetch(url);
    if (!res.ok) throw new Error(`GET ${url}: ${res.status}`);
    writeFileSync(zip, new Uint8Array(await res.arrayBuffer()));
  }
  return zip;
}

function treeSize(dir: string): number {
  let total = 0;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, entry.name);
    total += entry.isDirectory() ? treeSize(p) : statSync(p).size;
  }
  return total;
}

function mke2fs(): string {
  for (const candidate of [process.env.MKE2FS, "mke2fs", "/opt/homebrew/opt/e2fsprogs/sbin/mke2fs", "/usr/local/opt/e2fsprogs/sbin/mke2fs"]) {
    if (!candidate) continue;
    try {
      execFileSync(candidate, ["-V"], { stdio: "ignore" });
      return candidate;
    } catch {}
  }
  throw new Error("mke2fs not found: install e2fsprogs (brew install e2fsprogs, apt install e2fsprogs) or set MKE2FS");
}

async function main(): Promise<void> {
  mkdirSync(CACHE, { recursive: true });
  const compactc = supportedCompactc();
  const moonproof = moonproofBinary();
  const metadata = JSON.parse(run("cargo", ["metadata", "--no-deps", "--format-version", "1"]));
  const moonproofVersion: string = metadata.packages.find(
    (p: { name: string }) => p.name === "moonproof-cli",
  ).version;

  // The toolchain tree, as the guest sees it under /opt/moonproof.
  const stage = path.join(CACHE, "stage");
  rmSync(stage, { recursive: true, force: true });
  mkdirSync(path.join(stage, "bin"), { recursive: true });
  copyFileSync(moonproof, path.join(stage, "bin/moonproof"));
  chmodSync(path.join(stage, "bin/moonproof"), 0o755);
  const versionDir = path.join(stage, "compact/versions", compactc, TRIPLE);
  mkdirSync(versionDir, { recursive: true });
  run("unzip", ["-q", "-o", await compactcRelease(compactc), "-d", versionDir]);
  rmSync(path.join(versionDir, "zkir-v3"));
  writeFileSync(path.join(stage, "compact/active-version"), compactc);
  writeFileSync(
    path.join(stage, "image.json"),
    `${JSON.stringify({ moonproof: moonproofVersion, compactc }, null, 2)}\n`,
  );

  // A read-only ext4 with room for its metadata; no journal, no reserve.
  const bytes = treeSize(stage);
  const mib = Math.ceil((bytes * 1.08) / 2 ** 20) + 16;
  const raw = path.join(CACHE, "toolchain.img");
  rmSync(raw, { force: true });
  run(mke2fs(), [
    "-q",
    "-t",
    "ext4",
    "-L",
    "moonproof",
    "-O",
    "^has_journal",
    "-m",
    "0",
    "-b",
    "4096",
    "-E",
    "root_owner=0:0",
    "-d",
    stage,
    raw,
    `${mib}M`,
  ]);

  mkdirSync(OUT, { recursive: true });
  for (const old of readdirSync(OUT)) rmSync(path.join(OUT, old), { force: true });
  const toolchainHash = sha256(raw);
  const toolchainName = `toolchain-${toolchainHash.slice(0, 16)}.img`;
  copyFileSync(raw, path.join(OUT, toolchainName));

  const distroPath = await fetchDistro("alpine");
  const distroHash = sha256(distroPath);
  const distroName = `alpine-${distroHash.slice(0, 16)}${path.extname(distroPath) || ".img"}`;
  copyFileSync(distroPath, path.join(OUT, distroName));

  const manifest = {
    distro: { file: distroName, size: statSync(distroPath).size, sha256: distroHash },
    toolchain: { file: toolchainName, size: statSync(raw).size, sha256: toolchainHash, label: "moonproof" },
    moonproof: moonproofVersion,
    compactc,
    triple: TRIPLE,
  };
  writeFileSync(path.join(OUT, "manifest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
  console.log(
    `wrote ${OUT}: ${distroName} (${(manifest.distro.size / 2 ** 20).toFixed(1)} MiB), ` +
      `${toolchainName} (${(manifest.toolchain.size / 2 ** 20).toFixed(1)} MiB), moonproof ${moonproofVersion}, compactc ${compactc}`,
  );
}

await main();
