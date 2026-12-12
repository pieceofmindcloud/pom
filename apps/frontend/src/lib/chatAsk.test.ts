// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const streamSse = vi.fn();
const get = vi.fn();
vi.mock("./api", () => ({
  api: { get: (...args: unknown[]) => get(...args) },
  streamSse: (...args: unknown[]) => streamSse(...args),
}));

import { askChat } from "./chatAsk";
import { readChatSessions } from "./chatStore";

function chunks(...parts: string[]) {
  return (async function* () {
    for (const part of parts) yield JSON.stringify({ choices: [{ delta: { content: part } }] });
    yield "[DONE]";
  })();
}

describe("askChat", () => {
  beforeEach(() => {
    localStorage.clear();
    streamSse.mockReset();
    get.mockReset();
    get.mockResolvedValue({ data: [{ id: "qwen" }, { id: "llama" }] });
  });

  it("answers with the whole reply and keeps both turns in the plugin's conversation", async () => {
    streamSse.mockReturnValueOnce(chunks("Olá", ", tudo bem?"));
    const answer = await askChat("oi", { from: "jarvis" });
    expect(answer).toMatchObject({ text: "Olá, tudo bem?", model: "qwen" });
    const [session] = readChatSessions();
    expect(session.askedBy).toBe("jarvis");
    expect(session.messages.map((m) => [m.role, m.content])).toEqual([
      ["user", "oi"],
      ["assistant", "Olá, tudo bem?"],
    ]);
    expect(streamSse.mock.calls[0][1]).toMatchObject({ model: "qwen", stream: true, session: session.id });
  });

  it("carries the conversation into the next question and keeps one conversation", async () => {
    streamSse.mockReturnValueOnce(chunks("primeira")).mockReturnValueOnce(chunks("segunda"));
    await askChat("um", { from: "jarvis", model: "llama" });
    await askChat("dois", { from: "jarvis", model: "llama" });
    expect(readChatSessions()).toHaveLength(1);
    const sent = streamSse.mock.calls[1][1] as { messages: Array<{ role: string; content: string }> };
    expect(sent.messages.map((m) => m.content)).toEqual(["um", "primeira", "dois"]);
  });

  it("sends the plugin's instruction first and does not keep it", async () => {
    streamSse.mockReturnValueOnce(chunks("Curto."));
    await askChat("explica", { from: "jarvis", system: "Answer in one short sentence." });
    const sent = streamSse.mock.calls[0][1] as { messages: Array<{ role: string; content: string }> };
    expect(sent.messages[0]).toEqual({ role: "system", content: "Answer in one short sentence." });
    expect(readChatSessions()[0].messages.map((m) => m.role)).toEqual(["user", "assistant"]);
  });

  it("rejects with the node's reason and keeps it on the reply", async () => {
    streamSse.mockImplementationOnce(() => {
      throw new Error("no deployment serves qwen");
    });
    await expect(askChat("oi", { from: "jarvis" })).rejects.toThrow("no deployment serves qwen");
    expect(readChatSessions()[0].messages[1].error).toBe("no deployment serves qwen");
  });

  it("refuses when the network serves no model", async () => {
    get.mockResolvedValueOnce({ data: [] });
    await expect(askChat("oi", { from: "jarvis" })).rejects.toThrow("serves no model");
  });
});
