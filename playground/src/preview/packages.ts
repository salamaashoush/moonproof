/**
 * The `@moonproof/*` packages a dApp in the preview installs from the
 * playground rather than the registry: the wallet and React bindings as they
 * are built in this repository, and `@moonproof/wasm` as the simulator module
 * whose calls are the playground's services.
 */

interface Manifest {
  name: string;
  version: string;
  exports?: unknown;
  dependencies?: Record<string, string>;
  peerDependencies?: Record<string, string>;
}

type Packages = Readonly<Record<string, ReadonlyMap<string, Uint8Array>>>;

const encoder = new TextEncoder();

/**
 * A built package's own `package.json`, with its `workspace:` ranges named by
 * the versions the playground hosts, and only what resolving it reads.
 */
function hostedManifest(own: Manifest, versions: ReadonlyMap<string, string>): string {
  const dependencies = Object.fromEntries(
    Object.entries(own.dependencies ?? {}).map(([name, range]) => [
      name,
      versions.get(name) ?? range,
    ]),
  );
  return JSON.stringify({
    name: own.name,
    version: own.version,
    type: "module",
    exports: own.exports,
    dependencies,
    ...(own.peerDependencies?.react === undefined
      ? {}
      : { peerDependencies: { react: own.peerDependencies.react } }),
  });
}

function encoded(files: Readonly<Record<string, string>>): Map<string, Uint8Array> {
  return new Map(Object.entries(files).map(([path, text]) => [path, encoder.encode(text)]));
}

let loading: Promise<Packages> | undefined;

/** The packages, by name, as `npm.packages` takes them: each file by its path in the package. */
export function moonproofPackages(): Promise<Packages> {
  loading ??= import("virtual:moonproof/host-packages").then(({ default: sources }) => {
    const { wasm, ...built } = sources;
    const manifests = Object.values(built).map(
      (files) => JSON.parse(files["package.json"] ?? "{}") as Manifest,
    );
    const versions = new Map(manifests.map((one) => [one.name, one.version]));
    const packages: Record<string, Map<string, Uint8Array>> = {};
    for (const [index, files] of Object.values(built).entries()) {
      const manifest = manifests[index];
      if (manifest === undefined) continue;
      const hosted = encoded(files);
      hosted.set("package.json", encoder.encode(hostedManifest(manifest, versions)));
      packages[manifest.name] = hosted;
    }
    if (wasm !== undefined) {
      const own = JSON.parse(wasm["package.json"] ?? "{}") as Manifest;
      const sdk = encoded(wasm);
      sdk.set(
        "package.json",
        encoder.encode(
          JSON.stringify({
            name: own.name,
            version: own.version,
            type: "module",
            exports: { ".": "./preview-sdk.ts" },
          }),
        ),
      );
      packages[own.name] = sdk;
    }
    return packages;
  });
  return loading;
}
