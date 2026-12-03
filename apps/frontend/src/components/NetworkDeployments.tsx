import { useQuery } from "@tanstack/react-query";
import { Boxes } from "lucide-react";
import { api } from "../lib/api";
import { useI18n } from "../i18n/provider";

/** One deployment as a member may see it (`crate::network_view`). */
export interface NetworkDeployment {
  model: string;
  deployment_name?: string;
  deploy_id?: string;
  total_layers?: number;
  ready?: boolean;
  /** The layer ranges this machine serves in it, `[start, end]` inclusive. */
  own_parts?: [number, number][];
}

/** `GET /api/ui/network-deployments`: `full` when the admin opened the whole list to this role. */
export interface NetworkDeploymentsView {
  full: boolean;
  deployments: NetworkDeployment[];
}

export function networkDeploymentsPath(network: string | null): string {
  return network ? `/api/ui/network-deployments?network=${encodeURIComponent(network)}` : "/api/ui/network-deployments";
}

/**
 * What a member that is not an admin sees of a network's deployments
 * (need-to-know workers spec, 12.2). The admin answers by the network's
 * privacy settings: the deployments this machine serves a part of, or all of
 * them when the admin opened the list to its role. Never where they run.
 */
export function NetworkDeployments({ network }: { network: string | null }) {
  const { t } = useI18n();
  const view = useQuery<NetworkDeploymentsView>({
    queryKey: ["network-deployments", network ?? ""],
    queryFn: () => api.get<NetworkDeploymentsView>(networkDeploymentsPath(network)),
    refetchInterval: 15_000,
    retry: false,
  });
  if (view.isError) {
    return <p data-testid="network-deployments-error" className="mx-3 mt-2 text-xs text-faint">{t("networkDeployments.unavailable")}</p>;
  }
  if (!view.data) return null;
  const { full, deployments } = view.data;
  return (
    <section data-testid="network-deployments" className="mx-3 mt-2 rounded-lg border border-line bg-raised/75 px-3 py-2">
      <p className="eyebrow mb-1.5 flex items-center gap-1.5"><Boxes className="h-3.5 w-3.5" />{t(full ? "networkDeployments.all" : "networkDeployments.mine")}</p>
      {deployments.length === 0 ? (
        <p className="text-xs text-faint">{t(full ? "networkDeployments.noneInNetwork" : "networkDeployments.noneHere")}</p>
      ) : (
        <ul className="divide-y divide-line">
          {deployments.map((d) => (
            <li key={`${d.model}@${d.deploy_id ?? ""}`} className="flex flex-wrap items-baseline justify-between gap-2 py-1.5 text-sm" data-testid="network-deployment">
              <span className="min-w-0 truncate text-fg">{d.deployment_name || d.model}</span>
              <span className="flex items-center gap-3 text-xs text-muted">
                {(d.own_parts ?? []).length > 0 && <span data-testid="network-deployment-parts">{t("networkDeployments.yourLayers", { ranges: (d.own_parts ?? []).map(([a, b]) => `${a}-${b}`).join(", "), total: d.total_layers ?? "?" })}</span>}
                <span className={d.ready ? "text-aqua" : "text-amber"}>{t(d.ready ? "networkDeployments.ready" : "networkDeployments.notReady")}</span>
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
