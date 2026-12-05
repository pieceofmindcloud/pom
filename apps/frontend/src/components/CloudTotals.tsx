/**
 * The POM Cloud totals over the public networks this machine knows: how many,
 * their machines, VRAM and distinct models (from what each network chose to
 * publish), how many take new members, and the nearest by measured latency.
 * "Open to join" is a filter: pressing it narrows the map and the list.
 */
import clsx from "clsx";
import type { NetworkStats } from "../lib/networkStats";

export interface TotalsNetwork {
  name: string;
  publisherKey: string;
  joinable: boolean;
  latency: number | "checking" | "failed" | undefined;
}

type T = (key: string, values?: Record<string, string | number>) => string;

export function cloudTotals(networks: TotalsNetwork[], stats: Record<string, NetworkStats>) {
  let machines = 0;
  let vramMb = 0;
  let publishing = 0;
  const models = new Set<string>();
  for (const network of networks) {
    const published = stats[network.publisherKey];
    if (!published) continue;
    publishing += 1;
    machines += published.nodeCount;
    vramMb += published.vramTotalMb ?? 0;
    for (const model of published.models) models.add(model);
  }
  const measured = networks.filter((network): network is TotalsNetwork & { latency: number } => typeof network.latency === "number");
  const nearest = measured.sort((a, b) => a.latency - b.latency)[0] ?? null;
  return {
    networks: networks.length,
    publishing,
    machines,
    vramMb,
    models: models.size,
    joinable: networks.filter((network) => network.joinable).length,
    nearest: nearest ? { name: nearest.name, latency: nearest.latency } : null,
  };
}

export function CloudTotals({ networks, stats, joinableOnly, onToggleJoinable, t }: {
  networks: TotalsNetwork[];
  stats: Record<string, NetworkStats>;
  joinableOnly: boolean;
  onToggleJoinable: () => void;
  t: T;
}) {
  const totals = cloudTotals(networks, stats);
  const tile = "min-w-0 px-4 py-2.5 text-left";
  const label = "font-mono text-[0.62rem] uppercase tracking-[0.1em] text-muted";
  const value = "mt-0.5 font-display text-xl font-semibold text-fg";
  const note = "truncate text-[0.68rem] text-faint";
  return (
    <section data-testid="cloud-totals" aria-label={t("cloudTotals.label")} className="grid grid-cols-2 divide-line overflow-hidden rounded-xl border border-line bg-surface sm:grid-cols-3 lg:grid-cols-6 lg:divide-x">
      <div className={tile}><p className={label}>{t("cloudTotals.networks")}</p><p className={value} data-testid="cloud-total-networks">{totals.networks}</p><p className={note}>{t("cloudTotals.publishing", { count: totals.publishing })}</p></div>
      <div className={tile}><p className={label}>{t("cloudTotals.machines")}</p><p className={value}>{totals.machines}</p><p className={note}>{t("cloudTotals.published")}</p></div>
      <div className={tile}><p className={label}>{t("cloudTotals.vram")}</p><p className={value}>{totals.vramMb >= 1024 * 1024 ? `${(totals.vramMb / 1024 / 1024).toFixed(1)} TB` : `${(totals.vramMb / 1024).toFixed(0)} GB`}</p><p className={note}>{t("cloudTotals.published")}</p></div>
      <div className={tile}><p className={label}>{t("cloudTotals.models")}</p><p className={value}>{totals.models}</p><p className={note}>{t("cloudTotals.modelsNote")}</p></div>
      <button
        type="button"
        data-testid="cloud-total-joinable"
        aria-pressed={joinableOnly}
        onClick={onToggleJoinable}
        className={clsx(tile, "transition-colors hover:bg-raised", joinableOnly && "bg-raised shadow-[inset_0_-2px_0_rgb(var(--aqua))]")}
      >
        <p className={clsx(label, joinableOnly && "text-aqua")}>{t("cloudTotals.joinable")}</p>
        <p className={value}>{totals.joinable}</p>
        <p className={note}>{t(joinableOnly ? "cloudTotals.filterOn" : "cloudTotals.filterOff")}</p>
      </button>
      <div className={tile}><p className={label}>{t("cloudTotals.nearest")}</p><p className={value}>{totals.nearest ? <>{totals.nearest.latency}<span className="ml-1 text-sm text-muted">ms</span></> : "-"}</p><p className={note}>{totals.nearest ? totals.nearest.name : t("cloudTotals.measureHint")}</p></div>
    </section>
  );
}
