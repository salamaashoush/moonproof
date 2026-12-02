/// <reference lib="webworker" />
/**
 * Midnight Compact Language Server running in a Web Worker:
 * speaks standard LSP JSON-RPC 2.0 strings over `postMessage` (`portTransport`).
 */
declare const self: DedicatedWorkerGlobalScope;

import { loadWasm, type PlaygroundWasm } from "../compact/wasm.ts";

let server: InstanceType<PlaygroundWasm["LanguageServer"]> | undefined;
let idleTimer: ReturnType<typeof setTimeout> | undefined;
const pending: string[] = [];

function emit(messages: readonly string[]): void {
  for (const msg of messages) {
    self.postMessage(msg);
  }
}

function scheduleIdle(): void {
  if (idleTimer !== undefined) clearTimeout(idleTimer);
  idleTimer = setTimeout(() => {
    idleTimer = undefined;
    if (server) emit(server.idle());
  }, 120);
}

function handleMessage(raw: string): void {
  if (!server) {
    pending.push(raw);
    return;
  }
  emit(server.handle(raw));
  scheduleIdle();
}

self.onmessage = (ev: MessageEvent<unknown>) => {
  const raw = typeof ev.data === "string" ? ev.data : JSON.stringify(ev.data);
  handleMessage(raw);
};

void loadWasm()
  .then((wasm) => {
    server = new wasm.LanguageServer();
    while (pending.length > 0) {
      const next = pending.shift()!;
      emit(server.handle(next));
    }
    scheduleIdle();
  })
  .catch((err: unknown) => {
    const message = err instanceof Error ? err.message : String(err);
    self.postMessage(
      JSON.stringify({
        jsonrpc: "2.0",
        method: "window/showMessage",
        params: { type: 1, message: `Compact LSP failed to start: ${message}` },
      }),
    );
  });

export {};
