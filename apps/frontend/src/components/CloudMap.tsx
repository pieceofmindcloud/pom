/**
 * The POM Cloud map: where the public networks are, how far they answer and
 * where this machine is. The world outline is bundled (`lib/worldOutline.ts`),
 * so nothing is fetched to draw it. Each network is a dot at the coordinates
 * it published: sized by its machines, coloured by the latency this node
 * measured (the bands of the table), ringed when it takes new members, dashed
 * and hollow when it runs another network protocol, a soft halo when it
 * published only its city. This machine is the "You" pin, with a line to each
 * network it is in.
 *
 * The wheel and the +/- buttons zoom (around the pointer, or the centre),
 * dragging pans, Fit goes back to the whole world. Networks closer than a dot
 * at the current zoom merge into a numbered cluster; clicking one zooms in on
 * it. Dots keep their size on screen whatever the zoom.
 */
import clsx from "clsx";
import { Maximize2, Minus, Plus } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { project, WORLD_LAND_PATH, WORLD_VIEWBOX } from "../lib/worldOutline";

export type MapLatency = number | "checking" | "failed" | undefined;

export interface MapNetwork {
  id: string;
  name: string;
  place: string;
  latitude: number;
  longitude: number;
  /** Published precision in metres; city level or coarser draws a halo. */
  accuracyM?: number;
  latency: MapLatency;
  machines?: number;
  vramMb?: number | null;
  models?: string[];
  joinable: boolean;
  /** It speaks another network protocol: shown, never joinable. */
  incompatible: boolean;
  /** Both protocols in words (`protocolTip`), when they differ or are unknown. */
  protocolTip?: string;
  /** This machine's role there, when it is a member. */
  role?: "worker" | "visitor" | "validator";
}

export interface MapViewer {
  latitude: number;
  longitude: number;
  label: string;
}

type T = (key: string, values?: Record<string, string | number>) => string;

interface ViewBox {
  x: number;
  y: number;
  w: number;
  h: number;
}

const FULL: ViewBox = { x: 0, y: 0, w: WORLD_VIEWBOX.width, h: WORLD_VIEWBOX.height };
const MAX_ZOOM = 12;
const HALO_FROM_M = 5_000;

/** The colour of a latency, in the bands the network table uses. */
export function latencyColor(latency: MapLatency): string {
  if (typeof latency !== "number") return latency === "failed" ? "rgb(var(--rose))" : "rgb(var(--faint))";
  if (latency < 60) return "rgb(var(--lime))";
  if (latency < 150) return "rgb(var(--amber))";
  if (latency < 300) return "rgb(var(--relay))";
  return "rgb(var(--rose))";
}

/** Dot radius at the whole-world zoom, in viewBox units, for a machine count. */
export function dotRadius(machines: number | undefined): number {
  if (!machines || machines < 1) return 1.6;
  return Math.min(4.2, 1.6 + Math.sqrt(machines) * 0.45);
}

/** Keeps a view inside the world and between the whole world and MAX_ZOOM. */
export function clampView(view: ViewBox): ViewBox {
  const w = Math.min(FULL.w, Math.max(FULL.w / MAX_ZOOM, view.w));
  const h = (w * FULL.h) / FULL.w;
  const x = Math.min(FULL.w - w, Math.max(0, view.x));
  const y = Math.min(FULL.h - h, Math.max(0, view.y));
  return { x, y, w, h };
}

/** A view zoomed by `factor` (above 1 zooms in) around a point of the map. */
export function zoomView(view: ViewBox, factor: number, at: { x: number; y: number }): ViewBox {
  const w = view.w / factor;
  const h = view.h / factor;
  return clampView({ x: at.x - ((at.x - view.x) * w) / view.w, y: at.y - ((at.y - view.y) * h) / view.h, w, h });
}

export interface Placed {
  ids: string[];
  x: number;
  y: number;
}

/**
 * Networks within `distance` (viewBox units) of a group's first member join
 * it, greedily, in the given order. A group of one is a plain dot.
 */
export function clusterPoints(points: { id: string; x: number; y: number }[], distance: number): Placed[] {
  const groups: Placed[] = [];
  for (const point of points) {
    const group = groups.find((entry) => Math.hypot(entry.x - point.x, entry.y - point.y) < distance);
    if (group) {
      const n = group.ids.length;
      group.x = (group.x * n + point.x) / (n + 1);
      group.y = (group.y * n + point.y) / (n + 1);
      group.ids.push(point.id);
    } else {
      groups.push({ ids: [point.id], x: point.x, y: point.y });
    }
  }
  return groups;
}

export function CloudMap({ networks, viewer, selectedId, highlightId, onSelect, onHover, onSetLocation, t }: {
  networks: MapNetwork[];
  viewer: MapViewer | null;
  selectedId?: string | null;
  /** A network the list points at (its row under the pointer). */
  highlightId?: string | null;
  onSelect: (id: string) => void;
  onHover?: (id: string | null) => void;
  onSetLocation?: () => void;
  t: T;
}) {
  const [hovered, setHoveredState] = useState<string | null>(null);
  const [view, setView] = useState<ViewBox>(FULL);
  const svgRef = useRef<SVGSVGElement | null>(null);
  const drag = useRef<{ x: number; y: number; view: ViewBox; moved: boolean } | null>(null);
  const setHovered = useCallback((id: string | null) => {
    setHoveredState(id);
    onHover?.(id);
  }, [onHover]);

  // Screen-constant sizes: everything drawn scales with the zoom.
  const k = view.w / FULL.w;
  const byId = useMemo(() => new Map(networks.map((network) => [network.id, network])), [networks]);
  const points = useMemo(
    () => networks.map((network) => ({ id: network.id, ...project(network.latitude, network.longitude) })),
    [networks],
  );
  const groups = useMemo(() => clusterPoints(points, 6 * k), [points, k]);
  const you = viewer ? project(viewer.latitude, viewer.longitude) : null;
  const shownId = hovered ?? highlightId ?? null;
  const shown = shownId ? byId.get(shownId) ?? null : null;
  const shownAt = shownId ? points.find((point) => point.id === shownId) ?? null : null;

  /** A point of the map under a screen position. */
  const toMap = useCallback((clientX: number, clientY: number) => {
    const box = svgRef.current?.getBoundingClientRect();
    if (!box || box.width === 0) return { x: view.x + view.w / 2, y: view.y + view.h / 2 };
    return { x: view.x + ((clientX - box.left) / box.width) * view.w, y: view.y + ((clientY - box.top) / box.height) * view.h };
  }, [view]);

  // The wheel zooms; registered by hand because React's listener is passive.
  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return undefined;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const at = toMap(event.clientX, event.clientY);
      setView((current) => zoomView(current, event.deltaY < 0 ? 1.25 : 0.8, at));
    };
    svg.addEventListener("wheel", onWheel, { passive: false });
    return () => svg.removeEventListener("wheel", onWheel);
  }, [toMap]);

  const onPointerDown = (event: ReactPointerEvent<SVGSVGElement>) => {
    if ((event.target as Element).closest("[data-dot]")) return;
    drag.current = { x: event.clientX, y: event.clientY, view, moved: false };
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };
  const onPointerMove = (event: ReactPointerEvent<SVGSVGElement>) => {
    const start = drag.current;
    const box = svgRef.current?.getBoundingClientRect();
    if (!start || !box || box.width === 0) return;
    const dx = ((event.clientX - start.x) / box.width) * start.view.w;
    const dy = ((event.clientY - start.y) / box.height) * start.view.h;
    if (Math.abs(event.clientX - start.x) + Math.abs(event.clientY - start.y) > 3) start.moved = true;
    setView(clampView({ ...start.view, x: start.view.x - dx, y: start.view.y - dy }));
  };
  const onPointerUp = () => {
    drag.current = null;
  };

  const center = { x: view.x + view.w / 2, y: view.y + view.h / 2 };
  const zoomed = view.w < FULL.w - 0.01;

  return (
    <div data-testid="cloud-map" className="relative w-full overflow-hidden rounded-xl border border-line bg-surface">
      <svg
        ref={svgRef}
        viewBox={`${view.x} ${view.y} ${view.w} ${view.h}`}
        data-zoom={(FULL.w / view.w).toFixed(2)}
        className={clsx("block h-auto w-full touch-none select-none", drag.current ? "cursor-grabbing" : "cursor-grab")}
        role="img"
        aria-label={t("cloudMap.label", { count: networks.length })}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
      >
        <path d={WORLD_LAND_PATH} fill="rgb(var(--raised))" stroke="rgb(var(--line))" strokeWidth={0.25 * k} strokeLinejoin="round" />
        {you && points.filter((point) => byId.get(point.id)?.role).map((point) => {
          const role = byId.get(point.id)!.role;
          return (
            <path
              key={`link-${point.id}`}
              data-testid={`cloud-link-${point.id}`}
              d={`M${you.x} ${you.y} Q ${(you.x + point.x) / 2} ${Math.min(you.y, point.y) - 12 * k} ${point.x} ${point.y}`}
              fill="none"
              stroke={role === "worker" ? "rgb(var(--lime))" : role === "validator" ? "rgb(var(--iris))" : "rgb(var(--muted))"}
              strokeWidth={0.4 * k}
              strokeDasharray={role === "worker" ? undefined : `${1.2 * k} ${1.2 * k}`}
            />
          );
        })}
        {groups.map((group) => {
          if (group.ids.length > 1) {
            const r = 3.2 * k;
            return (
              <g
                key={`cluster-${group.ids.join("-")}`}
                data-dot
                data-testid={`cloud-cluster-${group.ids.length}`}
                role="button"
                tabIndex={0}
                aria-label={t("cloudMap.cluster", { count: group.ids.length })}
                onClick={() => setView((current) => zoomView(current, 2.5, group))}
                onKeyDown={(event) => {
                  if (event.key === "Enter" || event.key === " ") {
                    event.preventDefault();
                    setView((current) => zoomView(current, 2.5, group));
                  }
                }}
                className="cursor-pointer outline-none"
              >
                <circle cx={group.x} cy={group.y} r={r} fill="rgb(var(--raised))" stroke="rgb(var(--line-strong))" strokeWidth={0.35 * k} />
                <text x={group.x} y={group.y} dy="0.35em" textAnchor="middle" fontSize={3 * k} fontWeight={600} fill="rgb(var(--fg))" className="font-mono">{group.ids.length}</text>
              </g>
            );
          }
          const network = byId.get(group.ids[0])!;
          const r = dotRadius(network.machines) * k;
          const color = latencyColor(network.latency);
          const halo = (network.accuracyM ?? 0) >= HALO_FROM_M;
          const marked = selectedId === network.id || shownId === network.id;
          return (
            <g
              key={network.id}
              data-dot
              data-testid={`cloud-dot-${network.id}`}
              data-latency={typeof network.latency === "number" ? network.latency : network.latency ?? "unmeasured"}
              data-highlighted={shownId === network.id ? "true" : undefined}
              tabIndex={0}
              role="button"
              aria-label={t("cloudMap.dotLabel", { name: network.name, place: network.place })}
              onMouseEnter={() => setHovered(network.id)}
              onMouseLeave={() => setHovered(null)}
              onFocus={() => setHovered(network.id)}
              onBlur={() => setHovered(null)}
              onClick={() => onSelect(network.id)}
              onKeyDown={(event) => {
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  onSelect(network.id);
                }
              }}
              className="cursor-pointer outline-none"
            >
              {halo && <circle cx={group.x} cy={group.y} r={r * 2.6} fill={color} fillOpacity={0.14} />}
              {network.joinable && !network.incompatible && (
                <circle cx={group.x} cy={group.y} r={r + 1.1 * k} fill="none" stroke="rgb(var(--aqua))" strokeWidth={0.35 * k} />
              )}
              {network.incompatible
                ? <circle cx={group.x} cy={group.y} r={r} fill="none" stroke="rgb(var(--faint))" strokeWidth={0.45 * k} strokeDasharray={`${0.8 * k} ${0.6 * k}`} />
                : <circle cx={group.x} cy={group.y} r={r} fill={color} fillOpacity={0.9} />}
              {marked && <circle cx={group.x} cy={group.y} r={r + 2 * k} fill="none" stroke="rgb(var(--fg))" strokeWidth={0.35 * k} />}
            </g>
          );
        })}
        {you && (
          <g data-testid="cloud-you" aria-hidden="true">
            <circle cx={you.x} cy={you.y} r={5 * k} fill="rgb(var(--iris))" fillOpacity={0.12} />
            <circle cx={you.x} cy={you.y} r={2.2 * k} fill="rgb(var(--iris))" stroke="rgb(var(--fg))" strokeWidth={0.6 * k} />
          </g>
        )}
      </svg>

      {you && viewer && you.x >= view.x && you.x <= view.x + view.w && you.y >= view.y && you.y <= view.y + view.h && (
        <span
          className="pointer-events-none absolute -translate-y-1/2 rounded-md bg-iris px-1.5 py-0.5 font-mono text-[0.62rem] font-semibold text-ink"
          style={{ left: `calc(${((you.x - view.x) / view.w) * 100}% + 10px)`, top: `${((you.y - view.y) / view.h) * 100}%` }}
        >
          {t("cloudMap.you", { name: viewer.label })}
        </span>
      )}
      {!viewer && onSetLocation && (
        <button
          type="button"
          data-testid="cloud-set-location"
          onClick={onSetLocation}
          className="absolute left-3 top-3 rounded-lg border border-line bg-surface/90 px-2.5 py-1.5 text-[0.72rem] text-muted hover:border-line-strong hover:text-fg"
        >
          {t("cloudMap.setLocation")}
        </button>
      )}

      <div className="absolute right-3 top-3 flex flex-col gap-1">
        <button type="button" data-testid="cloud-zoom-in" aria-label={t("cloudMap.zoomIn")} title={t("cloudMap.zoomIn")} onClick={() => setView((current) => zoomView(current, 1.5, center))} className="flex h-7 w-7 items-center justify-center rounded-md border border-line bg-surface/90 text-muted hover:text-fg"><Plus className="h-3.5 w-3.5" /></button>
        <button type="button" data-testid="cloud-zoom-out" aria-label={t("cloudMap.zoomOut")} title={t("cloudMap.zoomOut")} onClick={() => setView((current) => zoomView(current, 1 / 1.5, center))} className="flex h-7 w-7 items-center justify-center rounded-md border border-line bg-surface/90 text-muted hover:text-fg"><Minus className="h-3.5 w-3.5" /></button>
        <button type="button" data-testid="cloud-zoom-fit" aria-label={t("cloudMap.fit")} title={t("cloudMap.fit")} disabled={!zoomed} onClick={() => setView(FULL)} className="flex h-7 w-7 items-center justify-center rounded-md border border-line bg-surface/90 text-muted hover:text-fg disabled:opacity-40"><Maximize2 className="h-3.5 w-3.5" /></button>
      </div>

      {shown && shownAt && shownAt.x >= view.x && shownAt.x <= view.x + view.w && (
        <div
          role="tooltip"
          data-testid="cloud-hover"
          className="pointer-events-none absolute z-10 w-56 rounded-lg border border-line-strong bg-raised p-2.5 text-[0.72rem] shadow-panel"
          style={{
            left: `min(calc(${((shownAt.x - view.x) / view.w) * 100}% + 12px), calc(100% - 15rem))`,
            top: `max(calc(${((shownAt.y - view.y) / view.h) * 100}% - 4rem), 0.5rem)`,
          }}
        >
          <p className="flex items-center gap-1.5 font-display text-[0.85rem] font-semibold text-fg">
            {shown.name}
            {shown.role && <span className="rounded-full bg-fg/10 px-1.5 font-mono text-[0.58rem] uppercase text-muted">{t(`memberships.role.${shown.role}`)}</span>}
          </p>
          <p className="text-muted">{shown.place}</p>
          <p className="mt-1 flex flex-wrap gap-x-3 font-mono">
            <span style={{ color: latencyColor(shown.latency) }}>
              {typeof shown.latency === "number" ? t("publicNetworks.latencyValue", { value: shown.latency }) : t(shown.latency === "failed" ? "publicNetworks.latencyFailed" : "cloudMap.notMeasured")}
            </span>
            {shown.machines != null && <span className="text-fg/80">{t("publicNetworks.nodeCount", { count: shown.machines })}</span>}
            {shown.vramMb != null && <span className="text-fg/80">{`${(shown.vramMb / 1024).toFixed(0)} GB`}</span>}
          </p>
          {shown.models && shown.models.length > 0 && (
            <p className="mt-1 truncate text-fg/80">{shown.models.slice(0, 2).join(", ")}{shown.models.length > 2 ? ` +${shown.models.length - 2}` : ""}</p>
          )}
          {shown.incompatible && <p className="mt-1 text-amber">{t("publicNetworks.incompatibleDetail")}</p>}
          {shown.protocolTip && <p data-testid="cloud-map-protocol" className={shown.incompatible ? "mt-0.5 text-amber/80" : "mt-1 text-faint"}>{shown.protocolTip}</p>}
        </div>
      )}

      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 border-t border-line px-3 py-2 text-[0.68rem] text-muted">
        {[
          ["rgb(var(--lime))", "< 60 ms"],
          ["rgb(var(--amber))", "< 150"],
          ["rgb(var(--relay))", "< 300"],
          ["rgb(var(--rose))", t("cloudMap.slower")],
          ["rgb(var(--faint))", t("cloudMap.notMeasured")],
        ].map(([color, label]) => (
          <span key={label} className="flex items-center gap-1.5"><span className="h-2 w-2 rounded-full" style={{ background: color }} />{label}</span>
        ))}
        <span className="h-3 w-px bg-line-strong" />
        <span className="flex items-center gap-1.5"><span className="h-2 w-2 rounded-full ring-1 ring-aqua ring-offset-1 ring-offset-surface" />{t("cloudMap.open")}</span>
        <span className="flex items-center gap-1.5"><span className="h-2 w-2 rounded-full border border-dashed border-faint" />{t("cloudMap.otherRelease")}</span>
        <span className="ml-auto hidden text-faint xl:inline">{t("cloudMap.sizeHint")}</span>
      </div>
    </div>
  );
}
