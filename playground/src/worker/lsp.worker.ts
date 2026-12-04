/**
 * The Compact language server in a worker: standard LSP JSON-RPC, one
 * message per `postMessage`, as a string each way.
 */
import { serveWasmLanguageServer } from "@barqjs/arc-code/worker";

import { loadWasm } from "../compact/wasm.ts";

serveWasmLanguageServer({
  name: "Compact language server",
  load: async () => {
    const { LanguageServer, takePanic } = await loadWasm();
    return { server: new LanguageServer(), panic: takePanic };
  },
  flushOn: ["workspace/didChangeConfiguration"],
});
