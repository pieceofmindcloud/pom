// @vitest-environment jsdom
import { MemoryRouter } from "react-router-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useEffect, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Chat } from "./Chat";
import { LocaleProvider } from "../i18n/provider";
import { ProfileProvider } from "../lib/profile";
import { ThemeProvider } from "../lib/theme";
import { ToastProvider } from "../lib/toast";
import { ChatSessionProvider } from "../lib/chatStore";

const trace = {
  model: "qwen",
  input_tokens: 10,
  output_tokens: 3,
  prefill_ms: 80,
  total_bytes_sent: 100,
  total_bytes_received: 100,
  hops: [
    {
      node_id: "abcdef0123456789",
      start_layer: 0,
      end_layer: 15,
    },
    {
      node_id: "fedcba9876543210",
      start_layer: 16,
      end_layer: 31,
    },
  ],
};

const timings = {
  pipeline_first_token_ms: 80,
  ttft_ms: 80,
  prefill_ms: 50,
  prefill_tokens: 10,
  prefill_tokens_per_sec: 200,
  generation_ms: 150,
  generation_tokens: 3,
  generation_tokens_per_sec: 20,
  total_ms: 230,
  total_tokens_per_sec: 13,
};

let streamIndex = 0;

// No node behind the tests: the Chat's MCP session fails at once instead of dialing.
vi.mock("../lib/mcpClient", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/mcpClient")>()),
  McpClient: { connect: () => Promise.reject(new Error("no /mcp in tests")) },
}));

vi.mock("../lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/api")>();
  return {
    ...actual,
    // eslint-disable-next-line require-yield
    streamSse: async function* () {
      const index = ++streamIndex;
      yield JSON.stringify({ choices: [{ delta: { content: index === 1 ? "oi" : `resposta ${index}` } }] });
      yield JSON.stringify({
        choices: [{ delta: {} }],
        x_pom: { trace, timings, source: `gateway-${index}` },
      });
      yield "[DONE]";
    },
  };
});

// Simulates react-query resolving *after* the stream has already finished and
// the assistant bubble has already rendered once without network data.
vi.mock("../lib/queries", () => ({
  useChatAgents: () => ({ data: { agents: [] }, isLoading: false }),
  useConnection: () => ({ data: { phase: "connected", since: 0, last_error: null } }),
  useNode: () => ({
    data: { active_model: "qwen", config: { n_ctx: 4, max_new_tokens: 64 } },
    isLoading: false,
    isError: false,
  }),
  useCluster: () => ({ data: null }),
  useLocalCatalog: () => ({ data: undefined }),
  useChatCapabilities: () => ({
    data: { vision: "supported", coverage: "complete", thinking: "unsupported" },
  }),
  useServableModels: () => ({ data: [{ id: "qwen", context_length: 4 }] }),
  useInferenceHeads: () => ({ data: undefined, isLoading: false, isError: false }),
  useChatTelemetryNetwork: (_nodeIds: string[], enabled: boolean, _messageId?: string) => {
    const [data, setData] = useState<unknown>(undefined);
    useEffect(() => {
      if (!enabled) return;
      const rtt = streamIndex === 1 ? 12.5 : 25;
      const timer = setTimeout(() => {
        setData({ measurements: [{ from_node_id: "abcdef0123456789", to_node_id: "fedcba9876543210", rtt_ms: rtt, transport: "p2p" }] });
      }, 30);
      return () => clearTimeout(timer);
    }, [enabled, _messageId]);
    return { data, isLoading: !data, isError: false };
  },
  usePeerRuntimes: () => [],
}));

// A fake plugin claiming the `chat.telemetry` slot: it prints what the Chat
// hands it, so the test sees the slot contract rather than a real bundle.
vi.mock("../components/PluginSlot", () => ({
  usePluginSlot: (slot: string) => slot === "chat.telemetry"
    ? { code: "fake", slot, screen: { module: "ui/screens.js" }, version: "1" }
    : null,
  PluginSlot: ({ props }: { props: { source?: string; environment?: { network?: { measurements: Array<{ rtt_ms: number }> } } } }) => (
    <span data-testid="fake-telemetry-slot">
      slot {props.source} {props.environment?.network?.measurements.map((m) => `${m.rtt_ms} ms`).join(",") ?? "sem rede"}
    </span>
  ),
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

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  streamIndex = 0;
});

describe("footer telemetry updates without F5", () => {
  it("shows the network RTT as soon as the query resolves, without remounting the screen", async () => {
    mountChat();

    const composer = await screen.findByRole("textbox");
    act(() => {
      fireEvent.change(composer, { target: { value: "oi" } });
    });
    act(() => {
      fireEvent.click(screen.getByRole("button", { name: /enviar/i }));
    });

    await screen.findByText("oi", { selector: "p" });

    // The final capture must mount the footer even if the transcript patch and
    // lastStreamResult are observed in separate React commits.
    await waitFor(
      () => expect(screen.getByTestId("telemetry-line")).toBeTruthy(),
      { timeout: 2000 },
    );

    // The network RTT query resolves ~30ms after the stream ends. Without a
    // remount, the plugin slot must receive it once the query settles.
    await waitFor(
      () => expect(screen.getByTestId("fake-telemetry-slot").textContent).toContain("12.5 ms"),
      { timeout: 2000 },
    );
  });

  it("keeps the summary, card and environment of each previous response", async () => {
    mountChat();

    await screen.findByRole("textbox");
    const send = async (content: string, reply: string) => {
      // The composer moves from the opening screen to the bottom on the
      // first message, so it is looked up again each time.
      const composer = screen.getByRole("textbox");
      act(() => {
        fireEvent.change(composer, { target: { value: content } });
        fireEvent.click(screen.getByRole("button", { name: /enviar/i }));
      });
      await screen.findByText(reply, { selector: "p" });
    };

    await send("primeira", "oi");
    await waitFor(
      () => expect(screen.getByTestId("fake-telemetry-slot").textContent).toContain("12.5 ms"),
      { timeout: 2000 },
    );
    await send("segunda", "resposta 2");

    await waitFor(() => {
      expect(screen.getAllByTestId("telemetry-line")).toHaveLength(2);
      const slots = screen.getAllByTestId("fake-telemetry-slot").map((slot) => slot.textContent);
      expect(slots).toHaveLength(2);
      expect(slots[0]).toContain("gateway-1");
      expect(slots[0]).toContain("12.5 ms");
      expect(slots[1]).toContain("gateway-2");
      expect(slots[1]).toContain("25 ms");
    }, { timeout: 2000 });
  });
});
