// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import type { DiscoveryView } from "../lib/types";
import { DiscoveryCard, outcomeText } from "./DiscoveryCard";

const mocks = vi.hoisted(() => ({ get: vi.fn(), profile: "admin" }));
vi.mock("../lib/api", () => ({ api: { get: mocks.get, getConditional: mocks.get } }));
vi.mock("../lib/profile", () => ({ useProfile: () => ({ profile: mocks.profile }) }));

const now = Date.now();
const outcome = (extra = {}) => ({ last_ok_ms: null, last_error_ms: null, last_error: null, failing_since_ms: null, ...extra });

function view(extra: Partial<DiscoveryView> = {}): DiscoveryView {
  return {
    node_id: "self",
    detached: false,
    direct_only: false,
    pkarr: {
      enabled: true,
      key: "pk:abc",
      publish: outcome({ last_ok_ms: now - 60_000 }),
      published_via: "https://host.example/api/public/pkarr",
      record: { a: ["203.0.113.7:42777"] },
      retired_at_ms: null,
      dht_reachable: false,
      lookups: [{ at_ms: now, key: "pk:other", found: false, via: "dht", ms: 812 }],
      relays: [{ url: "https://host.example/api/public/pkarr", source: "host", ...outcome({ last_ok_ms: now }) }],
    },
    relay: {
      connected: [],
      expected: true,
      no_relay_since_ms: now - 15 * 60_000,
      nat: "private",
      hole_punch_ok: 2,
      routes: { p2p_direct: 1, relayed: 1 },
      relayed_peers: [{ node_id: "peer-b", hostname: "box-b", relay_kind: "public" }],
      server: { serving: false, everyone: false, url: null },
    },
    directory: {
      hosting: true,
      hosts_known: 3,
      hosts: { "pk:host": { address: "198.51.100.4:8080", sync: outcome({ failing_since_ms: now - 120_000, last_error: "did not answer" }), push: outcome(), records_taken: 0 } },
      no_host_since_ms: null,
      last_push_ms: null,
      last_push_hosts: [],
      reach: null,
      served: {
        records: { taken: 5, rate_limited: 1, full: 0, refused: 2 },
        pkarr_relay: { puts: 4, gets: 9, not_found: 1, rate_limited: 0, refused: 1 },
      },
    },
    ...extra,
  };
}

function mount() {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <LocaleProvider initialLocale="en">
        <MemoryRouter><DiscoveryCard /></MemoryRouter>
      </LocaleProvider>
    </QueryClientProvider>,
  );
}

function answer(discovery: (path: string) => DiscoveryView) {
  mocks.get.mockImplementation(async (path: string) => {
    if (path.startsWith("/api/ui/discovery")) return discovery(path);
    if (path.startsWith("/api/ui/node")) return { node_id: "self", hostname: "box-a" };
    if (path.startsWith("/api/ui/cluster")) {
      return { peers: [{ node_id: "self", node: { hostname: "box-a" } }, { node_id: "peer-b", node: { hostname: "box-b" } }] };
    }
    throw new Error(`unexpected ${path}`);
  });
}

describe("DiscoveryCard", () => {
  afterEach(() => {
    cleanup();
    mocks.get.mockReset();
    mocks.profile = "admin";
  });

  it("names the hosts and relays of each part and what fails", async () => {
    answer(() => view());
    mount();
    await screen.findByTestId("discovery-pkarr");
    expect(screen.getByText("pk:abc")).toBeTruthy();
    expect(screen.getByText(/through https:\/\/host\.example/)).toBeTruthy();
    expect(screen.getByText(/Does not answer/)).toBeTruthy();
    expect(screen.getByTestId("discovery-no-relay").textContent).toMatch(/None since/);
    expect(screen.getByTestId("discovery-relay").textContent).toContain("Through a relaybox-b");
    expect(screen.getByText(/198\.51\.100\.4:8080/)).toBeTruthy();
    expect(screen.getByText(/Failing since .*did not answer/)).toBeTruthy();
    expect(screen.getByTestId("discovery-served").textContent).toContain("5 taken, 3 refused");
  });

  it("lets an admin read another machine's", async () => {
    answer((path) => view({ node_id: path.includes("node_id=peer-b") ? "peer-b" : "self" }));
    mount();
    const picker = await screen.findByLabelText("Machine");
    fireEvent.change(picker, { target: { value: "peer-b" } });
    await waitFor(() => expect(mocks.get).toHaveBeenCalledWith("/api/ui/discovery?node_id=peer-b"));
    expect(screen.getByText("Open the log").getAttribute("href")).toContain("node=peer-b");
  });

  it("draws nothing for a visitor", () => {
    mocks.profile = "visitor";
    answer(() => view());
    mount();
    expect(screen.queryByTestId("discovery-card")).toBeNull();
    expect(mocks.get).not.toHaveBeenCalledWith("/api/ui/discovery");
  });

  it("says a part that is off why", async () => {
    answer(() => view({ direct_only: true }));
    mount();
    expect((await screen.findByTestId("discovery-pkarr")).textContent).toMatch(/iroh is off/);
  });

  it("reads an outcome as failing, worked or not tried", () => {
    const t = (key: string, values?: Record<string, string | number>) => `${key}:${values?.error ?? ""}`;
    expect(outcomeText(outcome({ failing_since_ms: now, last_error: "x" }), t)).toEqual({ text: "discovery.failingSince:x", failing: true });
    expect(outcomeText(outcome({ last_ok_ms: now }), t).failing).toBe(false);
    expect(outcomeText(outcome(), t).text).toBe("discovery.notYet:");
  });
});
