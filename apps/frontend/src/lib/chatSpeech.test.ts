// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("./chatImage", () => ({ withKey: (path: string, init: RequestInit) => fetch(path, init) }));

import { speakText, speechVoices } from "./chatSpeech";

describe("chatSpeech", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("lists the network's voices", async () => {
    const voices = [{ id: "kokoro:pf_dora", engine: "kokoro", name: "Dora", lang: "pt-BR", gender: "female", machines: ["a"] }];
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ voices }), { status: 200 })));
    expect(await speechVoices()).toEqual(voices);
  });

  it("posts the text and answers the WAV", async () => {
    const fetchMock = vi.fn(async () => new Response(new Blob(["RIFF"], { type: "audio/wav" }), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    const wav = await speakText("olá", { voice: "kokoro:pf_dora", speed: 1.2 });
    expect(wav.size).toBeGreaterThan(0);
    const [path, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(path).toBe("/api/ui/chat/speak");
    expect(JSON.parse(init.body as string)).toEqual({ text: "olá", voice: "kokoro:pf_dora", speed: 1.2 });
  });

  it("rejects with the node's reason", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ error: "no machine offers the voice" }), { status: 404 })));
    await expect(speakText("olá", { voice: "x" })).rejects.toThrow("no machine offers the voice");
  });
});
