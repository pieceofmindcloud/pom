import type { ClusterView, PeerView } from "./types";
import type { NetworkDeploymentsView } from "../components/NetworkDeployments";

/**
 * The cluster the Flow canvas draws on a member that is not an admin. Such a
 * node knows only itself (`/api/ui/cluster`), so the canvas would be empty;
 * when the admin opened the deployments to this member, its answer carries
 * each part's node name and layers (`network_view::DeploymentPart`), and each
 * part not this machine's own becomes a canvas entry. The entries carry only
 * that: no address, route, load or hardware, which the admin never sends.
 */
export function withDeploymentParts(cluster: ClusterView, view: NetworkDeploymentsView | undefined): ClusterView {
  const extra: PeerView[] = [];
  for (const deployment of view?.deployments ?? []) {
    for (const part of deployment.parts ?? []) {
      if (part.own) continue;
      const name = part.node_name || "?";
      extra.push({
        node_id: `part:${deployment.deploy_id ?? ""}:${name}:${part.start_layer}`,
        short_id: name,
        shared_only: true,
        addr: "",
        model: deployment.model,
        deployment_name: deployment.deployment_name,
        start_layer: part.start_layer,
        end_layer: part.end_layer,
        total_layers: deployment.total_layers ?? part.end_layer + 1,
        capabilities: [{
          model_id: deployment.model,
          start_layer: part.start_layer,
          end_layer: part.end_layer,
          total_layers: deployment.total_layers ?? null,
          supports_inference: true,
        }],
        inference_url: null,
        route: null,
        gateway_url: null,
        load: null,
        is_self: false,
        node: null,
        unreachable: part.ready ? null : "not ready",
        rediscovering: false,
      });
    }
  }
  return extra.length === 0 ? cluster : { ...cluster, peers: [...cluster.peers, ...extra] };
}
