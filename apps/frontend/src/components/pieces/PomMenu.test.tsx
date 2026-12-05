// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../../i18n/provider";
import { PomMenu } from "./PomMenu";
import { WindowLayer, WindowsProvider } from "./windows";

vi.mock("../../lib/profile", () => ({ useProfile: () => ({ profile: "admin", known: true }) }));
vi.mock("../UpdatesCheck", () => ({ useUpdatesCheck: () => ({ checking: false, run: vi.fn(), dialog: null }) }));
vi.mock("../../lib/queries", () => ({
  useNode: () => ({ data: { pom_version: "v0.9.1", pom_dev_mode: true, build_commit: "abc1234" } }),
  usePomCoreUpdateStatus: () => ({ data: undefined }),
}));
vi.mock("./systemApps", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./systemApps")>()),
  useSettingsApp: () => null,
}));

afterEach(cleanup);

function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>;
}

describe("PomMenu", () => {
  it("opens Pieces on the desktop and the other entries in windows", () => {
    render(
      <LocaleProvider initialLocale="en">
        <MemoryRouter initialEntries={["/"]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
          <WindowsProvider>
            <PomMenu />
            <Routes><Route path="*" element={<Where />} /></Routes>
            <WindowLayer />
          </WindowsProvider>
        </MemoryRouter>
      </LocaleProvider>,
    );
    fireEvent.click(screen.getByTestId("pom-menu"));
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Pieces", "Plugins", "Documentation", "Aboutv0.9.1 · abc1234", "Check for updates…"]);
    expect(screen.getByTestId("pom-menu-version").textContent).toBe("v0.9.1 · abc1234");
    fireEvent.click(screen.getByRole("menuitem", { name: /^About/ }));
    expect(screen.getByTestId("window-frame-system:about").getAttribute("src")).toBe("/admin-ui/config/about?pom-window=1&pom-app=system%3Aabout");
    fireEvent.click(screen.getByTestId("pom-menu"));
    fireEvent.click(screen.getByRole("menuitem", { name: "Pieces" }));
    expect(screen.getByTestId("where").textContent).toBe("/pieces");
  });
});
