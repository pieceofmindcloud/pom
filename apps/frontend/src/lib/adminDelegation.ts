/**
 * Admin delegation, as the screens read it: a worker whose operator
 * delegated its management to the admins (`Config.admin_delegated`, announced
 * as `admin/delegated-v1`). The worker enforces it; the screens only avoid
 * offering what it would refuse.
 */
import type { AdmissionRecord } from "./admissions";
import type { PeerView } from "./types";

/**
 * Whether this node's operator may download models and manage plugins on
 * `peer` from here: on itself always, on an admin as before, on a worker only
 * when it delegated. A visitor holds no model.
 */
export function adminMayManage(peer: Pick<PeerView, "is_self" | "node"> | null | undefined): boolean {
  if (!peer) return false;
  if (peer.is_self) return true;
  const profile = peer.node?.profile;
  if (profile === "admin") return true;
  return profile === "worker" && peer.node?.admin_delegated === true;
}

/**
 * A worker known not to have delegated its management: it refuses a
 * download or a plugin call started from another node. A machine the screen
 * cannot read yet is not assumed either way.
 */
export function withholdsManagement(peer: Pick<PeerView, "is_self" | "node"> | null | undefined): boolean {
  return !!peer && !peer.is_self && peer.node?.profile === "worker" && peer.node.admin_delegated !== true;
}

/** The workers that delegated their management, by name: the Plugins screen's targets. */
export function delegatedWorkers(peers: PeerView[] | null | undefined): PeerView[] {
  return (peers ?? []).filter(
    (peer) => !peer.is_self && peer.node?.profile === "worker" && peer.node?.admin_delegated === true,
  );
}

/**
 * Whether a worker's request lets the admins manage it ("Delegated" / "Not
 * delegated"), so an admin sees it before deciding. `null` for a visitor,
 * which is never delegated.
 */
export function delegationLabel(record: Pick<AdmissionRecord, "role" | "admin_delegated">, t: (key: string) => string): string | null {
  if (record.role !== "worker") return null;
  return t(record.admin_delegated ? "lobby.delegation.delegatedShort" : "lobby.delegation.selfShort");
}

/**
 * Whether a worker's request also uses the models ("Also uses the models" /
 * "Serves only"), so an admin sees it before deciding. `null` for a visitor,
 * which uses them by its role.
 */
export function consumeLabel(record: Pick<AdmissionRecord, "role" | "also_visitor">, t: (key: string) => string): string | null {
  if (record.role !== "worker") return null;
  return t(record.also_visitor ? "lobby.alsoVisitorShort" : "lobby.servesOnlyShort");
}
