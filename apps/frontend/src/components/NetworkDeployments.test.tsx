// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { NetworkDeployments, networkDeploymentsPath } from "./NetworkDeployments";

const mocks = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock("../lib/api", () => ({ api: { get: mocks.get } }));

function mount(network: string | null) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <LocaleProvider initialLocale="en">
        <NetworkDeployments network={network} />
      </LocaleProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("NetworkDeployments", () => {
  it("asks the picked network and names only this machine's layers", async () => {
    mocks.get.mockResolvedValue({ full: false, deployments: [{ model: "m1", deployment_name: "Chat", total_layers: 30, ready: true, own_parts: [[0, 14]] }] });
    mount("net-a");
    expect(await screen.findByText("Chat")).toBeTruthy();
    expect(mocks.get).toHaveBeenCalledWith("/api/ui/network-deployments?network=net-a");
    expect(screen.getByTestId("network-deployment-parts").textContent).toContain("0-14");
    expect(screen.getByText("Deployments this machine serves")).toBeTruthy();
  });

  it("says when the admin opened the whole list", async () => {
    mocks.get.mockResolvedValue({ full: true, deployments: [{ model: "m2", ready: false }] });
    mount(null);
    expect(await screen.findByText("Deployments in this network")).toBeTruthy();
    expect(networkDeploymentsPath(null)).toBe("/api/ui/network-deployments");
    expect(screen.queryByTestId("network-deployment-topology")).toBeNull();
  });

  it("draws the parts in layer order when the view carries them", async () => {
    mocks.get.mockResolvedValue({
      full: true,
      deployments: [{
        model: "m3",
        total_layers: 30,
        ready: true,
        parts: [
          { node_name: "gpu-a", start_layer: 0, end_layer: 14, ready: true, own: true },
          { node_name: "gpu-b", start_layer: 15, end_layer: 29, ready: false },
        ],
      }],
    });
    mount(null);
    const parts = await screen.findAllByTestId("network-deployment-part");
    expect(parts.map((part) => part.textContent)).toEqual(["gpu-aL0-14", "gpu-bL15-29"]);
  });
});
