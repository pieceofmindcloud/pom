// The Chat as an MCP client of its own node (`/mcp`, `crates/node/src/mcp.rs`):
// a thin wrapper over the SDK's `Client` + `StreamableHTTPClientTransport`.
// It connects with the panel session (same-origin cookies, no Authorization
// header), lists and calls tools, opens and closes plugins, and reports the
// plugins' events (`notifications/message`) and list changes. The helpers at
// the end turn MCP tools into OpenAI tools: OpenAI names forbid `.`, so
// `harness.send_message` travels to the model as `harness__send_message`.
//
// The SDK is loaded on connect, in its own chunk: the Chat's first paint does
// not wait for it, and a node without `/mcp` never downloads it.
import type { Client } from "@modelcontextprotocol/sdk/client/index.js";
import type { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";

async function loadSdk() {
  const [client, transport, types] = await Promise.all([
    import("@modelcontextprotocol/sdk/client/index.js"),
    import("@modelcontextprotocol/sdk/client/streamableHttp.js"),
    import("@modelcontextprotocol/sdk/types.js"),
  ]);
  return { Client: client.Client, Transport: transport.StreamableHTTPClientTransport, types };
}

export const PLUGINS_TOOL = "pom.plugins";
export const OPEN_TOOL = "pom.open_plugin";
export const CLOSE_TOOL = "pom.close_plugin";
/**
 * The way in for MCP clients that do not refresh their tools: describe a
 * plugin's tools, then call them through `pom.call`. The Chat refreshes after
 * `pom.open_plugin`, so it leaves both out: offered both ways, a model listed
 * a plugin's tools with `pom.plugin_tools` and stopped, since the tools it saw
 * were not among the ones it could call.
 */
export const DESCRIBE_ONLY_TOOLS = new Set(["pom.plugin_tools", "pom.call"]);

export interface McpTool {
  name: string;
  description?: string;
  inputSchema: Record<string, unknown>;
  /** `annotations.destructiveHint`: the Chat asks before calling it. */
  destructive: boolean;
}

export interface McpResult {
  /** The text parts of the result, joined: what the model reads. */
  text: string;
  isError: boolean;
  content: unknown[];
}

export interface PluginEvent {
  plugin: string;
  type: string;
  payload: unknown;
  /** Set by the Chat: its confirmation was answered by auto-approve, with this option's label. */
  autoApproved?: string;
}

export interface McpPluginInfo {
  code: string;
  summary: string;
  tools: number;
  open: boolean;
}

export interface McpConnectOptions {
  /** Defaults to `<origin>/mcp`. */
  url?: string;
  /** Tests inject the fetch; the default is the browser's, same-origin. */
  fetch?: typeof fetch;
}

/** `/mcp?plugins=a,b`: the plugins opened at initialize. */
export function mcpUrl(plugins: string[], base?: string): URL {
  const origin = typeof window !== "undefined" ? window.location.origin : "http://localhost";
  const url = new URL(base ?? "/mcp", origin);
  if (plugins.length > 0) url.searchParams.set("plugins", plugins.join(","));
  return url;
}

function resultOf(raw: unknown): McpResult {
  const value = (raw ?? {}) as { content?: unknown; isError?: unknown };
  const content = Array.isArray(value.content) ? value.content : [];
  const text = content
    .map((part) => {
      const p = part as { type?: string; text?: unknown };
      return p.type === "text" && typeof p.text === "string" ? p.text : JSON.stringify(part);
    })
    .join("\n");
  return { text, isError: value.isError === true, content };
}

/** The lines `pom.plugins` answers: `code - summary (n tools[, open])`. */
export function parsePluginList(text: string): McpPluginInfo[] {
  const plugins: McpPluginInfo[] = [];
  for (const line of text.split("\n")) {
    const match = /^(\S+) - (.*) \((\d+) tools(, open)?\)$/.exec(line.trim());
    if (match) plugins.push({ code: match[1], summary: match[2], tools: Number(match[3]), open: Boolean(match[4]) });
  }
  return plugins;
}

export class McpClient {
  private eventListeners = new Set<(event: PluginEvent) => void>();
  private toolListeners = new Set<() => void>();
  private disposed = false;

  private constructor(
    private client: Client,
    private transport: StreamableHTTPClientTransport,
    types: Awaited<ReturnType<typeof loadSdk>>["types"],
  ) {
    client.setNotificationHandler(types.LoggingMessageNotificationSchema, (notification) => {
      const data = notification.params.data as Partial<PluginEvent> | undefined;
      if (!data || typeof data.plugin !== "string") return;
      const event: PluginEvent = { plugin: data.plugin, type: String(data.type ?? ""), payload: data.payload };
      for (const listener of this.eventListeners) listener(event);
    });
    client.setNotificationHandler(types.ToolListChangedNotificationSchema, () => {
      for (const listener of this.toolListeners) listener();
    });
  }

  static async connect(plugins: string[], options: McpConnectOptions = {}): Promise<McpClient> {
    const sdk = await loadSdk();
    const transport = new sdk.Transport(mcpUrl(plugins, options.url), {
      // The panel session's HttpOnly cookie authenticates; no Authorization header.
      requestInit: { credentials: "same-origin" },
      ...(options.fetch ? { fetch: options.fetch } : {}),
    });
    const client = new sdk.Client({ name: "pom-chat", version: "1.0.0" });
    const wrapper = new McpClient(client, transport, sdk.types);
    await client.connect(transport);
    return wrapper;
  }

  get sessionId(): string | undefined {
    return this.transport.sessionId;
  }

  async listTools(): Promise<McpTool[]> {
    const listed = await this.client.listTools();
    return listed.tools.map((tool) => ({
      name: tool.name,
      description: tool.description,
      inputSchema: tool.inputSchema as Record<string, unknown>,
      destructive: tool.annotations?.destructiveHint === true,
    }));
  }

  async call(name: string, args: unknown): Promise<McpResult> {
    const raw = await this.client.callTool({
      name,
      arguments: (args && typeof args === "object" && !Array.isArray(args) ? args : {}) as Record<string, unknown>,
    });
    return resultOf(raw);
  }

  async plugins(): Promise<McpPluginInfo[]> {
    const result = await this.call(PLUGINS_TOOL, {});
    return result.isError ? [] : parsePluginList(result.text);
  }

  async open(code: string): Promise<void> {
    const result = await this.call(OPEN_TOOL, { code });
    if (result.isError) throw new Error(result.text);
  }

  async close(code: string): Promise<void> {
    await this.call(CLOSE_TOOL, { code });
  }

  onEvent(fn: (event: PluginEvent) => void): () => void {
    this.eventListeners.add(fn);
    return () => this.eventListeners.delete(fn);
  }

  onToolsChanged(fn: () => void): () => void {
    this.toolListeners.add(fn);
    return () => this.toolListeners.delete(fn);
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.eventListeners.clear();
    this.toolListeners.clear();
    void this.transport.terminateSession().catch(() => undefined).finally(() => {
      void this.client.close().catch(() => undefined);
    });
  }
}

/** `harness.send_message` -> `harness__send_message` (OpenAI names allow `[a-zA-Z0-9_-]`). */
export function toOpenAiName(name: string): string {
  return name.replace(/\./g, "__");
}

export interface OpenAiToolSet {
  tools: Array<{ type: "function"; function: { name: string; description: string; parameters: Record<string, unknown> } }>;
  /** The OpenAI name back to the MCP tool. */
  byName: Map<string, McpTool>;
}

export function openAiTools(tools: McpTool[]): OpenAiToolSet {
  const byName = new Map<string, McpTool>();
  const out: OpenAiToolSet["tools"] = [];
  for (const tool of tools) {
    if (DESCRIBE_ONLY_TOOLS.has(tool.name)) continue;
    const name = toOpenAiName(tool.name);
    if (byName.has(name)) {
      console.warn(`MCP tool ${tool.name} maps to ${name}, already taken by ${byName.get(name)!.name}; left out`);
      continue;
    }
    byName.set(name, tool);
    out.push({
      type: "function",
      function: {
        name,
        description: tool.description ?? tool.name,
        parameters: tool.inputSchema && typeof tool.inputSchema === "object" ? tool.inputSchema : { type: "object", properties: {} },
      },
    });
  }
  return { tools: out, byName };
}
