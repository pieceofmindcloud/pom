/**
 * Which network a screen reads: the own one (`null`), or a network this
 * machine joined, by its id. The Dashboard of a worker of another network
 * shows that network's cluster this way: its reads carry the network header
 * (`x-<slug>-network`, `registry::network_header` on the node), which the
 * gateway sends to that membership's router. Only the reads that opt in
 * (`useNetworkScope` in `lib/queries.ts`) carry it; outside a provider
 * nothing changes.
 */
import { createContext, useContext, type ReactNode } from "react";
import { brand } from "./brand";

export const NETWORK_HEADER = `x-${brand.slug}-network`;

const NetworkScopeContext = createContext<string | null>(null);

export function NetworkScopeProvider({ network, children }: { network: string | null; children: ReactNode }) {
  return <NetworkScopeContext.Provider value={network}>{children}</NetworkScopeContext.Provider>;
}

/** The network id the screen reads, or `null` for the own network. */
export function useNetworkScope(): string | null {
  return useContext(NetworkScopeContext);
}
