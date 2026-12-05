import { sumVram } from "./gpu";
import type { ClusterView } from "./types";
import { isVisitorPeer } from "./visitors";

export interface NetworkStats {
  /** The network's members (admins and workers): visitors are not part of it. */
  nodeCount: number;
  /** Visitors seen, reported apart; absent where nobody counted them. */
  visitorCount?: number;
  averageLatencyMs: number | null;
  vramTotalMb: number | null;
  models: string[];
}

/** Computes only the facts published in the current cluster snapshot. */
export function networkStats(cluster: ClusterView | null | undefined): NetworkStats {
  const all = cluster?.peers ?? [];
  // Visitors serve nothing and are not part of the cluster: no machine, VRAM
  // or latency of theirs counts as the network's.
  const peers = all.filter((peer) => !isVisitorPeer(peer));
  const latencies = peers
    .map((peer) => peer.route?.rtt_ms)
    .filter((value): value is number => value != null && Number.isFinite(value) && value >= 0);
  const totals = peers
    .map((peer) => peer.node?.system?.gpus ?? [])
    .map((gpus) => sumVram(gpus)?.total ?? null)
    .filter((value): value is number => value != null);
  const models = new Set<string>();
  for (const model of cluster?.model_inventory ?? []) if (model.model_id) models.add(model.model_id);
  for (const peer of peers) if (peer.model) models.add(peer.model);
  if (cluster?.active_model) models.add(cluster.active_model);

  return {
    nodeCount: peers.length,
    visitorCount: all.length - peers.length + (cluster?.visitors?.length ?? 0),
    averageLatencyMs: latencies.length ? latencies.reduce((sum, value) => sum + value, 0) / latencies.length : null,
    vramTotalMb: totals.length ? totals.reduce((sum, value) => sum + value, 0) : null,
    models: [...models].sort(),
  };
}
