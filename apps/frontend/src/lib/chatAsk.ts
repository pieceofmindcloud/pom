// A turn a plugin asks of the network's model and waits for (plugin host SDK
// version 12, `plugin(code).chat.ask`): the voice assistant's commands, for
// one. It runs without the Chat screen: the reply streams from
// `/v1/chat/completions` with this node's chat key, and both turns are kept in
// one conversation of the Chat's history per plugin ("<plugin>: voice"), so
// the person finds them there and the next question carries the context.
import { api, streamSse } from "./api";
import { newId, readChatSessions, saveChatSession, turnsOnly, type ChatMessage, type ChatSession } from "./chatStore";

export interface ChatAnswer {
  text: string;
  model: string;
  /** The conversation the turns were kept in. */
  session: string;
}

const MAX_TEXT = 16_000;
/** The longest instruction a plugin may send with a turn. */
const MAX_SYSTEM = 2000;
/** Turns of the conversation sent with a question: enough context, short prompts. */
const HISTORY_TURNS = 12;

/** The conversation of `plugin`'s turns, marked so the next ask finds it. */
function sessionFor(plugin: string, model: string): ChatSession {
  const found = readChatSessions().find((session) => session.askedBy === plugin);
  if (found) return found;
  return {
    id: newId(),
    title: `${plugin}: voice`,
    titled: true,
    model,
    modelAtStart: model,
    thinkingEnabled: false,
    askedBy: plugin,
    messages: [],
    updatedAt: new Date().toISOString(),
  };
}

/** The model to answer: the one asked for, else the last conversation's, else the first the network serves. */
export async function pickModel(asked?: string): Promise<string> {
  if (asked) return asked;
  const recent = readChatSessions().find((session) => session.model && session.messages.length > 0)?.model;
  const served = await api.get<{ data?: Array<{ id: string }> }>("/v1/models").then((r) => (r.data ?? []).map((m) => m.id));
  if (recent && served.includes(recent)) return recent;
  if (served[0]) return served[0];
  throw new Error("the network serves no model");
}

/** Sends `text` as a turn and resolves with the whole reply. */
export async function askChat(
  text: string,
  options: { from: string; model?: string; system?: string; signal?: AbortSignal },
): Promise<ChatAnswer> {
  const question = text.slice(0, MAX_TEXT).trim();
  if (!question) throw new Error("empty question");
  const model = await pickModel(options.model);
  let session = sessionFor(options.from, model);
  const user: ChatMessage = { id: newId(), role: "user", content: question, at: new Date().toISOString() };
  const history = [...turnsOnly(session.messages).slice(-HISTORY_TURNS), user];
  session = { ...session, model, messages: [...session.messages, user] };
  saveChatSession(session);

  let reply = "";
  let failure = "";
  try {
    for await (const data of streamSse(
      "/v1/chat/completions",
      {
        model,
        session: session.id,
        stream: true,
        thinking_enabled: false,
        messages: [
          // How to answer (a voice assistant asks for short replies); sent with
          // every turn, never kept in the conversation.
          ...(options.system?.trim() ? [{ role: "system", content: options.system.trim().slice(0, MAX_SYSTEM) }] : []),
          ...history.map((message) => ({ role: message.role, content: message.content })),
        ],
      },
      options.signal,
    )) {
      if (data === "[DONE]") break;
      try {
        const chunk = JSON.parse(data);
        const error = chunk?.error?.message ?? (typeof chunk?.error === "string" ? chunk.error : "");
        if (error) failure = String(error);
        const delta = chunk?.choices?.[0]?.delta?.content;
        if (typeof delta === "string") reply += delta;
      } catch {
        // a line that is not JSON carries no token
      }
    }
  } catch (error) {
    failure = error instanceof Error ? error.message : String(error);
  }
  const answer: ChatMessage = {
    id: newId(),
    role: "assistant",
    content: reply,
    at: new Date().toISOString(),
    ...(failure && !reply ? { error: failure } : {}),
  };
  saveChatSession({ ...session, messages: [...session.messages, answer] });
  if (!reply && failure) throw new Error(failure);
  return { text: reply, model, session: session.id };
}
