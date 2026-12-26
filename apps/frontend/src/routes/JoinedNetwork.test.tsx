// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import type { JoinedNetworkInfo, MembershipsView } from "../lib/queries";
import { SettingsScope } from "../components/SettingsScope";
import { JoinedNetwork, JoinedNetworks } from "./JoinedNetwork";

const mocks = vi.hoisted(() => ({
  view: undefined as MembershipsView | undefined,
  info: undefined as JoinedNetworkInfo | undefined,
}));
vi.mock("../lib/queries", async (original) => ({
  ...(await original<typeof import("../lib/queries")>()),
  useMemberships: () => ({ data: mocks.view, isLoading: false }),
  useJoinedNetwork: () => ({ data: mocks.info, isError: false }),
  useNetworkJournal: (id: string) => ({ data: { network_id: id, entries: [] }, isLoading: false, isError: false }),
}));
vi.mock("../lib/toast", () => ({ useToast: () => ({ success: vi.fn(), fromError: vi.fn() }) }));

const own = { network_id: "own1", name: "Home", role: "admin", state: "connected" as const, peers: 1 };
const far = {
  network_id: "far", name: "far", label: "Far Lab", role: "worker", state: "connected" as const, peers: 4, delegated: false,
  validator: false, serving: true, quotas: {}, inference_port: 18000, joined_at: 1_700_000_000, metered: false, loaded: "qwen",
  credit: { balance_micro: null, spent_micro: 0 }, earnings_micro: null,
};
const info: JoinedNetworkInfo = {
  network_id: "far", name: "Far Lab", organization: "Far Org", description: "A lab.", rules: "Be kind.", channels: "",
  listing: "public", admission: "ask", connections: "any_relay", city: "Lisbon", country_name: "Portugal",
  role: "worker", validator: false, sees_all_deployments: false, may_use_models: true, chat_open_to_visitors: false,
  metering: true, payments: false,
};

function mount(path: string) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <LocaleProvider initialLocale="en">
          <Routes>
            <Route path="/config/networks" element={<JoinedNetworks />} />
            <Route path="/config/networks/:networkId" element={<JoinedNetwork />} />
            <Route path="/own" element={<SettingsScope kind="own" />} />
            <Route path="/machine" element={<SettingsScope kind="machine" />} />
          </Routes>
        </LocaleProvider>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("JoinedNetwork", () => {
  afterEach(cleanup);

  it("shows what the network published and what its rules give this role", () => {
    mocks.view = { own, remote: [far], worker_network_id: "far" };
    mocks.info = info;
    mount("/config/networks/far");
    expect(screen.getByRole("heading", { name: "Far Lab" })).toBeTruthy();
    expect(screen.getByTestId("joined-role").textContent).toMatch(/Worker · serving/);
    expect(screen.getByTestId("grant-models").getAttribute("data-on")).toBe("true");
    expect(screen.getByTestId("grant-deployments").textContent).toMatch(/only the deployments it serves/);
    expect(screen.getByTestId("grant-metering").getAttribute("data-on")).toBe("true");
    expect(screen.queryByTestId("grant-chat")).toBeNull();
    expect(screen.getByTestId("joined-rules").textContent).toMatch(/Be kind/);
    expect(screen.getByTestId("joined-dashboard").getAttribute("href")).toBe("/?network=far");
    // The worker's limits are edited here.
    expect(screen.getByTestId("quota-disk-far")).toBeTruthy();
  });

  it("names a secondary admin there, with what it may do and Deploy on that network", () => {
    const admin = { ...far, role: "admin" };
    mocks.view = { own, remote: [admin], worker_network_id: "far" };
    mocks.info = { ...info, role: "admin", sees_all_deployments: true };
    mount("/config/networks/far");
    expect(screen.getByTestId("joined-role").textContent).toMatch(/Secondary admin · serving/);
    expect(screen.getByTestId("grant-administers").textContent).toMatch(/deploys models/);
    expect(screen.getByTestId("joined-deploy").getAttribute("href")).toBe("/deploy?network=far");
    // Delegation is a worker's choice: an admin there manages itself.
    expect(screen.queryByTestId("delegated-far")).toBeNull();
    expect(screen.getByTestId("quota-disk-far")).toBeTruthy();
    cleanup();
    // The joined networks list says it too.
    mount("/config/networks");
    expect(screen.getByTestId("membership-link-far").textContent).toMatch(/Secondary admin/);
  });

  it("says when this machine is not in that network", () => {
    mocks.view = { own, remote: [], worker_network_id: null };
    mount("/config/networks/gone");
    expect(screen.getByText("This machine is not in that network")).toBeTruthy();
  });

  it("lists the joined networks, or says there is none", () => {
    mocks.view = { own, remote: [far], worker_network_id: null };
    mount("/config/networks");
    expect(screen.getByTestId("membership-link-far").getAttribute("href")).toBe("/config/networks/far");
    cleanup();
    mocks.view = { own, remote: [], worker_network_id: null };
    mount("/config/networks");
    expect(screen.getByText("This machine joined no other network")).toBeTruthy();
  });
});

describe("SettingsScope", () => {
  afterEach(cleanup);

  it("names the own network, and points at the joined ones when there are any", () => {
    mocks.view = { own, remote: [], worker_network_id: null };
    mount("/own");
    expect(screen.getByTestId("settings-scope").textContent).toMatch(/Network: Home, this machine's own network/);
    expect(screen.queryByRole("link")).toBeNull();
    cleanup();
    mocks.view = { own, remote: [far], worker_network_id: null };
    mount("/own");
    expect(screen.getByRole("link", { name: "Joined networks" }).getAttribute("href")).toBe("/config/networks");
  });

  it("says a machine-wide screen covers every network only when there is more than one", () => {
    mocks.view = { own, remote: [], worker_network_id: null };
    mount("/machine");
    expect(screen.queryByTestId("settings-scope")).toBeNull();
    cleanup();
    mocks.view = { own, remote: [far], worker_network_id: null };
    mount("/machine");
    expect(screen.getByTestId("settings-scope").textContent).toMatch(/every network it is in/);
  });
});
