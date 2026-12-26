// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { useNetworkScope } from "../lib/networkScope";
import { DeployTabs } from "./DeployTabs";

const mocks = vi.hoisted(() => ({ view: undefined as unknown }));
vi.mock("../lib/queries", () => ({ useMemberships: () => ({ data: mocks.view }) }));

/** The studio stand-in says which network its calls would go to. */
function Studio() {
  return <p data-testid="studio-network">studio {useNetworkScope() ?? "own"}</p>;
}

function mount(path = "/deploy") {
  return render(
    <MemoryRouter initialEntries={[path]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
      <LocaleProvider initialLocale="en"><DeployTabs><Studio /></DeployTabs></LocaleProvider>
    </MemoryRouter>,
  );
}

describe("DeployTabs", () => {
  afterEach(cleanup);

  it("shows the studio while this machine serves its own network", () => {
    mocks.view = { remote: [], worker_network_id: null };
    mount();
    expect(screen.getByTestId("studio-network").textContent).toBe("studio own");
    expect(screen.queryByTestId("deploy-network-picker")).toBeNull();
  });

  it("deploys on a network this machine administers, the one it serves by default", () => {
    const lab = { network_id: "c", name: "c", label: "Cnet", role: "admin", serving: true, validator: false };
    mocks.view = { own: { name: "Home" }, remote: [lab, { ...lab, network_id: "d", label: "Dnet", role: "worker", serving: false }], worker_network_id: "c" };
    mount();
    expect(screen.queryByTestId("deploy-serving-elsewhere")).toBeNull();
    expect(screen.getByTestId("studio-network").textContent).toBe("studio c");
    // Only the networks it administers are offered, each with its role.
    expect(screen.getByTestId("deploy-network-picker-c").textContent).toMatch(/Cnet.*Secondary admin/);
    expect(screen.queryByTestId("deploy-network-picker-d")).toBeNull();
    // Choosing the own network says it serves elsewhere, as before.
    fireEvent.click(screen.getByTestId("deploy-network-picker-own"));
    expect(screen.getByTestId("deploy-serving-elsewhere")).toBeTruthy();
    cleanup();
    // A network it does not administer is not taken from the address.
    mount("/deploy?network=d");
    expect(screen.getByTestId("deploy-serving-elsewhere")).toBeTruthy();
  });

  it("says the machine works for another network instead of the studio", () => {
    mocks.view = { remote: [{ network_id: "c", label: "Cnet", serving: true }], worker_network_id: "c" };
    mount();
    expect(screen.queryByTestId("studio-network")).toBeNull();
    expect(screen.getByTestId("deploy-serving-elsewhere").textContent).toMatch(/Cnet/);
  });
});
