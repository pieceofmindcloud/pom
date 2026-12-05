// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { DeployTabs } from "./DeployTabs";

const mocks = vi.hoisted(() => ({ view: undefined as unknown }));
vi.mock("../lib/queries", () => ({ useMemberships: () => ({ data: mocks.view }) }));

function mount() {
  return render(
    <MemoryRouter initialEntries={["/deploy"]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
      <LocaleProvider initialLocale="en"><DeployTabs><p>studio</p></DeployTabs></LocaleProvider>
    </MemoryRouter>,
  );
}

describe("DeployTabs", () => {
  afterEach(cleanup);

  it("shows the studio while this machine serves its own network", () => {
    mocks.view = { remote: [], worker_network_id: null };
    mount();
    expect(screen.getByText("studio")).toBeTruthy();
  });

  it("says the machine works for another network instead of the studio", () => {
    mocks.view = { remote: [{ network_id: "c", label: "Cnet", serving: true }], worker_network_id: "c" };
    mount();
    expect(screen.queryByText("studio")).toBeNull();
    expect(screen.getByTestId("deploy-serving-elsewhere").textContent).toMatch(/Cnet/);
  });
});
