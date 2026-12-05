// @vitest-environment jsdom
import { MemoryRouter, useLocation } from "react-router-dom";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { Chat } from "../routes/Chat";

const baseModel = "Qwen3.8-27B-Q3_K_S-0fc04107";
const deploymentModel = `${baseModel}@d-80442220`;
const servable = vi.hoisted(() => ({ extra: [] as Array<{ id: string; x_pom?: Record<string, string> }> }));

vi.mock("./queries", () => ({
  useChatAgents: () => ({ data: { agents: [] }, isLoading: false }),
  useConnection: () => ({ data: { phase: "connected", since: 0, last_error: null } }),
  useCluster: () => ({ data: undefined }),
  useLocalCatalog: () => ({ data: undefined }),
  useChatCapabilities: () => ({ data: { vision: "unavailable", coverage: "unavailable", thinking: "unavailable" } }),
  useNode: () => ({ data: undefined }),
  useServableModels: () => ({ data: [{ id: deploymentModel }, { id: baseModel }, ...servable.extra] }),
  useInferenceHeads: () => ({ data: undefined, isLoading: false, isError: false }),
  useChatTelemetryNetwork: () => ({ data: undefined, isLoading: false, isError: false }),
  usePeerRuntimes: () => [],
  usePluginUi: () => ({ data: { plugins: [] }, isLoading: false, isError: false }),
}));

vi.mock("./chatStore", async () => {
  const actual = await vi.importActual<typeof import("./chatStore")>("./chatStore");
  return {
    ...actual,
    useChatSessions: () => ({ sessions: [], upsert: vi.fn(), remove: vi.fn() }),
  };
});

vi.mock("./toast", () => ({
  useToast: () => ({ error: vi.fn(), success: vi.fn() }),
}));

describe("Chat model picker", () => {
  afterEach(cleanup);

  it("keeps the base model visible and hides deployment-specific variants", () => {
    render(
      <LocaleProvider initialLocale="pt-BR">
        <MemoryRouter future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
          <Chat />
        </MemoryRouter>
      </LocaleProvider>,
    );

    expect(screen.getByRole("option", { name: baseModel })).toBeTruthy();
    expect(screen.queryByRole("option", { name: deploymentModel })).toBeNull();
  });

  it("picks the model the address names (POM Cloud's Use in Chat) and clears it", () => {
    servable.extra = [{ id: "kimi@Lab", x_pom: { network: "Lab", network_id: "lab1", status: "available" } }];
    function Where() {
      const location = useLocation();
      return <p data-testid="where">{location.pathname + location.search}</p>;
    }
    render(
      <LocaleProvider initialLocale="pt-BR">
        <MemoryRouter initialEntries={["/chat?model=kimi%40Lab"]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
          <Chat />
          <Where />
        </MemoryRouter>
      </LocaleProvider>,
    );
    const select = screen.getByRole("option", { name: "Lab - kimi" }).closest("select") as HTMLSelectElement;
    expect(select.value).toBe("kimi@Lab");
    // The router's address, the one an inline window has, loses the query.
    expect(screen.getByTestId("where").textContent).toBe("/chat");
    servable.extra = [];
  });
});
