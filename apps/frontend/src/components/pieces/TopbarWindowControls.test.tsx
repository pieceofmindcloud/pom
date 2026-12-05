// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Boxes } from "lucide-react";
import { LocaleProvider } from "../../i18n/provider";
import { TopbarWindowControls } from "./TopbarWindowControls";
import { WindowLayer, WindowsProvider, useWindows } from "./windows";

vi.mock("./systemApps", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./systemApps")>()),
  useMenuSections: () => [{ labelKey: "nav.models", icon: Boxes, to: "/models" }],
}));

afterEach(() => {
  cleanup();
  localStorage.clear();
});

function Where() {
  const windows = useWindows()!;
  return <p data-testid="where">{`${useLocation().pathname} ${windows.mode}`}</p>;
}

function Open() {
  const windows = useWindows()!;
  return <button onClick={() => windows.open({ key: "system:models", title: "Models", path: "/models", icon: null })}>open</button>;
}

describe("TopbarWindowControls", () => {
  it("shows the pieces in full screen entered from a window, and green goes back to windows", () => {
    localStorage.setItem("pom.desktop-mode", "custom");
    render(
      <LocaleProvider initialLocale="en">
        <MemoryRouter initialEntries={["/pieces"]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
          <WindowsProvider>
            <TopbarWindowControls />
            <Open />
            <Routes><Route path="*" element={<Where />} /></Routes>
            <WindowLayer />
          </WindowsProvider>
        </MemoryRouter>
      </LocaleProvider>,
    );
    expect(screen.queryByTestId("topbar-window-controls")).toBeNull();
    fireEvent.click(screen.getByText("open"));
    fireEvent.click(screen.getByRole("button", { name: "Full screen Models" }));
    expect(screen.getByTestId("where").textContent).toBe("/models full");
    expect(screen.getByTestId("topbar-window-controls")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Back to windows (Models)" }));
    expect(screen.getByTestId("where").textContent).toBe("/pieces custom");
    expect(screen.getByTestId("window-system:models")).toBeTruthy();
  });
});
