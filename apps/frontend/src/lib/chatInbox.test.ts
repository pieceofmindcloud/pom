// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import {
  chatEventTurnStarted,
  chatTurnRefused,
  chatTurnStarted,
  chatTurnsSettled,
  onChatReply,
  postToChat,
  subscribeChatInbox,
  type ChatInboxMessage,
  type ChatReply,
} from "./chatInbox";

describe("chat inbox", () => {
  it("keeps a message until the Chat listens, then delivers live ones at once", () => {
    postToChat("turn on the lights", { from: "whisper" });
    const seen: ChatInboxMessage[] = [];
    const stop = subscribeChatInbox((message) => seen.push(message));
    expect(seen).toMatchObject([{ text: "turn on the lights", submit: true, from: "whisper" }]);
    postToChat("draft only", { from: "whisper", submit: false });
    expect(seen[1]).toEqual({ text: "draft only", submit: false, from: "whisper" });
    expect(seen[0].answer).toBeTypeOf("function");
    postToChat("   ", { from: "whisper" });
    expect(seen).toHaveLength(2);
    stop();
  });

  it("hands a turn to one Chat only, the last mounted one still open", () => {
    const first: ChatInboxMessage[] = [];
    const second: ChatInboxMessage[] = [];
    const stopFirst = subscribeChatInbox((message) => first.push(message));
    const stopSecond = subscribeChatInbox((message) => second.push(message));
    postToChat("veja as últimas notícias", { from: "jarvis" });
    expect(first).toHaveLength(0);
    expect(second).toHaveLength(1);
    stopSecond();
    postToChat("e a previsão do tempo", { from: "jarvis" });
    expect(first.map((m) => m.text)).toEqual(["e a previsão do tempo"]);
    stopFirst();
  });

  it("skips a Chat whose window's iframe is gone without unsubscribing", () => {
    const frame = document.createElement("iframe");
    document.body.appendChild(frame);
    const inner = frame.contentWindow!;
    const box = (window as unknown as { __pomChatInbox: { listeners: Set<(m: ChatInboxMessage) => void>; frames: Map<unknown, Window> } }).__pomChatInbox;
    const orphan: ChatInboxMessage[] = [];
    const orphanListener = (message: ChatInboxMessage) => orphan.push(message);
    const main: ChatInboxMessage[] = [];
    const stopMain = subscribeChatInbox((message) => main.push(message));
    // a Chat window mounted after the panel's Chat, then closed abruptly
    box.listeners.add(orphanListener);
    box.frames.set(orphanListener, inner);
    frame.remove();
    postToChat("veja as últimas notícias", { from: "jarvis" });
    expect(orphan).toHaveLength(0);
    expect(main).toHaveLength(1);
    expect(box.listeners.has(orphanListener)).toBe(false);
    stopMain();
  });

  it("hands the reply back once its stream ended, and later replies of that conversation to the plugin", async () => {
    let message: ChatInboxMessage | null = null;
    const stop = subscribeChatInbox((m) => (message = m));
    const reply = postToChat("abre um agente", { from: "jarvis", instruction: "be brief" });
    expect(message).toMatchObject({ text: "abre um agente", instruction: "be brief" });
    chatTurnStarted(message!, "r1", "s1");
    const store: Record<string, { content: string; error?: string }> = {};
    const find = (_session: string, id: string) => store[id];
    // the empty reply is there before its stream starts: not an answer yet
    store.r1 = { content: "" };
    chatTurnsSettled(find, null);
    chatTurnsSettled(find, "s1"); // streaming
    store.r1 = { content: "Abri o agente pi-4." };
    chatTurnsSettled(find, "s1");
    chatTurnsSettled(find, null);
    await expect(reply).resolves.toEqual({ text: "Abri o agente pi-4." });

    const heard: ChatReply[] = [];
    const off = onChatReply("jarvis", (r) => heard.push(r));
    chatEventTurnStarted("r2", "s1");
    chatEventTurnStarted("r3", "other-session");
    chatTurnsSettled(find, "s1");
    store.r2 = { content: "O agente terminou." };
    store.r3 = { content: "not ours" };
    chatTurnsSettled(find, null);
    expect(heard).toEqual([{ text: "O agente terminou.", followUp: true }]);
    off();
    stop();
  });

  it("says why when the Chat does not take the turn", async () => {
    let message: ChatInboxMessage | null = null;
    const stop = subscribeChatInbox((m) => (message = m));
    const reply = postToChat("oi", { from: "jarvis" });
    chatTurnRefused(message!, "busy");
    await expect(reply).resolves.toEqual({ text: "", error: "busy" });
    stop();
  });

  it("tells the plugin the reply's text while it is written", async () => {
    let message: ChatInboxMessage | null = null;
    const stop = subscribeChatInbox((m) => (message = m));
    const seen: string[] = [];
    const reply = postToChat("abre", { from: "jarvis", onProgress: (text) => seen.push(text) });
    chatTurnStarted(message!, "p1", "s9");
    const store: Record<string, { content: string }> = { p1: { content: "" } };
    const find = (_s: string, id: string) => store[id];
    chatTurnsSettled(find, "s9");
    store.p1 = { content: "[voice] Abrindo o Harness. [/voice]" };
    chatTurnsSettled(find, "s9");
    chatTurnsSettled(find, "s9");
    store.p1 = { content: "[voice] Abrindo o Harness. [/voice]\n\nPronto." };
    chatTurnsSettled(find, null);
    await expect(reply).resolves.toEqual({ text: "[voice] Abrindo o Harness. [/voice]\n\nPronto." });
    expect(seen).toEqual(["[voice] Abrindo o Harness. [/voice]"]);
    stop();
  });
});
