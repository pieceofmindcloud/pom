import { splitVisitors } from "../lib/visitors";
import clsx from "clsx";
import { motion } from "framer-motion";
import {
  LayoutGrid,
  MemoryStick,
  PanelRightClose,
  Plus,
  Route as RouteIcon,
  Zap,
} from "lucide-react";
import { useMemo, useState, type ReactNode } from "react";
import { LayerRibbon, PipelineRail } from "../components/PipelineRail";
import { PeerDetailCard } from "../components/PeerDetailCard";
import { DeploymentInspector } from "../components/DeploymentInspector";
import { DeploymentLogDock } from "../components/DeploymentLogDock";
import { UndeployPipeline } from "../components/UndeployPipeline";
import { AddNodeDialog } from "../components/AddNodeDialog";
import { ModelNetworkCanvas } from "../components/ModelNetworkCanvas";
import { NetworkDeployments, useNetworkDeployments } from "../components/NetworkDeployments";
import { ImageAddReplicaButton, ImagePipelineMap, ImageUndeploy } from "../components/ImagePipelineMap";
import { AudioUndeployButton, useAudioDeployments } from "../components/AudioDeployStudio";
import { AudioPipelineMap, audioModelId, deployIdOfAudioModel } from "../components/AudioPipelineMap";
import { canvasModelIds } from "../lib/networkGraph";
import { withDeploymentParts } from "../lib/deploymentParts";
import { deployIdOfImageModel, imageModelId } from "../lib/imagePipeline";
import { Button, Empty, ErrorState, Footnote, Panel, Skeleton } from "../components/ui";
import { canSeePeerDetails } from "../lib/access";
import { engineOfParams, inferenceServiceCatalog, inferenceServicesOf } from "../lib/inferenceServices";
import { isServing, layerRange, num, pct, since } from "../lib/format";
import { selectedCanvasModel } from "../lib/networkGraph";
import { networkPeers } from "../lib/networkPeers";
import { useCluster, useDeployments, useImageDeployments, useInvalidate, useJobs, useMemberships, useNetworkRtt, useNode } from "../lib/queries";
import { NetworkScopeProvider } from "../lib/networkScope";
import { useSearchParams } from "react-router-dom";
import { useProfile } from "../lib/profile";
import type { PeerView, RuntimeParams } from "../lib/types";
import { machineParamsOf } from "../lib/machineParams";
import { useI18n } from "../i18n/provider";

type View = "minima" | "estendida";

function ViewSwitch({ view, onChange }: { view: View; onChange: (v: View) => void }) {
  const { t } = useI18n();
  const options: Array<{ id: View; label: string; icon: typeof RouteIcon }> = [
    { id: "minima", label: t("dashboard.flow"), icon: RouteIcon },
    { id: "estendida", label: t("dashboard.details"), icon: LayoutGrid },
  ];
  return (
    <div className="flex items-center gap-1 rounded-lg border border-line bg-raised p-1">
      {options.map((o) => {
        const active = view === o.id;
        const Icon = o.icon;
        return (
          <button
            key={o.id}
            onClick={() => onChange(o.id)}
            aria-pressed={active}
            className={clsx(
              "relative flex h-7 items-center gap-1.5 rounded-md px-2.5 text-[0.8rem] font-medium",
              "transition-colors duration-150",
              active ? "text-fg" : "text-muted hover:text-fg",
            )}
          >
            {active && (
              <motion.span
                layoutId="view-switch"
                className="absolute inset-0 rounded-md bg-surface shadow-panel ring-1 ring-inset ring-line"
                transition={{ type: "spring", stiffness: 520, damping: 40 }}
              />
            )}
            <Icon className="relative h-3.5 w-3.5" />
            <span className="relative">{o.label}</span>
          </button>
        );
      })}
    </div>
  );
}

function ClusterStat({
  label,
  value,
  detail,
  progress,
  tone = "neutral",
}: {
  label: string;
  value: string;
  detail?: string;
  progress?: number | null;
  tone?: "neutral" | "aqua" | "amber" | "rose" | "iris";
}) {
  const color = {
    neutral: "text-fg",
    aqua: "text-aqua",
    amber: "text-amber",
    rose: "text-rose",
    iris: "text-iris",
  }[tone];
  return (
    // Two short lines - the label, then the value with its detail beside it -
    // so the bar takes as little height as it can from the deployment map.
    <div className="relative min-w-0 px-3 py-1">
      <div className="eyebrow text-[0.6rem] leading-none">{label}</div>
      <div className="mt-1 flex min-w-0 items-baseline gap-2">
        <span className={clsx("max-w-full shrink-0 truncate font-display text-[0.95rem] font-bold leading-tight tracking-tight", color)} title={value}>
          {value}
        </span>
        {detail && <span className="min-w-0 truncate text-[0.7rem] text-muted" title={detail}>{detail}</span>}
      </div>
      {progress != null && (
        <div className="absolute inset-x-3 bottom-0.5 h-0.5 overflow-hidden rounded-full bg-line" aria-label={`${label}: ${value}`}>
          <div className={clsx("h-full rounded-full", tone === "amber" ? "bg-amber" : "bg-aqua")} style={{ width: `${Math.max(0, Math.min(100, progress))}%` }} />
        </div>
      )}
    </div>
  );
}

/** The label of one of the two card groups of the Details tab. */
function GroupHeading({
  id,
  title,
  detail,
  count,
}: {
  id: string;
  title: string;
  detail?: string;
  count: number;
}) {
  return (
    <div className="mb-3 flex flex-wrap items-baseline gap-x-3 gap-y-1">
      <h2 id={id} className="font-display text-sm font-semibold text-fg">
        {title}
      </h2>
      <span className="font-mono text-xs text-faint">{num(count)}</span>
      {detail && <p className="min-w-0 flex-1 text-xs text-muted">{detail}</p>}
    </div>
  );
}

/** Ranges of the *other* machines of the pipeline, which is what `RemoveNode` compares. */
function otherRangesFor(pipeline: PeerView[], peer: PeerView): [number, number][] {
  return pipeline
    .filter((o) => o.node_id !== peer.node_id)
    .map((o) => [o.start_layer, o.end_layer] as [number, number]);
}

/**
 * The Dashboard, of the own network or - for a machine that joined others - of
 * one of them: a picker above it chooses, kept in `?network=`. Another
 * network's Dashboard reads that network's cluster through the network header
 * (`lib/networkScope.tsx`) and is read-only: the deploy controls are the own
 * network's admin's.
 */
export function Dashboard() {
  const { t } = useI18n();
  const [params, setParams] = useSearchParams();
  const memberships = useMemberships();
  const remote = memberships.data?.remote ?? [];
  const asked = params.get("network");
  const network = asked && remote.some((m) => m.network_id === asked) ? asked : null;
  const pick = (next: string) => {
    const copy = new URLSearchParams(params);
    if (next) copy.set("network", next);
    else copy.delete("network");
    setParams(copy, { replace: true });
  };
  // Below the stats bar, not at the screen's top edge: in a dock window the
  // title bar slides over the top 28px on hover (`pieces/windows.tsx`) and
  // took the pointer from a picker drawn there.
  const picker = remote.length > 0 ? (
    <div data-testid="dashboard-network-picker" className="flex shrink-0 flex-wrap items-center gap-2 border-b border-line bg-surface/80 px-3 py-1.5 text-xs text-muted">
      <span className="eyebrow">{t("dashboard.networkPicker")}</span>
      <div role="group" aria-label={t("dashboard.networkPicker")} className="flex flex-wrap gap-1">
        {[{ id: "", label: memberships.data?.own.name || t("dashboard.ownNetwork"), role: null as string | null }, ...remote.map((m) => ({ id: m.network_id, label: m.label || m.name, role: m.role as string | null }))].map((entry) => {
          const on = (network ?? "") === entry.id;
          return (
            <button
              key={entry.id || "own"}
              type="button"
              aria-pressed={on}
              onClick={() => pick(entry.id)}
              className={clsx(
                "rounded-md border px-2.5 py-1 text-[0.72rem] font-medium transition-colors",
                on ? "border-iris/60 bg-iris/15 text-fg" : "border-line bg-raised/60 text-muted hover:border-iris/40 hover:text-fg",
              )}
            >
              {entry.label}
              {entry.role && <span className="ml-1.5 text-faint">{t(`memberships.role.${entry.role}`)}</span>}
            </button>
          );
        })}
      </div>
      {network && <span className="text-faint">{t("dashboard.remoteReadOnly")}</span>}
    </div>
  ) : null;
  return (
    <div className="flex h-full min-h-0 flex-col">
      <NetworkScopeProvider network={network}>
        <DashboardView key={network ?? "own"} remote={network !== null} network={network} picker={picker} />
      </NetworkScopeProvider>
    </div>
  );
}

function DashboardView({ remote, network, picker }: { remote: boolean; network: string | null; picker?: ReactNode }) {
  const { t } = useI18n();
  const [viewOverride, setViewOverride] = useState<View | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [showProperties, setShowProperties] = useState(true);
  // The machine picked on the map: its own configuration shows in the properties panel (null: the version's).
  const [propertiesMachine, setPropertiesMachine] = useState<string | null>(null);
  // The model picked in the Flow's bar. Add and Undeploy act on it, not on the first one.
  const [pickedModel, setPickedModel] = useState<string | null>(null);
  const cluster = useCluster();
  const node = useNode();
  // Another network's Dashboard reads only what a scoped read may: the
  // deployments, image deployments and pipeline timings are its admins'
  // (they take the connection key, which a scoped read does not carry).
  const deployments = useDeployments(!remote);
  const invalidateAll = useInvalidate();
  const { profile } = useProfile();
  // Deploy controls belong to every admin; the cluster log is the principal's.
  // Another network's Dashboard is read-only here: this machine is not its admin.
  const isAdmin = profile === "admin" && !remote;
  // The process log is kept by the logs plugin; without it there is no dock.
  // Without Details only Flow is left, and a single view is not a choice: the
  // selector leaves the screen along with the tab it opened.
  const detailed = canSeePeerDetails(profile) && !remote;

  // Visitors are not part of the cluster: the map, the details, the coverage
  // and the counts are the members'; visitors are counted apart.
  // A member that is not an admin knows only itself; the admin's answer adds
  // the parts of the deployments it opened to this member, so the Flow draws
  // the machines by name (`withDeploymentParts`).
  const deploymentsView = useNetworkDeployments(network, !isAdmin);
  const split = useMemo(() => {
    if (!cluster.data) return null;
    const known = isAdmin ? cluster.data : withDeploymentParts(cluster.data, deploymentsView.data);
    return splitVisitors(known);
  }, [cluster.data, isAdmin, deploymentsView.data]);
  const c = split?.members;
  const visitorCount = split?.visitors.length ?? 0;
  // Two lists: who serves the active model, in pipeline order, and the rest of
  // the network. The Details tab shows both - a connected machine with no slice
  // is exactly the one that shows up nowhere when one only looks at the pipeline.
  const { pipeline: peers, others } = c
    ? networkPeers(c)
    : { pipeline: [] as PeerView[], others: [] as PeerView[] };
  // The model shown on the map, which is the one the toolbar actions and the
  // properties panel are about. With several models live, acting on the active
  // one while another is on screen took down the wrong deployment.
  const group = (c ? selectedCanvasModel(c, pickedModel) : undefined) ?? "";
  // Who serves that model, in layer order; `peers` stays the active pipeline the details tab shows.
  const groupPeers = (c?.peers ?? [])
    .filter((p) => p.model === group && p.total_layers > 0)
    .sort((a, b) => a.start_layer - b.start_layer || a.short_id.localeCompare(b.short_id));
  // Image deployments (text encoder -> diffusion -> VAE) sit beside the LLMs in the map's bar.
  const imageDeployments = useImageDeployments(!remote);
  const images = imageDeployments.data?.deployments ?? [];
  const pickedImageId = deployIdOfImageModel(pickedModel);
  // Audio deployments sit in the same bar, after the image ones; picking one draws its map.
  const audioDeployments = useAudioDeployments(!remote);
  const audios = remote ? [] : audioDeployments.data?.deployments ?? [];
  const pickedAudioId = deployIdOfAudioModel(pickedModel);
  const audioDeployment = audios.find((d) => d.deploy_id === pickedAudioId)
    ?? (!group && images.length === 0 && pickedImageId == null ? audios[0] : undefined);
  const imageDeployment = audioDeployment ? undefined : images.find((d) => d.deploy_id === pickedImageId)
    ?? (!group ? images[0] : undefined);
  const hasActiveModel = Boolean(group) || imageDeployment != null || audioDeployment != null;
  // Every model of the bar, each with its kind: the LLMs, then image, then audio.
  const extraModels = [
    ...images.map((d) => ({ id: imageModelId(d.deploy_id), label: d.name, kind: "image" as const })),
    ...audios.map((d) => ({ id: audioModelId(d.deploy_id), label: d.name, kind: "audio" as const })),
  ];
  // A deploy still copying or loading: the admin may give up on it before any
  // machine announces the model, so Undeploy shows while it runs.
  const jobs = useJobs(isAdmin);
  const startingDeploy = jobs.data?.jobs.find(
    (job) => job.kind === "deploy" && job.state === "running" && job.deploy_id,
  );
  const view: View = viewOverride ?? (hasActiveModel ? "minima" : "estendida");
  const modelDeployments = deployments.data?.deployments.filter(
    (row) => row.deployment.model.label === group,
  ) ?? [];
  // A principal may have old and current copies of the same model in its
  // local history. The API marks the current one explicitly; taking the first
  // row made the properties toggle depend on deploy_id ordering and could
  // leave `activeVersion` empty for an otherwise valid deployment.
  const activeDeployment = modelDeployments.find((row) => row.is_default && row.serving)?.deployment
    ?? modelDeployments.find((row) => row.serving)?.deployment
    ?? modelDeployments.find((row) => row.is_default)?.deployment
    ?? modelDeployments[0]?.deployment;
  const activeVersion = activeDeployment?.versions.find(
    (version) => version.version === activeDeployment.active_version,
  ) ?? activeDeployment?.versions.at(-1);
  // A plugin's engine (Strata, ...) shows its own section, not llama.cpp's numbers.
  const engineCatalog = useMemo(() => inferenceServiceCatalog(cluster.data?.peers), [cluster.data]);
  // A machine picked on the map shows its own configuration in the properties panel; none picked, the version's.
  const propertiesNode = propertiesMachine && activeVersion ? activeVersion.nodes.find((candidate) => candidate.node_id === propertiesMachine) ?? null : null;
  const propertiesParams = activeVersion ? (propertiesNode ? machineParamsOf(propertiesNode, activeVersion) : activeVersion.params) : ({} as RuntimeParams);
  const propertiesEngine = engineOfParams(propertiesParams.inference_service, engineCatalog);
  // A pipeline is built on one engine: a model served by two engines is noticed here (its machines do not link).
  const mixedEngineModels = useMemo(() => {
    const engines = new Map<string, Set<string>>();
    for (const peer of cluster.data?.peers ?? []) {
      if (!peer.model) continue;
      const set = engines.get(peer.model) ?? new Set<string>();
      set.add(peer.engine ?? "llama.cpp");
      engines.set(peer.model, set);
    }
    return [...engines].filter(([, set]) => set.size > 1).map(([model]) => model);
  }, [cluster.data]);
  const activeDeployId =
    activeDeployment?.deploy_id
    ?? groupPeers.find((peer) => peer.node?.config?.deploy_id)?.node?.config?.deploy_id;
  const rttNodeIds = useMemo(() => {
    if (!c) return [];
    return Array.from(new Set(
      [...c.routing_edges, ...c.candidate_edges]
        .flatMap((edge) => [edge.from_node_id, edge.to_node_id]),
    )).sort();
  }, [c]);
  const networkRtt = useNetworkRtt(rttNodeIds, !remote && c != null && Boolean(c.active_model));

  const serving = peers.filter((p) => isServing(p.node?.status.state)).length;
  const inFlightKnown = peers.every((p) => p.load != null);
  const inFlight = inFlightKnown ? peers.reduce((sum, p) => sum + (p.load ?? 0), 0) : null;
  // The machines the undeploy will reach, in pipeline order. The node
  // re-surveys the cluster before acting; this list is only what the
  // confirmation shows, so the operator sees who it is talking about.
  const undeployTargets = groupPeers
    .map((p) => ({
      node_id: p.node_id,
      hostname: p.node?.hostname || p.short_id,
      start_layer: p.start_layer,
      end_layer: p.end_layer,
    }));

  if (cluster.isError) {
    return <div className="flex h-full min-h-0 flex-col pt-8">{picker}<div className="p-6"><ErrorState title={t("dashboard.nodeNoResponse")} error={cluster.error} onRetry={() => void cluster.refetch()} /></div></div>;
  }

  if (cluster.isLoading || !c) {
    return <div className="flex h-full min-h-0 flex-col pt-8">{picker}<div className="grid min-h-0 flex-1 place-items-center p-6"><div className="w-full max-w-xl space-y-4"><Skeleton className="h-16 w-full" /><Skeleton className="h-[32rem] w-full" /></div></div></div>;
  }

  // How many machines the active model depends on and this node could not read.
  const coverageUnconfirmed =
    (c.model_inventory ?? []).find((entry) => entry.model_id === c.active_model)
      ?.unreadable_nodes?.length ?? 0;
  // In another network this machine is described by that network's view of it
  // (its slice there), not by the own network's.
  const selfPeer = c.peers.find((peer) => peer.is_self || peer.node_id === c.self_id)?.node ?? null;
  const localNode = remote ? selfPeer : node.data ?? selfPeer;
  const localModel = localNode?.active_model || localNode?.config?.model_label || null;
  const localConfig = localNode?.config;
  const localSlice = localConfig
    && localConfig.total_layers > 0
    && localConfig.start_layer <= localConfig.end_layer
    ? layerRange(localConfig.start_layer, localConfig.end_layer)
    : null;
  const localSliceValue = localNode == null
    ? t("dashboard.unknown")
    : localSlice ?? t("dashboard.noSlice");
  const localSliceDetail = localNode == null
    ? t("dashboard.localDataUnavailable")
    : localSlice
      ? localModel ?? t("dashboard.localModelUnavailable")
      : localModel
        ? t("dashboard.localSliceUnavailable")
        : t("dashboard.localNoSliceDetail");
  const localModelValue = localNode == null
    ? t("dashboard.unknown")
    : localModel ?? t("dashboard.noModelAssigned");
  const localModelDetail = localNode == null
    ? t("dashboard.localDataUnavailable")
    : localModel
      ? localNode.status.state === "idle"
        ? t("dashboard.localIdle")
        : isServing(localNode.status.state) ? t("dashboard.localServing") : t("dashboard.notServing")
      : t("dashboard.localNoSliceDetail");
  const localLoad = localNode && typeof localNode.load === "number" ? localNode.load : null;

  // No background of its own: the window or the shell tints it over the wallpaper.
  return <div className="flex h-full min-h-0 flex-col">
    <div data-testid="dashboard-toolbar" className="relative z-30 flex shrink-0 flex-wrap items-stretch justify-between gap-2 border-b border-line bg-surface/95 px-3 py-1 shadow-panel backdrop-blur-md">
      {/* One row of stats: the whole width on a phone, with the actions on the
          next line, scrolling sideways rather than stacking into a grid. */}
      <div data-testid="dashboard-stats" className="flex min-w-0 basis-full divide-x divide-line overflow-x-auto overscroll-x-contain rounded-lg border border-line bg-raised/75 md:basis-0 md:flex-1 [&>*]:min-w-[6.5rem] [&>*]:flex-auto">
        {isAdmin ? (
          <>
            {/*
              The coverage comes from what the peers announce in the gossip, not from
              reading each one: a machine whose address died keeps contributing
              layers. The green of "complete" while half the model is unreadable
              is the worst possible state of the screen - that is why amber wins.
            */}
            <ClusterStat label={t("dashboard.coverage")} value={c.total_layers > 0 ? pct((c.covered_layers / c.total_layers) * 100) : "—"} detail={coverageUnconfirmed > 0 ? t("dashboard.coverageUnconfirmed", { count: coverageUnconfirmed }) : c.total_layers > 0 ? t("dashboard.layers", { covered: c.covered_layers, total: c.total_layers }) : t("dashboard.noModelAssigned")} progress={c.total_layers > 0 ? (c.covered_layers / c.total_layers) * 100 : null} tone={c.complete && coverageUnconfirmed === 0 ? "aqua" : "amber"} />
            <ClusterStat label={t("dashboard.machines")} value={num(c.peers.length)} detail={num(serving) + " " + t("dashboard.serving") + (visitorCount > 0 ? " · " + t("dashboard.visitorsApart", { count: visitorCount }) : "")} tone="iris" />
            <ClusterStat label={t("dashboard.model")} value={c.active_model || "—"} detail={c.complete ? t("dashboard.closedPipeline") : t("dashboard.incompletePipeline")} tone={c.complete ? "aqua" : "amber"} />
            <ClusterStat label={t("dashboard.inFlight")} value={inFlight == null ? t("dashboard.unknown") : num(inFlight)} detail={inFlight == null ? t("dashboard.inFlightUnavailable") : t("dashboard.thisNode", { count: num(node.data?.load) })} tone={inFlight == null ? "amber" : inFlight > 0 ? "amber" : "neutral"} />
          </>
        ) : (
          <>
            {/*
              Node and infer profiles own a local fact, not the administrator's
              cluster verdict. A missing local response is explicit; it never
              becomes an empty model, an incomplete pipeline, or load zero.
            */}
            <ClusterStat label={t("dashboard.localSlice")} value={localSliceValue} detail={localSliceDetail} tone={localNode == null ? "amber" : localSlice ? "aqua" : "neutral"} />
            <ClusterStat label={t("dashboard.model")} value={localModelValue} detail={localModelDetail} tone={localNode == null ? "amber" : localModel ? "aqua" : "neutral"} />
            <ClusterStat label={t("dashboard.localLoad")} value={localLoad == null ? t("dashboard.unknown") : num(localLoad)} detail={localLoad == null ? t("dashboard.localDataUnavailable") : t("dashboard.localLoadDetail")} progress={localLoad == null ? null : Math.min(100, (localLoad / 8) * 100)} tone={localLoad == null ? "amber" : localLoad > 0 ? "amber" : "neutral"} />
          </>
        )}
      </div>
      <div className="flex items-center gap-2">
        {/* One Undeploy place for every kind of model: the one on screen. */}
        {isAdmin && audioDeployment?.recorded && <AudioUndeployButton deployment={audioDeployment} />}
        {isAdmin && imageDeployment && (
          <>
            <ImageAddReplicaButton deployment={imageDeployment} />
            <ImageUndeploy deployment={imageDeployment} />
          </>
        )}
        {isAdmin && hasActiveModel && !imageDeployment && !audioDeployment && (
          <>
            <Button size="sm" variant="outline" onClick={() => setAdding(true)}>
              <Plus className="h-3.5 w-3.5" />
              {t("deploy.addNode")}
            </Button>
            {/* Next to "Add node" because they are the same level of decision: one
                adds a machine to the pipeline, the other undoes the whole pipeline. It
                only shows when one is in service - a button that can only refuse is noise. */}
            {undeployTargets.length > 0 && (
              <UndeployPipeline
                group={group}
                deployId={activeDeployId}
                targets={undeployTargets}
                inProgress={startingDeploy != null && startingDeploy.deploy_id === activeDeployId}
              />
            )}
          </>
        )}
        {isAdmin && startingDeploy && !(undeployTargets.length > 0 && startingDeploy.deploy_id === activeDeployId) && (
          <UndeployPipeline
            group=""
            deployId={startingDeploy.deploy_id}
            label={startingDeploy.title ?? startingDeploy.deploy_id}
            targets={[]}
            inProgress
          />
        )}
        {detailed && <ViewSwitch view={view} onChange={(next) => setViewOverride(next)} />}
      </div>
    </div>
    {picker}

    <div className="flex min-h-0 flex-1">
      <div className="flex min-h-0 min-w-0 flex-1 flex-col">
        {!detailed || view === "minima" ? (
          <>
            {/* A member that is not an admin gets the network's deployments
                from an admin, by its privacy settings: a member the list is
                open to also sees each part's node and layers. */}
            {!isAdmin && <NetworkDeployments network={network} />}
            {mixedEngineModels.length > 0 && (
              <p role="status" className="mx-3 mt-2 rounded-md border border-amber/40 bg-amber/10 px-3 py-1.5 text-[0.7rem] text-amber">
                {t("dashboard.mixedEngines", { models: mixedEngineModels.join(", ") })}
              </p>
            )}
          {audioDeployment ? (
            <div className="min-h-0 flex-1">
              <AudioPipelineMap
                deployment={audioDeployment}
                models={[...canvasModelIds(c).map((id) => ({ id, label: id })), ...extraModels]}
                onModelChange={(next) => { setPickedModel(next); setPropertiesMachine(null); }}
                peers={c.peers}
              />
            </div>
          ) : imageDeployment ? (
            <div className="min-h-0 flex-1">
              <ImagePipelineMap
                deployment={imageDeployment}
                models={[...canvasModelIds(c).map((id) => ({ id, label: id })), ...extraModels]}
                peers={c.peers}
                onModelChange={(next) => { setPickedModel(next); setPropertiesMachine(null); }}
                rtt={networkRtt.data?.measurements}
                localNodeId={node.data?.node_id}
              />
            </div>
          ) : (
          <div className="min-h-0 flex-1"><ModelNetworkCanvas cluster={c} rttMeasurements={networkRtt.data?.measurements} pipelineCost={networkRtt.data?.pipeline_cost ? { legsMs: networkRtt.data.pipeline_cost.legs_ms, computeMs: networkRtt.data.pipeline_cost.compute_ms } : undefined} pipelineRoutes={networkRtt.data?.pipeline_routes?.map((route) => ({ nodeIds: route.node_ids, legsMs: route.legs_ms, computeMs: route.compute_ms ?? null, rttMs: route.rtt_ms, networkMs: route.network_ms ?? null, totalMs: route.total_ms ?? null, returnMode: route.return_mode ?? null, relayed: route.relayed ?? false, relayedLegs: route.relayed_legs ?? [], relayBypassedByRing: route.relay_bypassed_by_ring ?? false }))} peerPerf={networkRtt.data?.peer_perf} propertiesOpen={showProperties} onToggleProperties={activeVersion ? () => setShowProperties((value) => !value) : undefined} onSelectNode={activeVersion ? (nodeId) => setPropertiesMachine(nodeId) : undefined} model={group || undefined} onModelChange={(next) => { setPickedModel(next); setPropertiesMachine(null); }} extraModels={extraModels} /></div>
          )}
          </>
        ) : (
          <div className="min-h-0 flex-1 overflow-y-auto p-4 sm:p-6">
        {c.peers.length === 0 ? (
          <Panel><Empty icon={<MemoryStick className="h-5 w-5" />} title={t("dashboard.noMachines")}>{t("dashboard.noMachinesDetail")}</Empty></Panel>
        ) : (
          <div className="space-y-6">
            {peers.length > 0 && (
              <section aria-labelledby="detalhes-pipeline">
                {/* The title only shows when there is a second group to separate:
                    with the whole network inside the deployment, it would be a
                    caption for the only thing on the screen. */}
                {others.length > 0 && (
                  <GroupHeading
                    id="detalhes-pipeline"
                    title={t("dashboard.groupDeployed")}
                    detail={group ? t("dashboard.groupDeployedDetail", { model: group }) : undefined}
                    count={peers.length}
                  />
                )}
                <div className="grid gap-5 xl:grid-cols-2">{peers.map((p, i) => <PeerDetailCard key={p.node_id} peer={p} index={i} group={c.active_model} otherRanges={otherRangesFor(peers, p)} />)}</div>
              </section>
            )}
            {others.length > 0 && (
              <section aria-labelledby="detalhes-fora">
                <GroupHeading
                  id="detalhes-fora"
                  title={t("dashboard.groupOutside")}
                  detail={t("dashboard.groupOutsideDetail")}
                  count={others.length}
                />
                <div className="grid gap-5 xl:grid-cols-2">{others.map((p, i) => <PeerDetailCard key={p.node_id} peer={p} index={i} group={c.active_model} otherRanges={otherRangesFor(peers, p)} />)}</div>
              </section>
            )}
          </div>
        )}
        <Footnote icon={<Zap className="h-3.5 w-3.5" />} className="mt-5">{t("dashboard.sampled", { time: since(node.data?.system.sampled_at) })}</Footnote>
          </div>
        )}

        {/* Keep the former execution-order rail available for a later surface; the
            graph above is now the primary operational view. */}
        <div className="hidden" aria-hidden="true"><LayerRibbon cluster={c} /><PipelineRail cluster={c} selected={selected} onSelect={setSelected} /></div>
        {isAdmin && <DeploymentLogDock />}
      </div>

      {activeVersion && showProperties && <aside className="hidden min-h-0 w-[21rem] shrink-0 overflow-y-auto border-l border-line bg-surface/80 lg:block" aria-label={t("dashboard.versionProperties")}><div className="sticky top-0 z-10 flex items-center justify-between border-b border-line bg-surface px-3 py-2"><div className="min-w-0"><p className="eyebrow">{t("dashboard.versionProperties")}</p><p className="truncate font-mono text-[0.68rem] text-muted">v{activeVersion.version} · {activeDeployment?.deploy_id.slice(0, 8)}</p></div><button type="button" aria-label={t("dashboard.hideProperties")} onClick={() => setShowProperties(false)} className="rounded p-1 text-muted hover:text-fg"><PanelRightClose className="h-3.5 w-3.5" /></button></div>{propertiesMachine && propertiesNode && <div className="flex items-center justify-between gap-2 border-b border-line px-3 py-1.5 text-[0.68rem] text-iris"><span className="min-w-0 truncate">{t("dashboard.machineProperties", { host: propertiesNode.hostname || propertiesNode.node_id.slice(0, 12) })} · {t("deployments.machineEngine", { engine: propertiesEngine?.name ?? t("deploy.inferenceServiceLlama") })}</span><button type="button" onClick={() => setPropertiesMachine(null)} className="shrink-0 underline">{t("deployments.backToVersion")}</button></div>}<DeploymentInspector value={propertiesParams} readOnly pomDevMode={node.data?.pom_dev_mode === true} showHiddenStateDtype={propertiesParams.hidden_state_dtype != null} inferenceService={propertiesEngine ?? undefined} /></aside>}
    </div>

    {isAdmin && (
      <AddNodeDialog
        open={adding}
        group={group}
        deployId={activeDeployId}
        // An inference node holds and serves no model, so it is not a machine
        // to add; the node refuses the request as well.
        peers={c.peers.filter((p) => p.node?.profile !== "visitor").map((p) => ({ node_id: p.node_id, short_id: p.short_id, hostname: p.node?.hostname ?? p.short_id }))}
        slices={[]}
        services={inferenceServicesOf(c.peers)}
        existingRanges={groupPeers.map((p) => [p.start_layer, p.end_layer] as [number, number])}
        onClose={() => setAdding(false)}
        onDone={() => invalidateAll()}
      />
    )}
  </div>;
}
