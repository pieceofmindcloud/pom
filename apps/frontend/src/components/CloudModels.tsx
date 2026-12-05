/**
 * The POM Cloud Models view: "where can I run this model?". The networks this
 * machine knows are grouped by the models they serve (what each published),
 * with how many networks and machines serve it and the best latency measured
 * to one of them. A model the own network or a membership serves is used in
 * the Chat at once; otherwise its best network's lobby opens, to join it.
 */
import { useOpenScreen } from "./pieces/systemApps";
import clsx from "clsx";
import { useMemo, useState } from "react";
import { latencyColor, type MapLatency } from "./CloudMap";
import type { ListNetwork } from "./CloudList";

type T = (key: string, values?: Record<string, string | number>) => string;

export interface ModelServer {
  network: ListNetwork;
  /** Reachable now: the own network or a membership. */
  reachable: boolean;
}

export interface ModelGroup {
  model: string;
  servers: ModelServer[];
  machines: number;
  best: MapLatency;
  /** The server "Use" goes through: reachable first, then the lowest latency. */
  pick: ModelServer;
}

const latencyValue = (latency: MapLatency) => (typeof latency === "number" ? latency : Number.POSITIVE_INFINITY);

/** Groups the networks by model, the most reachable and fastest first. */
export function groupByModel(networks: ListNetwork[], own: { name: string; models: string[] } | null): ModelGroup[] {
  const byModel = new Map<string, ModelServer[]>();
  const add = (model: string, server: ModelServer) => {
    const list = byModel.get(model) ?? [];
    list.push(server);
    byModel.set(model, list);
  };
  if (own) {
    const self: ListNetwork = { id: "__own__", name: own.name, place: "", distanceKm: 0, latency: 0, joinable: false, incompatible: false, cached: false };
    for (const model of own.models) add(model, { network: self, reachable: true });
  }
  for (const network of networks) {
    for (const model of network.models ?? []) add(model, { network, reachable: Boolean(network.role) });
  }
  const groups: ModelGroup[] = [];
  for (const [model, servers] of byModel) {
    const ordered = [...servers].sort((a, b) =>
      Number(b.reachable) - Number(a.reachable)
      || Number(a.network.incompatible) - Number(b.network.incompatible)
      || latencyValue(a.network.latency) - latencyValue(b.network.latency));
    const measured = servers.map((server) => server.network.latency).filter((latency): latency is number => typeof latency === "number");
    groups.push({
      model,
      servers: ordered,
      machines: servers.reduce((sum, server) => sum + (server.network.machines ?? 0), 0),
      best: measured.length ? Math.min(...measured) : undefined,
      pick: ordered[0],
    });
  }
  return groups.sort((a, b) =>
    Number(b.pick.reachable) - Number(a.pick.reachable)
    || latencyValue(a.best) - latencyValue(b.best)
    || b.servers.length - a.servers.length
    || a.model.localeCompare(b.model));
}

export function CloudModels({ networks, own, labelOf, onLobby, t }: {
  networks: ListNetwork[];
  own: { name: string; models: string[] } | null;
  /** The label a membership's models carry in the Chat (`model@label`). */
  labelOf: (networkName: string) => string | null;
  onLobby: (networkId: string) => void;
  t: T;
}) {
  // The Chat opens in its own window (or as the page), never inside this one.
  const openScreen = useOpenScreen();
  const [query, setQuery] = useState("");
  const groups = useMemo(() => groupByModel(networks, own), [networks, own]);
  const shown = groups.filter((group) => group.model.toLowerCase().includes(query.trim().toLowerCase()));
  const [selected, setSelected] = useState<string | null>(null);
  const current = shown.find((group) => group.model === selected) ?? shown[0] ?? null;

  const use = (group: ModelGroup, server: ModelServer = group.pick) => {
    if (server.network.id === "__own__") {
      openScreen(`/chat?model=${encodeURIComponent(group.model)}`);
    } else if (server.reachable) {
      const label = labelOf(server.network.name) ?? server.network.name;
      openScreen(`/chat?model=${encodeURIComponent(`${group.model}@${label}`)}`);
    } else {
      onLobby(server.network.id);
    }
  };

  if (groups.length === 0) {
    return <p data-testid="cloud-models-empty" className="px-5 py-12 text-center text-sm text-muted">{t("cloudModels.empty")}</p>;
  }

  return (
    <div data-testid="cloud-models" className="flex min-h-0 flex-1 flex-col gap-3 p-3 sm:p-5 lg:flex-row">
      <section aria-label={t("cloudModels.label")} className="flex min-h-0 min-w-0 flex-1 flex-col rounded-xl border border-line bg-surface">
        <div className="flex items-center gap-2 border-b border-line px-3 py-2">
          <span className="flex-1 font-display text-sm font-semibold text-fg">{t("cloudModels.title")}</span>
          <input
            type="search"
            aria-label={t("cloudModels.search")}
            placeholder={t("cloudModels.search")}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            className="h-7 w-48 rounded-md border border-line bg-raised px-2 text-[0.72rem] text-fg"
          />
        </div>
        <div className="grid grid-cols-[minmax(0,1fr)_5rem_5rem_6rem_10rem] gap-2 border-b border-line px-3 py-2 font-mono text-[0.6rem] uppercase tracking-[0.1em] text-muted">
          <span>{t("cloudModels.model")}</span><span>{t("cloudModels.networks")}</span><span>{t("cloudModels.machines")}</span><span>{t("cloudModels.best")}</span><span />
        </div>
        <ul className="min-h-0 flex-1 divide-y divide-line/60 overflow-y-auto">
          {shown.map((group) => (
            <li
              key={group.model}
              data-testid={`cloud-model-${group.model}`}
              className={clsx("grid grid-cols-[minmax(0,1fr)_5rem_5rem_6rem_10rem] items-center gap-2 px-3 py-2", current?.model === group.model && "bg-raised shadow-[inset_3px_0_0_rgb(var(--iris))]")}
            >
              <button type="button" onClick={() => setSelected(group.model)} className="min-w-0 text-left">
                <p className="truncate font-mono text-[0.78rem] text-fg">{group.model}</p>
                <p className="truncate text-[0.68rem] text-muted">{group.pick.reachable ? t("cloudModels.reachableVia", { name: group.pick.network.name }) : t("cloudModels.joinToUse")}</p>
              </button>
              <span className="font-mono text-[0.75rem] text-fg">{group.servers.length}</span>
              <span className="font-mono text-[0.75rem] text-fg">{group.machines || "-"}</span>
              <span className="font-mono text-[0.75rem]" style={{ color: latencyColor(group.best) }}>{typeof group.best === "number" ? t("publicNetworks.latencyValue", { value: group.best }) : "-"}</span>
              {!group.pick.reachable && group.pick.network.incompatible ? (
                <span data-testid={`cloud-model-update-${group.model}`} className="cursor-help text-center text-[0.68rem] text-amber" title={group.pick.network.protocolTip}>{t("cloudList.updateToJoin")}</span>
              ) : (
              <button
                type="button"
                data-testid={`cloud-model-use-${group.model}`}
                onClick={() => use(group)}
                className={clsx("rounded-md px-2 py-1 text-[0.7rem] font-semibold", group.pick.reachable ? "bg-iris text-ink hover:bg-iris/90" : "border border-line text-muted hover:text-fg")}
              >
                {group.pick.reachable ? t("cloudModels.use") : t("cloudModels.join", { name: group.pick.network.name })}
              </button>
              )}
            </li>
          ))}
        </ul>
      </section>
      {current && (
        <aside data-testid="cloud-model-panel" aria-label={current.model} className="flex w-full shrink-0 flex-col gap-3 rounded-xl border border-line bg-surface p-4 lg:w-[22rem]">
          <div>
            <p className="font-mono text-[0.6rem] uppercase tracking-[0.1em] text-muted">{t("cloudModels.model")}</p>
            <p className="mt-1 break-all font-display text-lg font-semibold text-fg">{current.model}</p>
            <p className="mt-1 text-[0.75rem] text-muted">{t("cloudModels.servedBy", { count: current.servers.length })}</p>
          </div>
          <ul className="divide-y divide-line/60 rounded-lg border border-line">
            {current.servers.map((server) => (
              <li key={server.network.id} className="flex items-center gap-2.5 px-3 py-2">
                <span className="h-2 w-2 shrink-0 rounded-full" style={{ background: latencyColor(server.network.latency) }} />
                <div className="min-w-0 flex-1">
                  <p className="truncate text-[0.78rem] font-medium text-fg">{server.network.name}</p>
                  <p className="truncate text-[0.68rem] text-muted">
                    {server.network.id === "__own__"
                      ? t("cloudModels.yourNetwork")
                      : [server.network.role ? t(`memberships.role.${server.network.role}`) : server.network.joinable ? t("cloudModels.open") : t("cloudModels.byRequest"), server.network.machines != null ? t("publicNetworks.nodeCount", { count: server.network.machines }) : null].filter(Boolean).join(" · ")}
                  </p>
                </div>
                {server.network.id !== "__own__" && typeof server.network.latency === "number" && (
                  <span className="font-mono text-[0.7rem]" style={{ color: latencyColor(server.network.latency) }}>{t("publicNetworks.latencyValue", { value: server.network.latency })}</span>
                )}
                {!server.reachable && !server.network.incompatible && (
                  <button type="button" onClick={() => use(current, server)} className="rounded-md border border-line px-2 py-0.5 text-[0.68rem] text-muted hover:text-fg">{t("cloudList.lobby")}</button>
                )}
              </li>
            ))}
          </ul>
          {!current.pick.reachable && current.pick.network.incompatible
            ? <p className="text-[0.75rem] text-amber">{t("publicNetworks.incompatibleDetail")}</p>
            : (
              <button type="button" data-testid="cloud-model-panel-use" onClick={() => use(current)} className="h-9 rounded-lg bg-iris text-[0.8rem] font-semibold text-ink hover:bg-iris/90">
                {current.pick.reachable ? t("cloudModels.use") : t("cloudModels.join", { name: current.pick.network.name })}
              </button>
            )}
          <p className="text-[0.68rem] text-faint">{t("cloudModels.hint")}</p>
        </aside>
      )}
    </div>
  );
}
