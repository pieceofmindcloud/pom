/**
 * The POM's dock: the POM's own screens (the menu's entries this profile
 * sees, `systemApps.tsx`), then the open apps with a screen of their own, floating over the
 * bottom of every screen (absolute in the shell's content column, so it
 * centres on the screens and not on the window with the menu), like the macOS Dock. The POM's screens come
 * first, then a divider, the plugin apps that cannot be closed, another divider and the closable ones. A click goes to the app's
 * screen, a hover gear opens its settings, a hover X closes it, a right click
 * opens the system menu (`PiecesProvider`). It is always shown, on every
 * screen and size; a chevron at its end hides it, leaving a thin bar at the
 * bottom edge that brings it back. The choice is kept in this browser.
 */
import { ShellDockSlot } from "../ShellSlots";
import { ChevronDown, Settings2, X } from "lucide-react";
import { storageKey } from "../../lib/brand";
import clsx from "clsx";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { useLocation } from "react-router-dom";
import { useI18n } from "../../i18n/provider";
import type { ActivePluginUi } from "../../lib/pluginUi";
import { ALWAYS_ON_PLUGINS, pluginSurface } from "../../lib/pluginUi";
import { AppIcon } from "./shared";
import { usePieces } from "./PiecesProvider";
import { Launcher } from "./Launcher";
import { useWindows } from "./windows";
import { useChatUnread } from "../../lib/networkChatUnread";
import { setActiveApp } from "../../lib/activeApp";
import { removeFromDock, useDockPrefs, writeDockOrder } from "../../lib/dockPrefs";
import { onLauncherRequest } from "../../lib/launcher";

/** `items` in the saved order; an icon never placed keeps its turn after the placed ones. */
function inOrder<T>(items: T[], keyOf: (item: T) => string, order: string[]): T[] {
  const rank = (item: T) => {
    const index = order.indexOf(keyOf(item));
    return index < 0 ? order.length + items.indexOf(item) : index;
  };
  return [...items].sort((a, b) => rank(a) - rank(b));
}
import { PIECES_ROUTE, SystemAppIcon, isInApp, systemApps, useMenuSections, type SystemApp } from "./systemApps";


const HIDDEN_STORE = storageKey("dock-hidden");

function loadHidden(): boolean {
  try {
    return localStorage.getItem(HIDDEN_STORE) === "1";
  } catch {
    return false;
  }
}

export function Dock() {
  const { t } = useI18n();
  const { pathname } = useLocation();
  const pieces = usePieces();
  // A click opens the app in a window; without windows it goes to the screen.
  const windows = useWindows();
  const openApp = (key: string, title: string, path: string, icon: ReactNode) =>
    windows && windows.mode !== "full" ? windows.open({ key, title, path, icon }) : (setActiveApp(key), pieces.goTo(path));
  const windowed = (key: string) => (windows?.mode !== "full" && windows?.windows.some((w) => w.key === key)) ?? false;
  const { plugins, isOpen, routeOf, launching, busy, nameOf, entryOf, engines } = pieces;
  const [dockHidden, setHiddenState] = useState(loadHidden);
  const setHidden = (next: boolean) => {
    setHiddenState(next);
    try {
      localStorage.setItem(HIDDEN_STORE, next ? "1" : "0");
    } catch {
      // Blocked storage: the choice lasts until the page reloads.
    }
  };
  // The same menu the Sidebar draws, so the dock opens nothing the menu hides.
  // The operator drags the icons into the order they want, within each group
  // (POM's screens, resident apps, closable apps); the order is saved here.
  const { hidden, kept, order, setOrder } = useDockPrefs();
  const [dragKey, setDragKey] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ key: string; x: number; y: number } | null>(null);
  const [launcher, setLauncher] = useState(false);
  // The top bar's POM menu asks for it too (`lib/launcher.ts`).
  useEffect(() => onLauncherRequest(() => setLauncher(true)), []);
  const dockRef = useRef<HTMLUListElement>(null);
  // The POM screens the operator took off the dock stay off (Settings > Appearance brings them back).
  const allSystem = systemApps(useMenuSections());
  const system = inOrder(allSystem.filter((app) => !hidden.has(`system:${app.key}`)), (app) => `system:${app.key}`, order);
  // The screens taken off the dock stay reachable from the launcher.
  const offDock = allSystem.filter((app) => hidden.has(`system:${app.key}`));
  // The network Chat lives in Networks: its unread messages (and the lobby's,
  // for an admin) are a red count on that icon, like the phone menu's.
  const unread = useChatUnread().total;
  const pinnedOpen = pathname === PIECES_ROUTE;
  // Apps with a screen go on the dock; the ones without (an inference engine)
  // are notifications on Pieces.
  // Apps kept on the dock stay there closed, in their place.
  const docked = plugins.filter((plugin) => (isOpen(plugin) && (routeOf(plugin.code) || launching === plugin.code)) || (kept.has(plugin.code) && routeOf(plugin.code)));
  // Windows restored after a reload come without icons: the dock gives them theirs.
  const iconless = windows?.windows.filter((w) => w.icon == null).map((w) => w.key).join(",") ?? "";
  useEffect(() => {
    if (!windows || !iconless) return;
    for (const key of iconless.split(",")) {
      const app = system.find((a) => `system:${a.key}` === key);
      const plugin = plugins.find((p) => `plugin:${p.code}` === key);
      if (app) windows.setIcon(key, <SystemAppIcon app={app} />);
      else if (plugin) windows.setIcon(key, <AppIcon plugin={plugin} engine={engines.has(plugin.code)} dim={false} small storeIcon={entryOf(plugin.code)?.icon_url} />);
    }
  });
  const gone = docked.length === 0 && system.length === 0 && !pinnedOpen;
  const visible = !dockHidden && !gone;

  // The room the dock takes over the bottom of the screens
  // (`--pom-dock-space`), so a screen with a bar at its foot (the Chat's
  // composer) keeps that bar above it; 0 while hidden or gone. Before the
  // early return below, so the hooks run in the same order every render.
  useEffect(() => {
    const root = document.documentElement;
    const dock = dockRef.current;
    const set = () => {
      const space = visible && dock ? Math.ceil(dock.getBoundingClientRect().height) + 16 : 0;
      root.style.setProperty("--pom-dock-space", `${space}px`);
    };
    set();
    const observer = dock && typeof ResizeObserver !== "undefined" ? new ResizeObserver(set) : undefined;
    if (dock) observer?.observe(dock);
    return () => {
      observer?.disconnect();
      root.style.setProperty("--pom-dock-space", "0px");
    };
  }, [visible]);

  if (gone) return null;
  // A `service` plugin keeps running but is not an app icon: it never appears
  // as a pinned/closable tile here. The Notification Center lists it instead
  // (`BackgroundServicesWidget`), where its settings gear lives.
  const appDocked = docked.filter((plugin) => pluginSurface(plugin.code) !== "service");
  const pinned = inOrder(appDocked.filter((plugin) => !plugin.on_demand), (plugin) => `plugin:${plugin.code}`, order);
  const closable = inOrder(appDocked.filter((plugin) => plugin.on_demand), (plugin) => `plugin:${plugin.code}`, order);
  const groups = [system.map((app) => `system:${app.key}`), pinned.map((p) => `plugin:${p.code}`), closable.map((p) => `plugin:${p.code}`)];

  /** Drag handlers for an icon: dragging over another of its group moves it there, live. */
  const reorder = (key: string) => ({
    draggable: true,
    onDragStart: (event: React.DragEvent) => {
      setDragKey(key);
      event.dataTransfer.effectAllowed = "move";
      event.dataTransfer.setData("text/plain", key);
    },
    onDragOver: (event: React.DragEvent) => {
      if (!dragKey || dragKey === key) return;
      const group = groups.find((keys) => keys.includes(key));
      if (!group?.includes(dragKey)) return;
      event.preventDefault();
      const box = (event.currentTarget as HTMLElement).getBoundingClientRect();
      const after = (event.clientX ?? 0) > box.left + box.width / 2;
      const without = group.filter((k) => k !== dragKey);
      const at = without.indexOf(key) + (after ? 1 : 0);
      const next = [...without.slice(0, at), dragKey, ...without.slice(at)];
      if (next.join() === group.join()) return;
      // Everything on the dock as now shown, with this group's new order, then
      // the remembered icons that are off the dock for now (a closed app).
      const shown = groups.map((keys) => (keys === group ? next : keys)).flat();
      setOrder([...shown, ...order.filter((k) => !shown.includes(k))]);
    },
    onDrop: (event: React.DragEvent) => event.preventDefault(),
    onDragEnd: (event: React.DragEvent) => {
      setDragKey(null);
      writeDockOrder(order);
      // Dragged well above the dock and let go: off the dock, like macOS.
      const top = dockRef.current?.getBoundingClientRect().top ?? 0;
      if (event.clientY > 0 && event.clientY < top - 48) removeFromDock(key);
    },
  });

  const systemTile = (app: SystemApp) => {
    const name = t(app.labelKey);
    const here = isInApp(app, pathname);
    return (
      <li
        key={app.to}
        data-testid={`dock-system-${app.key}`}
        onContextMenu={(event) => {
          event.preventDefault();
          if (app.to !== PIECES_ROUTE) setMenu({ key: `system:${app.key}`, x: event.clientX, y: event.clientY });
        }}
        {...reorder(`system:${app.key}`)}
        className={clsx("group relative flex flex-col items-center gap-0.5", dragKey === `system:${app.key}` && "opacity-40")}
      >
        <button
          type="button"
          data-dock-key={`system:${app.key}`}
          onClick={() =>
            // Pieces goes to the desktop and opens the launcher (the search of
            // the apps), like the macOS Applications folder; again, it closes.
            app.to === PIECES_ROUTE ? (launcher ? setLauncher(false) : (setActiveApp("system:pieces"), pieces.goTo(PIECES_ROUTE), setLauncher(true))) : openApp(`system:${app.key}`, name, app.to, <SystemAppIcon app={app} />)
          }
          aria-label={t("backgroundServices.goToSystem", { name })}
          aria-current={here ? "page" : undefined}
          className="relative rounded-[0.7rem] transition-transform duration-200 ease-out hover:-translate-y-0.5 hover:scale-[1.06] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-aqua/70"
        >
          <SystemAppIcon app={app} />
          {app.key === "public-networks" && unread > 0 && (
            <span
              data-testid="dock-unread"
              aria-label={t("networkChat.unread", { count: unread })}
              className="absolute -right-1.5 -top-1.5 flex h-[18px] min-w-[18px] items-center justify-center rounded-full bg-[#ff3b30] px-1 text-[0.62rem] font-semibold leading-none text-white shadow ring-1 ring-black/20"
            >
              {unread > 99 ? "99+" : unread}
            </span>
          )}
        </button>
        {/* The app's name over its icon while the pointer is on it, like the macOS Dock. */}
        <span
          aria-hidden="true"
          className="pointer-events-none absolute bottom-full left-1/2 z-10 mb-3 -translate-x-1/2 whitespace-nowrap rounded-md border border-white/10 bg-black/70 px-2 py-0.5 text-xs font-medium text-white opacity-0 shadow-lg backdrop-blur-md transition-opacity duration-150 group-hover:opacity-100"
        >
          {name}
        </span>
        <span className={clsx("h-[3px] rounded-full transition-all duration-200", here ? "w-4 bg-iris" : windowed(`system:${app.key}`) ? "w-2 bg-fg/60" : "w-2 bg-transparent")} aria-hidden="true" />
      </li>
    );
  };

  const divider = (key: string) => (
    <li key={key} aria-hidden="true" data-testid="dock-divider" className="mx-0.5 mb-1.5 h-9 w-px self-end bg-fg/15" />
  );

  const tile = (plugin: ActivePluginUi) => {
    const name = nameOf(plugin);
    const route = routeOf(plugin.code);
    return (
      <li
        key={plugin.code}
        data-testid={`background-service-${plugin.code}`}
        onContextMenu={pieces.openMenu(plugin)}
        {...reorder(`plugin:${plugin.code}`)}
        className={clsx("group relative flex flex-col items-center gap-0.5", dragKey === `plugin:${plugin.code}` && "opacity-40")}
      >
        <button
          type="button"
          disabled={busy === plugin.code}
          data-dock-key={`plugin:${plugin.code}`}
          onClick={() =>
            !isOpen(plugin) && route
              ? pieces.launch(plugin)
              : route
              ? openApp(
                  `plugin:${plugin.code}`,
                  name,
                  route,
                  <AppIcon plugin={plugin} engine={engines.has(plugin.code)} dim={false} small storeIcon={entryOf(plugin.code)?.icon_url} />,
                )
              : pieces.openSettings(plugin.code)
          }
          aria-label={route ? t("backgroundServices.goTo", { name }) : t("backgroundServices.settingsNamed", { name })}
          className={clsx(
            "relative rounded-[0.7rem] transition-transform duration-200 ease-out hover:-translate-y-0.5 hover:scale-[1.06] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-aqua/70",
            busy === plugin.code && "animate-pulse",
            launching === plugin.code && "animate-bounce",
          )}
        >
          <AppIcon plugin={plugin} engine={engines.has(plugin.code)} dim={false} small storeIcon={entryOf(plugin.code)?.icon_url} />
        </button>
        {route && (
          <button
            type="button"
            onClick={() => pieces.openSettings(plugin.code)}
            aria-label={t("backgroundServices.settingsNamed", { name })}
            title={t("backgroundServices.settings")}
            className="absolute -right-1.5 -top-1.5 flex h-5 w-5 items-center justify-center rounded-full border border-white/20 bg-black/70 text-white/80 opacity-0 shadow transition-opacity hover:text-white focus-visible:opacity-100 group-hover:opacity-100"
          >
            <Settings2 size={11} />
          </button>
        )}
        {!ALWAYS_ON_PLUGINS.has(plugin.code) && isOpen(plugin) && (
          <button
            type="button"
            disabled={busy === plugin.code}
            onClick={() => pieces.askClose(plugin)}
            aria-label={t("backgroundServices.closeNamed", { name })}
            title={t("backgroundServices.close")}
            className="absolute -left-1.5 -top-1.5 flex h-5 w-5 items-center justify-center rounded-full border border-white/20 bg-black/70 text-white/80 opacity-0 shadow transition-opacity hover:text-rose focus-visible:opacity-100 group-hover:opacity-100"
          >
            <X size={12} />
          </button>
        )}
        {/* The app's name over its icon while the pointer is on it, like the macOS Dock. */}
        <span
          aria-hidden="true"
          className="pointer-events-none absolute bottom-full left-1/2 z-10 mb-3 -translate-x-1/2 whitespace-nowrap rounded-md border border-white/10 bg-black/70 px-2 py-0.5 text-xs font-medium text-white opacity-0 shadow-lg backdrop-blur-md transition-opacity duration-150 group-hover:opacity-100"
        >
          {name}
        </span>
        <span className={clsx("h-[3px] rounded-full transition-all duration-200", isOpen(plugin) ? "w-2 bg-fg/60" : "w-2 bg-transparent")} aria-hidden="true" />
      </li>
    );
  };

  return (
    <>
      {/* A hidden dock leaves a thin bar at the bottom edge that brings it back. */}
      {dockHidden && (
        <button
          type="button"
          data-testid="dock-show"
          aria-label={t("dock.show")}
          title={t("dock.show")}
          onClick={() => setHidden(false)}
          className="group absolute bottom-0 left-1/2 z-40 flex h-4 w-40 -translate-x-1/2 items-end justify-center pb-1"
        >
          <span className="h-1 w-24 rounded-full bg-white/40 shadow-[0_0_6px_rgb(0_0_0/0.5)] transition-colors group-hover:bg-white/70" />
        </button>
      )}
      <section
        aria-label={t("backgroundServices.running", { count: docked.length })}
        aria-hidden={dockHidden || undefined}
        className={clsx(
          "pointer-events-none absolute inset-x-0 bottom-3 z-40 flex items-end justify-center gap-1.5 px-4 transition-transform duration-300 ease-out",
          visible ? "translate-y-0" : "translate-y-[calc(100%+1rem)]",
        )}
      >
        <ul
          ref={dockRef}
          data-testid="services-dock"
          className="pointer-events-auto flex max-w-full flex-nowrap items-end justify-start gap-x-2 overflow-x-auto overscroll-x-contain [scrollbar-width:none] [&::-webkit-scrollbar]:hidden [&>li]:shrink-0 lg:flex-wrap lg:justify-center lg:gap-y-2 lg:overflow-visible rounded-[14px] bg-surface/45 px-2 pb-1 pt-1.5 shadow-[0_12px_36px_rgb(0_0_0/0.28)] backdrop-blur-2xl backdrop-saturate-150"
        >
          {system.map(systemTile)}
          {system.length > 0 && docked.length > 0 && divider("system-divider")}
          {docked.length === 0 && system.length === 0 && (
            <li className="px-4 py-2 text-xs text-muted">{t("backgroundServices.noneOpen")}</li>
          )}
          {pinned.map(tile)}
          {pinned.length > 0 && closable.length > 0 && divider("apps-divider")}
          {closable.map(tile)}
        </ul>
        {/* A plugin's badge on the dock's right (`shell.dock`). */}
        <ShellDockSlot />
        <button
          type="button"
          data-testid="dock-hide"
          aria-label={t("dock.hide")}
          title={t("dock.hide")}
          tabIndex={dockHidden ? -1 : undefined}
          onClick={() => setHidden(true)}
          className="pointer-events-auto mb-1 flex h-7 w-7 shrink-0 items-center justify-center rounded-[10px] bg-surface/45 text-muted shadow-lg backdrop-blur-2xl backdrop-saturate-150 hover:text-fg"
        >
          <ChevronDown className="h-4 w-4" aria-hidden="true" />
        </button>
      </section>
      {launcher && (
        <Launcher
          screens={offDock}
          onOpenScreen={(app) =>
            app.to === PIECES_ROUTE ? pieces.goTo(PIECES_ROUTE) : openApp(`system:${app.key}`, t(app.labelKey), app.to, <SystemAppIcon app={app} />)
          }
          onClose={() => setLauncher(false)}
        />
      )}
      {menu && (
        <div
          role="menu"
          style={{ left: menu.x, top: menu.y }}
          className="fixed z-[70] -translate-y-full rounded-lg border border-fg/10 bg-surface/90 p-1 shadow-lift backdrop-blur-2xl"
          onMouseLeave={() => setMenu(null)}
        >
          <button
            type="button"
            role="menuitem"
            data-testid="dock-remove"
            onClick={() => {
              removeFromDock(menu.key);
              setMenu(null);
            }}
            className="block w-full whitespace-nowrap rounded-md px-3 py-1.5 text-left text-[0.82rem] text-fg hover:bg-iris hover:text-white"
          >
            {t("backgroundServices.removeFromDock")}
          </button>
        </div>
      )}
    </>
  );
}
