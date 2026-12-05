/**
 * Pieces: the POM's "operating system", a main menu entry below Plugins, apart
 * from the operational Dashboard. A dark night sky with the POM pieces locking
 * together behind it (`PuzzleBackdrop`), the apps installed here that are
 * closed as free icons the operator drags anywhere (kept in this browser),
 * selected like any desktop's (a click, Ctrl/Cmd, a box drawn on the empty
 * desktop; dragging moves the whole selection; a double click opens), and
 * the running apps with no screen of their own (inference engines) as system
 * notifications at the top right. The closed apps' icons are hidden for now
 * (`showClosedApps`, off): they are reached from the launcher, which the
 * Pieces icon opens. The open apps are on the dock, which floats
 * over every screen (`components/pieces/Dock.tsx`). A double click on a closed app
 * launches it (it bounces on the dock, then its screen opens); a hover gear
 * opens its settings; a right click opens the system menu.
 */
import { Layers, Settings2 } from "lucide-react";
import clsx from "clsx";
import { useRef, useState } from "react";
import { Empty } from "../components/ui";
import { WallpaperView } from "../components/pieces/WallpaperView";
import { AppIcon } from "../components/pieces/shared";
import { usePieces } from "../components/pieces/PiecesProvider";
import { useI18n } from "../i18n/provider";
import { storageKey } from "../lib/brand";
import { useWallpaper } from "../lib/wallpaper";
import { keepInDock } from "../lib/dockPrefs";
import type { ActivePluginUi } from "../lib/pluginUi";

type DeskPosition = { x: number; y: number };
const TILE_W = 96;
const TILE_H = 96;
/** Room the dock takes at the bottom: a desktop icon is not dropped under it. */
const DOCK_SPACE = 80;
const POSITIONS_KEY = storageKey("services.desktop");

/** The desktop's first layout: columns from the top-left, like a desktop. */
function defaultPosition(index: number): DeskPosition {
  const rows = 4;
  return { x: 24 + Math.floor(index / rows) * 112, y: 24 + (index % rows) * 116 };
}

function readPositions(): Record<string, DeskPosition> {
  try {
    const raw = window.localStorage.getItem(POSITIONS_KEY);
    const parsed = raw ? (JSON.parse(raw) as Record<string, DeskPosition>) : {};
    return parsed && typeof parsed === "object" ? parsed : {};
  } catch {
    return {};
  }
}

function writePositions(positions: Record<string, DeskPosition>) {
  try {
    window.localStorage.setItem(POSITIONS_KEY, JSON.stringify(positions));
  } catch {
    // No storage (private window): the layout lasts until the page reloads.
  }
}

export function Pieces({ showClosedApps = false }: { showClosedApps?: boolean } = {}) {
  const { t } = useI18n();
  const pieces = usePieces();
  const { plugins, isOpen, busy, nameOf, entryOf, engines } = pieces;
  const stopped = plugins.filter((plugin) => !isOpen(plugin));

  const wallpaper = useWallpaper();
  const [positions, setPositions] = useState<Record<string, DeskPosition>>(readPositions);
  const desk = useRef<HTMLDivElement>(null);
  // Like any desktop: a click selects, Ctrl/Cmd toggles, a box drawn on the
  // empty desktop selects what it touches, a double click (or Enter) opens,
  // and dragging a selected icon moves the whole selection.
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [marquee, setMarquee] = useState<{ x0: number; y0: number; x1: number; y1: number } | null>(null);
  const marqueeBase = useRef<Set<string>>(new Set());
  const drag = useRef<{ codes: string[]; from: Record<string, DeskPosition>; sx: number; sy: number; moved: boolean } | null>(null);
  const [dragging, setDragging] = useState(false);
  const posOf = (code: string) => positions[code] ?? defaultPosition(stopped.findIndex((p) => p.code === code));

  const clamp = (pos: DeskPosition, box: DOMRect): DeskPosition => ({
    x: Math.min(Math.max(0, pos.x), Math.max(0, box.width - TILE_W)),
    y: Math.min(Math.max(0, pos.y), Math.max(0, box.height - TILE_H - DOCK_SPACE)),
  });

  // The box on the empty desktop: what it touches is selected, on top of the
  // selection already there when Shift, Ctrl or Cmd is held.
  const onDeskPointerDown = (event: React.PointerEvent<HTMLElement>) => {
    if (event.button !== 0 || event.target !== event.currentTarget) return;
    const box = desk.current?.getBoundingClientRect();
    if (!box) return;
    const additive = event.shiftKey || event.ctrlKey || event.metaKey;
    marqueeBase.current = additive ? new Set(selected) : new Set();
    if (!additive) setSelected(new Set());
    const x = event.clientX - box.left;
    const y = event.clientY - box.top;
    setMarquee({ x0: x, y0: y, x1: x, y1: y });
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };
  const onDeskPointerMove = (event: React.PointerEvent<HTMLElement>) => {
    const box = desk.current?.getBoundingClientRect();
    if (!marquee || !box) return;
    const next = { ...marquee, x1: event.clientX - box.left, y1: event.clientY - box.top };
    setMarquee(next);
    const left = Math.min(next.x0, next.x1);
    const right = Math.max(next.x0, next.x1);
    const top = Math.min(next.y0, next.y1);
    const bottom = Math.max(next.y0, next.y1);
    const hit = new Set(marqueeBase.current);
    for (const plugin of stopped) {
      const pos = posOf(plugin.code);
      if (pos.x < right && pos.x + TILE_W > left && pos.y < bottom && pos.y + TILE_H > top) hit.add(plugin.code);
    }
    setSelected(hit);
  };
  const onDeskPointerUp = () => setMarquee(null);

  const deskIcon = (plugin: ActivePluginUi) => {
    const name = nameOf(plugin);
    const pos = posOf(plugin.code);
    const isSelected = selected.has(plugin.code);
    const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
      if (event.button !== 0 || (event.target as HTMLElement).closest("[data-no-drag]")) return;
      // Ctrl/Cmd toggles this icon; a plain press on an unselected one selects only it.
      let moving = selected;
      if (event.ctrlKey || event.metaKey) {
        moving = new Set(selected);
        if (moving.has(plugin.code)) moving.delete(plugin.code);
        else moving.add(plugin.code);
      } else if (event.shiftKey) {
        moving = new Set(selected).add(plugin.code);
      } else if (!selected.has(plugin.code)) {
        moving = new Set([plugin.code]);
      }
      setSelected(moving);
      if (!moving.has(plugin.code)) return;
      const codes = [...moving];
      // No pointer capture yet: a capture now would send the click to this
      // wrapper instead of the icon's button, and a double click would be lost.
      drag.current = { codes, from: Object.fromEntries(codes.map((code) => [code, posOf(code)])), sx: event.clientX, sy: event.clientY, moved: false };
    };
    const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
      const current = drag.current;
      const box = desk.current?.getBoundingClientRect();
      if (!current || !box) return;
      if (!current.moved && Math.hypot(event.clientX - current.sx, event.clientY - current.sy) < 5) return;
      if (!current.moved) event.currentTarget.setPointerCapture?.(event.pointerId);
      current.moved = true;
      setDragging(true);
      const dx = event.clientX - current.sx;
      const dy = event.clientY - current.sy;
      setPositions((all) => {
        const next = { ...all };
        for (const code of current.codes) next[code] = clamp({ x: current.from[code].x + dx, y: current.from[code].y + dy }, box);
        return next;
      });
    };
    const onPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
      const current = drag.current;
      drag.current = null;
      setDragging(false);
      // Let go over the dock: kept there, before the icon under the pointer;
      // the icons go back to their place on the desk.
      const dock = document.querySelector<HTMLElement>("[data-testid=services-dock]");
      const box = dock?.getBoundingClientRect();
      if (current?.moved && box && box.width > 0 && event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top - 16 && event.clientY <= box.bottom) {
        const tiles = [...(dock?.querySelectorAll<HTMLElement>("[data-dock-key]") ?? [])];
        const before = tiles.find((tile) => {
          const r = tile.getBoundingClientRect();
          return event.clientX < r.left + r.width / 2;
        });
        keepInDock(current.codes, before?.dataset.dockKey ?? null);
        setPositions((all) => ({ ...all, ...current.from }));
        return;
      }
      if (current?.moved) {
        setPositions((all) => {
          writePositions(all);
          return all;
        });
      }
    };
    return (
      <div
        key={plugin.code}
        data-testid={`background-service-${plugin.code}`}
        data-selected={isSelected ? "true" : undefined}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onContextMenu={pieces.openMenu(plugin)}
        style={{ left: pos.x, top: pos.y, width: TILE_W, touchAction: "none" }}
        className={clsx("absolute flex select-none flex-col items-center gap-1.5 text-center", dragging && isSelected ? "z-20 cursor-grabbing" : "z-10 cursor-default")}
      >
        <span className={clsx("group relative rounded-[1.3rem] p-1", isSelected && "bg-white/15 ring-1 ring-white/25")}>
          <button
            type="button"
            disabled={busy === plugin.code}
            draggable={false}
            onDragStart={(event) => event.preventDefault()}
            onDoubleClick={() => pieces.launch(plugin)}
            onKeyDown={(event) => {
              if (event.key === "Enter") pieces.launch(plugin);
            }}
            aria-label={t("backgroundServices.openNamed", { name })}
            aria-pressed={isSelected}
            title={name}
            className={clsx(
              "relative block rounded-[1.1rem] transition-transform duration-200 ease-out focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-aqua/70",
              busy === plugin.code && "animate-pulse",
            )}
          >
            <AppIcon plugin={plugin} engine={engines.has(plugin.code)} dim storeIcon={entryOf(plugin.code)?.icon_url} />
          </button>
          <button
            type="button"
            data-no-drag
            onClick={() => pieces.openSettings(plugin.code)}
            aria-label={t("backgroundServices.settingsNamed", { name })}
            title={t("backgroundServices.settings")}
            className="absolute -right-1.5 -top-1.5 flex h-5 w-5 items-center justify-center rounded-full border border-white/20 bg-black/70 text-white/80 opacity-0 shadow transition-opacity hover:text-white focus-visible:opacity-100 group-hover:opacity-100"
          >
            <Settings2 size={11} />
          </button>
        </span>
        <span
          className={clsx(
            "max-w-full truncate rounded px-1.5 text-[0.72rem] font-medium text-white",
            isSelected ? "bg-iris" : "[text-shadow:0_1px_3px_rgb(0_0_0/0.9)]",
          )}
        >
          {name}
        </span>
      </div>
    );
  };

  return (
    <div data-testid="services-desktop" className="relative h-full min-h-[34rem] overflow-hidden bg-[#f1edfc] dark:bg-[#06040f]">
      {/* Until the wallpaper is known and loaded, a plain dark desk with a
          spinner, so the puzzle never flashes before a photo. */}
      {!wallpaper.ready && (
        <div data-testid="pieces-loading" className="absolute inset-0 z-30 flex items-center justify-center bg-[#f1edfc] dark:bg-[#06040f]">
          <span className="h-6 w-6 animate-spin rounded-full border-2 border-fg/20 border-t-fg/70" />
        </div>
      )}
      {/* The wallpaper chosen on Settings > Appearance (kept on the node), or
          the night sky and the POM pieces, behind everything. */}
      <WallpaperView wallpaper={wallpaper} credit />
      {plugins.length === 0 ? (
        <div className="relative z-10 flex h-full items-center justify-center">
          <Empty icon={<Layers size={18} />} title={t("backgroundServices.empty")} />
        </div>
      ) : (
        <>
          <section
            ref={desk}
            aria-label={t("backgroundServices.stoppedList")}
            data-testid="services-desk"
            tabIndex={-1}
            onPointerDown={onDeskPointerDown}
            onPointerMove={onDeskPointerMove}
            onPointerUp={onDeskPointerUp}
            onPointerCancel={onDeskPointerUp}
            onKeyDown={(event) => {
              if (event.key === "Escape") setSelected(new Set());
            }}
            className="absolute inset-0 top-8 outline-none"
          >
            {/* Kept for later: the closed apps live in the launcher today. */}
            {showClosedApps && stopped.map(deskIcon)}
            {marquee && (
              <div
                data-testid="desk-marquee"
                aria-hidden="true"
                className="pointer-events-none absolute z-30 rounded-sm border border-aqua/80 bg-aqua/15"
                style={{
                  left: Math.min(marquee.x0, marquee.x1),
                  top: Math.min(marquee.y0, marquee.y1),
                  width: Math.abs(marquee.x1 - marquee.x0),
                  height: Math.abs(marquee.y1 - marquee.y0),
                }}
              />
            )}
          </section>
        </>
      )}
    </div>
  );
}
