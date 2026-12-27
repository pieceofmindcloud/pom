/**
 * The cluster's process and engine lines (`ClusterLogEntry`) drawn on the
 * shared `Terminal`. Used by the Dashboard's cluster console, the Logs
 * screen's Cluster console tab (the core's live tail, no plugin) and the
 * Deployment Logs screen (the logs plugin's history).
 */
import type { ReactNode } from "react";
import type { ClusterLogEntry } from "../lib/types";
import { Terminal, type TerminalLine } from "./Terminal";
import { nodeLabel } from "../lib/peerName";

export function clusterLines(entries: ClusterLogEntry[]): TerminalLine[] {
  return entries.map((entry) => ({
    key: entry.received_seq,
    source: nodeLabel(entry.node_id, entry.node_name),
    time: entry.origin_at,
    level: entry.level,
    text: entry.message,
  }));
}

export function ClusterConsole({
  entries,
  ...rest
}: {
  entries: ClusterLogEntry[];
  loading?: boolean;
  error?: boolean;
  notice?: ReactNode;
  empty: { title: string; hint?: string };
  compact?: boolean;
  testId?: string;
  toolbar?: ReactNode;
}) {
  return <Terminal lines={clusterLines(entries)} {...rest} />;
}
