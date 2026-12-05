// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import { McpClient, openAiTools, parsePluginList, toOpenAiName } from "./mcpClient";

interface Seen { url: string; method: string; body?: { method?: string }; session?: string | null }

/** A fake `/mcp`: initialize answers with a session id, tools/list reflects what was opened. */
function fakeServer() {
  const seen: Seen[] = [];
  const open = new Set<string>();
  const fetchImpl = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = init?.method ?? "GET";
    const headers = new Headers(init?.headers);
    const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
    seen.push({ url, method, body, session: headers.get("mcp-session-id") });
    if (method === "GET") return new Response(null, { status: 405 });
    if (method === "DELETE") return new Response(null, { status: 200 });
    if (!body?.id && body?.id !== 0) return new Response(null, { status: 202 });
    const reply = (result: unknown, extra: Record<string, string> = {}) =>
      new Response(JSON.stringify({ jsonrpc: "2.0", id: body.id, result }), {
        status: 200,
        headers: { "content-type": "application/json", ...extra },
      });
    if (body.method === "initialize") {
      for (const code of new URL(url).searchParams.get("plugins")?.split(",") ?? []) open.add(code);
      return reply(
        { protocolVersion: body.params.protocolVersion, capabilities: { tools: { listChanged: true }, logging: {} }, serverInfo: { name: "pom", version: "1" } },
        { "mcp-session-id": "sess-1" },
      );
    }
    if (body.method === "tools/call") {
      if (body.params.name === "pom.open_plugin") open.add(body.params.arguments.code);
      return reply({ content: [{ type: "text", text: "ok" }], isError: false });
    }
    if (body.method === "tools/list") {
      const tools = [{ name: "pom.plugins", inputSchema: { type: "object" } }];
      if (open.has("harness")) {
        tools.push({ name: "harness.send_message", inputSchema: { type: "object" } });
        tools.push({ name: "harness.kill", inputSchema: { type: "object" }, annotations: { destructiveHint: true } } as never);
      }
      return reply({ tools });
    }
    return reply({});
  }) as typeof fetch;
  return { seen, fetchImpl };
}

describe("McpClient", () => {
  it("connect sends initialize with the plugins query and keeps the session id", async () => {
    const server = fakeServer();
    const client = await McpClient.connect(["harness"], { fetch: server.fetchImpl });
    const init = server.seen.find((s) => s.body?.method === "initialize")!;
    expect(new URL(init.url).pathname).toBe("/mcp");
    expect(new URL(init.url).searchParams.get("plugins")).toBe("harness");
    expect(client.sessionId).toBe("sess-1");
    await client.listTools();
    expect(server.seen.find((s) => s.body?.method === "tools/list")!.session).toBe("sess-1");
    client.dispose();
  });

  it("listTools after open includes harness.*", async () => {
    const server = fakeServer();
    const client = await McpClient.connect([], { fetch: server.fetchImpl });
    expect((await client.listTools()).map((t) => t.name)).toEqual(["pom.plugins"]);
    await client.open("harness");
    const tools = await client.listTools();
    expect(tools.map((t) => t.name)).toContain("harness.send_message");
    expect(tools.find((t) => t.name === "harness.kill")!.destructive).toBe(true);
    client.dispose();
  });
});

describe("helpers", () => {
  it("maps dotted names for OpenAI and back", () => {
    expect(toOpenAiName("harness.send_message")).toBe("harness__send_message");
    const set = openAiTools([{ name: "harness.send_message", inputSchema: { type: "object" }, destructive: false }]);
    expect(set.tools[0].function.name).toBe("harness__send_message");
    expect(set.byName.get("harness__send_message")!.name).toBe("harness.send_message");
  });

  it("leaves out the describe-and-call tools: the Chat opens a plugin instead", () => {
    const tool = (name: string) => ({ name, inputSchema: { type: "object" }, destructive: false });
    const set = openAiTools(["pom.plugins", "pom.open_plugin", "pom.close_plugin", "pom.plugin_tools", "pom.call"].map(tool));
    expect(set.tools.map((entry) => entry.function.name)).toEqual(["pom__plugins", "pom__open_plugin", "pom__close_plugin"]);
  });

  it("parses the pom.plugins lines", () => {
    expect(parsePluginList("harness - Agents (4 tools, open)\nchat - Talk (2 tools)")).toEqual([
      { code: "harness", summary: "Agents", tools: 4, open: true },
      { code: "chat", summary: "Talk", tools: 2, open: false },
    ]);
  });
});
