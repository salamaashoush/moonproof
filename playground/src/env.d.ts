/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** The dApp preview's origin, which the dev server starts and a build is given. */
  readonly VITE_PREVIEW_ORIGIN?: string;
}

declare module "virtual:moonproof/host-packages" {
  /** Each hosted package's files as text, by package folder (`react`, `wallet`, `wasm`) and path. */
  const packages: Readonly<Record<string, Readonly<Record<string, string>>>>;
  export default packages;
}

declare module "virtual:moonproof/type-libs" {
  /** Type declarations by their path in an installed project (`node_modules/@moonproof/wasm/dist/index.d.ts`). */
  const libs: Readonly<Record<string, string>>;
  export default libs;
}
