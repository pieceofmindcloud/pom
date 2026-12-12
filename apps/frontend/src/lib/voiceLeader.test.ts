// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ANSWER_WAIT_MS, resetVoiceLeaderForTest, voiceLeader } from "./voiceLeader";

const CHANNEL = "pom-voice-leader";

describe("voiceLeader", () => {
  let other: BroadcastChannel;
  const heard: unknown[] = [];

  beforeEach(() => {
    resetVoiceLeaderForTest();
    heard.length = 0;
    other = new BroadcastChannel(CHANNEL);
    other.onmessage = (event) => heard.push(event.data);
  });
  afterEach(() => {
    other.close();
    vi.restoreAllMocks();
    resetVoiceLeaderForTest();
  });

  const settle = () => new Promise((resolve) => setTimeout(resolve, 30));

  it("leads at once in a focused tab and announces it", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    expect(voiceLeader().leading).toBe(true);
    await settle();
    expect(heard).toContainEqual(expect.objectContaining({ type: "claim" }));
  });

  it("steps down when another tab claims, and takes over again on focus", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(true);
    const changes: boolean[] = [];
    voiceLeader((leading) => changes.push(leading));
    other.postMessage({ type: "claim", id: "other-tab" });
    await settle();
    expect(changes).toEqual([false]);
    window.dispatchEvent(new Event("focus"));
    expect(changes).toEqual([false, true]);
  });

  it("an unfocused tab waits for a leader and leads when none answers", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    const changes: boolean[] = [];
    expect(voiceLeader((leading) => changes.push(leading)).leading).toBe(false);
    await new Promise((resolve) => setTimeout(resolve, ANSWER_WAIT_MS + 50));
    expect(changes).toEqual([true]);
  });

  it("an unfocused tab stays quiet when a leader answers", async () => {
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    other.onmessage = (event) => {
      if ((event.data as { type: string }).type === "who") other.postMessage({ type: "claim", id: "other-tab" });
    };
    const changes: boolean[] = [];
    voiceLeader((leading) => changes.push(leading));
    await new Promise((resolve) => setTimeout(resolve, ANSWER_WAIT_MS + 50));
    expect(changes).toEqual([]);
  });
});
