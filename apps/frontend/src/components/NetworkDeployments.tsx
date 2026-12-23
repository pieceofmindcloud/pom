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
  /** The reduced topology, in layer order, when the admin opened the list to this member. */
  parts?: NetworkDeploymentPart[];
}

/** One part: the node's name and its layers, never its id or address. */
export interface NetworkDeploymentPart {
  node_name: string;
  start_layer: number;
  end_layer: number;
  ready?: boolean;
  own?: boolean;
}

/** The parts of a deployment as a strip, one block per node in layer order. */
function PartsStrip({ parts }: { parts: NetworkDeploymentPart[] }) {
  const { t } = useI18n();
  return (
    <ol data-testid="network-deployment-topology" className="mt-1.5 flex w-full flex-wrap items-center gap-1 text-[0.7rem]">
      {parts.map((part, index) => (
        <li key={`${part.node_name}-${part.start_layer}`} className="flex items-center gap-1">
          {index > 0 && <span aria-hidden className="text-faint">→</span>}
          <span
            data-testid="network-deployment-part"
            className={`rounded border px-1.5 py-0.5 ${part.own ? "border-iris/60 bg-iris/10 text-fg" : "border-line text-muted"}`}
            title={t(part.ready ? "networkDeployments.ready" : "networkDeployments.notReady")}
          >
            <span className={`mr-1 inline-block h-1.5 w-1.5 rounded-full align-middle ${part.ready ? "bg-aqua" : "bg-amber"}`} />
            {part.node_name || "?"}
            <span className="ml-1 text-faint">{t("networkDeployments.partLayers", { start: part.start_layer, end: part.end_layer })}</span>
          </span>
        </li>
      ))}
    </ol>
  );
}

/** `GET /api/ui/network-deployments`: `full` when the admin opened the whole list to this role. */
export interface NetworkDeploymentsView {
  full: boolean;
  deployments: NetworkDeployment[];
}

export function networkDeploymentsPath(network: string | null): string {
  return network ? `/api/ui/network-deployments?network=${encodeURIComponent(network)}` : "/api/ui/network-deployments";
}

/** The admin's answer for `network`, shared by the list and the Dashboard's canvas. */
export function useNetworkDeployments(network: string | null, enabled = true) {
  return useQuery<NetworkDeploymentsView>({
    queryKey: ["network-deployments", network ?? ""],
    queryFn: () => api.get<NetworkDeploymentsView>(networkDeploymentsPath(network)),
    // While no admin answers (503 `no_admin`), ask once a minute, not every 15 s.
    refetchInterval: (query) => (query.state.status === "error" ? 60_000 : 15_000),
    retry: false,
    enabled,
  });
}

/**
 * What a member that is not an admin sees of a network's deployments
 * (need-to-know workers spec, 12.2). The admin answers by the network's
 * privacy settings: the deployments this machine serves a part of, or all of
 * them when the admin opened the list to its role. A member the list is open
 * to also sees each deployment's parts (node name and layers), never an
 * address or the hardware.
 */
export function NetworkDeployments({ network }: { network: string | null }) {
  const { t } = useI18n();
  const view = useNetworkDeployments(network);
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
              {(d.parts ?? []).length > 0 && <PartsStrip parts={d.parts ?? []} />}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
