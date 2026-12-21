// The version of the network's signed state a node holds, as the node
// reports it: `<roster seq>.<card seq>` (`NetworkAuthority::version`). The
// roster says who the admins are, the card the network's public settings;
// both are signed by the network's key and only grow.

export interface ClusterVersionStatus {
  roster_seq: number;
  /** Absent while the principal has not signed a card yet. */
  card_seq?: number | null;
}

/** `4.2`: the roster and card sequences, as announced. */
export function formatClusterVersion(version: string | null | undefined): string {
  return version ?? "";
}
