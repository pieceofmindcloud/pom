// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import type { MembershipsView } from "../lib/queries";
import { MembershipsPanel, quotaBytes } from "./MembershipsPanel";

const mocks = vi.hoisted(() => ({ view: undefined as MembershipsView | undefined, put: vi.fn(async () => ({})) }));
vi.mock("../lib/queries", async (original) => ({
  ...(await original<typeof import("../lib/queries")>()),
  useMemberships: () => ({ data: mocks.view }),
}));
vi.mock("../lib/api", () => ({ api: { put: mocks.put } }));
vi.mock("../lib/toast", () => ({ useToast: () => ({ success: vi.fn(), fromError: vi.fn() }) }));

const own = { network_id: "own1", name: "Home", role: "admin", state: "connected" as const, peers: 1 };
const member = (id: string, role: string, balance: number | null, spent: number) => ({
  network_id: id, name: id, label: id, role, state: "connected" as const, peers: 2, delegated: false,
  validator: false, serving: role === "worker",
  quotas: { disk_bytes: 50 * 1024 ** 3 }, inference_port: 18000, joined_at: 0, metered: true, loaded: null,
  credit: { balance_micro: balance, spent_micro: spent }, earnings_micro: null,
});

function mount() {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <LocaleProvider initialLocale="en"><MembershipsPanel /></LocaleProvider>
    </QueryClientProvider>,
  );
}

describe("MembershipsPanel", () => {
  afterEach(() => {
    cleanup();
    mocks.put.mockClear();
  });

  it("is not drawn without memberships", () => {
    mocks.view = { own, remote: [], worker_network_id: null };
    mount();
    expect(screen.queryByTestId("memberships-panel")).toBeNull();
  });

  it("totals the credit and shows unrecorded earnings as unknown", () => {
    mocks.view = { own, remote: [member("lab", "visitor", 2_000_000, 500_000), member("far", "worker", null, 1_000_000)], worker_network_id: null };
    mount();
    expect(screen.getByTestId("memberships-total").textContent).toMatch(/2\.00 left, 1\.50 spent/);
    expect(screen.getByTestId("membership-lab").textContent).toMatch(/not recorded here/);
    expect(screen.queryByTestId("quota-disk-lab")).toBeNull();
  });

  it("saves the worker membership's disk limit and delegation", async () => {
    mocks.view = { own, remote: [member("far", "worker", null, 0)], worker_network_id: null };
    mount();
    expect((screen.getByTestId("quota-disk-far") as HTMLInputElement).value).toBe("50");
    fireEvent.change(screen.getByTestId("quota-disk-far"), { target: { value: "100" } });
    fireEvent.click(screen.getByTestId("delegated-far"));
    fireEvent.click(screen.getByTestId("membership-save-far"));
    await waitFor(() =>
      expect(mocks.put).toHaveBeenCalledWith("/api/ui/memberships/far", {
        quotas: { disk_bytes: 100 * 1024 ** 3 },
        delegated: true,
      }),
    );
  });

  it("offers delegation only to the network this machine works for", () => {
    const validator = { ...member("val", "worker", null, 0), validator: true, serving: false };
    mocks.view = { own, remote: [validator], worker_network_id: null };
    mount();
    expect(screen.getByTestId("quota-disk-val")).toBeTruthy();
    expect(screen.queryByTestId("delegated-val")).toBeNull();
  });

  it("reads an empty quota as no limit", () => {
    expect(quotaBytes("")).toBeUndefined();
    expect(quotaBytes("1,5")).toBe(Math.round(1.5 * 1024 ** 3));
  });
});
