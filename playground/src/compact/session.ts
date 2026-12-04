import { type WorkerSession, workerSession } from "@barqjs/primitives/worker";

import type { SessionApi } from "./protocol.ts";

export type PlaygroundSession = WorkerSession<SessionApi>;

/**
 * The page's side of the simulator worker. A worker started again after a
 * trap holds a fresh simulator; `replay` loads the workspace's contracts
 * into it again.
 */
export function startSession(replay: (session: PlaygroundSession) => Promise<void>): PlaygroundSession {
  return workerSession<SessionApi>(
    () => new Worker(new URL("../worker/session.worker.ts", import.meta.url), { type: "module" }),
    { replay },
  );
}
