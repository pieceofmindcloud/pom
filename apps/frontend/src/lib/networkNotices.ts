import { storageKey } from "./brand";

/**
 * Which network notices (`GET /api/ui/memberships/notices`: a network's admins
 * changed its settings, what this machine may see of its deployments, or
 * whether it may use the models) this browser already showed in an open bell
 * and which the operator removed. The node keeps the notices themselves, in
 * each network's timeline; the bell only remembers what it did with them,
 * as it does for finished jobs (`finishedJobs.ts`).
 */
const SEEN_KEY = storageKey("networkNoticesSeen");
const DISMISSED_KEY = storageKey("networkNoticesDismissed");
/** More than the node ever answers (100). */
const MAX_REMEMBERED = 300;

function read(key: string): Set<number> {
  try {
    const value = JSON.parse(localStorage.getItem(key) ?? "[]");
    return new Set(Array.isArray(value) ? value.filter((id): id is number => typeof id === "number") : []);
  } catch {
    return new Set();
  }
}

function add(key: string, ids: number[]): Set<number> {
  const set = read(key);
  for (const id of ids) set.add(id);
  try {
    localStorage.setItem(key, JSON.stringify([...set].slice(-MAX_REMEMBERED)));
  } catch {
    // Private window or full storage: the bell still works for this tab.
  }
  return set;
}

export const readSeenNetworkNotices = () => read(SEEN_KEY);
export const readDismissedNetworkNotices = () => read(DISMISSED_KEY);
export const markNetworkNoticesSeen = (ids: number[]) => add(SEEN_KEY, ids);
export const dismissNetworkNotices = (ids: number[]) => add(DISMISSED_KEY, ids);
