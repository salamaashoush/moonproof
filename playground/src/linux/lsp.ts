/**
 * A Language Server Protocol connection over a process's stdio:
 * `Content-Length` framed JSON-RPC 2.0, requests matched to responses by
 * id, notifications and server-to-client requests to listeners.
 */

export interface LspMessage {
  jsonrpc: "2.0";
  id?: number | string | null;
  method?: string;
  params?: unknown;
  result?: unknown;
  error?: { code: number; message: string; data?: unknown };
}

type Listener = (message: LspMessage) => void;

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const HEADER_END = encoder.encode("\r\n\r\n");

function indexOf(haystack: Uint8Array, needle: Uint8Array, from: number): number {
  outer: for (let i = from; i <= haystack.length - needle.length; i++) {
    for (let j = 0; j < needle.length; j++) if (haystack[i + j] !== needle[j]) continue outer;
    return i;
  }
  return -1;
}

export class LspConnection {
  private nextId = 1;
  private readonly pending = new Map<number, { resolve: (r: unknown) => void; reject: (e: Error) => void }>();
  private readonly listeners = new Set<Listener>();
  private readonly writer: WritableStreamDefaultWriter<Uint8Array>;
  private closed = false;

  constructor(stdin: WritableStream<Uint8Array>, stdout: ReadableStream<Uint8Array>) {
    this.writer = stdin.getWriter();
    void this.read(stdout);
  }

  /** Send a request; resolves with its result, rejects with its error. */
  request<R = unknown>(method: string, params?: unknown): Promise<R> {
    const id = this.nextId++;
    return new Promise<R>((resolve, reject) => {
      this.pending.set(id, { resolve: resolve as (r: unknown) => void, reject });
      this.send({ jsonrpc: "2.0", id, method, params }).catch(reject);
    });
  }

  notify(method: string, params?: unknown): Promise<void> {
    return this.send({ jsonrpc: "2.0", method, params });
  }

  /** Notifications and server-to-client requests. */
  onMessage(listener: Listener): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    await this.writer.close().catch(() => {});
    for (const p of this.pending.values()) p.reject(new Error("language server connection closed"));
    this.pending.clear();
  }

  private async send(message: LspMessage): Promise<void> {
    if (this.closed) throw new Error("language server connection closed");
    const body = encoder.encode(JSON.stringify(message));
    const head = encoder.encode(`Content-Length: ${body.length}\r\n\r\n`);
    const frame = new Uint8Array(head.length + body.length);
    frame.set(head);
    frame.set(body, head.length);
    await this.writer.write(frame);
  }

  private async read(stdout: ReadableStream<Uint8Array>): Promise<void> {
    const reader = stdout.getReader();
    let buf = new Uint8Array(0);
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      const merged = new Uint8Array(buf.length + value.length);
      merged.set(buf);
      merged.set(value, buf.length);
      buf = merged;
      for (;;) {
        const end = indexOf(buf, HEADER_END, 0);
        if (end < 0) break;
        const length = /Content-Length:\s*(\d+)/i.exec(decoder.decode(buf.subarray(0, end)));
        if (!length) throw new Error("language server frame without Content-Length");
        const start = end + HEADER_END.length;
        const size = Number(length[1]);
        if (buf.length < start + size) break;
        const message = JSON.parse(decoder.decode(buf.subarray(start, start + size))) as LspMessage;
        buf = buf.slice(start + size);
        this.dispatch(message);
      }
    }
    await this.close();
  }

  private dispatch(message: LspMessage): void {
    const isResponse = message.method === undefined && typeof message.id === "number";
    if (isResponse) {
      const waiting = this.pending.get(message.id as number);
      if (!waiting) return;
      this.pending.delete(message.id as number);
      if (message.error) waiting.reject(new Error(message.error.message));
      else waiting.resolve(message.result);
      return;
    }
    for (const listener of this.listeners) listener(message);
  }
}
