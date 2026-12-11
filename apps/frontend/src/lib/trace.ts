/**
 * The event trace, browser side: what the Chat sees (plugin events taken or
 * set aside, turns sent, tool calls the model asked for) goes to the node's
 * `event_trace` table (`POST /api/ui/trace`, `crates/node/src/backend/trace.rs`),
 * beside what the node records itself. Entries are batched and sent without
 * waiting; a failed send is dropped, never retried, so tracing never gets in
 * the way of the Chat.
 */
export interface TraceEntry {
  source: string;
  kind: string;
  session?: string;
  summary?: string;
  payload?: unknown;
}

const FLUSH_MS = 400;
const MAX_BATCH = 50;
let queue: TraceEntry[] = [];
let timer: ReturnType<typeof setTimeout> | null = null;

/** Which Chat instance wrote an entry: one id per window that runs the Chat. */
export const chatInstance = Math.random().toString(36).slice(2, 8);

function flush(): void {
  timer = null;
  while (queue.length > 0) {
    const batch = queue.splice(0, MAX_BATCH);
    void fetch("/api/ui/trace", {
      method: "POST",
      credentials: "same-origin",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(batch),
    }).catch(() => {});
  }
}

export function trace(entry: TraceEntry): void {
  if (typeof fetch !== "function" || import.meta.env?.MODE === "test") return;
  queue.push(entry);
  if (timer === null) timer = setTimeout(flush, FLUSH_MS);
}

/** A Chat entry: source `chat`, the instance in the payload. */
export function traceChat(kind: string, session: string, summary: string, payload: Record<string, unknown> = {}): void {
  trace({ source: "chat", kind, session, summary: `[chat ${chatInstance}] ${summary}`, payload: { chat: chatInstance, ...payload } });
}
