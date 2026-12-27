// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../../i18n/provider";
import type { MembershipsView } from "../../lib/queries";
import { NetworksMenu } from "./NetworksMenu";

let view: MembershipsView | undefined;
const del = vi.fn(async () => ({}));
vi.mock("../../lib/queries", async (original) => ({
  ...(await original<typeof import("../../lib/queries")>()),
  useMemberships: () => ({ data: view }),
  useNetworkJournal: (id: string) => ({ data: { network_id: id, entries: [] }, isLoading: false, isError: false }),
}));
vi.mock("../../lib/api", () => ({ api: { del: (path: string) => del(path) } }));
const openScreen = vi.fn();
vi.mock("./systemApps", () => ({ useOpenScreen: () => openScreen }));

const own = { network_id: "own1", name: "Home", role: "admin", state: "connected" as const, peers: 2 };
const remote = (id: string, state: "connected" | "connecting" | "unreachable") => ({
  network_id: id, name: id, label: id, role: "worker", state, peers: state === "connected" ? 3 : 0,
  delegated: false, validator: false, serving: false, quotas: {}, inference_port: 18000, joined_at: 0, metered: false, loaded: null,
  credit: { balance_micro: null, spent_micro: 0 }, earnings_micro: null,
});

function mount() {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <LocaleProvider><NetworksMenu /></LocaleProvider>
    </QueryClientProvider>,
  );
}

describe("NetworksMenu", () => {
  afterEach(cleanup);
  beforeEach(() => {
    view = undefined;
    del.mockClear();
  });

  it("is not drawn with the own network alone", () => {
    view = { own, remote: [], worker_network_id: null };
    mount();
    expect(screen.queryByTestId("topbar-networks")).toBeNull();
  });

  it("marks the icon when this machine works for another network, delegated or not", () => {
    const visited = { ...remote("lab", "connected"), role: "visitor", peers: null };
    view = { own, remote: [visited], worker_network_id: null };
    mount();
    expect(screen.queryByTestId("topbar-networks-worker")).toBeNull();
    cleanup();
    view = { own, remote: [visited, { ...remote("work", "connected"), delegated: true }], worker_network_id: "work" };
    mount();
    expect(screen.getByTestId("topbar-networks-worker")).toBeTruthy();
    expect(screen.getByTestId("topbar-networks").getAttribute("title")).toMatch(/work/);
  });

  it("names the role this machine holds in each network, a secondary admin's too", () => {
    view = { own, remote: [{ ...remote("lab", "connected"), role: "admin", serving: true }], worker_network_id: "lab" };
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    expect(screen.getByTestId("network-lab").textContent).toMatch(/Secondary admin/);
  });

  it("lists the own network and each membership with its state", () => {
    view = { own, remote: [remote("lab", "connected"), remote("far", "unreachable")], worker_network_id: null };
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    expect(screen.getByTestId("network-own").textContent).toMatch(/Home/);
    expect(screen.getByTestId("network-lab").getAttribute("data-state")).toBe("connected");
    expect(screen.getByTestId("network-far").getAttribute("data-state")).toBe("unreachable");
  });

  it("keeps a long name inside the popover, with Leave beside it", () => {
    view = { own, remote: [{ ...remote("lab", "connected"), label: "a-network-name-far-longer-than-the-popover-is-wide" }], worker_network_id: null };
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    // An auto grid column grows to the longest name and pushes the row's
    // buttons out; one shrinkable column holds the row to the popover.
    expect(screen.getByTestId("network-lab").parentElement?.className).toMatch(/\bgrid-cols-1\b/);
    expect(screen.getByTestId("network-leave-lab").className).toMatch(/\bshrink-0\b/);
  });

  it("opens the timeline of the own network and of each membership", async () => {
    view = { own, remote: [remote("lab", "connected")], worker_network_id: null };
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    fireEvent.click(screen.getByTestId("network-timeline-lab"));
    await waitFor(() => expect(screen.queryByTestId("networks-popover")).toBeNull());
    expect(await screen.findByText(/Timeline of lab|Linha do tempo de lab/)).toBeTruthy();
    cleanup();
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    fireEvent.click(screen.getByTestId("network-timeline-own"));
    expect(await screen.findByText(/Timeline of Home|Linha do tempo de Home/)).toBeTruthy();
  });

  it("shows no machine count for a network this machine only visits", () => {
    const visited = { ...remote("lab", "connected"), role: "visitor", peers: null };
    view = { own, remote: [visited, remote("work", "connected")], worker_network_id: null };
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    expect(screen.getByTestId("network-lab").textContent).not.toMatch(/machine|máquina/);
    expect(screen.getByTestId("network-work").textContent).toMatch(/3/);
  });

  it("marks the network this machine works for", () => {
    view = { own, remote: [{ ...remote("lab", "connected"), serving: true }], worker_network_id: "lab" };
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    expect(screen.getByTestId("network-lab-serving")).toBeTruthy();
    expect(screen.queryByTestId("network-own-serving")).toBeNull();
  });

  it("leaves a membership after confirming", async () => {
    view = { own, remote: [remote("lab", "connected")], worker_network_id: null };
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    fireEvent.click(screen.getByTestId("network-leave-lab"));
    const confirm = screen.getAllByRole("button").find((b) => /^(Leave|Sair)$/.test(b.textContent ?? "") && !b.dataset.testid);
    fireEvent.click(confirm!);
    await waitFor(() => expect(del).toHaveBeenCalledWith("/api/ui/memberships/lab"));
  });

  it("opens a joined network's page from its row", () => {
    view = { own, remote: [remote("far", "connected")], worker_network_id: null };
    mount();
    fireEvent.click(screen.getByTestId("topbar-networks"));
    fireEvent.click(screen.getByTestId("network-far-open"));
    expect(openScreen).toHaveBeenCalledWith("/config/networks/far");
    fireEvent.click(screen.getByTestId("topbar-networks"));
    fireEvent.click(screen.getByTestId("network-own-open"));
    expect(openScreen).toHaveBeenCalledWith("/config/network");
  });
});
