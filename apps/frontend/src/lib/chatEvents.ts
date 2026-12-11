/**
 * Which plugin events belong to a Chat conversation, and what the model is
 * told about them.
 *
 * An open plugin publishes every event it has (`notifications/message`), but
 * the conversation only owes an answer to what it started: an agent the model
 * launched, a job it queued. An event is the conversation's when one of its
 * identifiers (a top-level string or number such as `agent`, `id`, `job`)
 * appears in the arguments or the result of a tool the model ran here.
 */
import type { ChatMessage } from "./chatStore";
import type { PluginEvent } from "./mcpClient";

/** Fields that describe an event instead of naming what it is about. */
const PROSE = new Set(["summary", "message", "text", "description", "detail", "status", "reason", "title", "closed_by", "level", "kind", "output", "notice"]);

/** The identifiers an event names: its short top-level strings and numbers. */
export function eventIdentifiers(event: PluginEvent): string[] {
  const payload = event.payload;
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return [];
  const out: string[] = [];
  for (const [key, value] of Object.entries(payload as Record<string, unknown>)) {
    if (PROSE.has(key)) continue;
    if (typeof value === "number") out.push(String(value));
    // Two characters or more and no spaces: an id, not a sentence or a flag.
    else if (typeof value === "string" && value.length >= 2 && value.length <= 128 && !/\s/.test(value)) out.push(value);
  }
  return out;
}

/** Whether `needle` appears in `haystack` as a whole token, not inside a longer one ("pi-2" is not in "pi-21"). */
function mentions(haystack: string, needle: string): boolean {
  let from = 0;
  for (;;) {
    const at = haystack.indexOf(needle, from);
    if (at < 0) return false;
    const before = haystack[at - 1];
    const after = haystack[at + needle.length];
    const boundary = (char: string | undefined) => char === undefined || !/[\w-]/.test(char);
    if (boundary(before) && boundary(after)) return true;
    from = at + 1;
  }
}

/**
 * The identifiers that name this very occurrence: an `id` field or one
 * ending in `_id`/`Id` (`run_id`, `job_id`). A bot's or an agent's name is
 * shared by every conversation that used it; a run's id is not.
 */
export function eventOwnIdentifiers(event: PluginEvent): string[] {
  const payload = event.payload;
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) return [];
  const own = new Set(
    Object.entries(payload as Record<string, unknown>)
      .filter(([key]) => key === "id" || /(_id|Id)$/.test(key))
      .map(([, value]) => String(value)),
  );
  return eventIdentifiers(event).filter((id) => own.has(id));
}

/**
 * Whether the conversation's tool runs started what this event is about.
 * An event that names its own run (`run_id`) is the conversation's only when
 * that id is: two conversations that asked the same bot each answer their own
 * run, not the other's as well.
 */
export function eventBelongsTo(event: PluginEvent, messages: ChatMessage[]): boolean {
  const own = eventOwnIdentifiers(event);
  const ids = own.length > 0 ? own : eventIdentifiers(event);
  if (ids.length === 0) return false;
  const pluginPrefix = `${event.plugin}.`;
  for (const message of messages) {
    for (const run of message.toolRuns ?? []) {
      if (!run.name.startsWith(pluginPrefix)) continue;
      const text = `${run.arguments ?? ""}\n${run.result ?? ""}`;
      if (ids.some((id) => mentions(text, id))) return true;
    }
  }
  return false;
}

/** The turn that hands the events to the model, which decides what to tell the person. */
export function eventTurnText(events: PluginEvent[]): string {
  const lines = events.map((event) => JSON.stringify({ plugin: event.plugin, type: event.type, payload: event.payload }));
  return [
    "[Plugin events - not written by the person]",
    "The tools you ran in this conversation published these events:",
    ...lines,
    "`closed_by` says who ended an agent: \"person\" (they closed it on purpose), \"agent\" (it exited by itself) or \"tool\" (stop_agent). Without it, the person may have caused the event. Do not restart, retry or redo anything because of an event.",
    "An `output` field is the end of the agent's screen when its turn finished: report what it found from it.",
    "A `notice` field is a question the person answers with buttons shown under your reply: just put the question to them, without listing the options as commands.",
    "Tell the person briefly, in their language, what happened. If an event asks a question or needs a decision, ask them and wait for their answer.",
  ].join("\n");
}
