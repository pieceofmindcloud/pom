import { describe, expect, it } from "vitest";
import { networkStats } from "./networkStats";
import { isVisitorPeer, splitVisitors } from "./visitors";
import type { ClusterView, PeerView } from "./types";

const peer = (id: string, profile: string, vram: number): PeerView =>
  ({ node_id: id, short_id: id, model: "", node: { profile, system: { gpus: [{ vram_total_mb: vram }] } } }) as unknown as PeerView;

describe("visitors apart", () => {
  const cluster = { peers: [peer("a", "admin", 16000), peer("w", "worker", 8000), peer("v", "visitor", 24000)], model_inventory: [], active_model: "" } as unknown as ClusterView;

  it("splits the cluster's members from its visitors", () => {
    const { members, visitors } = splitVisitors(cluster);
    expect(members.peers.map((p) => p.node_id)).toEqual(["a", "w"]);
    expect(visitors.map((p) => p.node_id)).toEqual(["v"]);
    expect(isVisitorPeer(cluster.peers[2])).toBe(true);
  });

  it("takes the visitors the node lists apart, and older nodes' stray ones", () => {
    const listed = { ...cluster, visitors: [{ node_id: "v2", short_id: "v2", hostname: "phone" }] } as ClusterView;
    const { members, visitors } = splitVisitors(listed);
    expect(members.peers.map((p) => p.node_id)).toEqual(["a", "w"]);
    expect(visitors.map((v) => v.node_id)).toEqual(["v2", "v"]);
    expect(networkStats(listed).visitorCount).toBe(2);
  });

  it("counts no visitor machine or VRAM as the network's", () => {
    const stats = networkStats(cluster);
    expect(stats.nodeCount).toBe(2);
    expect(stats.visitorCount).toBe(1);
    expect(stats.vramTotalMb).toBe(24000);
  });
});
