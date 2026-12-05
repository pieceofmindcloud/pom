/**
 * Visitors are not part of a network's cluster: they ask its models through
 * an admin and serve nothing (admin-hub routing). Every count, total and map
 * of the network's machines leaves them out, and the screens report them on
 * their own.
 */
import type { ClusterView, PeerView, VisitorView } from "./types";

/** A peer the network admitted as a visitor. */
export function isVisitorPeer(peer: PeerView): boolean {
  return peer.node?.profile === "visitor";
}

/**
 * The cluster's members (admins and workers) and its visitors, apart. The
 * node lists visitors in `cluster.visitors` (by their vouched role); an older
 * node kept them in `peers`, so a peer announcing `visitor` there moves too.
 */
export function splitVisitors(cluster: ClusterView): { members: ClusterView; visitors: VisitorView[] } {
  const stray = cluster.peers.filter(isVisitorPeer);
  const visitors: VisitorView[] = [
    ...(cluster.visitors ?? []),
    ...stray.map((peer) => ({ node_id: peer.node_id, short_id: peer.short_id, hostname: peer.node?.hostname ?? "" })),
  ];
  if (stray.length === 0) return { members: cluster, visitors };
  return { members: { ...cluster, peers: cluster.peers.filter((peer) => !isVisitorPeer(peer)) }, visitors };
}
