// Text a plugin hands to the POM Chat (plugin host SDK version 11,
// `plugin(code).chat.send`): the Whisper plugin's voice commands, for one.
// The inbox lives on the top window of the panel, so a plugin screen drawn in
// a dock window's iframe reaches the Chat of the main panel. A message waits
// until the Chat is mounted; with `submit` the Chat sends it as a turn, else
// it fills the composer.
//
// A submitted message resolves with the Chat's reply once the turn ends, its
// tool rounds included (host SDK 14): the voice assistant speaks it. The
// conversation is the Chat's own, with its plugin tools and events; when an
// event of it makes the Chat answer again, the plugin that spoke there hears
// that reply too (`onChatReply`).

import { trace } from "./trace";

export interface ChatInboxMessage {
  text: string;
  submit: boolean;
  /** The plugin that sent it. */
  from: string;
  /** Sent with the turn to the model, not shown: "answer in one short sentence". */
  instruction?: string;
  /**
   * What the person said, when `text` is a request made on their behalf (a
   * voice routine's step): the Chat shows this as the person's message and
   * folds `text` into a closed chip under it. Empty: the chip alone (a second
   * routine of the same phrase). Host version 15.
   */
  said?: string;
  /** Called once with the reply (submitted messages only). */
  answer?: (reply: ChatReply) => void;
  /** Called with the reply's text so far while it is written (tool rounds included). */
  progress?: (text: string) => void;
  /** Called as each tool call of the reply starts, before it runs (host version 15). */
  tool?: (call: ChatToolCall) => void;
}

/** A tool call the Chat starts in a plugin's turn: the OpenAI name (`harness__read_agent`) and its arguments. */
export interface ChatToolCall {
  name: string;
  arguments: string;
}

/** The Chat's answer to a turn a plugin started, or to an event of its conversation. */
export interface ChatReply {
  text: string;
  /** Why there is no answer: the Chat was busy, no model, or the stream failed. */
  error?: string;
  /** The reply came after an event, not after the plugin's own turn. */
  followUp?: boolean;
}

type Listener = (message: ChatInboxMessage) => void;
type ReplyListener = (reply: ChatReply) => void;

interface Waiter {
  replyId: string;
  sessionId: string;
  answer: (reply: ChatReply) => void;
  progress?: (text: string) => void;
  tool?: (call: ChatToolCall) => void;
  /** The text last handed to `progress`. */
  shown?: string;
  /**
   * Its stream was seen running. The Chat adds the empty reply before the
   * stream starts (it first lists the plugin tools), so "not streaming" alone
   * would hand back an empty reply.
   */
  streamed?: boolean;
}

interface Inbox {
  pending: ChatInboxMessage[];
  listeners: Set<Listener>;
  /** The window of each listener's Chat: the panel's own, or a window's iframe. */
  frames?: Map<Listener, Window>;
  waiters?: Waiter[];
  /** The conversations a plugin spoke in, by session id. */
  spokenIn?: Map<string, string>;
  replyListeners?: Map<string, Set<ReplyListener>>;
}

const MAX_TEXT = 16_000;
const MAX_INSTRUCTION = 2000;

function inbox(): Inbox {
  let scope: Window = window;
  try {
    // same origin: the panel that holds the Chat
    if (window.top && window.top.location.origin === window.location.origin) scope = window.top;
  } catch {
    // another origin: stay on this window
  }
  const holder = scope as unknown as { __pomChatInbox?: Inbox };
  holder.__pomChatInbox ??= { pending: [], listeners: new Set() };
  return holder.__pomChatInbox;
}

/**
 * Hands `text` to the Chat; opens the Chat screen when nobody listens. A
 * submitted message resolves with the reply when the turn ends.
 */
export function postToChat(
  text: string,
  options: { submit?: boolean; from: string; instruction?: string; said?: string; onProgress?: (text: string) => void; onTool?: (call: ChatToolCall) => void },
): Promise<ChatReply> {
  const submit = options.submit ?? true;
  const body = text.slice(0, MAX_TEXT);
  if (!body.trim()) return Promise.resolve({ text: "", error: "empty text" });
  let answer: (reply: ChatReply) => void = () => {};
  const replied = new Promise<ChatReply>((resolve) => (answer = resolve));
  const instruction = options.instruction?.trim().slice(0, MAX_INSTRUCTION);
  const message: ChatInboxMessage = {
    text: body,
    submit,
    from: options.from,
    ...(instruction ? { instruction } : {}),
    ...(typeof options.said === "string" ? { said: options.said.slice(0, MAX_TEXT) } : {}),
    ...(submit ? { answer } : {}),
    ...(submit && options.onProgress ? { progress: options.onProgress } : {}),
    ...(submit && options.onTool ? { tool: options.onTool } : {}),
  };
  if (!submit) answer({ text: "" });
  deliver(message);
  return replied;
}

/**
 * Whether the Chat in `frame` still exists. A Chat drawn in a window's iframe
 * that was closed may not have unsubscribed (removing an iframe does not
 * always run its cleanup), and its listener would still take turns.
 */
function frameAlive(frame: Window | undefined): boolean {
  if (!frame) return true;
  try {
    if (frame.closed) return false;
    if (frame === frame.top) return true;
    const element = frame.frameElement;
    return !element || element.isConnected;
  } catch {
    return false;
  }
}

/**
 * One Chat takes each message: the one mounted last that still exists. Every
 * mounted Chat used to take it, so a Chat window open beside another Chat
 * (or one closed without unsubscribing) sent the same turn twice, and its
 * tool calls and the events they raised ran twice too.
 */
function deliver(message: ChatInboxMessage) {
  const box = inbox();
  const live = [...box.listeners].filter((listener) => {
    if (frameAlive(box.frames?.get(listener))) return true;
    box.listeners.delete(listener);
    box.frames?.delete(listener);
    return false;
  });
  const chat = live.at(-1);
  trace({
    source: "chat",
    kind: "chat.inbox.deliver",
    summary: `${message.from} -> ${chat ? `1 of ${live.length} open Chat(s)` : "no Chat open, opening one"}: ${message.text}`,
    payload: { from: message.from, text: message.text, submit: message.submit, live_chats: live.length },
  });
  if (chat) {
    chat(message);
    return;
  }
  box.pending.push(message);
  openChatScreen();
}

/** The Chat started the turn of `message`: its reply goes back when it ends. */
export function chatTurnStarted(message: ChatInboxMessage, replyId: string, sessionId: string): void {
  if (!message.answer) return;
  const box = inbox();
  (box.waiters ??= []).push({ replyId, sessionId, answer: message.answer, progress: message.progress, tool: message.tool });
  (box.spokenIn ??= new Map()).set(sessionId, message.from);
}

/** The Chat did not take the turn (busy, no model). */
export function chatTurnRefused(message: ChatInboxMessage, error: string): void {
  message.answer?.({ text: "", error });
}

/** The Chat answers an event in `sessionId`: the plugin that spoke there hears the reply. */
export function chatEventTurnStarted(replyId: string, sessionId: string): void {
  const box = inbox();
  const from = box.spokenIn?.get(sessionId);
  const listeners = from ? box.replyListeners?.get(from) : undefined;
  if (!listeners || listeners.size === 0) return;
  (box.waiters ??= []).push({
    replyId,
    sessionId,
    answer: (reply) => listeners.forEach((listener) => listener({ ...reply, followUp: true })),
  });
}

/**
 * Called by the Chat when its messages or its stream change: every awaited
 * reply whose stream ended (`streamingSessionId` is another conversation, or
 * none) is handed back. `find` reads a reply by id in a conversation.
 */
export function chatTurnsSettled(
  find: (sessionId: string, replyId: string) => { content: string; error?: string } | undefined,
  streamingSessionId: string | null,
): void {
  const box = inbox();
  if (!box.waiters?.length) return;
  box.waiters = box.waiters.filter((waiter) => {
    if (waiter.sessionId === streamingSessionId) {
      waiter.streamed = true;
      const partial = waiter.progress ? find(waiter.sessionId, waiter.replyId)?.content : undefined;
      if (partial && partial !== waiter.shown) {
        waiter.shown = partial;
        try {
          waiter.progress!(partial);
        } catch {
          // the plugin's handler failed: the turn goes on
        }
      }
      return true;
    }
    const reply = find(waiter.sessionId, waiter.replyId);
    if (!reply) return true;
    // not started yet: wait, unless the reply already holds its outcome
    if (!waiter.streamed && !reply.content.trim() && !reply.error) return true;
    waiter.answer(reply.content.trim() ? { text: reply.content } : { text: "", error: reply.error || "empty reply" });
    return false;
  });
}

/**
 * The Chat starts tool calls in the conversation `sessionId`: the plugin whose
 * turn it streams hears each one before it runs (a voice assistant says what
 * is being done, so the model need not announce it in text).
 */
export function chatToolsStarted(sessionId: string, calls: ChatToolCall[]): void {
  const waiter = inbox().waiters?.find((item) => item.sessionId === sessionId && item.tool);
  if (!waiter) return;
  for (const call of calls) {
    try {
      waiter.tool!({ name: call.name, arguments: call.arguments });
    } catch {
      // the plugin's handler failed: the turn goes on
    }
  }
}

/** Replies of `from`'s conversations that followed an event (host SDK 14 `chat.onReply`). */
export function onChatReply(from: string, listener: ReplyListener): () => void {
  const box = inbox();
  const map = (box.replyListeners ??= new Map());
  const set = map.get(from) ?? new Set<ReplyListener>();
  set.add(listener);
  map.set(from, set);
  return () => {
    set.delete(listener);
  };
}

function openChatScreen() {
  let target: Window = window;
  try {
    if (window.top && window.top.location.origin === window.location.origin) target = window.top;
  } catch {
    // keep this window
  }
  const base = "/admin-ui";
  if (!target.location.pathname.startsWith(`${base}/chat`)) {
    target.history.pushState({}, "", `${base}/chat`);
    target.dispatchEvent(new PopStateEvent("popstate"));
  }
}

/** The Chat listens while mounted; what waited is delivered at once. */
export function subscribeChatInbox(listener: Listener): () => void {
  const box = inbox();
  // the last one mounted takes the messages: delete-then-add keeps that order
  box.listeners.delete(listener);
  box.listeners.add(listener);
  (box.frames ??= new Map()).set(listener, window);
  const waiting = box.pending.splice(0);
  waiting.forEach((message) => listener(message));
  return () => {
    box.listeners.delete(listener);
    box.frames?.delete(listener);
  };
}
