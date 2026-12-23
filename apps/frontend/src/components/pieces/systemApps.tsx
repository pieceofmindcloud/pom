/**
 * The POM's own screens as apps on the dock: the menu's entries as this
 * profile sees them (`navForProfile`, the same table the Sidebar and the
 * route guard read), each drawn as an app icon - a tile with its own colour
 * and the menu's glyph. Pieces itself leads the dock (its tile goes to the
 * desktop, never a window), and left out is a plugin's single menu entry, which is that plugin's app and already
 * comes on the dock while it runs. A plugin with several entries (the logs
 * plugin's Logs, Statistics, Quota and Metrics) is one app too: its dock tile
 * opens a window listing them (`usePluginApp`, `SettingsWindow.tsx`). POM's
 * own Logs (the console and the engines' logs) is a POM app until the business
 * pack is installed; then Logs is one of that app's pages. My Network and Settings are one app, Settings, like
 * the macOS System Settings: its window lists the pages of both menus on the
 * side (`SettingsWindow.tsx`).
 */
import { Settings, type LucideIcon } from "lucide-react";
import { useNavigate } from "react-router-dom";
import { useI18n } from "../../i18n/provider";
import { setActiveApp } from "../../lib/activeApp";
import { useWindows } from "./windows";
import { useNetworkChatOpen } from "../../lib/networkChatUnread";
import { useProfile } from "../../lib/profile";
import { useNode } from "../../lib/queries";
import { navForProfile, type NavLeaf, type NavSection } from "../nav";

export const PIECES_ROUTE = "/pieces";

export interface SystemApp {
  key: string;
  labelKey: string;
  to: string;
  icon: LucideIcon;
  /** The routes that count as being in this app (a section's children). */
  routes: string[];
  /** Settings only: the menus it gathers, each with its pages, for the window's side list. */
  panes?: SettingsPane[];
}

export interface SettingsPane {
  labelKey: string;
  leaves: NavLeaf[];
}

/** The menu sections the Settings app gathers. */
const SETTINGS_SECTIONS = ["nav.network", "nav.thisMachine", "nav.settings"];
export const SETTINGS_APP = "nav.settings";

/** The menu this profile sees, the same the Sidebar draws. */
export function useMenuSections(): NavSection[] {
  const { profile, known } = useProfile();
  const networkChat = useNetworkChatOpen();
  const { data: node } = useNode();
  return known ? navForProfile(profile, true, { networkChat, devMode: node?.pom_dev_mode === true }) : [];
}

/**
 * A plugin as one app: its menu entries (as this profile sees them) as the
 * pages of its window, or `null` when it has fewer than two.
 */
export function usePluginApp(code: string | null): SystemApp | null {
  const sections = useMenuSections();
  if (!code) return null;
  const leaves = sections
    .filter((section) => section.pluginCode === code || section.children?.some((child) => child.pluginCode === code))
    .flatMap((section): NavLeaf[] =>
      section.to ? [{ labelKey: section.labelKey, to: section.to, icon: section.icon, iconImage: section.iconImage }] : (section.children ?? []).filter((child) => child.pluginCode === code),
    );
  if (leaves.length < 2) return null;
  return { key: `plugin:${code}`, labelKey: "", to: leaves[0].to, icon: leaves[0].icon ?? Settings, routes: leaves.map((leaf) => leaf.to), panes: [{ labelKey: "", leaves }] };
}

/** The Settings app as this profile sees it, or `null` when it has no page. */
export function useSettingsApp(): SystemApp | null {
  return systemApps(useMenuSections()).find((app) => app.key === SETTINGS_APP) ?? null;
}

/**
 * The tile colours, by the app's last route segment (or the section's label):
 * a light top and a deep bottom, blended on a diagonal like a macOS app icon.
 */
const TINTS: Readonly<Record<string, readonly [string, string]>> = {
  // The night sky the puzzle animation plays on, under its white strokes.
  pieces: ["#3b2a75", "#07040f"],
  "public-networks": ["#5ea8ff", "#2336b8"],
  dashboard: ["#4fe3d0", "#0b6f8a"],
  chat: ["#c58bff", "#7a1fc4"],
  "network-chat": ["#5ef0b0", "#0b7f68"],
  models: ["#ffc46b", "#e5600f"],
  deploy: ["#ff7a7a", "#c0182e"],
  logs: ["#8a96a8", "#2c3442"],
  statistics: ["#7ce38b", "#16883a"],
  quota: ["#ffe36b", "#e09a00"],
  metrics: ["#ff8ac2", "#c4206e"],
  plugins: ["#8f8bff", "#4b23c9"],
  documentation: ["#ff9f5a", "#d4321f"],
  "my-keys": ["#ffd85e", "#e06a12"],
  "nav.network": ["#5fd4ff", "#1c4fc4"],
  "nav.thisMachine": ["#7ce3c8", "#13797a"],
  "nav.settings": ["#b8bec8", "#4a505c"],
};
const DEFAULT_TINT = ["#9b8cff", "#2bb3c9"] as const;

function tintKey(section: NavSection): string {
  if (SETTINGS_SECTIONS.includes(section.labelKey)) return section.labelKey;
  if (section.to === "/") return "dashboard";
  return section.to?.split("/").filter(Boolean).pop() ?? section.labelKey;
}

/** The dock's first screens after Pieces, by app key: Cloud, Chat, Models, Deploy, Dashboard. */
const DOCK_LEAD = ["public-networks", "chat", "models", "deploy", "dashboard"];

/** The menu's sections that are apps on the dock: Pieces, `DOCK_LEAD`, then the menu's order. */
export function systemApps(sections: NavSection[]): SystemApp[] {
  let settings: SystemApp | null = null;
  const apps = sections.flatMap((section): SystemApp[] => {
    if (SETTINGS_SECTIONS.includes(section.labelKey)) {
      const leaves = (section.children ?? []).flatMap((child) => [child, ...(child.children ?? [])]);
      if (leaves.length === 0) return [];
      const pane = { labelKey: section.labelKey, leaves };
      const routes = leaves.map((leaf) => leaf.to);
      // The first of the two takes the place on the dock; the second joins it.
      if (settings) {
        settings.panes!.push(pane);
        settings.routes.push(...routes);
        return [];
      }
      settings = { key: SETTINGS_APP, labelKey: "nav.settings", to: leaves[0].to, icon: Settings, routes, panes: [pane] };
      return [settings];
    }
    // A plugin's entries are its app's, Logs included when the business pack
    // takes it over: its window lists Logs with POM's console tabs, so the
    // dock shows the business pack alone.
    if (section.pluginCode) return [];
    const to = section.to ?? section.children?.[0]?.to;
    if (!to) return [];
    const routes = section.to ? [section.to] : (section.children ?? []).map((child) => child.to);
    return [{ key: tintKey(section), labelKey: section.labelKey, to, icon: section.icon, routes }];
  });
  // Pieces leads the dock, like the Finder, then the screens used most
  // (`DOCK_LEAD`), then the rest in the menu's order. An order the operator
  // dragged into place (`dockPrefs`) still wins over this one.
  const rank = (app: SystemApp) => {
    if (app.to === PIECES_ROUTE) return -1;
    const lead = DOCK_LEAD.indexOf(app.key);
    return lead < 0 ? DOCK_LEAD.length : lead;
  };
  return apps.map((app, index) => ({ app, index })).sort((a, b) => rank(a.app) - rank(b.app) || a.index - b.index).map(({ app }) => app);
}

/** Whether the screen at `pathname` belongs to the app. */
export function isInApp(app: SystemApp, pathname: string): boolean {
  return app.routes.some((route) => (route === "/" ? pathname === "/" : pathname === route || pathname.startsWith(`${route}/`)));
}

/**
 * The app icon of a POM screen, drawn like a macOS app icon: a squircle in the
 * app's colours with a soft light from the top, an inner bevel and the
 * glyph, big and crisp.
 */
export function SystemAppIcon({ app }: { app: SystemApp }) {
  const Icon = app.icon;
  const [light, deep] = TINTS[app.key] ?? DEFAULT_TINT;
  return (
    <span
      className="relative flex h-10 w-10 items-center justify-center overflow-hidden rounded-[0.72rem] text-white"
      style={{
        background: `radial-gradient(120% 85% at 25% 0%, rgb(255 255 255 / 0.28), transparent 55%), linear-gradient(155deg, ${light} 0%, ${deep} 100%)`,
        boxShadow: "inset 0 1px 0 rgb(255 255 255 / 0.35), inset 0 -1.5px 3px rgb(0 0 0 / 0.28), 0 0 0 0.5px rgb(0 0 0 / 0.35), 0 6px 14px rgb(0 0 0 / 0.3)",
      }}
    >
      <Icon size={24} strokeWidth={1.85} className="relative drop-shadow-[0_1.5px_1.5px_rgb(0_0_0/0.35)]" />
    </span>
  );
}

/**
 * Opens one of POM's screens from inside another: in its own dock window
 * (raised, and moved to `path` when already open), or as the page in full
 * screen mode. A screen drawn inline in a window cannot just navigate - its
 * router is the window's own - so "Use in Chat" on Cloud goes through here.
 */
export function useOpenScreen(): (path: string) => void {
  const windows = useWindows();
  const navigate = useNavigate();
  const { t } = useI18n();
  const apps = systemApps(useMenuSections());
  return (path: string) => {
    const pathname = path.split(/[?#]/)[0] || "/";
    const app = apps.find((candidate) => isInApp(candidate, pathname));
    if (!app || !windows || windows.mode === "full") {
      if (app) setActiveApp(`system:${app.key}`);
      navigate(path);
      return;
    }
    windows.open({ key: `system:${app.key}`, title: t(app.labelKey), path, icon: <SystemAppIcon app={app} /> });
  };
}

