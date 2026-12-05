/**
 * The window of an app with several pages - Settings, or a plugin with several
 * menu entries (the logs plugin's Logs, Statistics, Quota and Metrics) - like
 * the macOS System Settings. For Settings: the pages of
 * the My Network and Settings menus (as this profile sees them) listed on
 * the side, grouped by menu, and the page chosen beside them. In a narrow
 * window (a phone) it goes list first, like iOS Settings: the list takes the
 * screen, a page chosen takes its place with a Back row above it. Drawn only inside a dock
 * window (`App.tsx`, `?pom-window=1`) on one of those pages; the shell with
 * the Sidebar never uses it. The side list is translucent, like macOS
 * sidebars: in a window the desktop shows through it, blurred by the window.
 */
import clsx from "clsx";
import { useEffect, useState, type ReactNode } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { NavLink, useLocation } from "react-router-dom";
import { useI18n } from "../../i18n/provider";
import { useWindowFrame } from "../../lib/inlineWindow";
import { useActiveApp } from "../../lib/activeApp";
import { isInApp, useMenuSections, usePluginApp, useSettingsApp } from "./systemApps";

/** The screens drawn over the wallpaper with one tint (`App.tsx` uses it in full screen too). */
export const SEE_THROUGH: ReadonlySet<string> = new Set(["/", "/chat", "/deploy", "/plugins", "/public-networks", "/models"]);

export function SettingsWindow({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const { pathname } = useLocation();
  // A plugin's window (`plugin:<code>`) lists that plugin's pages; any other
  // window on a Settings page lists the Settings ones.
  // Outside a window (full screen mode), the app the dock last opened as a page.
  const activeApp = useActiveApp();
  // Narrow only (the classes below): the list until a page is chosen, back to
  // the list whenever the app is opened again from the dock or the menu.
  const [listShown, setListShown] = useState(true);
  useEffect(() => setListShown(true), [activeApp]);
  const frame = useWindowFrame();
  const sections = useMenuSections();
  // Outside a window the app comes from the address too, so a reload or a
  // link (not only the dock) keeps the side list: the plugin that owns this
  // page, else Settings when the page is one of its.
  const holds = (to?: string) => Boolean(to) && (pathname === to || pathname.startsWith(`${to}/`));
  const routePlugin = sections.flatMap((section) => [section, ...(section.children ?? [])]).find((entry) => entry.pluginCode && holds(entry.to))?.pluginCode ?? null;
  const owner = frame.framed ? frame.app : routePlugin ? `plugin:${routePlugin}` : activeApp;
  const plugin = usePluginApp(owner?.startsWith("plugin:") ? owner.slice("plugin:".length) : null);
  const settings = useSettingsApp();
  const app = owner?.startsWith("plugin:") && plugin ? plugin : frame.framed || !owner?.startsWith("plugin:") ? settings : null;
  if (!app?.panes || !isInApp(app, pathname)) {
    // A window's page is opaque; only the side list of a paged app lets the
    // desktop through (the window frame is transparent, `index.css`).
    // Documentation draws its own translucent side list and opaque reader.
    if (pathname === "/documentation") return <>{children}</>;
    // The Chat, the Dashboard and Deploy are see-through too, tinted enough to read.
    const tint = SEE_THROUGH.has(pathname) ? "bg-ink/80" : "bg-ink";
    return frame.framed ? <div className={clsx("flex h-full min-h-0 flex-col", tint)}>{children}</div> : <>{children}</>;
  }
  const leaves = app.panes.flatMap((pane) => pane.leaves);
  // The deepest page that holds the address (Participants, not Network info).
  const current = leaves
    .filter((leaf) => pathname === leaf.to || pathname.startsWith(`${leaf.to}/`))
    .sort((a, b) => b.to.length - a.to.length)[0];
  return (
    <div className="flex h-full min-h-0 flex-1 flex-col sm:flex-row">
      <nav
        aria-label={app.labelKey ? t(app.labelKey) : undefined}
        className={clsx(
          "min-h-0 w-full shrink-0 overflow-y-auto bg-surface/65 px-2 pb-3 sm:block sm:w-56 sm:border-r sm:border-line",
          // A window's traffic lights sit over the top left corner; in full
          // screen the translucent top bar (2rem) floats over the column.
          "pt-11",
          listShown ? "flex-1 sm:flex-none" : "hidden",
        )}
      >
        {app.panes.map((pane) => (
          <div key={pane.labelKey || "pages"} className="mb-4">
            {pane.labelKey && <p className="px-2 pb-1 text-[11px] font-semibold uppercase tracking-wide text-muted">{t(pane.labelKey)}</p>}
            {pane.leaves.map((leaf) => {
              const Icon = leaf.icon;
              return (
                <NavLink
                  key={leaf.to}
                  to={leaf.to}
                  onClick={() => setListShown(false)}
                  className={clsx(
                    "flex items-center gap-2 rounded-md px-2 py-2.5 text-[0.95rem] sm:py-1.5 sm:text-sm",
                    leaf === current ? "sm:bg-iris/20 sm:font-medium" : "",
                    leaf === current ? "text-fg" : "text-muted hover:bg-fg/[0.06] hover:text-fg",
                  )}
                >
                  {leaf.iconImage ? (
                    <img src={leaf.iconImage} alt="" className="h-5 w-5 rounded" />
                  ) : (
                    Icon && (
                      <span className="flex h-5 w-5 items-center justify-center rounded bg-fg/10">
                        <Icon size={13} />
                      </span>
                    )
                  )}
                  <span className="min-w-0 flex-1 truncate">{t(leaf.labelKey)}</span>
                  <ChevronRight className="h-4 w-4 shrink-0 text-faint sm:hidden" aria-hidden="true" />
                </NavLink>
              );
            })}
          </div>
        ))}
      </nav>
      {!listShown && (
        <button
          type="button"
          data-testid="settings-back"
          onClick={() => setListShown(true)}
          className={clsx(
            "flex shrink-0 items-center gap-1 border-b border-line bg-surface px-3 py-2.5 text-left text-sm text-iris sm:hidden",
            // Below the full screen top bar, which floats over the column (`App.tsx` gives `main` the same room).
            !frame.framed && "mt-8",
          )}
        >
          <ChevronLeft className="h-4 w-4" aria-hidden="true" />
          {app.labelKey ? t(app.labelKey) : t("docs.back")}
          {current && <span className="ml-auto truncate pl-3 text-xs text-muted">{t(current.labelKey)}</span>}
        </button>
      )}
      <div
        className={clsx(
          "min-h-0 min-w-0 flex-1 flex-col bg-ink sm:flex",
          listShown ? "hidden" : "flex",
          // The Back row already took the top bar's room: the page's `main` needs none below it.
          !frame.framed && "max-sm:[&>main]:!pt-0",
        )}
      >
        {children}
      </div>
    </div>
  );
}
