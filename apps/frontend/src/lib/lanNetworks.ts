import type { LanNetwork } from "./types";

/** The LAN-listed networks worth offering: the ones this machine does not belong to. */
export function joinableLanNetworks(networks: LanNetwork[] | undefined): LanNetwork[] {
  return (networks ?? []).filter((network) => !network.member);
}
