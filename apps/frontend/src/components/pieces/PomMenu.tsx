/**
 * The POM menu at the top left of the top bar, like the Apple menu: the
 * product's menu bar glyph (`brand.menubar`, the macOS app's template image,
 * drawn as a mask in the text colour) opens Pieces, Plugins, Settings,
 * Documentation and About. Pieces goes to the desktop itself; the others open
 * in a dock window (`windows.tsx`), or navigate without windows. Each entry
 * shows only when this profile may open it (`canAccessRoute`), like the menu.
 */
import clsx from "clsx";
import { useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useI18n } from "../../i18n/provider";
import { canAccessRoute } from "../../lib/access";
import { brand, brandMarkImage } from "../../lib/brand";
import { useProfile } from "../../lib/profile";
import { useWindows } from "./windows";
import { setActiveApp } from "../../lib/activeApp";
import { PIECES_ROUTE, SystemAppIcon, useSettingsApp, type SystemApp } from "./systemApps";
import { BookOpen, Info, Puzzle, RefreshCw, Settings } from "lucide-react";
import { useUpdatesCheck } from "../UpdatesCheck";
import { openLauncher } from "../../lib/launcher";
import { PuzzleIcon } from "../icons/PuzzleIcon";
import { useNode, usePomCoreUpdateStatus } from "../../lib/queries";

type Entry = { key: string; labelKey: string; to: string; app: SystemApp; separatorBefore?: boolean };

function app(key: string, labelKey: string, to: string, icon: SystemApp["icon"]): SystemApp {
  return { key, labelKey, to, icon, routes: [to] };
}

export function PomMenu() {
  const { t } = useI18n();
  const { profile, known } = useProfile();
  const windows = useWindows();
  const navigate = useNavigate();
  const settings = useSettingsApp();
  const updates = useUpdatesCheck();
  const [open, setOpen] = useState(false);
  // About carries the release (and, in development mode, the commit) as a badge.
  const { data: node } = useNode();
  const { data: coreUpdate } = usePomCoreUpdateStatus();
  const version = node?.pom_version || coreUpdate?.current_version || "";
  const build = node?.pom_dev_mode && node.build_commit ? node.build_commit : "";
  const root = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDown = (event: MouseEvent) => {
      if (root.current && !root.current.contains(event.target as Node)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => event.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const entries: Entry[] = [
    { key: "pieces", labelKey: "nav.pieces", to: PIECES_ROUTE, app: app("pieces", "nav.pieces", PIECES_ROUTE, PuzzleIcon) },
    { key: "plugins", labelKey: "nav.plugins", to: "/plugins", app: app("plugins", "nav.plugins", "/plugins", Puzzle) },
    ...(settings ? [{ key: settings.key, labelKey: "nav.settings", to: settings.to, app: settings, separatorBefore: true }] : []),
    { key: "documentation", labelKey: "nav.documentation", to: "/documentation", app: app("documentation", "nav.documentation", "/documentation", BookOpen) },
    { key: "about", labelKey: "nav.about", to: "/config/about", app: app("about", "nav.about", "/config/about", Info), separatorBefore: true },
  ].filter((entry) => known && canAccessRoute(entry.to, profile));

  const choose = (entry: Entry) => {
    setOpen(false);
    if (entry.to === PIECES_ROUTE || !windows || windows.mode === "full") {
      setActiveApp(`system:${entry.key}`);
      navigate(entry.to);
      // Pieces lands on the desktop with the search of the apps open, like the dock's icon.
      if (entry.to === PIECES_ROUTE) openLauncher();
      return;
    }
    windows.open({ key: `system:${entry.key}`, title: t(entry.labelKey), path: entry.to, icon: <SystemAppIcon app={entry.app} /> });
  };

  return (
    <div ref={root} className="relative shrink-0">
      <button
        type="button"
        data-testid="pom-menu"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={brand.name}
        title={brand.name}
        onClick={() => setOpen((value) => !value)}
        className={clsx("flex h-6 w-8 items-center justify-center rounded-md transition-colors", open ? "bg-fg/15" : "hover:bg-fg/10")}
      >
        {brandMarkImage() ? (
          <img src={brandMarkImage()!} alt="" aria-hidden="true" className="h-[18px] w-[18px] rounded-[22%] object-contain" draggable={false} />
        ) : brand.menubar ? (
          <span
            aria-hidden="true"
            className="h-[18px] w-[18px] bg-fg"
            style={{ WebkitMask: `url(${brand.menubar}) center / contain no-repeat`, mask: `url(${brand.menubar}) center / contain no-repeat` }}
          />
        ) : (
          <Settings className="h-4 w-4" />
        )}
      </button>
      {open && (
        <div
          role="menu"
          aria-label={brand.name}
          className="absolute left-0 top-full z-50 mt-1 min-w-[13rem] rounded-lg border border-fg/10 bg-surface/85 p-1 shadow-lift backdrop-blur-2xl backdrop-saturate-150"
        >
          {entries.map((entry) => (
            <div key={entry.key}>
              {entry.separatorBefore && <div className="mx-2 my-1 h-px bg-fg/10" />}
              <button
                type="button"
                role="menuitem"
                onClick={() => choose(entry)}
                className="group flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[0.82rem] text-fg hover:bg-iris hover:text-white"
              >
                <entry.app.icon className="h-3.5 w-3.5 opacity-80" aria-hidden="true" />
                <span className="flex-1">{t(entry.labelKey)}</span>
                {entry.key === "about" && version && (
                  <span
                    data-testid="pom-menu-version"
                    className="ml-3 shrink-0 rounded-full bg-fg/10 px-1.5 py-px font-mono text-[0.68rem] leading-4 text-muted group-hover:bg-white/20 group-hover:text-white"
                  >
                    {version}
                    {build ? ` · ${build}` : null}
                  </span>
                )}
              </button>
            </div>
          ))}
          {/* Plugins and POM itself, like macOS's Software Update. */}
          {known && canAccessRoute("/plugins", profile) && (
            <>
              <div className="mx-2 my-1 h-px bg-fg/10" />
              <button
                type="button"
                role="menuitem"
                data-testid="pom-menu-updates"
                disabled={updates.checking}
                onClick={() => {
                  setOpen(false);
                  void updates.run();
                }}
                className="flex w-full items-center gap-2 rounded-md px-2.5 py-1.5 text-left text-[0.82rem] text-fg hover:bg-iris hover:text-white disabled:opacity-60"
              >
                <RefreshCw className={clsx("h-3.5 w-3.5 opacity-80", updates.checking && "animate-spin")} aria-hidden="true" />
                {t("plugins.updatesCheck")}…
              </button>
            </>
          )}
        </div>
      )}
      {updates.checking && !open && (
        <span data-testid="pom-menu-checking" className="pointer-events-none absolute left-full top-1/2 ml-1 -translate-y-1/2">
          <RefreshCw className="h-3 w-3 animate-spin text-muted" aria-hidden="true" />
        </span>
      )}
      {updates.dialog}
    </div>
  );
}
