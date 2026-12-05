/**
 * The POM Cloud column beside the map: "Your networks" (the own one and every
 * membership, with the one this machine serves marked) above a compact list of
 * the other networks, sortable on the page that is loaded. A row under the
 * pointer highlights its dot on the map, and the other way round.
 */
import clsx from "clsx";
import { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { latencyColor, type MapLatency } from "./CloudMap";
import type { RemoteMembershipView } from "../lib/queries";

export interface ListNetwork {
  id: string;
  name: string;
  place: string;
  distanceKm: number | null;
  latency: MapLatency;
  machines?: number;
  vramMb?: number | null;
  models?: string[];
  joinable: boolean;
  incompatible: boolean;
  /** Seen before but not in the last directory answer. */
  cached: boolean;
  /** This machine's role there, when it is a member. */
  role?: "worker" | "visitor" | "validator";
  /** How its protocol compares with this machine's (`protocolGap`). */
  gap?: "newer" | "older" | "unknown" | null;
  /** Both protocols in words, for the hover tip (`protocolTip`). */
  protocolTip?: string;
}

export type ListSort = "latency" | "distance" | "machines" | "vram" | "name";

type T = (key: string, values?: Record<string, string | number>) => string;

/** The list in the chosen order; whatever lacks the value goes last. */
export function sortNetworks(networks: ListNetwork[], sort: ListSort): ListNetwork[] {
  const value = (network: ListNetwork): number | null => {
    switch (sort) {
      case "latency": return typeof network.latency === "number" ? network.latency : null;
      case "distance": return network.distanceKm;
      case "machines": return network.machines != null ? -network.machines : null;
      case "vram": return network.vramMb != null ? -network.vramMb : null;
      default: return null;
    }
  };
  if (sort === "name") return [...networks].sort((a, b) => a.name.localeCompare(b.name));
  return [...networks].sort((a, b) => {
    const left = value(a);
    const right = value(b);
    if (left === null && right === null) return 0;
    if (left === null) return 1;
    if (right === null) return -1;
    return left - right;
  });
}

function latencyText(latency: MapLatency, t: T): string {
  if (typeof latency === "number") return t("publicNetworks.latencyValue", { value: latency });
  if (latency === "checking") return "…";
  if (latency === "failed") return t("publicNetworks.latencyFailed");
  return "-";
}

export function YourNetworks({ ownName, memberships, latencyOf, t }: {
  ownName: string;
  memberships: RemoteMembershipView[];
  latencyOf: (name: string) => MapLatency;
  t: T;
}) {
  const working = memberships.find((m) => m.serving);
  if (memberships.length === 0) return null;
  const roleOf = (m: RemoteMembershipView) => (m.validator ? "validator" : m.role);
  return (
    <section data-testid="cloud-your-networks" aria-label={t("cloudList.yours")} className="rounded-xl border border-line bg-surface">
      <p className="border-b border-line px-3 py-2 font-mono text-[0.62rem] uppercase tracking-[0.1em] text-muted">{t("cloudList.yours")}</p>
      <ul className="divide-y divide-line/60">
        <li className="flex items-center gap-2.5 px-3 py-2">
          <span className={clsx("h-2 w-2 shrink-0 rounded-full", working ? "bg-faint" : "bg-lime")} />
          <div className="min-w-0 flex-1">
            <p className="truncate text-[0.8rem] font-medium text-fg">{ownName}<span className="ml-1.5 font-mono text-[0.6rem] uppercase text-aqua">{t("cloudList.own")}</span></p>
            <p className="truncate text-[0.7rem] text-muted">{working ? t("cloudList.ownIdle", { name: working.label }) : t("cloudList.ownServing")}</p>
          </div>
        </li>
        {memberships.map((m) => {
          const latency = latencyOf(m.name);
          return (
            <li key={m.network_id} data-testid={`cloud-yours-${m.network_id}`} className={clsx("flex items-center gap-2.5 px-3 py-2", m.serving && "bg-lime/[0.05]")}>
              <span className={clsx("h-2 w-2 shrink-0 rounded-full", m.state === "connected" ? "bg-lime" : m.state === "connecting" ? "bg-amber" : "bg-rose")} />
              <div className="min-w-0 flex-1">
                <p className="truncate text-[0.8rem] font-medium text-fg">
                  {m.label}
                  {m.serving && <span className="ml-1.5 rounded-full bg-lime/15 px-1.5 py-0.5 font-mono text-[0.58rem] uppercase text-lime">{t("memberships.serving")}</span>}
                </p>
                <p className="truncate text-[0.7rem] text-muted">
                  {t(`memberships.role.${roleOf(m)}`)} · {t(`memberships.state.${m.state}`)}
                  {typeof latency === "number" && <> · <span style={{ color: latencyColor(latency) }}>{t("publicNetworks.latencyValue", { value: latency })}</span></>}
                </p>
              </div>
              <Link to={`/network-chat?network_id=${encodeURIComponent(m.network_id)}`} className="shrink-0 rounded-md border border-line px-2 py-1 text-[0.7rem] text-muted hover:border-line-strong hover:text-fg">{t("cloudList.chat")}</Link>
            </li>
          );
        })}
      </ul>
    </section>
  );
}

export function CloudList({ networks, highlightId, selectedId, onHover, onSelect, onJoin, t }: {
  networks: ListNetwork[];
  highlightId?: string | null;
  selectedId?: string | null;
  onHover: (id: string | null) => void;
  onSelect: (id: string) => void;
  onJoin: (id: string) => void;
  t: T;
}) {
  const [sort, setSort] = useState<ListSort>("latency");
  const sorted = useMemo(() => sortNetworks(networks, sort), [networks, sort]);
  return (
    <section data-testid="cloud-list" aria-label={t("cloudList.public")} className="flex min-h-0 flex-1 flex-col rounded-xl border border-line bg-surface">
      <div className="flex items-center gap-2 border-b border-line px-3 py-2">
        <span className="flex-1 font-mono text-[0.62rem] uppercase tracking-[0.1em] text-muted">{t("cloudList.publicCount", { count: networks.length })}</span>
        <label className="flex items-center gap-1.5 text-[0.7rem] text-muted">
          {t("publicNetworks.sort")}
          <select
            data-testid="cloud-list-sort"
            value={sort}
            onChange={(event) => setSort(event.target.value as ListSort)}
            className="h-7 rounded-md border border-line bg-raised px-1.5 text-[0.7rem] text-fg"
          >
            <option value="latency">{t("publicNetworks.sortLatency")}</option>
            <option value="distance">{t("publicNetworks.sortDistance")}</option>
            <option value="machines">{t("cloudList.sortMachines")}</option>
            <option value="vram">{t("cloudList.sortVram")}</option>
            <option value="name">{t("publicNetworks.sortName")}</option>
          </select>
        </label>
      </div>
      <ul className="min-h-0 flex-1 divide-y divide-line/60 overflow-y-auto overscroll-y-contain">
        {sorted.map((network) => (
          <li
            key={network.id}
            data-testid={`cloud-row-${network.id}`}
            data-highlighted={highlightId === network.id ? "true" : undefined}
            onMouseEnter={() => onHover(network.id)}
            onMouseLeave={() => onHover(null)}
            className={clsx(
              "grid grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-2.5 px-3 py-2 transition-colors",
              (highlightId === network.id || selectedId === network.id) && "bg-raised",
              network.incompatible && "opacity-60",
            )}
          >
            <button type="button" onClick={() => onSelect(network.id)} className="min-w-0 text-left">
              <p className="truncate text-[0.8rem] font-medium text-fg">
                {network.name}
                {network.role && <span className="ml-1.5 rounded-full bg-fg/10 px-1.5 font-mono text-[0.58rem] uppercase text-muted">{t(`memberships.role.${network.role}`)}</span>}
              </p>
              <p className="truncate text-[0.7rem] text-muted">
                {[
                  network.place,
                  network.distanceKm != null ? t("publicNetworks.distance", { value: network.distanceKm.toFixed(0) }) : null,
                  network.machines != null ? t("publicNetworks.nodeCount", { count: network.machines }) : null,
                  network.models && network.models.length > 0 ? network.models[0] + (network.models.length > 1 ? ` +${network.models.length - 1}` : "") : null,
                ].filter(Boolean).join(" · ")}
                {network.cached && <span className="text-faint"> · {t("cloudList.cached")}</span>}
              </p>
            </button>
            <span className="font-mono text-[0.72rem]" style={{ color: latencyColor(network.latency) }}>{latencyText(network.latency, t)}</span>
            {network.role
              ? <span className="w-16" />
              : network.gap && network.gap !== "unknown"
                ? <span data-testid={`cloud-gap-${network.id}`} className="w-16 cursor-help text-center text-[0.65rem] text-amber" title={network.protocolTip}>{t(network.gap === "newer" ? "cloudList.updateToJoin" : "cloudList.olderRelease")}</span>
                : <button type="button" title={network.protocolTip} data-testid={`cloud-join-${network.id}`} onClick={() => onJoin(network.id)} className={clsx("w-16 rounded-md px-2 py-1 text-[0.7rem] font-semibold", network.joinable ? "bg-iris text-ink hover:bg-iris/90" : "border border-line text-muted hover:text-fg")}>{t(network.joinable ? "cloudList.join" : "cloudList.lobby")}</button>}
          </li>
        ))}
      </ul>
    </section>
  );
}
