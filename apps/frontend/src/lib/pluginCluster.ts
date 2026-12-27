/**
 * One plugin across the machines this admin manages: what each machine has
 * and what can be done there. The Install button of a plugin card always
 * acts on this machine; the cluster dialog (`components/PluginClusterDialog`)
 * acts on the others through this node (`?node_id=`, `lib/pluginTarget.ts`).
 *
 * Every machine reads its own plugins and its own GitHub releases, so a
 * release's `available_for_node` is already that machine's platform.
 */
import { useQueries } from "@tanstack/react-query";
import { api } from "./api";
import { withPluginTarget } from "./pluginTarget";
import type { GithubRepository, PeerView, PluginStatus } from "./types";
import { compatibleReleases } from "./pluginReleases";
import { withholdsManagement } from "./adminDelegation";
import { nodeLabel } from "./peerName";


/** A machine of the cluster, as the dialog lists it. */
export interface ClusterMachine {
  /** `null` is this machine: its calls carry no `node_id`. */
  nodeId: string | null;
  name: string;
  /** A worker that did not delegate: listed, never acted on. */
  withheld: boolean;
}

/**
 * This machine first, then each other machine an admin may manage from here
 * (a delegated worker), then the workers that did not delegate, greyed. An
 * admin node is left out: its plugins are its own operator's.
 */
export function clusterMachines(peers: PeerView[] | null | undefined, selfName: string): ClusterMachine[] {
  const others = (peers ?? []).filter((peer) => !peer.is_self && peer.node?.profile === "worker");
  const name = (peer: PeerView) => nodeLabel(peer.node_id, peer.node?.hostname);
  return [
    { nodeId: null, name: selfName, withheld: false },
    ...others.filter((peer) => !withholdsManagement(peer)).map((peer) => ({ nodeId: peer.node_id, name: name(peer), withheld: false })),
    ...others.filter((peer) => withholdsManagement(peer)).map((peer) => ({ nodeId: peer.node_id, name: name(peer), withheld: true })),
  ];
}

export function sameRepository(a: string | null | undefined, b: string | null | undefined): boolean {
  const norm = (url: string) => url.trim().toLowerCase().replace(/\.git$/, "").replace(/\/+$/, "");
  return !!a && !!b && norm(a) === norm(b);
}

/** What one machine has of a plugin, and the one thing to do there. */
export type MachinePlugin =
  | { kind: "loading" }
  | { kind: "error"; message: string }
  | {
      kind: "ready";
      /** The installed version, `null` when not installed. */
      version: string | null;
      /** The next step on this machine, `null` when it is current. */
      action:
        | {
            type: "install-github";
            repositoryUrl: string;
            version: string | null;
            /** The repository and release when that machine already registered it. */
            repositoryId?: string;
            releaseId?: string;
          }
        | { type: "update-github"; repositoryId: string; releaseId: string; version: string }
        | { type: "activate-license" }
        | { type: "update-licensed"; releaseId: string; version: string }
        | null;
    };

const bare = (version: string) => version.replace(/^v/i, "");

/**
 * The state of `code` on one machine from what it answered. A GitHub plugin
 * installs its newest release compatible with that machine (registering the
 * repository there first when needed); a licensed one installs by activating
 * the license key and updates through its own release channel.
 */
export function machinePlugin(
  code: string,
  repositoryUrl: string | null,
  requiresLicense: boolean,
  statuses: PluginStatus[] | undefined,
  repositories: GithubRepository[] | undefined,
): Exclude<MachinePlugin, { kind: "loading" | "error" }> {
  const status = statuses?.find((item) => item.code === code) ?? null;
  const installed = status && (status.active || status.plugin_version) ? status : null;
  const version = installed?.plugin_version ?? null;
  const repository = repositoryUrl
    ? repositories?.find((item) => sameRepository(item.repository_url, repositoryUrl)) ?? null
    : null;
  if (installed && installed.public_install) {
    const newest = repository ? compatibleReleases(repository)[0] : undefined;
    if (repository && newest && (!version || bare(newest.tag_name) !== bare(version))) {
      return { kind: "ready", version, action: { type: "update-github", repositoryId: repository.id, releaseId: newest.release_id, version: bare(newest.tag_name) } };
    }
    return { kind: "ready", version, action: null };
  }
  if (installed) {
    const update = installed.available_update;
    return {
      kind: "ready",
      version,
      action: update ? { type: "update-licensed", releaseId: update.release_id, version: update.version } : null,
    };
  }
  if (requiresLicense) return { kind: "ready", version: null, action: { type: "activate-license" } };
  if (repositoryUrl) {
    const newest = repository ? compatibleReleases(repository)[0] : undefined;
    return {
      kind: "ready",
      version: null,
      action: repository && newest
        ? { type: "install-github", repositoryUrl, version: bare(newest.tag_name), repositoryId: repository.id, releaseId: newest.release_id }
        : { type: "install-github", repositoryUrl, version: newest ? bare(newest.tag_name) : null },
    };
  }
  return { kind: "ready", version: null, action: null };
}

/** Plugins and GitHub repositories of each machine, read through this node. */
export function useMachinesPlugins(machines: ClusterMachine[], enabled: boolean) {
  const live = machines.filter((machine) => !machine.withheld);
  const results = useQueries({
    queries: live.map((machine) => ({
      queryKey: ["cluster-plugins", machine.nodeId ?? "self"],
      enabled,
      retry: false,
      refetchInterval: 60_000,
      queryFn: async () => {
        const [statuses, repositories] = await Promise.all([
          api.get<PluginStatus[]>(withPluginTarget("/api/ui/plugins", machine.nodeId)),
          api.get<GithubRepository[]>(withPluginTarget("/api/ui/plugins/github-repositories", machine.nodeId)).catch(() => []),
        ]);
        return { statuses, repositories };
      },
    })),
  });
  return new Map(live.map((machine, index) => [machine.nodeId ?? "self", results[index]]));
}

/** Uninstalls `code` from one machine, whatever installed it (license, GitHub or a local build). */
export async function uninstallFromMachine(machine: ClusterMachine, code: string): Promise<void> {
  await api.post(withPluginTarget(`/api/ui/plugins/${encodeURIComponent(code)}/deactivate`, machine.nodeId));
}

/** Carries out one machine's action. `licenseKey` is needed by `activate-license`. */
export async function runMachineAction(
  machine: ClusterMachine,
  code: string,
  action: NonNullable<Extract<MachinePlugin, { kind: "ready" }>["action"]>,
  licenseKey: string,
): Promise<void> {
  const at = (path: string) => withPluginTarget(path, machine.nodeId);
  switch (action.type) {
    case "install-github": {
      if (action.repositoryId && action.releaseId) {
        await api.post(at(`/api/ui/plugins/github-repositories/${encodeURIComponent(action.repositoryId)}/install`), {
          release_id: action.releaseId,
        });
        return;
      }
      // Register the repository there; a machine that registered it since it
      // was read refuses that, and its own registration is used instead.
      const repository = await api
        .post<GithubRepository>(at("/api/ui/plugins/github-repositories"), { repository_url: action.repositoryUrl })
        .catch(async (error) => {
          const listed = await api.get<GithubRepository[]>(at("/api/ui/plugins/github-repositories"));
          const known = listed?.find((item) => sameRepository(item.repository_url, action.repositoryUrl));
          if (!known) throw error;
          return known;
        });
      const newest = Array.isArray(repository?.releases) ? compatibleReleases(repository)[0] : undefined;
      if (!newest) throw new Error("no_compatible_release");
      await api.post(at(`/api/ui/plugins/github-repositories/${encodeURIComponent(repository.id)}/install`), {
        release_id: newest.release_id,
      });
      return;
    }
    case "update-github":
      await api.post(at(`/api/ui/plugins/github-repositories/${encodeURIComponent(action.repositoryId)}/install`), {
        release_id: action.releaseId,
      });
      return;
    case "activate-license": {
      if (!licenseKey.trim()) throw new Error("license_key_required");
      const answer = await api.post<{ activated: string[] }>(at("/api/ui/plugins/activate"), { license_key: licenseKey.trim() });
      if (!answer?.activated?.includes(code)) throw new Error("license_does_not_grant_plugin");
      return;
    }
    case "update-licensed":
      await api.post(at(`/api/ui/plugins/${encodeURIComponent(code)}/update/apply`), { release_id: action.releaseId });
      return;
  }
}
