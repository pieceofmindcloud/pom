/**
 * The Networks screen's "On this LAN" section: the hidden and public
 * networks (and private ones with a pairing window open) whose admins
 * advertise on this local network. Talking to one opens its lobby, which
 * dials the admin's LAN address the node heard, with no internet lookup.
 */
import { MessageCircle, Wifi } from "lucide-react";
import { Button } from "./ui";
import type { LanNetwork } from "../lib/types";

type Translate = (key: string, values?: Record<string, string | number>) => string;

export function LanNetworks({ networks, onTalk, t }: { networks: LanNetwork[]; onTalk: (network: LanNetwork) => void; t: Translate }) {
  if (networks.length === 0) return null;
  return (
    <section data-testid="lan-networks" aria-label={t("publicNetworks.onThisLan")} className="shrink-0 border-b border-line px-3 py-2 sm:px-5">
      <p className="eyebrow mb-1.5 flex items-center gap-1.5"><Wifi className="h-3.5 w-3.5 text-sky" aria-hidden="true" />{t("publicNetworks.onThisLan")}</p>
      <ul className="flex flex-wrap gap-2">
        {networks.map((network) => {
          const addrs = Object.values(network.admins).flat();
          return (
            <li key={network.key} data-testid="lan-network" className="flex min-w-0 items-center gap-3 rounded-lg border border-sky/30 bg-sky/[0.05] px-3 py-2">
              <span className="min-w-0">
                <span className="block truncate text-sm text-fg">{network.name || t("publicNetworks.lanUnnamed")}</span>
                <span className="block truncate font-mono text-[0.66rem] text-faint" title={addrs.join(", ")}>{t("publicNetworks.lanAdmins", { count: Object.keys(network.admins).length })}{addrs[0] ? ` · ${addrs[0]}` : ""}</span>
              </span>
              <Button size="sm" variant="primary" data-testid="lan-network-talk" onClick={() => onTalk(network)} icon={<MessageCircle className="h-3.5 w-3.5" />}>{t("publicNetworks.join")}</Button>
            </li>
          );
        })}
      </ul>
      <p className="mt-1.5 text-[0.68rem] text-faint">{t("publicNetworks.onThisLanHint")}</p>
    </section>
  );
}
