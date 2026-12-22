// @vitest-environment jsdom
/** The Chat as an MCP client: `@` mentions, plugin tools in the request, confirmation, event cards. */
import { MemoryRouter } from "react-router-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Chat } from "./Chat";
import { LocaleProvider } from "../i18n/provider";
import { ProfileProvider } from "../lib/profile";
import { ThemeProvider } from "../lib/theme";
import { ToastProvider } from "../lib/toast";
import { ChatSessionProvider } from "../lib/chatStore";
import type { InferenceHeadsResponse } from "../lib/types";
import type { McpTool, PluginEvent } from "../lib/mcpClient";
import { postToChat } from "../lib/chatInbox";
import { storageKey } from "../lib/brand";

const headQuery = vi.hoisted(() => ({
  data: undefined as InferenceHeadsResponse | undefined,
  isLoading: false,
  isError: false,
}));
const thinkingScenario = vi.hoisted(() => ({ enabled: false }));
const ragScenario = vi.hoisted(() => ({ available: false, collections: [] as string[] }));
const imageResizeScenario = vi.hoisted(() => ({ calls: [] as number[], reject: false }));

const stream = vi.hoisted(() => ({
  bodies: [] as Array<Record<string, unknown>>,
  /** Rounds that answer with a tool call instead of text. */
  toolCalls: [] as Array<{ name: string; arguments: string }>,
  /** Notices answered from the Chat. */
  answers: [] as Array<{ path: string; body: unknown }>,
}));

const fake = vi.hoisted(() => ({
  open: new Set<string>(),
  calls: [] as Array<{ name: string; args: unknown }>,
  eventListener: null as null | ((event: PluginEvent) => void),
  /** When set, `pom.open_plugin` waits for it. */
  gate: null as null | Promise<void>,
  /** A tool's text answer, `done` otherwise. */
  results: {} as Record<string, string>,
  /** The node restarted: the first client's session is gone. */
  staleFirst: false,
  connects: 0,
}));

vi.mock("../lib/mcpClient", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/mcpClient")>();
  const builtIns: McpTool[] = [
    { name: "pom.plugins", inputSchema: { type: "object" }, destructive: false },
    { name: "pom.open_plugin", inputSchema: { type: "object" }, destructive: false },
    { name: "pom.close_plugin", inputSchema: { type: "object" }, destructive: false },
  ];
  class FakeClient {
    stale = false;
    static async connect() {
      const client = new FakeClient();
      client.stale = fake.staleFirst && fake.connects === 0;
      fake.connects += 1;
      return client;
    }
    async plugins() {
      return [
        { code: "harness", summary: "Coding agents", tools: 2, open: fake.open.has("harness") },
        { code: "notes", summary: "Notes", tools: 1, open: fake.open.has("notes") },
      ];
    }
    async listTools(): Promise<McpTool[]> {
      if (this.stale) throw new Error("Unauthorized: Session not found");
      return fake.open.has("harness")
        ? [
            ...builtIns,
            { name: "harness.send_message", inputSchema: { type: "object" }, destructive: false },
            { name: "harness.kill", inputSchema: { type: "object" }, destructive: true },
          ]
        : builtIns;
    }
    async open(code: string) {
      fake.open.add(code);
    }
    async close(code: string) {
      fake.open.delete(code);
    }
    async call(name: string, args: unknown) {
      fake.calls.push({ name, args });
      if (name === "pom.open_plugin" && fake.gate) await fake.gate;
      const code = (args as { code?: string }).code;
      if (name === "pom.open_plugin" && code) fake.open.add(code);
      if (name === "pom.close_plugin" && code) fake.open.delete(code);
      return { text: fake.results[name] ?? "done", isError: false, content: [] };
    }
    onEvent(fn: (event: PluginEvent) => void) {
      fake.eventListener = fn;
      return () => undefined;
    }
    onToolsChanged() {
      return () => undefined;
    }
    dispose() {}
  }
  return { ...actual, McpClient: FakeClient };
});

vi.mock("../lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/api")>();
  return {
    ...actual,
    api: {
      ...actual.api,
      post: async (path: string, body?: unknown) => {
        if (path.startsWith("/api/ui/notifications/")) {
          stream.answers.push({ path, body });
          return {};
        }
        return actual.api.post(path, body);
      },
    },
    streamSse: async function* (_path: string, body: unknown) {
      stream.bodies.push(body as Record<string, unknown>);
      const call = stream.toolCalls.shift();
      if (call) {
        yield JSON.stringify({ choices: [{ delta: { tool_calls: [{ index: 0, function: call }] } }] });
      } else {
        yield JSON.stringify({ choices: [{ delta: { content: "pronto" } }] });
      }
      yield "[DONE]";
    },
  };
});

vi.mock("../lib/queries", () => ({
  useChatAgents: () => ({ data: { agents: [] }, isLoading: false }),
  useConnection: () => ({ data: { phase: "connected", since: 0, last_error: null } }),
  useNode: () => ({
    data: {
      active_model: "qwen",
      config: { n_ctx: 4, max_new_tokens: 64 },
    },
    isLoading: false,
    isError: false,
  }),
  useCluster: () => ({ data: null }),
  useLocalCatalog: () => ({ data: undefined }),
  useChatCapabilities: () => ({
    data: {
      vision: "supported",
      coverage: "complete",
      thinking: thinkingScenario.enabled ? "supported" : "unsupported",
      rag: ragScenario.available ? "supported" : "unavailable",
      rag_collections: ragScenario.collections,
    },
  }),
  useServableModels: () => ({ data: [{ id: "qwen", context_length: 4, max_tokens: 3 }] }),
  useInferenceHeads: () => headQuery,
  useChatTelemetryNetwork: () => ({ data: undefined, isLoading: false, isError: false }),
  usePeerRuntimes: () => [],
  usePluginUi: () => ({ data: { plugins: [] }, isLoading: false, isError: false }),
}));

vi.mock("../lib/imageResize", () => {
  class ImageResizeLimitError extends Error {}
  return {
    imageBudgetBytes: (contextTokens: number, usedBytes = 0) => Math.max(0, Math.floor(contextTokens * 0.9) * 4 - usedBytes),
    ImageResizeLimitError,
    resizeImageForVision: async (_file: File, maxBytes?: number) => {
      imageResizeScenario.calls.push(maxBytes ?? 0);
      if (imageResizeScenario.reject) throw new ImageResizeLimitError();
      return {
        data: "data:image/jpeg;base64,ZmFrZQ==",
        size: 4,
        width: 512,
        height: 256,
        resized: true,
      };
    },
  };
});

const pdfMock = vi.hoisted(() => ({ read: vi.fn() }));
vi.mock("../lib/pdfDocument", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/pdfDocument")>()),
  readPdfAsText: pdfMock.read,
}));

vi.mock("../components/Logo", () => ({
  LogoFull: () => <div aria-hidden="true" />,
  LogoMark: () => <div aria-hidden="true" />,
}));

function mountChat() {
  return render(
    <LocaleProvider initialLocale="pt-BR">
      <ProfileProvider initialProfile="admin">
        <ThemeProvider>
          <ToastProvider>
            <MemoryRouter future={{ v7_startTransition: true, v7_relativeSplatPath: true }}><ChatSessionProvider>
              <Chat />
            </ChatSessionProvider></MemoryRouter>
          </ToastProvider>
        </ThemeProvider>
      </ProfileProvider>
    </LocaleProvider>,
  );
}

const toolNames = (body: Record<string, unknown> | undefined) =>
  ((body?.tools as Array<{ function: { name: string } }> | undefined) ?? []).map((tool) => tool.function.name);

async function pickHarness() {
  const box = screen.getByRole("textbox");
  fireEvent.change(box, { target: { value: "@" } });
  const option = await screen.findByRole("option", { name: /@harness/ });
  fireEvent.mouseDown(option);
  await waitFor(() => expect(fake.open.has("harness")).toBe(true));
}

async function sendText(text: string) {
  fireEvent.change(screen.getByRole("textbox"), { target: { value: text } });
  fireEvent.click(screen.getByRole("button", { name: /enviar/i }));
}

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  stream.bodies = [];
  stream.toolCalls = [];
  stream.answers = [];
  fake.open.clear();
  fake.calls = [];
  fake.staleFirst = false;
  fake.connects = 0;
  fake.eventListener = null;
  fake.gate = null;
});

describe("Chat with plugin tools", () => {
  it("typing @ lists plugins from pom.plugins", async () => {
    mountChat();
    fireEvent.change(await screen.findByRole("textbox"), { target: { value: "olá @ha" } });
    expect(await screen.findByRole("option", { name: /@harness/ })).toBeTruthy();
    expect(screen.getByText("Coding agents")).toBeTruthy();
  });

  it("the arrow keys move through the @ list and Enter picks the highlighted plugin", async () => {
    mountChat();
    const box = await screen.findByRole("textbox");
    fireEvent.change(box, { target: { value: "olá @" } });
    await screen.findByRole("option", { name: /@notes/ });
    expect(screen.getByRole("option", { name: /@harness/ }).getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(screen.getByRole("option", { name: /@notes/ }).getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(box, { key: "ArrowDown" });
    expect(screen.getByRole("option", { name: /@harness/ }).getAttribute("aria-selected")).toBe("true");
    fireEvent.keyDown(box, { key: "ArrowUp" });
    fireEvent.keyDown(box, { key: "Enter" });
    expect(await screen.findByText("@notes")).toBeTruthy();
    expect(screen.queryByRole("option", { name: /@/ })).toBeNull();
  });

  it("Escape closes the @ list without picking", async () => {
    mountChat();
    const box = await screen.findByRole("textbox");
    fireEvent.change(box, { target: { value: "olá @ha" } });
    await screen.findByRole("option", { name: /@harness/ });
    fireEvent.keyDown(box, { key: "Escape" });
    expect(screen.queryByRole("option", { name: /@/ })).toBeNull();
    expect(box).toHaveProperty("value", "olá @ha");
  });

  it("picking harness saves it in the session and sends its tools", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    // The mention stays in the text, and the sent message shows it as a chip.
    expect(screen.getByRole("textbox")).toHaveProperty("value", "@harness ");
    await sendText("@harness oi");
    await screen.findByText("pronto");
    expect((await screen.findAllByTestId("mention-chip")).map((chip) => chip.textContent)).toContain("@harness");
    expect(toolNames(stream.bodies[0])).toContain("harness__send_message");
    const saved = JSON.parse(window.localStorage.getItem(Object.keys(window.localStorage).find((key) => key.endsWith("chat.sessions"))!)!);
    expect(saved[0].openPlugins).toEqual(["harness"]);
  });

  it("without a mention only the built-in tools are sent", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await waitFor(() => expect(fake.eventListener).not.toBeNull());
    await sendText("oi");
    await screen.findByText("pronto");
    expect(toolNames(stream.bodies[0])).toEqual(["pom__plugins", "pom__open_plugin", "pom__close_plugin"]);
  });

  it("a session the node forgot connects again instead of sending no tools", async () => {
    fake.staleFirst = true;
    mountChat();
    await screen.findByRole("textbox");
    await waitFor(() => expect(fake.eventListener).not.toBeNull());
    await sendText("oi");
    await screen.findByText("pronto");
    expect(fake.connects).toBe(2);
    expect(toolNames(stream.bodies[0])).toEqual(["pom__plugins", "pom__open_plugin", "pom__close_plugin"]);
  });

  it("a destructive tool asks for confirmation before calling", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    stream.toolCalls.push({ name: "harness__kill", arguments: "{\"id\":1}" });
    await sendText("mata");
    const run = await screen.findByRole("button", { name: "Executar" });
    expect(fake.calls).toEqual([]);
    fireEvent.click(run);
    await screen.findByText("pronto");
    expect(fake.calls).toEqual([{ name: "harness.kill", args: { id: 1 } }]);
    const second = stream.bodies[1].messages as Array<{ role: string; tool_call_id?: string; content?: string }>;
    expect(second.at(-1)).toMatchObject({ role: "tool", content: "done" });
  });

  it("the confirmation is drawn in the conversation, its arguments folded, and Deny refuses", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    const long = "x".repeat(4000);
    stream.toolCalls.push({ name: "harness__kill", arguments: JSON.stringify({ command: long }) });
    await sendText("mata");
    const card = await screen.findByTestId("chat-tool-confirm");
    // No dialog: the card sits in the Chat, and the long command stays folded.
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByTestId("chat-tool-confirm-args")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /Argumentos/ }));
    expect(screen.getByTestId("chat-tool-confirm-args").textContent).toContain(long);
    expect(card.textContent).toContain("harness.kill");
    fireEvent.click(screen.getByRole("button", { name: "Recusar" }));
    await screen.findByText("pronto");
    expect(fake.calls).toEqual([]);
    expect(screen.queryByTestId("chat-tool-confirm")).toBeNull();
  });

  it("Always allow runs this call and the next ones without asking", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    stream.toolCalls.push({ name: "harness__kill", arguments: "{\"id\":1}" });
    await sendText("mata");
    fireEvent.click(await screen.findByRole("button", { name: "Sempre permitir" }));
    await screen.findByText("pronto");
    expect(fake.calls).toEqual([{ name: "harness.kill", args: { id: 1 } }]);
    expect(screen.getByTestId("chat-auto-approve-toggle").getAttribute("aria-pressed")).toBe("true");
    stream.toolCalls.push({ name: "harness__kill", arguments: "{\"id\":2}" });
    await sendText("mata de novo");
    await waitFor(() => expect(fake.calls).toHaveLength(2));
    expect(screen.queryByTestId("chat-tool-confirm")).toBeNull();
  });

  it("auto-approve answers a plugin's approval notice as it arrives, not a question", async () => {
    window.localStorage.setItem(storageKey("chat.autoApprove"), "1");
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    fake.results["harness.send_message"] = JSON.stringify({ run_id: "r1" });
    stream.toolCalls.push({ name: "harness__send_message", arguments: "{}" });
    await sendText("roda");
    await screen.findByText("pronto");
    act(() => {
      fake.eventListener!({
        plugin: "harness",
        type: "run.needs_approval",
        payload: { run_id: "r1", notice: { id: "n9", actions: [{ id: "approve", label: "Allow once" }, { id: "deny", label: "Deny" }], body: "rm -rf build" } },
      });
      fake.eventListener!({
        plugin: "harness",
        type: "agent.needs_input",
        payload: { run_id: "r1", notice: { id: "n10", actions: [{ id: "opt_1", label: "Sim" }], body: "Continuar?" } },
      });
    });
    await waitFor(() => expect(stream.answers).toEqual([{ path: "/api/ui/notifications/n9/answer", body: { action: "approve" } }]));
    expect(await screen.findByText("Aprovado automaticamente: Allow once")).toBeTruthy();
    // The question still waits for the person.
    expect(screen.getByRole("button", { name: "Sim" })).toBeTruthy();
    delete fake.results["harness.send_message"];
  });

  it("an approval auto-approve answered wakes no model turn, and Calm mode does not draw it", async () => {
    window.localStorage.setItem(storageKey("chat.autoApprove"), "1");
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    fake.results["harness.send_message"] = JSON.stringify({ run_id: "r2" });
    stream.toolCalls.push({ name: "harness__send_message", arguments: "{}" });
    await sendText("roda");
    await screen.findByText("pronto");
    const turns = stream.bodies.length;
    act(() => {
      fake.eventListener!({
        plugin: "harness",
        type: "run.needs_approval",
        payload: { run_id: "r2", notice: { id: "n21", actions: [{ id: "approve", label: "Allow once" }], body: "python3 - <<'EOF'" } },
      });
    });
    await waitFor(() => expect(stream.answers).toEqual([{ path: "/api/ui/notifications/n21/answer", body: { action: "approve" } }]));
    // One quiet line, the command folded behind it.
    expect(await screen.findByTestId("chat-notice-auto")).toBeTruthy();
    expect(screen.queryByText("python3 - <<'EOF'")).toBeNull();
    // It is this conversation's run, yet the model is not asked to report it.
    expect(stream.bodies).toHaveLength(turns);
    fireEvent.click(screen.getByTestId("chat-calm-toggle"));
    await waitFor(() => expect(screen.queryByTestId("chat-notice-auto")).toBeNull());
    expect(stream.bodies).toHaveLength(turns);
    delete fake.results["harness.send_message"];
  });

  it("an event from an open plugin renders a card", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    await waitFor(() => expect(fake.eventListener).not.toBeNull());
    act(() => {
      fake.eventListener!({ plugin: "other", type: "x", payload: {} });
      fake.eventListener!({ plugin: "harness", type: "agent.finished", payload: { agent: "a1" } });
    });
    const chip = await screen.findByTestId("chat-events");
    expect(chip.textContent).toContain("1 evento");
    expect(screen.queryByTestId("plugin-event-card")).toBeNull();
    fireEvent.click(chip);
    const cards = await screen.findAllByTestId("plugin-event-card");
    expect(cards).toHaveLength(1);
    expect(cards[0].textContent).toContain("agent.finished");
  });

  it("a plugin the model opens gets its chip and its events render", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await waitFor(() => expect(fake.eventListener).not.toBeNull());
    stream.toolCalls.push({ name: "pom__open_plugin", arguments: "{\"code\":\"harness\"}" });
    await sendText("abre o harness");
    await screen.findByText("pronto");
    expect(screen.getByRole("button", { name: "Remover harness desta conversa" })).toBeTruthy();
    expect(toolNames(stream.bodies[1])).toContain("harness__send_message");
    act(() => fake.eventListener!({ plugin: "harness", type: "agent.finished", payload: {} }));
    fireEvent.click(await screen.findByTestId("chat-events"));
    expect(await screen.findByTestId("plugin-event-card")).toBeTruthy();
    // Nothing of this conversation's: no new turn for the model.
    expect(stream.bodies).toHaveLength(2);
  });

  it("the tool calls are one closed block above the answer", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    stream.toolCalls.push({ name: "harness__send_message", arguments: "{}" }, { name: "harness__send_message", arguments: "{}" });
    await sendText("manda");
    await screen.findByText("pronto");
    const chip = screen.getByTestId("chat-tool-calls");
    expect(chip.textContent).toContain("2 chamadas de ferramentas");
    expect(screen.queryByTestId("tool-runs")).toBeNull();
    fireEvent.click(chip);
    expect(await screen.findByTestId("tool-runs")).toBeTruthy();
  });

  it("an agent's question is answered with buttons in the conversation", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    fake.results["harness.send_message"] = JSON.stringify({ id: "pi-3" });
    stream.toolCalls.push({ name: "harness__send_message", arguments: "{}" });
    await sendText("abre");
    await screen.findByText("pronto");
    act(() => fake.eventListener!({
      plugin: "harness",
      type: "agent.needs_input",
      payload: { agent: "pi-3", name: "pi-3", summary: "Inspecionar?", notice: { id: "n7", actions: [{ id: "opt_1", label: "Sim" }, { id: "opt_2", label: "Não" }], body: "Inspecionar os arquivos?" } },
    }));
    const question = await screen.findByTestId("chat-notice-question");
    expect(question.textContent).toContain("Inspecionar os arquivos?");
    fireEvent.click(screen.getByRole("button", { name: "Sim" }));
    await waitFor(() => expect(stream.answers).toEqual([{ path: "/api/ui/notifications/n7/answer", body: { action: "opt_1" } }]));
    expect(await screen.findByText("Respondido: Sim")).toBeTruthy();
    delete fake.results["harness.send_message"];
  });

  it("calm mode leaves only the conversation", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    stream.toolCalls.push({ name: "harness__send_message", arguments: "{}" });
    await sendText("manda");
    await screen.findByText("pronto");
    expect(screen.getByTestId("chat-tool-calls")).toBeTruthy();
    const modelMark = /model used at conversation start|modelo usado no início da conversa/;
    expect(screen.getByText(modelMark)).toBeTruthy();
    fireEvent.click(screen.getByTestId("chat-calm-toggle"));
    expect(screen.queryByTestId("chat-tool-calls")).toBeNull();
    // Nor the model's name between the turns.
    expect(screen.queryByText(modelMark)).toBeNull();
    expect(screen.getByText("pronto")).toBeTruthy();
    fireEvent.click(screen.getByTestId("chat-calm-toggle"));
    expect(screen.getByTestId("chat-tool-calls")).toBeTruthy();
  });

  it("a plugin's turns wait for the Chat, run one after the other with its tools and hand back each reply", async () => {
    // sent before the Chat is mounted, and the second while the first is answered
    const first = postToChat("abre um agente", { from: "jarvis", instruction: "fale pouco" });
    const second = postToChat("e agora?", { from: "jarvis" });
    mountChat();
    await expect(first).resolves.toEqual({ text: "pronto" });
    await expect(second).resolves.toEqual({ text: "pronto" });
    expect(stream.bodies).toHaveLength(2);
    const asked = (stream.bodies[0].messages as Array<{ role: string; content: string }>).at(-1)!;
    expect(asked.content).toBe("abre um agente\n\n(fale pouco)");
    // the Chat's own tools go with a plugin's turn
    expect(toolNames(stream.bodies[0])).toContain("pom__open_plugin");
    // the person's draft is left alone
    expect((screen.getByRole("textbox") as HTMLTextAreaElement).value).toBe("");
  });

  it("a plugin's turn hears each tool call before it runs", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    stream.toolCalls.push({ name: "harness__send_message", arguments: "{\"text\":\"oi\"}" });
    const heard: Array<{ name: string; arguments: string }> = [];
    await expect(postToChat("manda oi", { from: "jarvis", onTool: (call) => heard.push(call) })).resolves.toEqual({ text: "pronto" });
    expect(heard).toEqual([{ name: "harness__send_message", arguments: "{\"text\":\"oi\"}" }]);
  });

  it("a routine's request shows what the person said, with the request folded in a chip", async () => {
    const first = postToChat("peça ao bot as notícias", { from: "jarvis", said: "me traga as notícias e a previsão do tempo" });
    const second = postToChat("peça ao bot a previsão do tempo", { from: "jarvis", said: "" });
    mountChat();
    await expect(first).resolves.toEqual({ text: "pronto" });
    await expect(second).resolves.toEqual({ text: "pronto" });
    // the model gets the routine's requests
    const asked = (stream.bodies[0].messages as Array<{ role: string; content: string }>).at(-1)!;
    expect(asked.content).toBe("peça ao bot as notícias");
    // the person sees what they said once, and the requests only as closed chips
    // (the conversation's title is what was said, too)
    const bubbles = screen.getAllByText("me traga as notícias e a previsão do tempo").filter((el) => el.closest(".rounded-br-md"));
    expect(bubbles).toHaveLength(1);
    expect(screen.queryAllByText("peça ao bot as notícias").filter((el) => el.closest(".rounded-br-md"))).toHaveLength(0);
    const chips = screen.getAllByTestId("chat-delegated-request");
    expect(chips).toHaveLength(2);
    expect(chips.every((chip) => !(chip as HTMLDetailsElement).open)).toBe(true);
    expect(chips[0].textContent).toContain("Pedido enviado por jarvis");
  });

  it("an event of an agent this conversation started goes back to the model, which answers", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    fake.results["harness.send_message"] = JSON.stringify({ id: "pi-2", status: "starting" });
    stream.toolCalls.push({ name: "harness__send_message", arguments: "{}" });
    await sendText("abre um agente");
    await screen.findByText("pronto");
    expect(stream.bodies).toHaveLength(2);
    act(() => {
      fake.eventListener!({ plugin: "harness", type: "agent.needs_input", payload: { agent: "pi-2", summary: "Sim ou não?" } });
      fake.eventListener!({ plugin: "harness", type: "agent.finished", payload: { agent: "pi-21" } });
    });
    await waitFor(() => expect(stream.bodies).toHaveLength(3));
    const last = (stream.bodies[2].messages as Array<{ role: string; content: string }>).at(-1)!;
    expect(last.role).toBe("user");
    expect(last.content).toContain("agent.needs_input");
    // The model cannot act on an event by itself: no tools on that turn.
    expect(stream.bodies[2].tools).toBeUndefined();
    await waitFor(() => expect(screen.getAllByText("pronto")).toHaveLength(2));
    expect(screen.getByTestId("chat-events").textContent).toContain("2 eventos");
    delete fake.results["harness.send_message"];
  });

  it("a plugin the model closes loses its chip", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    expect(screen.getByRole("button", { name: "Remover harness desta conversa" })).toBeTruthy();
    stream.toolCalls.push({ name: "pom__close_plugin", arguments: "{\"code\":\"harness\"}" });
    await sendText("fecha o harness");
    await screen.findByText("pronto");
    expect(screen.queryByRole("button", { name: "Remover harness desta conversa" })).toBeNull();
    expect(fake.open.has("harness")).toBe(false);
  });

  it("switching conversation during a round that opens a plugin leaves the other conversation's plugins alone", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await waitFor(() => expect(fake.eventListener).not.toBeNull());
    let release!: () => void;
    fake.gate = new Promise<void>((resolve) => (release = resolve));
    stream.toolCalls.push({ name: "pom__open_plugin", arguments: "{\"code\":\"harness\"}" });
    await sendText("abre o harness");
    await waitFor(() => expect(fake.calls.some((call) => call.name === "pom.open_plugin")).toBe(true));
    fireEvent.click(screen.getAllByRole("button", { name: /conversa nova/i })[0]);
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "@no" } });
    fireEvent.mouseDown(await screen.findByRole("option", { name: /@notes/ }));
    expect(await screen.findByRole("button", { name: "Remover notes desta conversa" })).toBeTruthy();
    act(() => release());
    const key = () => Object.keys(window.localStorage).find((name) => name.endsWith("chat.sessions"))!;
    await waitFor(() => {
      const saved = JSON.parse(window.localStorage.getItem(key()) ?? "[]") as Array<{ openPlugins?: string[]; messages: Array<{ content: string }> }>;
      const streamed = saved.find((entry) => entry.messages.some((message) => message.content === "pronto"));
      expect(streamed?.openPlugins).toEqual(["harness"]);
    });
    expect(screen.getByRole("button", { name: "Remover notes desta conversa" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Remover harness desta conversa" })).toBeNull();
  });

  it("a chip removed while the answer streams stays removed", async () => {
    mountChat();
    await screen.findByRole("textbox");
    await pickHarness();
    let release!: () => void;
    fake.gate = new Promise<void>((resolve) => (release = resolve));
    stream.toolCalls.push({ name: "pom__open_plugin", arguments: "{\"code\":\"notes\"}" });
    await sendText("abre notes");
    await waitFor(() => expect(fake.calls.some((call) => call.name === "pom.open_plugin")).toBe(true));
    fireEvent.click(screen.getByRole("button", { name: "Remover harness desta conversa" }));
    act(() => release());
    await screen.findByText("pronto");
    expect(screen.queryByRole("button", { name: "Remover harness desta conversa" })).toBeNull();
    expect(screen.getByRole("button", { name: "Remover notes desta conversa" })).toBeTruthy();
  });
});
