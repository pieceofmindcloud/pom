// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, forgetChatApiKey } from "./api";
import { callEngine, engineModels, llmTurn } from "./chatEngine";

afterEach(() => {
  forgetChatApiKey();
  vi.unstubAllGlobals();
});

function json(value: unknown, status = 200) {
  return new Response(JSON.stringify(value), { status, headers: { "content-type": "application/json" } });
}

describe("plugin engine host helpers", () => {
  it("calls a same-origin engine route with the chat key, JSON body and abort signal", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input) === "/api/ui/chat-key") return json({ key: "sk-panel" });
      return json({ text: "hello" });
    });
    vi.stubGlobal("fetch", fetchMock);
    const controller = new AbortController();

    await expect(callEngine("basalt", "turn", { model: "qwen", max_tokens: 3 }, { signal: controller.signal }))
      .resolves.toEqual({ text: "hello" });

    const [url, init] = fetchMock.mock.calls[1] as unknown as [string, RequestInit];
    expect(url).toBe("/v1/engines/basalt/turn");
    expect(init.method).toBe("POST");
    expect(init.credentials).toBe("same-origin");
    expect(new Headers(init.headers).get("X-API-Key")).toBe("sk-panel");
    expect(new Headers(init.headers).get("Content-Type")).toBe("application/json");
    expect(JSON.parse(String(init.body))).toEqual({ model: "qwen", max_tokens: 3 });
    expect(init.signal).toBe(controller.signal);
  });

  it("preserves nested route segments and rejects with the node's error", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input) === "/api/ui/chat-key") return json({ key: "sk-panel" });
      return json({ error: { message: "route unavailable" } }, 503);
    });
    vi.stubGlobal("fetch", fetchMock);

    await expect(callEngine("my_engine", "route/with space", {}, {})).rejects.toMatchObject({
      name: "ApiError",
      status: 503,
      message: "route unavailable",
    });
    expect(fetchMock.mock.calls[1]?.[0]).toBe("/v1/engines/my_engine/route/with%20space");
  });

  it("lists only model ids annotated for the requested engine", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input) === "/api/ui/chat-key") return json({ key: "sk-panel" });
      return json({ data: [
        { id: "qwen", x_pom: { engine: "basalt" } },
        { id: "shared", x_pom: { engines: ["basalt", "strata"] } },
        { id: "llama", x_pom: null },
        { id: "other", x_pom: { engine: "strata" } },
      ] });
    });
    vi.stubGlobal("fetch", fetchMock);

    await expect(engineModels("basalt")).resolves.toEqual(["qwen", "shared"]);
    expect(fetchMock.mock.calls[1]?.[0]).toBe("/v1/models");
  });

  it("rejects a successful non-JSON engine answer with an Error", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      if (String(input) === "/api/ui/chat-key") return json({ key: "sk-panel" });
      return new Response("not json", { status: 200 });
    });
    vi.stubGlobal("fetch", fetchMock);

    await expect(callEngine("basalt", "turn", {})).rejects.toBeInstanceOf(ApiError);
  });

  it("sends a micro-turn to /v1/turn with the model the Chat would use", async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url === "/api/ui/chat-key") return json({ key: "sk-panel" });
      if (url.startsWith("/v1/models")) return json({ data: [{ id: "qwen4" }, { id: "other" }] });
      return json({ text: "Hi", listen: false, p_listen: 0.1 });
    });
    vi.stubGlobal("fetch", fetchMock);
    const controller = new AbortController();

    await expect(llmTurn({ messages: [{ role: "user", content: "hello" }] }, { signal: controller.signal }))
      .resolves.toEqual({ text: "Hi", listen: false, p_listen: 0.1 });

    const call = fetchMock.mock.calls.find(([input]) => String(input) === "/v1/turn") as unknown as [string, RequestInit];
    expect(call).toBeDefined();
    const [, init] = call;
    expect(init.method).toBe("POST");
    expect(new Headers(init.headers).get("X-API-Key")).toBe("sk-panel");
    expect(JSON.parse(String(init.body))).toEqual({ messages: [{ role: "user", content: "hello" }], model: "qwen4" });
    expect(init.signal).toBe(controller.signal);
  });

  it("rejects a micro-turn with the node's error", async () => {
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url === "/api/ui/chat-key") return json({ key: "sk-panel" });
      if (url.startsWith("/v1/models")) return json({ data: [{ id: "m" }] });
      return json({ error: { message: "the engine has no micro-turn route" } }, 409);
    }));
    await expect(llmTurn({ messages: [] })).rejects.toMatchObject({ status: 409, message: "the engine has no micro-turn route" });
  });
});
