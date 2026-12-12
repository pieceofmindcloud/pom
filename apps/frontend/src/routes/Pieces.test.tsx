// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within, act } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { Pieces } from "./Pieces";
import { PiecesProvider } from "../components/pieces/PiecesProvider";
import { keepInDock, removeFromDock } from "../lib/dockPrefs";
import { BackgroundServicesWidget } from "../components/pieces/NotificationCenter";
import { Dock } from "../components/pieces/Dock";
import { openLauncher } from "../lib/launcher";
import { setPluginUi } from "../lib/pluginUi";
import { useLocation } from "react-router-dom";
import { ProfileProvider } from "../lib/profile";
import type { Profile } from "../lib/profile";

const manifest = (code: string, surface?: "app" | "service") => ({ schema: "pom-plugin-ui/v1", plugin_code: code, menu: [], routes: [], screens: {}, assets: [], ...(surface ? { surface } : {}) });

const mocks = vi.hoisted(() => ({
  wallpaper: null as null | { choice: { kind: string }; url: string | null; ready: boolean; credit: { author: string; photoUrl: string } | null },
  chatMessages: [] as unknown[],
  openPlugin: vi.fn(),
  closePlugin: vi.fn(),
  setPluginLifecycle: vi.fn(),
  refetch: vi.fn(),
  plugins: [] as unknown[],
  node: { plugin_services: [], config: null } as unknown,
  catalog: [] as unknown[],
}));

const menu = vi.hoisted(() => ({ items: [] as Array<{ code: string; to: string; id: string }> }));
vi.mock("../lib/pluginUi", async (original) => {
  const actual = await original<typeof import("../lib/pluginUi")>();
  return { ...actual, pluginMenuItems: () => menu.items };
});
// The wallpaper comes from the node; here, the default unless a test sets one.
vi.mock("../lib/wallpaper", () => ({
  useWallpaper: () => mocks.wallpaper ?? { choice: { kind: "default" }, url: null, ready: true, credit: null },
}));
vi.mock("../lib/api", () => ({
  openPlugin: mocks.openPlugin,
  closePlugin: mocks.closePlugin,
  setPluginLifecycle: mocks.setPluginLifecycle,
}));
vi.mock("../lib/queries", () => ({
  usePluginUi: () => ({ data: { plugins: mocks.plugins }, isLoading: false, refetch: mocks.refetch }),
  useNode: () => ({ data: mocks.node }),
  useNetworkInfo: () => ({ data: { network: { chat_visitors: false } } }),
  useNetworkChat: () => ({ data: { messages: mocks.chatMessages ?? [], enabled: true, lobbyEnabled: false }, isSuccess: true }),
  usePublicPluginCatalog: () => ({ data: { plugins: mocks.catalog } }),
}));

function mount(profile?: Profile) {
  const tree = (
    <MemoryRouter initialEntries={["/pieces"]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
      <PiecesProvider>
        <Routes>
          <Route path="/pieces" element={<Pieces showClosedApps />} />
          <Route path="/hermes/main" element={<p>hermes screen</p>} />
          <Route path="/models" element={<p>models screen</p>} />
        </Routes>
        <Dock />
        <BackgroundServicesWidget />
      </PiecesProvider>
    </MemoryRouter>
  );
  return render(
    <LocaleProvider initialLocale="en">
      {profile ? <ProfileProvider initialProfile={profile}>{tree}</ProfileProvider> : tree}
    </LocaleProvider>,
  );
}

afterEach(() => {
  cleanup();
  setPluginUi([]);
  mocks.openPlugin.mockReset();
  mocks.closePlugin.mockReset();
  mocks.refetch.mockReset();
});

describe("Services", () => {
  it("draws a desktop: available apps on it, open ones on the dock, resident ones pinned before a divider", () => {
    mocks.catalog = [{ code: "logs", display_name: "Business Pack", icon_url: "https://store.example/logs.png" }];
    menu.items = [{ code: "logs", id: "logs", to: "/logs" }, { code: "goose", id: "goose", to: "/goose/main" }];
    mocks.plugins = [
      { code: "goose", version: "0.1.0", manifest: manifest("goose"), on_demand: true, running: true, memory_bytes: 314572800 },
      { code: "logs", version: "1.0.0", manifest: manifest("logs"), on_demand: false, running: true, memory_bytes: 34603008 },
      { code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false },
    ];
    mount();
    expect(screen.getByTestId("puzzle-backdrop")).toBeTruthy();
    const dock = screen.getByTestId("services-dock");
    const items = Array.from(dock.querySelectorAll(":scope > li")).map((li) => li.getAttribute("data-testid"));
    expect(items).toEqual(["background-service-logs", "dock-divider", "background-service-goose"]);
    const logs = screen.getByTestId("background-service-logs");
    expect(within(logs).getByText("Business Pack")).toBeTruthy();
    expect(logs.querySelector("img")?.getAttribute("src")).toBe("https://store.example/logs.png");
    // The labels left the icons: no memory, no "always on" on the desktop.
    expect(screen.queryByText("300 MB")).toBeNull();
    expect(screen.queryByText("always on")).toBeNull();
    const desktop = screen.getByRole("region", { name: "Available" });
    expect(within(desktop).getByText("Hermes")).toBeTruthy();
    mocks.catalog = [];
    menu.items = [];
  });

  it("keeps the memory and the served model in the app's settings window", () => {
    mocks.plugins = [
      { code: "vllm", version: "1.2.0", manifest: manifest("vllm"), on_demand: true, running: true, memory_bytes: 314572800 },
    ];
    mocks.node = {
      plugin_services: [{ plugin_code: "vllm", id: "vllm", kind: "inference", name: "vLLM", status: "ready" }],
      config: { model_label: "Qwen3", inference_service: "vllm" },
    };
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Settings of Vllm" }));
    expect(within(screen.getByTestId("app-settings")).getByText("300 MB")).toBeTruthy();
    // Stopping the engine that serves the model warns first.
    fireEvent.click(screen.getByRole("button", { name: "Close Vllm" }));
    expect(screen.getByText(/releases that model first/)).toBeTruthy();
    mocks.node = { plugin_services: [], config: null };
  });

  it("opens a closed app with a double click, which moves it to the dock", async () => {
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false }];
    mocks.openPlugin.mockResolvedValue({ code: "hermes", running: true });
    mount();
    fireEvent.doubleClick(screen.getByRole("button", { name: "Open Hermes" }));
    await waitFor(() => expect(mocks.openPlugin).toHaveBeenCalledWith("hermes"));
    await waitFor(() => expect(mocks.refetch).toHaveBeenCalled());
  });

  it("goes to an open app's screen from the dock", async () => {
    menu.items = [{ code: "hermes", id: "hermes", to: "/hermes/main" }];
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: true }];
    mount();
    expect(within(screen.getByTestId("services-dock")).getByRole("button", { name: "Settings of Hermes" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open Hermes's screen" }));
    expect(await screen.findByText("hermes screen")).toBeTruthy();
    menu.items = [];
  });

  it("launches a closed app like a system: on the dock, bouncing, then its screen", async () => {
    menu.items = [{ code: "hermes", id: "hermes", to: "/hermes/main" }];
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false }];
    mocks.openPlugin.mockResolvedValue({ code: "hermes", running: true });
    mount();
    fireEvent.doubleClick(screen.getByRole("button", { name: "Open Hermes" }));
    // At once on the dock, bouncing while it starts.
    const docked = within(screen.getByTestId("services-dock")).getByTestId("background-service-hermes");
    expect(docked.querySelector(".animate-bounce")).toBeTruthy();
    expect(await screen.findByText("hermes screen", {}, { timeout: 3000 })).toBeTruthy();
    menu.items = [];
  });

  it("shows a running app with no screen as a system notification, with settings and close", () => {
    mocks.plugins = [{ code: "vllm", version: "1.2.0", manifest: manifest("vllm"), on_demand: true, running: true, memory_bytes: 3 * 1024 ** 3 }];
    mocks.node = {
      plugin_services: [{ plugin_code: "vllm", id: "vllm", kind: "inference", name: "vLLM", status: "ready" }],
      config: { model_label: "Qwen3", inference_service: "vllm" },
    };
    mount();
    const notes = screen.getByTestId("services-notifications");
    expect(within(notes).getByText("serving Qwen3")).toBeTruthy();
    expect(within(notes).getByTestId("service-memory-vllm").textContent).toBe("3.0 GB RAM");
    expect(within(notes).getByRole("button", { name: "Settings of Vllm" })).toBeTruthy();
    expect(within(notes).getByRole("button", { name: "Close Vllm" })).toBeTruthy();
    expect(within(screen.getByTestId("services-dock")).queryByTestId("background-service-vllm")).toBeNull();
    mocks.node = { plugin_services: [], config: null };
  });

  it("lists an open service plugin in the Notification Center with a settings gear, not on the dock", () => {
    // A `service` plugin keeps its screen/route but is not an app tile: it is
    // listed in the Notification Center, where the settings gear opens its config.
    menu.items = [{ code: "whisper", id: "whisper", to: "/whisper/main" }];
    mocks.plugins = [{ code: "whisper", version: "1.0.0", manifest: manifest("whisper", "service"), on_demand: false, running: true }];
    setPluginUi(mocks.plugins as never);
    mount();
    // Not an app tile on the dock, even though it has a route.
    expect(within(screen.getByTestId("services-dock")).queryByTestId("background-service-whisper")).toBeNull();
    // Listed in the Notification Center, with its settings gear.
    const notes = screen.getByTestId("services-notifications");
    expect(within(notes).getByTestId("background-service-whisper")).toBeTruthy();
    fireEvent.click(within(notes).getByRole("button", { name: "Settings of Whisper" }));
    expect(screen.getByTestId("app-settings")).toBeTruthy();
    menu.items = [];
  });

  it("opens an operating-system-like menu on a right click", async () => {
    menu.items = [{ code: "goose", id: "goose", to: "/goose/main" }];
    mocks.plugins = [{ code: "goose", version: "0.1.0", manifest: manifest("goose"), on_demand: true, running: true, lifecycle_default: "on_demand" }];
    mocks.setPluginLifecycle.mockResolvedValue({});
    mount();
    fireEvent.contextMenu(screen.getByTestId("background-service-goose"), { clientX: 100, clientY: 100 });
    const contextMenu = screen.getByTestId("app-context-menu");
    const labels = within(contextMenu).getAllByRole("menuitem").map((item) => item.textContent);
    expect(labels).toEqual(["Go to screen", "Settings…", "Keep in Dock", "Keep always on", "Close"]);
    fireEvent.click(within(contextMenu).getByRole("menuitem", { name: "Keep always on" }));
    await waitFor(() => expect(mocks.setPluginLifecycle).toHaveBeenCalledWith("goose", "resident"));
    expect(screen.queryByTestId("app-context-menu")).toBeNull();
    menu.items = [];
  });

  it("lets the operator drag an available app anywhere on the desktop and keeps it there", () => {
    // jsdom has no PointerEvent: a MouseEvent carries the coordinates.
    if (!("PointerEvent" in window)) {
      class PointerEventShim extends MouseEvent {
        pointerId: number;
        constructor(type: string, init: PointerEventInit = {}) {
          super(type, init);
          this.pointerId = init.pointerId ?? 1;
        }
      }
      (window as unknown as { PointerEvent: typeof MouseEvent }).PointerEvent = PointerEventShim;
    }
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false }];
    mount();
    const desk = screen.getByRole("region", { name: "Available" });
    desk.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 800, right: 1000, bottom: 800, x: 0, y: 0, toJSON: () => ({}) });
    const icon = screen.getByTestId("background-service-hermes");
    fireEvent.pointerDown(icon, { button: 0, clientX: 40, clientY: 40, pointerId: 1 });
    fireEvent.pointerMove(icon, { clientX: 340, clientY: 240, pointerId: 1 });
    fireEvent.pointerUp(icon, { pointerId: 1 });
    expect(icon.style.left).toBe("324px");
    expect(icon.style.top).toBe("224px");
    expect(window.localStorage.getItem(Object.keys(window.localStorage).find((k) => k.endsWith("services.desktop")) ?? "")).toContain("hermes");
  });

  it("selects icons with a box drawn on the desktop and drags the selection together", () => {
    mocks.plugins = [
      { code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false },
      { code: "goose", version: "0.1.0", manifest: manifest("goose"), on_demand: true, running: false },
    ];
    window.localStorage.removeItem("pom.services.desktop");
    mount();
    const desk = screen.getByRole("region", { name: "Available" });
    desk.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1000, height: 800, right: 1000, bottom: 800, x: 0, y: 0, toJSON: () => ({}) });
    const hermes = screen.getByTestId("background-service-hermes");
    const goose = screen.getByTestId("background-service-goose");
    // The two first icons sit in the first column; a box over it takes both.
    fireEvent.pointerDown(desk, { button: 0, clientX: 5, clientY: 5, pointerId: 1 });
    fireEvent.pointerMove(desk, { clientX: 140, clientY: 300, pointerId: 1 });
    expect(screen.getByTestId("desk-marquee")).toBeTruthy();
    fireEvent.pointerUp(desk, { pointerId: 1 });
    expect(hermes.dataset.selected).toBe("true");
    expect(goose.dataset.selected).toBe("true");
    const [hx, gx] = [parseFloat(hermes.style.left), parseFloat(goose.style.left)];
    fireEvent.pointerDown(hermes, { button: 0, clientX: 40, clientY: 40, pointerId: 1 });
    fireEvent.pointerMove(hermes, { clientX: 240, clientY: 40, pointerId: 1 });
    fireEvent.pointerUp(hermes, { pointerId: 1 });
    expect(parseFloat(hermes.style.left)).toBe(hx + 200);
    expect(parseFloat(goose.style.left)).toBe(gx + 200);
    // A press on the empty desktop clears the selection.
    fireEvent.pointerDown(desk, { button: 0, clientX: 900, clientY: 700, pointerId: 1 });
    fireEvent.pointerUp(desk, { pointerId: 1 });
    expect(hermes.dataset.selected).toBeUndefined();
  });

  it("puts the POM's screens the menu shows on the dock, before the apps", async () => {
    menu.items = [];
    mocks.plugins = [{ code: "goose", version: "0.1.0", manifest: manifest("goose"), on_demand: true, running: true }];
    menu.items = [{ code: "goose", id: "goose", to: "/goose/main" }];
    mount("admin");
    const dock = screen.getByTestId("services-dock");
    const items = Array.from(dock.querySelectorAll(":scope > li")).map((li) => li.getAttribute("data-testid"));
    expect(items).toEqual([
      "dock-system-pieces",
      "dock-system-public-networks",
      "dock-system-chat",
      "dock-system-models",
      "dock-system-deploy",
      "dock-system-dashboard",
      "dock-system-logs",
      "dock-system-statistics",
      "dock-system-plugins",
      "dock-system-documentation",
      "dock-system-nav.settings",
      "dock-divider",
      "background-service-goose",
    ]);
    fireEvent.click(within(dock).getByRole("button", { name: "Open Models" }));
    await waitFor(() => expect(screen.getByText("models screen")).toBeTruthy());
    menu.items = [];
  });

  it("keeps a plugin's several menu entries in its own app, Logs included", () => {
    mocks.plugins = [];
    menu.items = [
      { code: "logs", id: "request-logs", to: "/logs" },
      { code: "logs", id: "statistics", to: "/statistics" },
      { code: "logs", id: "quota", to: "/logs/quota" },
      { code: "logs", id: "metrics", to: "/logs/metrics" },
      { code: "goose", id: "goose", to: "/goose/main" },
    ];
    mount("admin");
    const dock = screen.getByTestId("services-dock");
    // With the business pack, Logs is one of its pages, not a dock icon of its own.
    expect(within(dock).queryByTestId("dock-system-logs")).toBeNull();
    expect(within(dock).queryByTestId("dock-system-statistics")).toBeNull();
    expect(within(dock).queryByTestId("dock-system-quota")).toBeNull();
    expect(within(dock).queryByTestId("dock-system-metrics")).toBeNull();
    expect(within(dock).queryByTestId("dock-system-main")).toBeNull();
    menu.items = [];
  });

  it("counts the unread network Chat messages in red on the Networks icon", () => {
    mocks.plugins = [];
    mocks.chatMessages = [
      { messageId: "m1", sentAt: "2026-11-28T10:00:00Z", senderNodeId: "someone", kind: "text" },
      { messageId: "m2", sentAt: "2026-11-28T10:01:00Z", senderNodeId: "someone", kind: "text" },
    ];
    // Read up to an earlier message, as another page of the panel would say.
    localStorage.setItem("pom.network-chat.read", JSON.stringify({ messageId: "m0", sentAt: "2026-11-28T09:00:00Z" }));
    window.dispatchEvent(new StorageEvent("storage", { key: "pom.network-chat.read" }));
    mount("admin");
    const networks = screen.getByTestId("dock-system-public-networks");
    expect(within(networks).getByTestId("dock-unread").textContent).toBe("2");
    mocks.chatMessages = [];
  });

  it("lets the operator drag the dock's icons into another order, and keeps it", () => {
    mocks.plugins = [];
    window.localStorage.removeItem("pom.dock.order");
    const first = mount("admin");
    const dock = screen.getByTestId("services-dock");
    const ids = () => Array.from(dock.querySelectorAll(":scope > li[data-testid^='dock-system']")).map((li) => li.getAttribute("data-testid"));
    expect(ids().slice(0, 3)).toEqual(["dock-system-pieces", "dock-system-public-networks", "dock-system-chat"]);
    const dataTransfer = { setData: () => undefined, effectAllowed: "" };
    fireEvent.dragStart(screen.getByTestId("dock-system-pieces"), { dataTransfer });
    // Past the middle of Chat (jsdom drops a drag event's clientX, so the box moves): Pieces lands after it.
    const chat = screen.getByTestId("dock-system-chat");
    chat.getBoundingClientRect = () => ({ left: -100, width: 40, top: 0, height: 40, right: -60, bottom: 40, x: -100, y: 0, toJSON: () => ({}) });
    fireEvent.dragOver(chat, { dataTransfer });
    fireEvent.dragEnd(screen.getByTestId("dock-system-pieces"), { dataTransfer });
    expect(ids().slice(0, 3)).toEqual(["dock-system-public-networks", "dock-system-chat", "dock-system-pieces"]);
    first.unmount();
    mount("admin");
    expect(ids().length).toBeGreaterThan(0);
    const again = Array.from(screen.getByTestId("services-dock").querySelectorAll(":scope > li[data-testid^='dock-system']")).map((li) => li.getAttribute("data-testid"));
    expect(again.slice(0, 3)).toEqual(["dock-system-public-networks", "dock-system-chat", "dock-system-pieces"]);
    window.localStorage.removeItem("pom.dock.order");
  });

  it("draws the wallpaper chosen on Appearance instead of the puzzle, crediting an Unsplash photo", () => {
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false }];
    mocks.wallpaper = { choice: { kind: "unsplash" }, url: "https://images.unsplash.com/photo-1", ready: true, credit: { author: "Ana", photoUrl: "https://unsplash.com/photos/x" } };
    mount();
    expect(screen.getByTestId("pieces-wallpaper").style.backgroundImage).toContain("images.unsplash.com/photo-1");
    expect(screen.queryByTestId("puzzle-backdrop")).toBeNull();
    expect(screen.getByText(/Photo by Ana/)).toBeTruthy();
    mocks.wallpaper = null;
  });

  it("gives a visitor only the screens its menu shows", () => {
    mocks.plugins = [];
    mount("visitor");
    const dock = screen.getByTestId("services-dock");
    expect(within(dock).queryByTestId("dock-system-deploy")).toBeNull();
    expect(within(dock).queryByTestId("dock-system-models")).toBeNull();
    expect(within(dock).getByTestId("dock-system-plugins")).toBeTruthy();
  });

  it("closes an open app at once, with no question", async () => {
    mocks.plugins = [{ code: "goose", version: "0.1.0", manifest: manifest("goose"), on_demand: true, running: true }];
    mocks.closePlugin.mockResolvedValue({ code: "goose", running: false });
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Close Goose" }));
    await waitFor(() => expect(mocks.closePlugin).toHaveBeenCalledWith("goose"));
    await waitFor(() => expect(mocks.refetch).toHaveBeenCalled());
  });

  it("asks before closing an engine that is serving a model", async () => {
    mocks.plugins = [{ code: "vllm", version: "1.2.0", manifest: manifest("vllm"), on_demand: true, running: true }];
    mocks.node = { plugin_services: [{ plugin_code: "vllm", id: "vllm", kind: "inference", name: "vLLM", status: "ready" }], config: { model_label: "Qwen3", inference_service: "vllm" } };
    mocks.closePlugin.mockReset();
    mocks.closePlugin.mockResolvedValue({ code: "vllm", running: false });
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Close Vllm" }));
    expect(mocks.closePlugin).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(mocks.closePlugin).toHaveBeenCalledWith("vllm"));
    mocks.node = { plugin_services: [], config: null };
  });

  it("keeps an app dragged to the dock there, closed, and takes a screen off the dock", () => {
    menu.items = [{ code: "hermes", id: "hermes", to: "/hermes/main" }];
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false }];
    mount("admin");
    const dock = screen.getByTestId("services-dock");
    expect(within(dock).queryByTestId("background-service-hermes")).toBeNull();
    act(() => keepInDock(["hermes"], null));
    expect(within(dock).getByTestId("background-service-hermes")).toBeTruthy();
    const models = within(dock).getByTestId("dock-system-models");
    fireEvent.contextMenu(models, { clientX: 10, clientY: 10 });
    fireEvent.click(screen.getByTestId("dock-remove"));
    expect(within(dock).queryByTestId("dock-system-models")).toBeNull();
    menu.items = [];
  });

  it("opens an app's settings from its icon, where a stopped one is started", async () => {
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false }];
    mocks.openPlugin.mockResolvedValue({ code: "hermes", running: true });
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Settings of Hermes" }));
    expect(screen.getByTestId("app-settings")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Open" }));
    await waitFor(() => expect(mocks.openPlugin).toHaveBeenCalledWith("hermes"));
  });

  it("lets the operator turn an always-on plugin on demand, and give the choice back", async () => {
    mocks.plugins = [{
      code: "hermes", version: "1.0.0", manifest: manifest("hermes"), on_demand: false, running: true,
      lifecycle_default: "resident",
    }];
    mocks.setPluginLifecycle.mockResolvedValue({ code: "hermes", on_demand: true, running: true });
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Settings of Hermes" }));
    expect(screen.getByTestId("lifecycle-resident").getAttribute("aria-checked")).toBe("true");
    expect(within(screen.getByTestId("lifecycle-resident")).getByText("plugin default")).toBeTruthy();
    fireEvent.click(screen.getByTestId("lifecycle-on_demand"));
    await waitFor(() => expect(mocks.setPluginLifecycle).toHaveBeenCalledWith("hermes", "on_demand"));
    await waitFor(() => expect(mocks.refetch).toHaveBeenCalled());
    cleanup();
    // Overridden: picking the plugin's default clears the override (null).
    mocks.plugins = [{
      code: "hermes", version: "1.0.0", manifest: manifest("hermes"), on_demand: true, running: true,
      lifecycle_default: "resident", lifecycle_override: "on_demand",
    }];
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Settings of Hermes" }));
    fireEvent.click(screen.getByTestId("lifecycle-resident"));
    await waitFor(() => expect(mocks.setPluginLifecycle).toHaveBeenCalledWith("hermes", null));
  });

  it("offers no on-demand choice for the business pack, which is always on", () => {
    mocks.plugins = [{ code: "logs", version: "1.0.0", manifest: manifest("logs"), on_demand: false, running: true, lifecycle_default: "resident" }];
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Settings of Logs" }));
    expect(screen.queryByTestId("lifecycle-on_demand")).toBeNull();
  });

  it("hides the closed apps' icons on the desktop by default", () => {
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false }];
    render(
      <LocaleProvider initialLocale="en">
        <MemoryRouter initialEntries={["/pieces"]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
          <PiecesProvider>
            <Routes><Route path="/pieces" element={<Pieces />} /></Routes>
          </PiecesProvider>
        </MemoryRouter>
      </LocaleProvider>,
    );
    expect(screen.getByTestId("services-desk").querySelectorAll("[data-testid^='background-service-']")).toHaveLength(0);
    expect(screen.queryByText("hermes")).toBeNull();
  });

  it("goes to the desktop with the launcher open from another screen, and from the top bar's menu", () => {
    mocks.plugins = [{ code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false }];
    function Where() {
      return <p data-testid="where">{useLocation().pathname}</p>;
    }
    render(
      <LocaleProvider initialLocale="en">
        <ProfileProvider initialProfile="admin">
          <MemoryRouter initialEntries={["/models"]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
            <PiecesProvider>
              <Where />
              <Dock />
            </PiecesProvider>
          </MemoryRouter>
        </ProfileProvider>
      </LocaleProvider>,
    );
    fireEvent.click(within(screen.getByTestId("dock-system-pieces")).getByRole("button"));
    expect(screen.getByTestId("where").textContent).toBe("/pieces");
    expect(screen.getByTestId("pieces-launcher")).toBeTruthy();
    fireEvent.click(within(screen.getByTestId("dock-system-pieces")).getByRole("button"));
    expect(screen.queryByTestId("pieces-launcher")).toBeNull();
    act(() => openLauncher());
    expect(screen.getByTestId("pieces-launcher")).toBeTruthy();
  });

  it("opens the launcher from the Pieces icon, searches the closed apps and starts one", async () => {
    mocks.plugins = [
      { code: "hermes", version: "0.2.0", manifest: manifest("hermes"), on_demand: true, running: false },
      { code: "goose", version: "0.1.0", manifest: manifest("goose"), on_demand: true, running: false },
    ];
    mocks.openPlugin.mockResolvedValue({ code: "goose", running: true });
    mount("admin");
    fireEvent.click(within(screen.getByTestId("dock-system-pieces")).getByRole("button"));
    const launcher = screen.getByTestId("pieces-launcher");
    expect(within(launcher).getByTestId("launcher-app-hermes")).toBeTruthy();
    fireEvent.change(within(launcher).getByRole("textbox"), { target: { value: "goo" } });
    expect(within(launcher).queryByTestId("launcher-app-hermes")).toBeNull();
    fireEvent.click(within(launcher).getByTestId("launcher-app-goose"));
    await waitFor(() => expect(mocks.openPlugin).toHaveBeenCalledWith("goose"));
    expect(screen.queryByTestId("pieces-launcher")).toBeNull();
  });

  it("lists the screens taken off the dock in the launcher, and never takes Pieces off", () => {
    mocks.plugins = [];
    mount("admin");
    const dock = screen.getByTestId("services-dock");
    act(() => removeFromDock("system:models"));
    act(() => removeFromDock("system:pieces"));
    expect(within(dock).getByTestId("dock-system-pieces")).toBeTruthy();
    fireEvent.click(within(within(dock).getByTestId("dock-system-pieces")).getByRole("button"));
    expect(within(screen.getByTestId("pieces-launcher")).getByTestId("launcher-screen-models")).toBeTruthy();
    localStorage.clear();
  });

  it("says so when no plugin is installed", () => {
    mocks.plugins = [];
    mount();
    expect(screen.getByText("No plugin is installed on this machine.")).toBeTruthy();
  });
});
