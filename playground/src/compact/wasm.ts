import init, * as wasm from "../wasm-pkg/moonproof_playground_wasm.js";
import wasmUrl from "../wasm-pkg/moonproof_playground_wasm_bg.wasm?url";

let ready: Promise<typeof wasm> | undefined;

/** Initialize the Moonproof Playground WASM module once per thread/worker. */
export function loadWasm(): Promise<typeof wasm> {
  if (ready === undefined) {
    ready = init({ module_or_path: wasmUrl })
      .then(() => wasm)
      .catch((err) => {
        ready = undefined;
        throw err;
      });
  }
  return ready;
}

export type PlaygroundWasm = typeof wasm;
