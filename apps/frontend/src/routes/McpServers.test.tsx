// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { LocaleProvider } from "../i18n/provider";

const mocks = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn(), put: vi.fn(), del: vi.fn() }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  api: { get: mocks.get, post: mocks.post, put: mocks.put, del: mocks.del },
}));

import { McpServers, type McpServer } from "./McpServers";

const docs: McpServer = {
  id: "docs",
  code: "mcp-docs",
  name: "Docs",
  url: "https://docs.example/mcp",
  enabled: true,
  header_names: ["Authorization"],
  needs_reentry: false,
  tools: 3,
  error: null,
  tool_list: [
    { name: "read_wiki_structure", description: "Topics of a repository" },
    { name: "read_wiki_contents", description: "The wiki" },
    { name: "ask_question", description: "Ask about a repository" },
  ],
};

const pom = {
  path: "/mcp",
  tools: [
    { group: "pom", name: "pom.fetch", description: "Reads a page" },
    { group: "pom", name: "pom.web_search", description: "Searches" },
    { group: "harness", name: "harness.start_agent", description: "Starts an agent" },
  ],
};

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <LocaleProvider initialLocale="en">
        <McpServers />
      </LocaleProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("McpServers", () => {
  it("lists a server with its tool count and header names, never values", async () => {
    mocks.get.mockResolvedValue({ servers: [docs] });
    mount();
    const row = await screen.findByTestId("mcp-server-docs");
    expect(within(row).getByText("3 tools")).toBeTruthy();
    expect(within(row).getByText("mcp-docs")).toBeTruthy();
  });

  it("adds a server with its headers and shows the node's refusal", async () => {
    mocks.get.mockResolvedValue({ servers: [] });
    mocks.post.mockRejectedValueOnce(new Error("the server did not answer"));
    mount();
    const form = await screen.findByTestId("mcp-server-form");
    fireEvent.change(within(form).getByLabelText("Name"), { target: { value: "Docs" } });
    fireEvent.change(within(form).getByLabelText("Server URL"), { target: { value: "https://docs.example/mcp" } });
    fireEvent.change(within(form).getByLabelText("Value"), { target: { value: "Bearer x" } });
    fireEvent.click(within(form).getByRole("button", { name: "Add server" }));
    expect(await screen.findByRole("alert")).toHaveProperty("textContent", "the server did not answer");
    expect(mocks.post).toHaveBeenCalledWith("/api/ui/mcp-servers", {
      name: "Docs",
      url: "https://docs.example/mcp",
      enabled: true,
      headers: { Authorization: "Bearer x" },
    });
  });

  it("a change without new headers keeps the saved ones", async () => {
    mocks.get.mockResolvedValue({ servers: [docs] });
    mocks.put.mockResolvedValue({ servers: [{ ...docs, name: "Docs 2" }] });
    mount();
    const row = await screen.findByTestId("mcp-server-docs");
    fireEvent.click(within(row).getByRole("button", { name: "Change" }));
    const form = within(row).getByTestId("mcp-server-form-docs");
    fireEvent.change(within(form).getByLabelText("Name"), { target: { value: "Docs 2" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(mocks.put).toHaveBeenCalled());
    expect(mocks.put.mock.calls[0][1]).not.toHaveProperty("headers");
  });

  it("lists a server's tools and the node's own MCP with the pi guide", async () => {
    mocks.get.mockResolvedValue({ servers: [docs], pom });
    mount();
    const tools = await screen.findByTestId("mcp-tools-docs");
    expect(within(tools).getByText("ask_question")).toBeTruthy();
    const panel = screen.getByTestId("pom-mcp");
    expect(within(panel).getByText(`${window.location.origin}/mcp`)).toBeTruthy();
    expect(within(screen.getByTestId("pom-tools-pom")).getByText("pom.web_search")).toBeTruthy();
    expect(within(screen.getByTestId("pom-tools-harness")).getByText("harness.start_agent")).toBeTruthy();
    fireEvent.click(screen.getByTestId("pi-guide-open"));
    const guide = await screen.findByTestId("pi-guide");
    expect(guide.textContent).toContain("pom_call");
    expect(guide.textContent).toContain(`"url": "${window.location.origin}/mcp"`);
  });
});
