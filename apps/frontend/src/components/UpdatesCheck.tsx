/**
 * "Check for updates": asks every installed plugin's source (a licensed
 * plugin's license server, a GitHub install's repository) and POM's own
 * releases at once, then opens `PluginUpdatesDialog` with what is newer. The
 * Plugins screen's header and the top bar's POM menu share it.
 */
import { useQueryClient } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { useI18n } from "../i18n/provider";
import { api } from "../lib/api";
import { engineRoutesWiden } from "../lib/pluginEngineRoutes";
import { sandboxPermissions, sandboxWidens } from "../lib/pluginSandbox";
import { keys, useGithubRepositories, usePlugins, usePublicPluginCatalog } from "../lib/queries";
import type { GithubRepository, PluginStatus, PomCoreUpdateStatus } from "../lib/types";
import { compatibleReleases, sameVersion } from "../lib/pluginReleases";
import { PluginUpdatesDialog, type UpdateItem } from "./PluginUpdatesDialog";

export function useUpdatesCheck(): { checking: boolean; run: () => Promise<void>; dialog: ReactNode } {
  const { t } = useI18n();
  const queryClient = useQueryClient();
  const plugins = usePlugins();
  const catalog = usePublicPluginCatalog();
  const githubRepositories = useGithubRepositories();
  const [checking, setUpdatesChecking] = useState(false);
  const [updates, setUpdates] = useState<{ items: UpdateItem[]; error: string | null } | null>(null);
  const publicEntries = catalog.data?.plugins ?? [];
  const repositories = githubRepositories.data ?? [];
  const permissionsText = (sandbox: GithubRepository["manifest"]["sandbox"]) =>
    sandbox ? sandboxPermissions(sandbox, t).join("\n") : t("plugins.sandboxLeaves");
  const refreshPluginData = () => Promise.all([plugins.refetch(), queryClient.invalidateQueries({ queryKey: keys.pluginUi })]);

  /** Asks every installed plugin's source and POM's own releases at once. */
  async function checkAllUpdates() {
    setUpdatesChecking(true);
    const items: UpdateItem[] = [];
    const failed: string[] = [];
    const statuses = (plugins.data ?? []).filter((status) => status.active);
    const nameOf = (code: string) => publicEntries.find((entry) => entry.code === code)?.display_name
      ?? repositories.find((repository) => repository.manifest.plugin_code === code)?.manifest.display_name
      ?? code;
    const pluginChecks = statuses.map(async (status) => {
      if (status.public_install) {
        const repository = repositories.find((candidate) => candidate.repository_url === status.github_repository);
        if (!repository) return;
        const fresh = await api.post<GithubRepository>(`/api/ui/plugins/github-repositories/${encodeURIComponent(repository.id)}/refresh`);
        const releases = compatibleReleases(fresh ?? repository);
        const installed = releases.findIndex((release) => sameVersion(release.tag_name, status.plugin_version));
        const newest = releases[0];
        if (!newest || installed === 0) return;
        items.push({
          key: `github:${status.code}`,
          kind: "github",
          name: nameOf(status.code),
          from: status.plugin_version,
          to: newest.tag_name,
          changelog: newest.changelog,
          unverified: publicEntries.find((entry) => entry.code === status.code)?.pom_team !== true,
          morePermissions: [
            sandboxWidens(status.sandbox, (fresh ?? repository).manifest.sandbox)
              ? permissionsText((fresh ?? repository).manifest.sandbox ?? null)
              : null,
            engineRoutesWiden(status.engine_routes, (fresh ?? repository).manifest.engine_routes)
              ? t("plugins.engineRoutesWidenTitle")
              : null,
          ].filter(Boolean).join(" ") || null,
          install: () => api.post(`/api/ui/plugins/github-repositories/${encodeURIComponent(repository.id)}/install`, {
            release_id: newest.release_id,
          }),
        });
      } else if (!status.development_install || status.licensed_plugins.includes(status.code)) {
        const answer = await api.post<PluginStatus[]>(`/api/ui/plugins/${encodeURIComponent(status.code)}/update/check`);
        const update = (Array.isArray(answer) ? answer : []).find((entry) => entry.code === status.code)?.available_update;
        if (!update) return;
        items.push({
          key: `licensed:${status.code}`,
          kind: "licensed",
          name: nameOf(status.code),
          from: status.plugin_version,
          to: update.version,
          changelog: update.changelog,
          install: () => api.post(`/api/ui/plugins/${encodeURIComponent(status.code)}/update/apply`, { release_id: update.release_id }),
        });
      }
    });
    const pomCheck = api.post<PomCoreUpdateStatus>("/api/ui/pom-update/check").then((answer) => {
      if (answer?.check_error && !answer.core_update) failed.push(`POM: ${answer.check_error}`);
      const update = answer?.core_update;
      if (!update) return;
      items.push({
        key: "pom",
        kind: "pom",
        name: "POM",
        from: answer.current_version ?? null,
        to: update.release_id,
        changelog: update.changelog,
        blocked: update.installable
          ? null
          : t(update.blocked === "container" ? "about.pomBlockedContainer" : "about.pomBlockedInvitation"),
        install: () => api.post("/api/ui/pom-update/apply", { release_id: update.release_id }),
      });
    });
    const results = await Promise.allSettled([...pluginChecks, pomCheck]);
    for (const result of results) {
      if (result.status === "rejected") failed.push(result.reason instanceof Error ? result.reason.message : String(result.reason));
    }
    setUpdates({ items, error: failed.length > 0 ? `${t("plugins.updatesCheckFailed")} ${failed.join("; ")}` : null });
    setUpdatesChecking(false);
    await Promise.all([githubRepositories.refetch(), refreshPluginData()]);
  }

  const dialog = updates ? (
    <PluginUpdatesDialog
      open
      items={updates.items}
      error={updates.error}
      onClose={() => setUpdates(null)}
      onInstalled={() => Promise.all([githubRepositories.refetch(), refreshPluginData()])}
    />
  ) : null;
  return { checking, run: checkAllUpdates, dialog };
}
