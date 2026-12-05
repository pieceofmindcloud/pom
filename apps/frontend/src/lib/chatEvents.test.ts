import { describe, expect, it } from "vitest";
import { eventBelongsTo, eventIdentifiers } from "./chatEvents";
import type { ChatMessage } from "./chatStore";

const started: ChatMessage[] = [{
  id: "a", role: "assistant", content: "", at: "",
  toolRuns: [{ name: "harness.start_agent", arguments: "{\"kind\":\"pi\"}", result: "{\"id\":\"pi-2\",\"name\":\"pi-yesno\"}", isError: false }],
}];

describe("chatEvents", () => {
  it("reads ids, not prose", () => {
    expect(eventIdentifiers({ plugin: "harness", type: "x", payload: { agent: "pi-2", summary: "the agent finished", n: 3 } })).toEqual(["pi-2", "3"]);
  });
  it("an event of an agent the conversation started is its own", () => {
    expect(eventBelongsTo({ plugin: "harness", type: "agent.finished", payload: { agent: "pi-2" } }, started)).toBe(true);
  });
  it("another agent, another plugin or no id is not", () => {
    expect(eventBelongsTo({ plugin: "harness", type: "agent.finished", payload: { agent: "pi-21" } }, started)).toBe(false);
    expect(eventBelongsTo({ plugin: "notes", type: "x", payload: { agent: "pi-2" } }, started)).toBe(false);
    expect(eventBelongsTo({ plugin: "harness", type: "x", payload: {} }, started)).toBe(false);
  });
});
