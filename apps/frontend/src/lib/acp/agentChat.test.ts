// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { agentPrompt, messagesOf, replyOf } from "./agentChat";
import { applyUpdate, emptyConversation } from "./session";

const fold = (updates: Parameters<typeof applyUpdate>[1][]) => updates.reduce(applyUpdate, emptyConversation());

describe("the Chat answered by an ACP agent", () => {
  it("writes the agent's text, thoughts and tool calls into one reply", () => {
    const reply = replyOf(
      fold([
        { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "pensando" } },
        { sessionUpdate: "tool_call", toolCallId: "t1", title: "pom__open_plugin", status: "in_progress", rawInput: { code: "harness" } },
        { sessionUpdate: "tool_call_update", toolCallId: "t1", status: "completed", content: [{ type: "content", content: { type: "text", text: "aberto" } }] },
        { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Pron" } },
        { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "to" } },
      ] as never),
    );
    expect(reply.content).toBe("Pronto");
    expect(reply.reasoning).toBe("pensando");
    expect(reply.toolRuns).toEqual([{ name: "pom__open_plugin", arguments: '{"code":"harness"}', result: "aberto" }]);
  });

  it("turns a replayed session into the person's turns and the replies", () => {
    const messages = messagesOf(
      fold([
        { sessionUpdate: "user_message_chunk", content: { type: "text", text: "oi" } },
        { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "olá" } },
        { sessionUpdate: "user_message_chunk", content: { type: "text", text: "e aí" } },
        { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "tudo bem" } },
      ] as never),
      "2026-12-02T00:00:00.000Z",
    );
    expect(messages.map((message) => [message.role, message.content])).toEqual([
      ["user", "oi"],
      ["assistant", "olá"],
      ["user", "e aí"],
      ["assistant", "tudo bem"],
    ]);
  });

  it("sends images as image blocks and names the plugins opened with @", () => {
    const blocks = agentPrompt(
      {
        id: "u",
        role: "user",
        content: "veja",
        at: "",
        requestContent: [
          { type: "text", text: "veja" },
          { type: "image_url", image_url: { url: "data:image/png;base64,AAAA" } },
        ],
      },
      ["harness"],
    );
    expect(blocks[0]).toMatchObject({ type: "text" });
    expect((blocks[0] as { text: string }).text).toContain("harness");
    expect(blocks.slice(1)).toEqual([
      { type: "text", text: "veja" },
      { type: "image", mimeType: "image/png", data: "AAAA" },
    ]);
    expect(agentPrompt({ id: "u", role: "user", content: "oi", at: "" }, [])).toEqual([{ type: "text", text: "oi" }]);
  });
});
