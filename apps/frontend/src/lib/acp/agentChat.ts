/**
 * The Chat answered by an ACP agent of this machine (Goose): one connection
 * per agent, shared by every conversation, the turn written into the Chat's
 * own messages, and the agent's sessions as conversations.
 *
 * A conversation keeps the agent's session id (`ChatSession.agent`); a turn
 * on a connection that has not seen that session loads it first, and the
 * replayed history is ignored (the Chat already holds it).
 */
import type { ContentBlock, SessionNotification } from "@agentclientprotocol/sdk";
import { api, openPlugin } from "../api";
import type { ChatMessage, ChatToolRun } from "../chatStore";
import { chatAgentKey, type ChatAgent } from "../types";
import { openAcp, type AcpConnection, type AcpSessionInfo, type ModelChoice } from "./connection";
import { applyUpdate, emptyConversation, type AcpConversation, type AcpPermission } from "./session";

type SessionUpdate = SessionNotification["update"];

/** Asked when the agent wants permission for a tool: resolves with an option id, or null to decline. */
export type PermissionAsker = (request: AcpPermission) => Promise<string | null>;

let askPermission: PermissionAsker = async () => null;

/** The Chat's dialog for the agent's permission requests. */
export function setPermissionAsker(asker: PermissionAsker): () => void {
  askPermission = asker;
  return () => {
    if (askPermission === asker) askPermission = async () => null;
  };
}

interface Live {
  key: string;
  conn: AcpConnection;
  /** Sessions this connection created or loaded. */
  known: Set<string>;
  /** Where each session's updates go while a turn (or a load) runs. */
  listeners: Map<string, (update: SessionUpdate) => void>;
  /** The model choice of each session, as the agent last reported it. */
  models: Map<string, ModelChoice | null>;
  /** The reasoning level of each session, when the agent offers one. */
  thoughts: Map<string, ModelChoice | null>;
}

const connections = new Map<string, Promise<Live>>();

const STARTUP_TIMEOUT_MS = 120_000;

/** A stopped on-demand plugin is opened, and the agent waited for until it is ready. */
async function readyAgent(agent: ChatAgent, signal?: AbortSignal): Promise<ChatAgent> {
  if (agent.status === "ready") return agent;
  await openPlugin(agent.plugin_code);
  const deadline = Date.now() + STARTUP_TIMEOUT_MS;
  const key = chatAgentKey(agent);
  while (Date.now() < deadline) {
    if (signal?.aborted) throw new DOMException("aborted", "AbortError");
    await new Promise((resolve) => setTimeout(resolve, 1500));
    const listed = await api.get<{ agents: ChatAgent[] }>("/api/ui/chat/agents").catch(() => ({ agents: [] }));
    const current = listed.agents.find((entry) => chatAgentKey(entry) === key);
    if (current?.status === "ready") return current;
  }
  throw new Error(`${agent.name} did not start`);
}

function connect(agent: ChatAgent, signal?: AbortSignal): Promise<Live> {
  const key = chatAgentKey(agent);
  const existing = connections.get(key);
  if (existing) return existing;
  const listeners = new Map<string, (update: SessionUpdate) => void>();
  const opening = (async () => {
    const ready = await readyAgent(agent, signal);
    const conn = await openAcp(ready.proxy_path, {
      onUpdate: (notification) => listeners.get(notification.sessionId)?.(notification.update),
      onPermission: (_requestId, request) => askPermission(request),
    });
    const live: Live = { key, conn, known: new Set(), listeners, models: new Map(), thoughts: new Map() };
    void conn.closed.then(() => {
      if (connections.get(key) === opening) connections.delete(key);
    });
    return live;
  })();
  connections.set(key, opening);
  opening.catch(() => {
    if (connections.get(key) === opening) connections.delete(key);
  });
  return opening;
}

/** The session a conversation continues on this connection: created, or loaded once. */
async function sessionFor(live: Live, agent: ChatAgent, sessionId: string | undefined): Promise<string> {
  if (sessionId && live.known.has(sessionId)) return sessionId;
  if (sessionId && live.conn.canLoad) {
    // The replay goes nowhere: the conversation already holds those turns.
    const loaded = await live.conn.loadSession(sessionId, agent.cwd).catch(() => null);
    if (loaded) {
      live.known.add(sessionId);
      live.models.set(sessionId, loaded.model);
      live.thoughts.set(sessionId, loaded.thought ?? null);
      return sessionId;
    }
  }
  const created = await live.conn.newSession(agent.cwd);
  live.known.add(created.sessionId);
  live.models.set(created.sessionId, created.model);
  live.thoughts.set(created.sessionId, created.thought ?? null);
  return created.sessionId;
}

/** The reply the Chat draws from what the agent sent during one turn. */
export function replyOf(conversation: AcpConversation): Partial<ChatMessage> {
  const text: string[] = [];
  const thoughts: string[] = [];
  const toolRuns: ChatToolRun[] = [];
  for (const item of conversation.items) {
    if (item.kind === "agent") text.push(item.text);
    else if (item.kind === "thought") thoughts.push(item.text);
    else if (item.kind === "plan") thoughts.push(item.entries.map((entry) => `- [${entry.status === "completed" ? "x" : " "}] ${entry.content}`).join("\n"));
    else if (item.kind === "tool") {
      toolRuns.push({
        name: item.call.title || item.call.toolKind || "tool",
        arguments: item.call.input === undefined ? "" : JSON.stringify(item.call.input),
        result: item.call.output ?? "",
        ...(item.call.status === "failed" ? { isError: true } : {}),
      });
    }
  }
  return {
    content: text.join("\n\n"),
    reasoning: thoughts.join("\n\n") || undefined,
    toolRuns: toolRuns.length > 0 ? toolRuns : undefined,
  };
}

/** A replayed session as the Chat's messages: each person's turn, then the agent's reply to it. */
export function messagesOf(conversation: AcpConversation, at: string): ChatMessage[] {
  const messages: ChatMessage[] = [];
  let turn: AcpConversation = emptyConversation();
  let n = 0;
  const flush = () => {
    if (turn.items.length === 0) return;
    messages.push({ id: `agent-${n++}`, role: "assistant", at, ...replyOf(turn), content: replyOf(turn).content ?? "" });
    turn = emptyConversation();
  };
  for (const item of conversation.items) {
    if (item.kind === "user") {
      flush();
      messages.push({ id: `agent-${n++}`, role: "user", content: item.text, at });
    } else if (item.kind !== "permission") {
      turn = { items: [...turn.items, item] };
    }
  }
  flush();
  return messages;
}

export interface AgentTurn {
  agent: ChatAgent;
  /** The conversation's agent session, when it already has one. */
  sessionId?: string;
  prompt: ContentBlock[];
  /** The Chat's model: picked in the agent when it is one of the agent's models. */
  model?: string | null;
  /** The Chat's Think choice: applied when the agent offers a reasoning level. */
  thinking?: boolean;
  signal: AbortSignal;
  /** Called with the session id as soon as it is known (before the reply). */
  onSession: (sessionId: string) => void;
  onReply: (reply: Partial<ChatMessage>) => void;
}

const OFF = /^(off|none|disabled?|no)$/i;

/** The Chat's model and Think choice, set in the agent session when they differ from it. */
async function applyChoices(live: Live, sessionId: string, model: string | null | undefined, thinking: boolean | undefined) {
  const models = live.models.get(sessionId);
  if (models && model && model !== models.current && models.options.some((option) => option.value === model)) {
    await live.conn.setModel(sessionId, models.configId, model).catch(() => undefined);
    live.models.set(sessionId, { ...models, current: model });
  }
  const thought = live.thoughts.get(sessionId);
  if (thought && thinking !== undefined) {
    const off = thought.options.find((option) => OFF.test(option.value));
    const on = thought.options.find((option) => !OFF.test(option.value));
    const want = thinking ? on : off;
    if (want && want.value !== thought.current) {
      await live.conn.setModel(sessionId, thought.configId, want.value).catch(() => undefined);
      live.thoughts.set(sessionId, { ...thought, current: want.value });
    }
  }
}

/** Sends one turn and writes the reply as it arrives; a stop cancels the agent's turn. */
export async function runAgentTurn(turn: AgentTurn): Promise<void> {
  const live = await connect(turn.agent, turn.signal);
  const sessionId = await sessionFor(live, turn.agent, turn.sessionId);
  turn.onSession(sessionId);
  await applyChoices(live, sessionId, turn.model, turn.thinking);
  let conversation = emptyConversation();
  live.listeners.set(sessionId, (update) => {
    conversation = applyUpdate(conversation, update);
    turn.onReply(replyOf(conversation));
  });
  const cancel = () => void live.conn.cancel(sessionId).catch(() => undefined);
  turn.signal.addEventListener("abort", cancel);
  try {
    await live.conn.prompt(sessionId, turn.prompt);
    if (turn.signal.aborted) throw new DOMException("aborted", "AbortError");
  } finally {
    turn.signal.removeEventListener("abort", cancel);
    live.listeners.delete(sessionId);
  }
}

/** The agent's earlier sessions, newest first; none when it cannot list them. */
export async function listAgentSessions(agent: ChatAgent): Promise<AcpSessionInfo[]> {
  if (agent.status !== "ready") return [];
  const live = await connect(agent);
  const sessions = await live.conn.listSessions(agent.cwd);
  return [...sessions].sort((left, right) => (right.updatedAt ?? "").localeCompare(left.updatedAt ?? ""));
}

/** One of the agent's sessions as the Chat's messages (its replayed history). */
export async function loadAgentTranscript(agent: ChatAgent, sessionId: string): Promise<ChatMessage[]> {
  const live = await connect(agent);
  let conversation = emptyConversation();
  live.listeners.set(sessionId, (update) => {
    conversation = applyUpdate(conversation, update);
  });
  try {
    const loaded = await live.conn.loadSession(sessionId, agent.cwd);
    live.known.add(sessionId);
    live.models.set(sessionId, loaded.model);
    live.thoughts.set(sessionId, loaded.thought ?? null);
  } finally {
    live.listeners.delete(sessionId);
  }
  return messagesOf(conversation, new Date().toISOString());
}

/** Whether the agent takes images in a prompt. */
export async function agentTakesImages(agent: ChatAgent): Promise<boolean> {
  const live = await connect(agent);
  return live.conn.promptImages;
}

/** Closes every agent connection (tests, sign-out). */
export function closeAgentConnections() {
  for (const opening of connections.values()) void opening.then((live) => live.conn.close()).catch(() => undefined);
  connections.clear();
}

/**
 * One turn for an ACP agent: the person's text, images as image blocks,
 * files already inlined as text. The plugins the conversation opened with
 * `@` are named first, so the agent reaches them through its `pom` MCP
 * extension (the node's `/mcp`): `pom.plugin_tools` and `pom.call`, which
 * need no MCP session (Goose speaks the sessionless revision).
 */
export function agentPrompt(message: ChatMessage, openPlugins: string[]): ContentBlock[] {
  const blocks: ContentBlock[] = [];
  if (openPlugins.length > 0) {
    blocks.push({
      type: "text",
      text: `[POM plugins opened in this conversation: ${openPlugins.join(", ")}. Their tools are reached through the pom extension: see a plugin's tools with pom.plugin_tools (code = the plugin), then run one with pom.call (tool = its full name, arguments = its input).]`,
    });
  }
  const content = message.requestContent ?? message.content;
  const parts = typeof content === "string" ? [{ type: "text" as const, text: content }] : content;
  for (const part of parts) {
    if (part.type === "text") {
      if (part.text) blocks.push({ type: "text", text: part.text });
    } else {
      const data = /^data:([^;,]+);base64,(.*)$/s.exec(part.image_url.url);
      if (data) blocks.push({ type: "image", mimeType: data[1], data: data[2] });
    }
  }
  return blocks;
}
