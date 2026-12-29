/**
 * Every read the panel does, in one place.
 *
 * Polling intervals are deliberately unequal: the cluster view fans out to each
 * peer's own `/api/ui/node`, and the catalog can walk a slow volume, so they are
 * not asked for at the same cadence as a progress bar. React Query pauses
 * refetching while the tab is hidden, which keeps an open panel from loading a
 * node nobody is watching.
 */
import { useNetworkScope } from "./networkScope";
import { nodeLabel, setKnownNodeNames } from "./peerName";
import type { ActivePluginUi } from "./pluginUi";
import { useQueries, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import {
  ApiError,
  api,
  onAdminSessionLost,
  listDeployments,
  listRemoteModelDownloads,
  setAdminAccessToken,
  setConnectionKey,
} from "./api";

/**
 * Administrative password written on first access (`auth::DEFAULT_ADMIN_PASSWORD`
 * on the node). It is not a secret: while it is in force, `/api/access` says
 * `default_password` and the interface enters without asking for it and asks for a change.
 */
export const DEFAULT_ADMIN_PASSWORD = "admin";
import { modelDownloadJobs, modelDownloadPollInterval } from "./modelProvider";
import { fetchPublicPlugin, fetchPublicPluginCatalog, type PublicPluginCatalogQuery } from "./pluginCatalog";
import { jobsPollInterval, offersPollInterval } from "./polling";
import { isConnecting } from "./connection";
import { isDemoUser, isUserSession } from "./session";
import type {
  LanDiscoveryView,
  ConnectionStatus,
  LocalCaStatus,
  SidecarLink,
  ChatCapabilities,
  AdminNode,
  AdminAccessInfo,
  AdminAccessStatus,
  AdminAuthorityView,
  ApiKey,
  CacheTypesResponse,
  CatalogResponse,
  ChatTelemetryNetwork,
  ClusterView,
  ClusterLogResponse,
  InferenceHeadsResponse,
  Job,
  NodeInfo,
  NetworkInfoView,
  NetworkChatRoom,
  NetworkChatSnapshot,
  NetworkOffer,
  PathsResponse,
  ImageDeployment,
  PeerCatalog,
  PeerRuntime,
  TransferJob,
  WindowsFirewallStatus,
  PluginStatus,
  GithubRepository,
  DevelopmentPluginSources,
  PomCoreUpdateStatus,
  LanNetwork,
  DiscoveryView,
} from "./types";
import { formatMessage, getActiveLocale } from "../i18n/locales";

/**
 * Answer `fallback` instead of failing when the node does not know the route.
 *
 * A node built before this panel existed has no `/api/ui/jobs` and no
 * `/api/ui/requests`. That is a node missing a feature, not an error worth
 * putting on screen: the notification menu simply has nothing to list.
 */
async function optional<T>(promise: Promise<T>, fallback: T): Promise<T> {
  try {
    return await promise;
  } catch (e) {
    if (e instanceof ApiError && e.status === 404) return fallback;
    throw e;
  }
}

export const keys = {
  node: ["node"] as const,
  connection: ["connection"] as const,
  nodeNames: ["node-names"] as const,
  localCa: ["tls", "ca"] as const,
  adminAccess: ["admin-access"] as const,
  adminSurface: ["admin-surface"] as const,
  adminAccessInfo: ["admin-access-info"] as const,
  cluster: ["cluster"] as const,
  chatCapabilities: ["chat-capabilities"] as const,
  models: ["models"] as const,
  clusterModels: ["cluster-models"] as const,
  imageDeployments: ["image-deployments"] as const,
  sidecarLinks: ["model-sidecar-links"] as const,
  paths: ["paths"] as const,
  cacheTypes: ["cache-types"] as const,
  jobs: ["jobs"] as const,
  transfers: ["transfers"] as const,
  offers: ["offers"] as const,
  adminAuthority: ["admin-authority"] as const,
  networkInfo: ["network-info"] as const,
  windowsFirewall: ["windows-firewall"] as const,
  networkChat: ["network-chat"] as const,
  adminNodes: ["admin-nodes"] as const,
  apiKeys: ["api-keys"] as const,
  plugins: ["plugins"] as const,
  githubRepositories: ["github-repositories"] as const,
  developmentPluginSources: ["development-plugin-sources"] as const,
  publicPluginCatalog: ["public-plugin-catalog"] as const,
  pomCoreUpdate: ["pom-core-update"] as const,
  myQuota: ["quota", "mine"] as const,
  memberships: ["memberships"] as const,
  joinedNetwork: (id: string) => ["memberships", "network", id] as const,
  networkJournal: ["networkJournal"] as const,
  networkNotices: ["networkNotices"] as const,
  peerRuntime: (nodeId: string) => ["peer-runtime", nodeId] as const,
  chatTelemetry: (executionId: string | undefined, nodeIds: string[]) => ["chat-telemetry", executionId ?? "idle", ...nodeIds] as const,
  networkRtt: (nodeIds: string[]) => ["network-rtt", ...nodeIds] as const,
  inferenceHeads: (model: string) => ["inference-heads", model] as const,
  openaiModels: ["openai-models"] as const,
  deployments: ["deployments"] as const,
  pluginUi: ["plugin-ui"] as const,
  chatAgents: ["chat-agents"] as const,
  clusterLogs: (deployId: string | undefined) => ["cluster-logs", deployId ?? "all"] as const,
  clusterConsole: (deployId: string | undefined) => ["cluster-console", deployId ?? "all"] as const,
  remoteModels: (query: string, ggufOnly: boolean, page: number) =>
    ["remote-models", query, ggufOnly, page] as const,
  remoteModelDetails: (repoId: string, revision: string | undefined) =>
    ["remote-model-details", repoId, revision ?? "default"] as const,
  remoteModelStorage: ["remote-model-storage"] as const,
  remoteModelProviderStatus: ["remote-model-provider-status"] as const,
  huggingFaceTokenConfig: ["hugging-face-token-config"] as const,
};

export type AdminSurfaceState = "available" | "requires-password" | "local-only";

/**
 * One probe decides which shell is safe to render. A valid server session
 * makes `/api/ui/node` succeed after a reload, so the password gate does not
 * return merely because React state was recreated by F5.
 */
export function useAdminSurface() {
  const client = useQueryClient();
  /*
   * The probe decides which shell is safe to draw and runs once per
   * load (`staleTime: Infinity`). But the administrative session lives
   * in the node's memory: a restart, or the 8 h of validity, drops it with the tab
   * open. Without redoing the probe, each screen started printing the raw
   * "missing administrative access password" in place of its content, and the
   * operator had no way back to the gate other than reloading by
   * hand.
   */
  useEffect(
    () =>
      onAdminSessionLost(() => {
        // Only a tab that believed it had a session probes again. The probe itself
        // answers 401 while there is no session, and that 401 also signals
        // "session lost": without this filter each answer asked for another probe,
        // thousands per minute, and the gate remounted nonstop.
        if (client.getQueryData(keys.adminSurface) !== "available") return;
        if (client.isFetching({ queryKey: keys.adminSurface }) > 0) return;
        void client.invalidateQueries({ queryKey: keys.adminSurface });
      }),
    [client],
  );
  return useQuery<AdminSurfaceState>({
    queryKey: keys.adminSurface,
    queryFn: async () => {
      try {
        await api.get<unknown>("/api/ui/node", { auth: false });
        return "available";
      } catch (error) {
        // A demonstration visitor waiting for a seat holds a session: the node
        // answers 423 (`demo_queue`) to everything but the queue itself, and
        // the shell draws the queue past the gate.
        if (error instanceof ApiError && error.status === 423) return "available";
        let access: AdminAccessStatus | null = null;
        try {
          access = await api.get<AdminAccessStatus>("/api/access", { auth: false });
        } catch {
          // A transient policy read must not expose a guessed UI state.
        }
        if (error instanceof ApiError && error.status === 403 && access?.admin_exposure === "localhost") {
          return "local-only";
        }
        // While the password is the first-access default, the gate does not
        // ask for it: the tab enters with it and the notice asks for the change.
        if (access?.default_password) {
          setAdminAccessToken(DEFAULT_ADMIN_PASSWORD);
          try {
            await api.get<unknown>("/api/ui/node", { auth: false });
            return "available";
          } catch {
            setAdminAccessToken("");
          }
        }
        return "requires-password";
      }
    },
    retry: false,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
}

function inactivePlugin(code: string): PluginStatus {
  return {
    code,
    active: false,
    development_install: false,
    state: "needs_activation",
    features: [],
    manage_url: "https://pieceofmind.cloud/plugins/",
    plugin_version: null,
    lease_expires_at: null,
    license_expires_at: null,
    activation_count: null,
    max_activations: null,
    licensed_plugins: [],
    plugin_usage: [],
    activation_candidates: [],
    installed_at: null,
    update_checked_at: null,
    available_update: null,
  };
}

/**
 * The whole plugin catalog, active or not - what the Plugins screen lists.
 * A missing endpoint (older node) is treated as an empty catalog, fail-closed.
 */
export function usePlugins() {
  return useQuery<PluginStatus[]>({
    queryKey: keys.plugins,
    // A signed-in person reaches the installed list only on a demonstration
    // node, read-only (`user_may_call`).
    enabled: !isUserSession() || isDemoUser(),
    queryFn: () => optional(api.get<PluginStatus[]>("/api/ui/plugins"), []),
    retry: false,
    refetchInterval: 30_000,
  });
}

/** Repository registrations are local to this POM node, never read from the license catalog. */
export function useGithubRepositories() {
  return useQuery<GithubRepository[]>({
    queryKey: keys.githubRepositories,
    queryFn: () => optional(api.get<GithubRepository[]>("/api/ui/plugins/github-repositories"), []),
    retry: false,
    refetchInterval: 60_000,
  });
}

/** Local mounted plugin sources are queried only by the development admin view. */
export function useDevelopmentPluginSources(enabled: boolean) {
  return useQuery<DevelopmentPluginSources>({
    queryKey: keys.developmentPluginSources,
    queryFn: () => api.get<DevelopmentPluginSources>("/api/ui/plugins/dev-sources"),
    enabled,
    retry: false,
    refetchInterval: 60_000,
  });
}

/**
 * Public store metadata is fetched directly without node credentials or cookies.
 * Without a query it is the whole catalog; with one, the license server searches
 * and pages it, and the previous page stays on screen while the next one loads.
 */
export function usePublicPluginCatalog(query?: PublicPluginCatalogQuery) {
  return useQuery({
    queryKey: query ? [...keys.publicPluginCatalog, query] : keys.publicPluginCatalog,
    queryFn: ({ signal }) => fetchPublicPluginCatalog(signal, query),
    retry: false,
    staleTime: 60_000,
    refetchInterval: 60_000,
    placeholderData: query ? (previous) => previous : undefined,
  });
}

/** One public store entry by plugin code (null when the store does not list it). */
export function usePublicPlugin(code: string) {
  return useQuery({
    queryKey: [...keys.publicPluginCatalog, "entry", code],
    queryFn: ({ signal }) => fetchPublicPlugin(code, signal),
    retry: false,
    staleTime: 60_000,
  });
}

/**
 * UI manifests of the active plugins (`pom-plugin-ui/v1`). An older node, an
 * inactive plugin or a failed request all mean "no plugin UI": the POM keeps
 * showing only its advertising fallbacks.
 */
export function usePluginUi() {
  return useQuery<{ plugins: ActivePluginUi[] }>({
    queryKey: keys.pluginUi,
    queryFn: () => optional(api.get<{ plugins: ActivePluginUi[] }>("/api/ui/plugins/ui", { auth: false }), { plugins: [] }),
    retry: false,
    refetchInterval: 30_000,
  });
}

/**
 * The `"logs"` plugin's status specifically (Request Logs/Statistics).
 * Built on `usePlugins()` so callers gating those two screens do not need to
 * know about the rest of the catalog.
 */
export function useEnterpriseStatus() {
  const query = usePlugins();
  const status = query.data?.find((plugin) => plugin.code === "logs") ?? inactivePlugin("logs");

  return { ...query, data: status };
}

/**
 * The `pom` binary's own update status - never mixed with plugin updates
 * (see the header of `crates/node/src/pom_core_update.rs`).
 */
export function usePomCoreUpdateStatus() {
  return useQuery<PomCoreUpdateStatus>({
    queryKey: keys.pomCoreUpdate,
    enabled: !isUserSession(),
    queryFn: () =>
      optional(api.get<PomCoreUpdateStatus>("/api/ui/pom-update/status", { auth: false }), {
        core_update: null,
      }),
    retry: false,
    refetchInterval: 30_000,
  });
}

/** Public metadata needed before the app knows whether to show the password gate. */
export function useAdminAccess() {
  return useQuery({
    queryKey: keys.adminAccess,
    queryFn: () => api.get<AdminAccessStatus>("/api/access", { auth: false }),
    retry: false,
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
}

/** Authenticated administrative state, including only password presence for settings. */
export function useAdminAccessInfo() {
  return useQuery({
    queryKey: keys.adminAccessInfo,
    queryFn: () => api.get<AdminAccessInfo>("/api/ui/access", { auth: false }),
    retry: false,
    staleTime: 10_000,
  });
}

/**
 * This node's token budget (`GET /api/ui/quota`), shared by the Usage screen
 * and the menu: `available: false` means no reachable machine runs the logs
 * plugin; `pending` means one that runs it has not answered yet, so the answer
 * is asked again soon instead of reading as "no budget".
 */
export function useMyQuota<T extends { available: boolean; pending?: boolean }>(enabled = true) {
  return useQuery<T>({
    queryKey: keys.myQuota,
    queryFn: () => api.get<T>("/api/ui/quota"),
    enabled,
    refetchInterval: (query) => (query.state.data?.pending ? 3_000 : 30_000),
  });
}

/**
 * This node's way into its network. Polled fast while it is still getting
 * there, so the screens follow each step, and slowly once it arrived.
 */
export function useConnection() {
  return useQuery({
    queryKey: keys.connection,
    enabled: !isUserSession(),
    queryFn: () => api.get<ConnectionStatus>("/api/ui/connection"),
    refetchInterval: (query) => (isConnecting(query.state.data) ? 2_000 : 15_000),
  });
}

/**
 * The node's book of machine names (`GET /api/ui/node-names`), handed to
 * `lib/peerName.ts` so every screen names a machine that left by its last
 * name. Mounted once in the shell.
 */
export function useNodeNames(enabled = true) {
  const query = useQuery({
    queryKey: keys.nodeNames,
    enabled: enabled && !isUserSession(),
    queryFn: () => api.get<{ names: Record<string, string> }>("/api/ui/node-names"),
    refetchInterval: 60_000,
    staleTime: 30_000,
  });
  setKnownNodeNames(query.data?.names);
  return query;
}

export function useNode(enabled = true) {
  return useQuery({
    queryKey: keys.node,
    queryFn: async () => {
      const node = await api.get<NodeInfo>("/api/ui/node", { auth: false });
      // The key travels with the node's own description; picking it up here is
      // what lets every authenticated call below just work.
      if (node.connection_key) setConnectionKey(node.connection_key);
      return node;
    },
    enabled,
    refetchInterval: 4000,
  });
}

/**
 * A member's views of a network (its models, the deployments it is shown, the
 * cluster) come from its admins' feed; `NodeInfo.view_revision` moves when a
 * frame changed one of them. Reloading them then makes an admin's saved
 * setting show here in seconds instead of at each view's own poll.
 */
export function useViewRevisionRefresh(enabled = true) {
  const client = useQueryClient();
  const node = useNode(enabled);
  const revision = node.data?.view_revision;
  const seen = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (revision == null) return;
    const before = seen.current;
    seen.current = revision;
    if (before == null || before === revision) return;
    for (const queryKey of [keys.openaiModels, ["network-deployments"], keys.cluster, keys.chatCapabilities]) {
      void client.invalidateQueries({ queryKey });
    }
  }, [client, revision]);
}

export function useCluster() {
  // In a network scope (another network's Dashboard) the key and the read carry its id.
  const network = useNetworkScope();
  return useQuery({
    queryKey: network ? [...keys.cluster, network] : keys.cluster,
    queryFn: () => api.getConditional<ClusterView>("/api/ui/cluster", { auth: false, network }),
    refetchInterval: 5000,
  });
}

/**
 * Shared network-chat snapshot for the chat page and its navigation badge.
 * Keeping one query source means a message received off the chat screen is
 * visible to the menu without mounting the chat route.
 */
export function useNetworkChat(room: NetworkChatRoom = "network", enabled = true, networkId: string | null = null) {
  return useQuery({
    enabled: enabled && !isUserSession(),
    // The main room keeps the bare key: the menu's unread counter and the
    // plugin bridge share that cache entry. A membership's Chat (plan task
    // 6.3) is keyed by its network and has the main room only.
    queryKey: networkId
      ? [...keys.networkChat, "membership", networkId]
      : room === "network" ? keys.networkChat : [...keys.networkChat, room],
    queryFn: () => api.get<NetworkChatSnapshot>(
      networkId
        ? `/api/ui/network-chat?network_id=${encodeURIComponent(networkId)}`
        : room === "network" ? "/api/ui/network-chat" : `/api/ui/network-chat?room=${room}`,
    ),
    refetchInterval: 1200,
    retry: false,
  });
}

const unavailableChatCapabilities: ChatCapabilities = {
  active_model: "",
  vision: "unavailable",
  coverage: "unavailable",
  thinking: "unavailable",
  rag: "unavailable",
};

/**
 * A refusal is not an empty cluster. The endpoint deliberately returns only
 * aggregate Chat facts, but an older node or a policy boundary can still deny
 * it. Keep that uncertainty explicit so the composer never invents a missing
 * model or missing vision support.
 */
/**
 * What the Chat can do with `model` (vision, thinking, coverage). Without a
 * model the node answers for the one the network serves, never only for the
 * one it loads itself: a coordinating node loads none.
 */
export function useChatCapabilities(model = "") {
  return useQuery({
    queryKey: [...keys.chatCapabilities, model],
    queryFn: () =>
      api
        .getConditional<ChatCapabilities>(
          model ? `/api/ui/chat/capabilities?model=${encodeURIComponent(model)}` : "/api/ui/chat/capabilities",
          { auth: false },
        )
        .catch(() => unavailableChatCapabilities),
    refetchInterval: 5000,
    staleTime: 2000,
  });
}

/**
 * How a machine loaded the model, fetched only with the card open.
 *
 * `enabled` is the point: this comes from the peer's `/health`, and asking per
 * peer on every Panel cycle would be a fan of calls for a screen that is almost
 * always closed. An old node without the route returns 404, and then the section
 * disappears instead of becoming an error - same criterion as the `optional` above.
 */
export function usePeerRuntime(nodeId: string, enabled: boolean) {
  const network = useNetworkScope();
  return useQuery({
    queryKey: network ? [...keys.peerRuntime(nodeId), network] : keys.peerRuntime(nodeId),
    queryFn: () =>
      optional(
        api.get<PeerRuntime>(`/api/ui/peer/${encodeURIComponent(nodeId)}/runtime`, {
          auth: false,
          network,
        }),
        { loaded: false, reason: formatMessage(getActiveLocale(), "peer.routeUnavailable") } as PeerRuntime,
      ),
    enabled,
    refetchInterval: 15_000,
    staleTime: 10_000,
  });
}

/** Health snapshot of the peers that have just taken part in an execution. */
export function usePeerRuntimes(nodeIds: string[], enabled: boolean, executionId?: string) {
  return useQueries({
    queries: nodeIds.map((nodeId) => ({
      queryKey: ["peer-runtime-snapshot", executionId ?? "idle", nodeId] as const,
      queryFn: () =>
        optional(
          api.get<PeerRuntime>(`/api/ui/peer/${encodeURIComponent(nodeId)}/runtime`, {
            auth: false,
          }),
          { loaded: false, reason: formatMessage(getActiveLocale(), "peer.routeUnavailable") } as PeerRuntime,
        ),
      enabled,
      retry: false,
      staleTime: 10_000,
    })),
  });
}

/** Directional RTT of the execution's edges, queried only after the stream. */
export function useChatTelemetryNetwork(nodeIds: string[], enabled: boolean, executionId?: string) {
  return useQuery({
    queryKey: keys.chatTelemetry(executionId, nodeIds),
    queryFn: () =>
      api.post<ChatTelemetryNetwork>("/api/ui/chat/telemetry", {
        node_ids: nodeIds,
        execution_id: executionId,
      }),
    enabled: enabled && nodeIds.length > 1,
    retry: false,
    staleTime: Infinity,
  });
}

/** Last RTT observed on the inference edges, for the Panel's map. */
/**
 * `enabled` is false on another network's Dashboard: the route takes the
 * connection key, which a scoped read does not carry (`lib/api.ts`), so it
 * would only answer 401.
 */
export function useNetworkRtt(nodeIds: string[], enabled: boolean) {
  const network = useNetworkScope();
  return useQuery({
    queryKey: network ? [...keys.networkRtt(nodeIds), network] : keys.networkRtt(nodeIds),
    queryFn: () =>
      api.post<ChatTelemetryNetwork>("/api/ui/chat/telemetry", { node_ids: nodeIds }, { network }),
    // A whole-model deployment can have one head and no graph edge. The
    // endpoint still needs to enumerate that route and its return RTT.
    enabled,
    retry: false,
    refetchInterval: 15000,
    staleTime: 10000,
  });
}

/** Heads of the model this infer node can choose, without opening the whole network. */
export function useInferenceHeads(model: string, enabled: boolean) {
  return useQuery({
    queryKey: keys.inferenceHeads(model),
    queryFn: () =>
      api.get<InferenceHeadsResponse>(
        `/api/ui/infer/heads?model=${encodeURIComponent(model)}`,
      ),
    enabled: enabled && Boolean(model),
    retry: false,
    refetchInterval: 15_000,
    staleTime: 5_000,
  });
}

export function useLocalCatalog(enabled = true) {
  return useQuery({
    enabled,
    queryKey: keys.models,
    queryFn: () => api.get<CatalogResponse>("/api/ui/models", { auth: false }),
    // A fast inventory is useful immediately, but keep asking while the node
    // is enriching GGUF headers so screens do not wait for the normal 30 s
    // catalog cadence.
    refetchInterval: (query) => {
      const data = query.state.data as CatalogResponse | undefined;
      return data?.metadata_complete === false ? 2_000 : 30_000;
    },
    staleTime: 15_000,
  });
}

/** Which projector and MTP draft belong to each model (kept on the principal). */
export function useSidecarLinks(enabled = true) {
  const network = useNetworkScope();
  return useQuery({
    queryKey: network ? [...keys.sidecarLinks, network] : keys.sidecarLinks,
    queryFn: () =>
      api.get<{ links: SidecarLink[]; stale: boolean }>("/api/ui/model-sidecar-links", { network }),
    enabled,
    staleTime: 15_000,
  });
}

/** The image models this node deployed by component, with each one's status. */
export function useImageDeployments(enabled = true) {
  const network = useNetworkScope();
  return useQuery({
    queryKey: network ? [...keys.imageDeployments, network] : keys.imageDeployments,
    // A demonstration visitor sees what the network serves, read-only.
    // Another network's Dashboard turns it off: the route takes the connection
    // key, which a scoped read does not carry (`lib/api.ts`).
    enabled: enabled && (!isUserSession() || isDemoUser()),
    queryFn: () => api.get<{ deployments: ImageDeployment[] }>("/api/ui/image-deployments", { network }),
    refetchInterval: 10_000,
  });
}

export function useClusterCatalog(enabled = true) {
  const network = useNetworkScope();
  return useQuery({
    queryKey: network ? [...keys.clusterModels, network] : keys.clusterModels,
    queryFn: () =>
      api.get<{ peers: PeerCatalog[] }>("/api/ui/cluster/models", { auth: false, network }),
    enabled,
    // Each peer publishes independently. Poll faster until every successful
    // peer reports complete metadata, then return to the quiet cadence.
    refetchInterval: (query) => {
      const data = query.state.data as { peers?: PeerCatalog[] } | undefined;
      return data?.peers?.some((peer) => peer.metadata_complete === false)
        ? 2_000
        : 60_000;
    },
    staleTime: 30_000,
  });
}

export function usePaths() {
  return useQuery({
    queryKey: keys.paths,
    queryFn: () => api.get<PathsResponse>("/api/ui/paths", { auth: false }),
    staleTime: 30_000,
  });
}

export function useCacheTypes() {
  return useQuery({
    queryKey: keys.cacheTypes,
    queryFn: () => api.get<CacheTypesResponse>("/api/ui/cache-types", { auth: false }),
    staleTime: 30_000,
  });
}

/**
 * Slicing and apply runs still in flight.
 *
 * This is the reason the notification menu survives a reload: the work lives on
 * the node, and the browser only asks what is running.
 */
/**
 * Slicing, deploy and apply jobs of this machine. `enabled` is false on a
 * `visitor`: it runs none, and its node refuses `/api/ui/jobs`.
 */
export function useJobs(enabled = true) {
  return useQuery({
    queryKey: keys.jobs,
    // A signed-in person (a demonstration visitor) runs no jobs: the node refuses the route.
    enabled: enabled && !isUserSession(),
    queryFn: () =>
      optional(
        api.getConditional<{ jobs: Job[] }>("/api/ui/jobs", { auth: false }),
        { jobs: [] },
      ),
    refetchInterval: (query) => jobsPollInterval(query.state.data),
  });
}

/**
 * The cluster's deployments.
 *
 * A longer interval than the panel's: the list changes when someone deploys or
 * undeploys, not on every heartbeat, and each call here is a fan-out from the
 * node to all the peers.
 */
/** `enabled` is false on another network's Dashboard, for the reason of `useImageDeployments`. */
export function useDeployments(enabled = true) {
  const network = useNetworkScope();
  return useQuery({
    queryKey: network ? [...keys.deployments, network] : keys.deployments,
    enabled,
    queryFn: () => optional(listDeployments(network), { node_id: "", deployments: [] }),
    refetchInterval: 10000,
  });
}

/** Process logs in arrival order at the local replica. */
/** The cluster's process log, kept by the logs plugin; idle while it is not active here. */
export function useClusterLogs(deployId?: string, enabled = true) {
  const query = new URLSearchParams();
  if (deployId) query.set("deploy_id", deployId);
  const suffix = query.toString();
  return useQuery<ClusterLogResponse>({
    queryKey: keys.clusterLogs(deployId),
    queryFn: () =>
      api.get<ClusterLogResponse>(`/api/ui/cluster-logs${suffix ? `?${suffix}` : ""}`),
    enabled,
    refetchInterval: enabled ? 1000 : false,
  });
}

/**
 * The cluster console: the last lines the admin received, kept by the core
 * with no plugin (`GET /api/ui/cluster-console`). The plugin's history is
 * `useClusterLogs`.
 */
export function useClusterConsole(deployId?: string, enabled = true) {
  const query = new URLSearchParams();
  if (deployId) query.set("deploy_id", deployId);
  const suffix = query.toString();
  return useQuery<ClusterLogResponse>({
    queryKey: keys.clusterConsole(deployId),
    queryFn: () =>
      api.get<ClusterLogResponse>(`/api/ui/cluster-console${suffix ? `?${suffix}` : ""}`),
    enabled,
    refetchInterval: enabled ? 1000 : false,
  });
}

/** One log source of one machine (`GET /api/ui/logs/read`). */
export interface LogSourceRead {
  source: string;
  name?: string;
  /** The engine or service runs now. */
  running?: boolean;
  /** The lines are what the previous process left before it went down. */
  previous_run?: boolean;
  /** An on-demand engine whose process is stopped. */
  stopped?: boolean;
  /** Plain lines, or records (`discovery`: `{source, time, level, text}`). */
  lines: (string | { source?: string; time?: string; level?: string; text: string })[];
  /** An inference engine's facts, from its own status; `null` when it serves nothing. */
  engine?: {
    state?: string | null;
    model?: string | null;
    n_ctx?: number | null;
    in_flight?: number | null;
    runtime?: string | null;
  } | null;
}

/**
 * How a machine is found and finds others (`GET /api/ui/discovery`): this
 * one's, or another's (`nodeId`) read through this node, admins only.
 */
export function useDiscovery(nodeId: string | undefined, enabled = true) {
  const query = nodeId ? `?node_id=${encodeURIComponent(nodeId)}` : "";
  return useQuery<DiscoveryView>({
    queryKey: ["discovery", nodeId ?? "self"],
    queryFn: () => api.get<DiscoveryView>(`/api/ui/discovery${query}`),
    enabled,
    refetchInterval: enabled ? 5000 : false,
  });
}

/**
 * A log source of a machine: `llama.cpp`, or a plugin's service. Another
 * machine's (`nodeId`) is read through this node, which forwards it signed;
 * only an admin may.
 */
export function useLogSource(source: string, nodeId: string | undefined, enabled = true) {
  const query = new URLSearchParams({ source });
  if (nodeId) query.set("node_id", nodeId);
  return useQuery<LogSourceRead>({
    queryKey: ["log-source", source, nodeId ?? "self"],
    queryFn: () => api.get<LogSourceRead>(`/api/ui/logs/read?${query.toString()}`),
    enabled,
    refetchInterval: enabled ? 2000 : false,
  });
}

/**
 * File transfers of this machine. `enabled` is false on a `visitor`: it holds
 * no model, and its node refuses every `/api/transfer` route.
 */
export function useTransfers(enabled = true) {
  return useQuery({
    queryKey: keys.transfers,
    queryFn: () =>
      optional(api.get<{ jobs: TransferJob[] }>("/api/transfer/jobs"), { jobs: [] }),
    enabled: enabled && !isUserSession(),
    refetchInterval: enabled && !isUserSession() ? 2000 : false,
  });
}

/**
 * Slice offers waiting for an answer.
 *
 * At the same cadence as the transfers, and not slower: an offer is a stalled
 * question waiting for a human, not a progress bar. While the sender hashed the
 * file before offering, this interval was noise (3 min 23 s of MD5 measured on a
 * 4.2 GB slice against 5 s of polling); with the offer going out in milliseconds,
 * what remains of the wait is precisely this.
 */
export function useOffers(enabled = true) {
  return useQuery({
    queryKey: keys.offers,
    enabled: enabled && !isUserSession(),
    queryFn: () =>
      optional(
        api.getConditional<{ offers: NetworkOffer[] }>("/api/transfer/offers"),
        { offers: [] },
      ).then((response) => ({
        offers: response.offers.map((offer) =>
          offer.kind ? offer : { ...offer, kind: "slice" as const },
        ),
      })),
    refetchInterval: (query) => offersPollInterval(query.state.data),
  });
}

/** Authority state is presentation data; mechanism details stay server-side. */
export function useAdminAuthority(enabled = true) {
  return useQuery({
    queryKey: keys.adminAuthority,
    queryFn: () => api.get<AdminAuthorityView>("/api/ui/network/admin-authority"),
    enabled,
    refetchInterval: 8000,
  });
}

/**
 * The networks listed on this LAN (`GET /api/ui/lan-networks`). Each read
 * keeps the node browsing the LAN listing for a minute, so the Networks
 * screen polls it only while it is open and the browse stops after it closes.
 */
export function useLanNetworks(enabled = true) {
  return useQuery<LanNetwork[]>({
    queryKey: ["lan-networks"],
    queryFn: async () => (await api.get<{ networks: LanNetwork[] }>("/api/ui/lan-networks")).networks ?? [],
    enabled,
    refetchInterval: 10_000,
    retry: false,
  });
}

export function useNetworkInfo(enabled = true) {
  return useQuery({
    queryKey: keys.networkInfo,
    queryFn: () => api.get<NetworkInfoView>("/api/ui/network/info"),
    enabled,
    refetchInterval: 10_000,
  });
}

export function useWindowsFirewall(enabled = true) {
  return useQuery({
    queryKey: keys.windowsFirewall,
    queryFn: () => api.get<WindowsFirewallStatus>("/api/ui/network/firewall"),
    enabled,
    refetchInterval: 5000,
  });
}

/** What this machine does on the LAN (`GET /api/ui/lan-discovery`), read
 * every 30 s: a pairing window opens and closes while a screen is open. */
export function useLanDiscovery(enabled = true) {
  return useQuery({
    queryKey: ["lan-discovery"],
    queryFn: () => api.get<LanDiscoveryView>("/api/ui/lan-discovery"),
    enabled,
    refetchInterval: 30000,
  });
}

export function useAdminNodes(enabled = true) {
  return useQuery({
    queryKey: keys.adminNodes,
    queryFn: () => api.get<AdminNode[]>("/admin/nodes"),
    enabled,
    refetchInterval: 8000,
  });
}

export function useApiKeys() {
  return useQuery({
    queryKey: keys.apiKeys,
    queryFn: () => api.get<ApiKey[]>("/admin/api-keys"),
  });
}

/** `fast` polls every 3 s, for a screen waiting on a network's first models. */
export function useServableModels(fast = false, enabled = true) {
  return useQuery({
    queryKey: keys.openaiModels,
    enabled,
    queryFn: () =>
      api.get<{
        data: Array<{
          id: string;
          context_length?: number | null;
          max_input_tokens?: number | null;
          max_tokens?: number | null;
          x_pom?: {
            network?: string;
            network_id?: string;
            status?: string;
            engine?: string;
            engines?: string[];
          } | null;
          /** A model of a commercial provider (`model@provider`), sent from this node. */
          pom?: { kind?: string; provider?: string } | null;
        }>;
      }>("/v1/models").then((r) => r.data ?? []),
    staleTime: fast ? 0 : 20_000,
    refetchInterval: fast ? 3_000 : 30_000,
  });
}






/** This machine's local CA and whether this computer trusts it (`webui/https.rs`). */
export function useLocalCa() {
  return useQuery({
    queryKey: keys.localCa,
    queryFn: ({ signal }) => api.get<LocalCaStatus>("/api/ui/tls/ca", { signal }),
    staleTime: 30_000,
    retry: false,
  });
}


export function useModelDownloads() {
  const jobs = useJobs();
  return {
    ...jobs,
    data: modelDownloadJobs(jobs.data?.jobs ?? []),
  };
}

/**
 * The machines, other than this one, that may hold models: every live peer
 * that is not a visitor. Where the admin can start a download.
 */
export function useServingMachines() {
  const cluster = useCluster();
  const machines = (cluster.data?.peers ?? [])
    .filter((peer) => !peer.is_self && peer.node?.profile !== "visitor")
    .map((peer) => ({ nodeId: peer.node_id, name: nodeLabel(peer.node_id, peer.node?.hostname) }));
  const seen = new Set<string>();
  return machines.filter((machine) => !seen.has(machine.nodeId) && seen.add(machine.nodeId));
}

/** Another machine's model downloads, polled faster while one runs. */
export function useMachineDownloads(nodeId: string) {
  const network = useNetworkScope();
  return useQuery({
    queryKey: network ? ["machine-downloads", nodeId, network] : ["machine-downloads", nodeId],
    queryFn: ({ signal }) => listRemoteModelDownloads(nodeId, signal, network).then((answer) => answer.downloads),
    refetchInterval: (query) => modelDownloadPollInterval(query.state.data ?? []),
    retry: false,
  });
}

/** After an action lands, the screens that could have changed refetch at once. */
export function invalidateAfterAction(qc: QueryClient) {
  for (const key of [
    keys.node,
    keys.cluster,
    keys.jobs,
    keys.offers,
    keys.adminAuthority,
    keys.networkInfo,
    keys.windowsFirewall,
    keys.adminNodes,
    keys.models,
    keys.remoteModelProviderStatus,
    keys.huggingFaceTokenConfig,
  ]) {
    void qc.invalidateQueries({ queryKey: key });
  }
}

export function useInvalidate() {
  const qc = useQueryClient();
  return () => invalidateAfterAction(qc);
}

/**
 * The ACP agents this machine's plugins serve, for the Chat
 * (`GET /api/ui/chat/agents`). A failed request or an older node means none.
 * Polls faster while `waking` (a chosen agent is starting up).
 */
export function useChatAgents(waking = false) {
  return useQuery<{ agents: import("./types").ChatAgent[] }>({
    queryKey: keys.chatAgents,
    queryFn: () => optional(api.get<{ agents: import("./types").ChatAgent[] }>("/api/ui/chat/agents"), { agents: [] }),
    retry: false,
    refetchInterval: waking ? 2_000 : 15_000,
  });
}

/** A network this machine joined besides its own (`GET /api/ui/memberships`). */
export interface RemoteMembershipView {
  network_id: string;
  name: string;
  label: string;
  role: string;
  state: "connected" | "connecting" | "unreachable";
  /** Machines seen there; `null` for a visitor, who sees only the models. */
  peers: number | null;
  delegated: boolean;
  /** Admitted as a validator there: re-runs sampled work, serves no slice. */
  validator: boolean;
  /** The one network this machine works for (serves its layers). */
  serving: boolean;
  quotas: { disk_bytes?: number };
  inference_port: number | null;
  joined_at: number;
  metered: boolean;
  loaded: string | null;
  credit: { balance_micro: number | null; spent_micro: number };
  earnings_micro: number | null;
  /** The network stamps its answers (visitor verification). */
  attestations?: boolean;
  /** This machine checks that network's answers (visitor only). */
  verify_answers?: boolean;
  /** That network's verification status here; `null` off a visitor. */
  verification_status?: import("../components/VerificationPanel").VerificationStatus | null;
}

export interface MembershipsView {
  own: { network_id: string; name: string; role: string; state: "connected" | "alone"; peers: number };
  remote: RemoteMembershipView[];
  /** The network this machine works for, if any; then the own one serves no model. */
  worker_network_id: string | null;
  /** Memberships a network ended (banned, or a visitor's approval expired), until dismissed. */
  ended?: EndedMembership[];
}

export interface EndedMembership {
  network_id: string;
  name: string;
  reason: "banned" | "expired";
  /** When this node learned it, unix seconds. */
  at: number;
}

/** Dismisses the notice of a membership a network ended. */
export function dismissEndedMembership(networkId: string) {
  return api.del(`/api/ui/memberships/ended/${encodeURIComponent(networkId)}`);
}

/** One entry of a network's timeline (`GET /api/ui/memberships/journal/:id`). */
export interface NetworkJournalEntry {
  id: number;
  /** When it first happened, Unix milliseconds. */
  at_ms: number;
  /** The last time it repeated; equal to `at_ms` when it did not. */
  last_at_ms: number;
  /** How many more times the same entry happened, folded into this one. */
  repeats: number;
  level: "info" | "warn" | "error";
  /** A stable label: `join.admitted`, `standing.granted`, `membership.banned`... */
  kind: string;
  /** Written by the node, in English. */
  summary: string;
  detail: Record<string, unknown> | string | null;
}

/** A network's timeline, newest first; the operator's own view only. */
export function useNetworkJournal(networkId: string | null, enabled = true) {
  return useQuery<{ network_id: string; entries: NetworkJournalEntry[] }>({
    queryKey: [...keys.networkJournal, networkId],
    queryFn: () =>
      api.get<{ network_id: string; entries: NetworkJournalEntry[] }>(
        `/api/ui/memberships/journal/${encodeURIComponent(networkId ?? "")}?limit=500`,
      ),
    enabled: enabled && Boolean(networkId),
    refetchInterval: 15_000,
  });
}

/** A timeline entry the bell shows (`GET /api/ui/memberships/notices`). */
export interface NetworkNotice extends NetworkJournalEntry {
  network_id: string;
  /** The network's name as this machine knows it. */
  network_name: string;
}

/** What the networks' admins changed about this machine's standing there, the last week. */
export function useNetworkNotices(enabled = true) {
  return useQuery<NetworkNotice[]>({
    queryKey: keys.networkNotices,
    queryFn: async () => (await api.get<{ notices: NetworkNotice[] }>("/api/ui/memberships/notices")).notices ?? [],
    enabled,
    refetchInterval: 30_000,
    retry: false,
  });
}

/** The own network and the memberships; the operator's own view only. */
export function useMemberships(enabled = true) {
  return useQuery<MembershipsView>({
    queryKey: keys.memberships,
    queryFn: () => api.get<MembershipsView>("/api/ui/memberships"),
    enabled,
    refetchInterval: 15_000,
  });
}

/** What a joined network's principal published about it and what its rules
 * give this machine's role there (`GET /api/ui/memberships/{id}/network`),
 * read from the settings the principal pushed over the membership feed. */
export interface JoinedNetworkInfo {
  network_id: string;
  name: string;
  organization: string;
  description: string;
  rules: string;
  channels: string;
  listing: "private" | "public";
  admission: "closed" | "ask" | "automatic";
  connections: "direct" | "own_relays" | "any_relay";
  city: string;
  country_name: string;
  role: string;
  validator: boolean;
  sees_all_deployments: boolean;
  may_use_models: boolean;
  chat_open_to_visitors: boolean;
  metering: boolean;
  payments: boolean;
  /** The network stamps its answers so visitors may check them. */
  attestations?: boolean;
}

export function useJoinedNetwork(id: string) {
  return useQuery<JoinedNetworkInfo>({
    queryKey: keys.joinedNetwork(id),
    queryFn: () => api.get<JoinedNetworkInfo>(`/api/ui/memberships/${encodeURIComponent(id)}/network`),
    enabled: id !== "",
    refetchInterval: 30_000,
  });
}
