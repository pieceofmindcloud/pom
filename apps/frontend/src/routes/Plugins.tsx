import { AlertTriangle, BookOpen, ChevronLeft, ChevronRight, Download, ExternalLink, GitBranch, Github, Hammer, KeyRound, MessageSquare, Package, RefreshCw, Save, Search, Settings, ShieldCheck, Sparkles, Trash2, Upload, X, XCircle } from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import type { Tone } from "../components/ui";
import { Badge, Button, Empty, ErrorState, FullBleedHeader, Input, Panel, PanelHeader, Select, Skeleton, Tabs } from "../components/ui";
import { Confirm, Modal } from "../components/Confirm";
import { PlatformIcon } from "../components/PlatformIcon";
import { useUpdatesCheck } from "../components/UpdatesCheck";
import { compatibleReleases, sameVersion } from "../lib/pluginReleases";
import { ApiError, api } from "../lib/api";
import { keys, useCluster, useDevelopmentPluginSources, useGithubRepositories, useNode, usePlugins, usePublicPlugin, usePublicPluginCatalog } from "../lib/queries";
import { useSearchParams } from "react-router-dom";
import type { DevelopmentPluginError, DevelopmentPluginRebuildResult, DevelopmentPluginSource, GithubRepository, GithubRepositoryRelease, PluginPreferences, PluginPreferencesSchema, PluginStatus } from "../lib/types";
import { clusterMachines, machinePlugin, useMachinesPlugins, type ClusterMachine } from "../lib/pluginCluster";
import { PluginClusterDialog } from "../components/PluginClusterDialog";
import { Server } from "lucide-react";
import { releaseForTarget, supportedPlatforms, type PublicPluginCatalogEntry } from "../lib/pluginCatalog";
import { navigateToPluginContact, navigateToPluginPurchase } from "../lib/pluginPurchase";
import { promotionEnd, promotionFor, salesByContact, termPrice, type PlanInterval } from "../lib/pluginPricing";
import { pluginAssetUrl, pluginUiSnapshot } from "../lib/pluginUi";
import { sandboxPermissions, sandboxSummary, sandboxWidens } from "../lib/pluginSandbox";
import { engineRouteDetail, engineRoutePath, engineRoutesWiden } from "../lib/pluginEngineRoutes";
import { useI18n } from "../i18n/provider";
import { isDemoUser } from "../lib/session";

function stateTone(state: PluginStatus["state"] | null): Tone {
  switch (state) {
    case "active":
      return "aqua";
    case "degraded":
      return "amber";
    case "expired":
    case "revoked":
      return "rose";
    default:
      return "neutral";
  }
}

/** Cards per page of the store; two columns from `xl`, so an even number fills the rows. */
export const PAGE_SIZE = 20;
/** The reference plugin the "Develop your plugin" tab puts first. */
const EXAMPLE_PLUGIN_CODE = "base";
const EXAMPLE_PLUGIN_REPOSITORY = "https://github.com/pieceofmindcloud/pom-plugin-base";
const PUBLISH_PLUGIN_URL = "https://pieceofmind.cloud/plugins/publicar/";

function formatDateTime(value: string | null | undefined, locale: string, time = true): string | null {
  if (!value) return null;
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return null;
  try {
    return new Intl.DateTimeFormat(locale, time ? { dateStyle: "medium", timeStyle: "short" } : { dateStyle: "medium" }).format(date);
  } catch {
    return null;
  }
}

function developmentError(error: unknown): DevelopmentPluginError {
  if (!(error instanceof ApiError) || !error.body || typeof error.body !== "object") {
    return { code: "unknown" };
  }
  const body = error.body as { error?: unknown; code?: unknown; stage?: unknown; exit_code?: unknown };
  const detail = body.error && typeof body.error === "object"
    ? body.error as { code?: unknown; stage?: unknown; exit_code?: unknown }
    : body;
  return {
    code: typeof detail.code === "string" ? detail.code : "unknown",
    ...(typeof detail.stage === "string" ? { stage: detail.stage as DevelopmentPluginError["stage"] } : {}),
    ...(typeof detail.exit_code === "number" ? { exit_code: detail.exit_code } : {}),
  };
}

function localizedText(texts: Record<string, string> | undefined, locale: string): string | null {
  if (!texts) return null;
  return texts[locale] ?? texts[locale.split("-")[0]] ?? texts.en ?? Object.values(texts)[0] ?? null;
}

function ScreenshotStrip({ name, screenshots }: { name: string; screenshots: string[] }) {
  const { t } = useI18n();
  const dialogTitleId = useId();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const returnFocusRef = useRef<HTMLButtonElement | null>(null);
  const [active, setActive] = useState<number | null>(null);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (active !== null) {
      if (!dialog.open) {
        if (typeof dialog.showModal === "function") dialog.showModal();
        else dialog.setAttribute("open", "");
        closeButtonRef.current?.focus();
      }
      return;
    }
    if (dialog.open) {
      if (typeof dialog.close === "function") dialog.close();
      else dialog.removeAttribute("open");
      returnFocusRef.current?.focus();
    }
  }, [active]);

  useEffect(() => {
    if (active === null) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        setActive(null);
      } else if (event.key === "ArrowLeft") {
        event.preventDefault();
        move(-1);
      } else if (event.key === "ArrowRight") {
        event.preventDefault();
        move(1);
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [active, screenshots.length]);

  function move(delta: number) {
    if (active === null || screenshots.length === 0) return;
    setActive((active + delta + screenshots.length) % screenshots.length);
  }

  if (screenshots.length === 0) return null;
  const arrow = "absolute top-1/2 inline-flex h-10 w-10 -translate-y-1/2 items-center justify-center rounded-full border border-white/20 bg-black/70 text-white hover:bg-black/90 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white";
  return (
    <>
      <div className="relative w-40 max-w-full" role="group" aria-label={t("plugins.screenshots")}>
        {screenshots.slice(0, 1).map((url, index) => (
          <button
            key={`${url}:${index}`}
            type="button"
            aria-label={t("plugins.screenshotOpen", { name, number: index + 1 })}
            aria-haspopup="dialog"
            onClick={(event) => {
              returnFocusRef.current = event.currentTarget;
              setActive(index);
            }}
            className="group block w-full overflow-hidden rounded-md border border-line bg-raised transition-colors hover:border-iris focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
          >
            <img
              src={url}
              alt={t("plugins.screenshotAlt", { name, number: index + 1 })}
              loading="lazy"
              referrerPolicy="no-referrer"
              className="aspect-video w-full object-cover transition-transform duration-200 group-hover:scale-[1.03] motion-reduce:transition-none"
            />
          </button>
        ))}
        {screenshots.length > 1 && (
          <span aria-hidden="true" className="pointer-events-none absolute bottom-1.5 right-1.5 rounded-md bg-black/70 px-1.5 py-0.5 text-[0.65rem] font-medium text-white">
            +{screenshots.length - 1}
          </span>
        )}
      </div>
      <dialog
        ref={dialogRef}
        aria-labelledby={dialogTitleId}
        aria-hidden={active === null}
        onCancel={(event) => {
          event.preventDefault();
          setActive(null);
        }}
        className="fixed inset-0 m-0 h-screen max-h-none w-screen max-w-none border-0 bg-transparent p-0 text-fg backdrop:bg-ink/90"
      >
        <div className="relative flex h-full w-full items-center justify-center p-4 sm:p-8">
          <h2 id={dialogTitleId} className="sr-only">{t("plugins.screenshotsTitle", { name })}</h2>
          {active !== null && screenshots[active] && (
            <img
              src={screenshots[active]}
              alt={t("plugins.screenshotAlt", { name, number: active + 1 })}
              referrerPolicy="no-referrer"
              className="max-h-full max-w-full rounded-lg object-contain shadow-2xl"
            />
          )}
          <button
            ref={closeButtonRef}
            type="button"
            aria-label={t("plugins.screenshotClose")}
            onClick={() => setActive(null)}
            className="absolute right-4 top-4 inline-flex h-10 w-10 items-center justify-center rounded-full border border-white/20 bg-black/70 text-white hover:bg-black/90 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white"
          >
            <X className="h-5 w-5" aria-hidden="true" />
          </button>
          {screenshots.length > 1 && (
            <>
              <button type="button" aria-label={t("plugins.screenshotPrevious")} onClick={() => move(-1)} className={`${arrow} left-4`}>
                <ChevronLeft className="h-5 w-5" aria-hidden="true" />
              </button>
              <button type="button" aria-label={t("plugins.screenshotNext")} onClick={() => move(1)} className={`${arrow} right-4`}>
                <ChevronRight className="h-5 w-5" aria-hidden="true" />
              </button>
            </>
          )}
          {active !== null && (
            <p className="absolute bottom-4 left-1/2 -translate-x-1/2 rounded-full bg-black/70 px-3 py-1 text-xs text-white">
              {active + 1} / {screenshots.length}
            </p>
          )}
        </div>
      </dialog>
    </>
  );
}

function PreferencesDialog({
  open,
  name,
  schema,
  saved,
  busy,
  error,
  onSave,
  onClose,
}: {
  open: boolean;
  name: string;
  schema: PluginPreferencesSchema;
  saved: PluginPreferences | null;
  busy: boolean;
  error: string | null;
  onSave: (preferences: PluginPreferences) => void;
  onClose: () => void;
}) {
  const { t } = useI18n();
  const defaults = useMemo<PluginPreferences>(() => ({
    features: {
      ...Object.fromEntries(schema.features.map((preference) => [preference.key, preference.default])),
      ...(saved?.features ?? {}),
    },
    storage_directory: saved ? saved.storage_directory ?? null : schema.storage_directory?.default ?? null,
  }), [schema, saved]);
  const [draft, setDraft] = useState<PluginPreferences>(defaults);
  useEffect(() => {
    if (open) setDraft(defaults);
  }, [open, defaults]);

  return (
    <Modal
      open={open}
      title={t("plugins.preferencesDialogTitle", { name })}
      onClose={onClose}
      footer={(
        <>
          <Button variant="ghost" onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="primary" loading={busy} icon={<Save className="h-3.5 w-3.5" />} onClick={() => onSave(draft)}>
            {t("plugins.preferencesSave")}
          </Button>
        </>
      )}
    >
      <div className="space-y-4">
        <p className="text-xs text-muted">{t("plugins.preferencesLocalOnly")}</p>
        {schema.features.length > 0 && (
          <fieldset className="space-y-3">
            <legend className="sr-only">{t("plugins.preferencesTitle")}</legend>
            {schema.features.map((preference) => (
              <label key={preference.key} className="flex items-start gap-3 text-sm text-fg">
                <input
                  type="checkbox"
                  checked={draft.features[preference.key] ?? preference.default}
                  onChange={(event) => setDraft({
                    ...draft,
                    features: { ...draft.features, [preference.key]: event.target.checked },
                  })}
                  className="mt-0.5 h-4 w-4 accent-iris focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
                />
                <span>
                  <span className="block font-medium">{preference.label}</span>
                  {preference.description && <span className="mt-0.5 block text-xs text-muted">{preference.description}</span>}
                </span>
              </label>
            ))}
          </fieldset>
        )}
        {schema.storage_directory && (
          <label className="block">
            <span className="mb-1.5 block text-xs font-medium text-muted">{schema.storage_directory.label}</span>
            <Input
              type="text"
              value={draft.storage_directory ?? ""}
              onChange={(event) => setDraft({ ...draft, storage_directory: event.target.value.trim() ? event.target.value : null })}
              aria-label={schema.storage_directory.label}
              placeholder="/data/workspace/.plugin"
              autoComplete="off"
            />
            <span className="mt-1 block text-[0.7rem] text-faint">{t("plugins.preferencesDirectoryHint")}</span>
          </label>
        )}
        {error !== null && (
          <p role="alert" className="break-words text-xs text-rose">
            {t("plugins.preferencesSaveFailed")}
            {error && <span className="mt-1 block">{error}</span>}
          </p>
        )}
      </div>
    </Modal>
  );
}

type PluginCardProps = {
  code: string;
  entry: PublicPluginCatalogEntry | null;
  status: PluginStatus | null;
  repository: GithubRepository | null;
  licenseStatus: PluginStatus | null;
  licenseStatusAvailable: boolean;
  busyCode: string | null;
  githubBusyId: string | null;
  githubFailedId: string | null;
  githubFailureMessage: string | null;
  updateFailedCode: string | null;
  deactivateFailedCode: string | null;
  locale: string;
  targetOs: string | null;
  targetArch: string | null;
  onRefresh: (code: string) => void;
  /** Starts again a plugin whose install or start failed. */
  onRetry: (code: string) => void;
  onSandbox: (code: string, enabled: boolean) => void;
  onDeactivate: (code: string) => void;
  onApplyUpdate: (code: string, releaseId: string) => void;
  onOpenPreferences: (code: string) => void;
  onBuy: (entry: PublicPluginCatalogEntry) => void;
  onGithubRefresh: (id: string) => void;
  onGithubRemove: (id: string) => void;
  onGithubInstall: (repository: GithubRepository, release: GithubRepositoryRelease, update: boolean) => void;
  /** Registers the catalog entry's GitHub repository and installs its latest release. */
  onInstallLatest: (repositoryUrl: string) => void;
  /** The mounted source this plugin builds from, when local development is on. */
  developmentSource: DevelopmentPluginSource | null;
  developmentBusyRepository: string | null;
  developmentSuccess: string | null;
  developmentFailure: string | null;
  onDevelopmentBuild: (source: DevelopmentPluginSource) => void;
  /** On an admin with delegated workers: how many machines hold this plugin. */
  cluster?: { installed: number; total: number; updates: number } | null;
  /** Opens the cluster dialog; absent when there is no other machine to manage. */
  onManageCluster?: () => void;
};

function PluginCard({
  code,
  entry,
  status,
  repository,
  licenseStatus,
  licenseStatusAvailable,
  busyCode,
  githubBusyId,
  githubFailedId,
  githubFailureMessage,
  updateFailedCode,
  deactivateFailedCode,
  locale,
  targetOs,
  targetArch,
  onRefresh,
  onRetry,
  onSandbox,
  onDeactivate,
  onApplyUpdate,
  onOpenPreferences,
  onBuy,
  onGithubRefresh,
  onGithubRemove,
  onGithubInstall,
  onInstallLatest,
  developmentSource,
  developmentBusyRepository,
  developmentSuccess,
  developmentFailure,
  onDevelopmentBuild,
  cluster,
  onManageCluster,
}: PluginCardProps) {
  const readOnly = isDemoUser();
  const { t } = useI18n();
  const uiPlugin = pluginUiSnapshot().find((plugin) => plugin.code === code);
  const name = entry?.display_name ?? repository?.manifest.display_name ?? developmentSource?.display_name ?? code;
  const active = Boolean(status?.active);
  const localOnlyDevelopmentInstall = Boolean(
    status?.development_install
      && !status.public_install
      && !status.licensed_plugins.includes(code),
  );
  const description = entry
    ? locale === "pt-BR" ? entry.description_pt_br ?? entry.description : entry.description
    : localizedText(repository?.description, locale)
      ?? localizedText(uiPlugin?.manifest.description, locale)
      ?? repository?.manifest.description
      ?? null;
  const iconUrl = entry?.icon_url
    ?? ((uiPlugin?.manifest.app_icon ?? uiPlugin?.manifest.icon_image)
      ? pluginAssetUrl(code, (uiPlugin?.manifest.app_icon ?? uiPlugin?.manifest.icon_image)!)
      : null);
  const release = entry ? releaseForTarget(entry.releases, targetOs, targetArch) : null;
  const hasRequiredLicense = entry?.requires_license === true;
  const fromGithub = Boolean(repository) || status?.public_install === true;
  const licenseLabel = entry?.requires_license === false || status?.public_install || (!entry && repository)
    ? t("plugins.noLicenseRequired")
    : !licenseStatusAvailable
      ? t("plugins.licenseUnknown")
      : status
        ? t(`plugins.state.${status.state}`)
        : entry?.requires_license === true
          ? t("plugins.state.needs_activation")
          : t("plugins.licenseUnknown");
  const badgeTone = entry?.requires_license === false || status?.public_install || (!entry && repository)
    ? "aqua"
    : status?.state
      ? stateTone(status.state)
      : "neutral";
  // The validity of the license, not the technical `lease_expires_at` that the
  // heartbeat pushes every few days.
  const licenseExpiresAt = formatDateTime(
    licenseStatus?.license_expires_at ?? status?.license_expires_at,
    locale,
  );
  // As the site sells it: no price for a "talk to sales" plugin, the full price struck beside the discounted one in a promotion.
  const contactSales = salesByContact(entry);
  const terms = contactSales ? [] : (["month", "year"] as PlanInterval[])
    .map((interval) => ({ interval, ...termPrice(entry, interval, locale) }))
    .filter((term) => term.full !== null);
  const promotion = terms.some((term) => term.sale) ? terms.map((term) => promotionFor(entry?.promotion, term.interval)).find(Boolean) ?? null : null;
  const screenshots = (entry?.screenshot_urls.length ? entry.screenshot_urls : repository?.screenshot_urls ?? []);
  const isLicenseEnded = status?.state === "expired" || status?.state === "revoked";
  const hasLicense = entry?.requires_license !== false
    && status?.public_install !== true
    && (status?.licensed_plugins.includes(code) === true
      || (!status?.development_install && status?.active === true)
      || (!isLicenseEnded && licenseStatus?.licensed_plugins.includes(code) === true));
  const directCount = status?.activation_count;
  const directMaximum = status?.max_activations;
  const directUsage = directCount !== null && directCount !== undefined
    && directMaximum !== null && directMaximum !== undefined && directMaximum > 0
    ? { active: directCount, max: directMaximum }
    : null;
  const sharedUsage = licenseStatus?.plugin_usage.find((usage) => usage.plugin_code === code);
  const activationUsage = hasLicense
    ? directUsage
      ?? (sharedUsage && sharedUsage.max_activations > 0
        ? { active: sharedUsage.activation_count, max: sharedUsage.max_activations }
        : null)
    : null;
  const machineLimitReached = activationUsage !== null && activationUsage.active >= activationUsage.max;
  const machineUsageState = activationUsage === null
    ? null
    : machineLimitReached ? "limitReached" : activationUsage.active > 0 ? "partial" : "unused";
  const machineUsageTone: Tone = machineLimitReached ? "rose" : activationUsage?.active ? "amber" : "aqua";
  const machineUsageCount = activationUsage
    ? t("plugins.activationUsage.count", { active: activationUsage.active, max: activationUsage.max })
    : null;
  const preferenceSchema = status?.preferences_schema ?? null;

  // GitHub: only releases installable on this node, newest first. A new
  // install always takes the newest; a version is only picked among updates.
  const releases = repository ? compatibleReleases(repository) : [];
  const installedFromThisRepository = Boolean(
    repository && status?.public_install && status.github_repository === repository.repository_url,
  );
  const installedIndex = installedFromThisRepository
    ? releases.findIndex((item) => sameVersion(item.tag_name, status?.plugin_version))
    : -1;
  const updates = installedFromThisRepository
    ? installedIndex >= 0 ? releases.slice(0, installedIndex) : releases.slice(0, 1)
    : [];
  const latest = releases[0] ?? null;
  const [selectedRelease, setSelectedRelease] = useState<string>(updates[0]?.release_id ?? "");
  const updateKey = updates.map((item) => item.release_id).join(",");
  useEffect(() => {
    if (!updates.some((item) => item.release_id === selectedRelease)) {
      setSelectedRelease(updates[0]?.release_id ?? "");
    }
  }, [updateKey]);
  const chosen = updates.find((item) => item.release_id === selectedRelease) ?? null;
  const sourceConflict = Boolean(repository && status?.public_install && status.github_repository !== repository.repository_url);
  const licensedConflict = Boolean(repository && status && status.public_install !== true && (
    status.active || status.licensed_plugins.includes(code)
  ));
  // One version: the installed one, otherwise the newest this node could install.
  const version = status?.plugin_version
    ?? release?.version
    ?? releases[0]?.tag_name.replace(/^v/i, "")
    ?? null;
  const platforms = entry ? supportedPlatforms(entry.releases) : [];
  const githubBusy = repository !== null && githubBusyId === repository.id;
  const catalogInstallId = `add:${code}`;
  const developmentBusy = developmentSource !== null && developmentBusyRepository === developmentSource.repository;

  return (
    <Panel className={`flex h-full flex-col ${active ? "border-aqua/35 bg-aqua/5" : "border-line"}`}>
      <div className="flex items-start gap-3 px-4 pt-4">
        {iconUrl ? (
          <img
            src={iconUrl}
            alt={name}
            loading="lazy"
            referrerPolicy="no-referrer"
            className="h-10 w-10 shrink-0 rounded-xl border border-line object-cover"
          />
        ) : (
          <span aria-hidden="true" className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-line bg-raised text-muted">
            <Package className="h-5 w-5" />
          </span>
        )}
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-2">
            <h2 className="truncate font-display text-sm font-semibold text-fg">{name}</h2>
            {platforms.length > 0 && (
              <span className="flex shrink-0 items-center gap-1.5 text-muted" aria-label={t("plugins.platforms")}>
                {platforms.map((os) => <PlatformIcon key={os} os={os} label={t(`plugins.platform.${os}`)} />)}
              </span>
            )}
          </div>
          <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
            <Badge tone={badgeTone}>{licenseLabel}</Badge>
            {entry?.featured && <Badge tone="iris">{t("plugins.featured")}</Badge>}
            {entry?.pom_team === true && <Badge tone="neutral">{t("plugins.pomTeam")}</Badge>}
            {entry?.pom_team === false && <Badge tone="neutral">{t("plugins.community")}</Badge>}
            {fromGithub && <Badge tone="neutral">GitHub</Badge>}
            {status?.development_install && <Badge tone="neutral">{t("plugins.devInstalled")}</Badge>}
            {status && (status.active || status.plugin_version || status.development_install) && (
              <span title={status.sandbox && status.sandbox_off ? t("plugins.sandboxOffHint") : sandboxSummary(status.sandbox, status.sandbox_enforced === true, t, status.sandbox_level)} data-testid={`plugin-sandbox-${code}`}>
                {!status.sandbox || status.sandbox_off
                  ? <Badge tone="amber">{t("plugins.unsandboxed")}</Badge>
                  : status.sandbox_enforced
                    ? <Badge tone="aqua">{t("plugins.sandboxed")}</Badge>
                    : <Badge tone="neutral">{t("plugins.sandboxDeclared")}</Badge>}
              </span>
            )}
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-0.5">
          {(repository?.repository_url ?? entry?.github_url) && (
            <a
              href={repository?.repository_url ?? entry?.github_url ?? undefined}
              target="_blank"
              rel="noreferrer"
              aria-label={t("plugins.repository")}
              title={(repository?.repository_url ?? entry?.github_url ?? "").replace(/^https:\/\//, "")}
              data-testid={`plugin-repository-${code}`}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-muted hover:bg-line/40 hover:text-fg"
            >
              <Github className="h-4 w-4" aria-hidden="true" />
            </a>
          )}
          {repository && !readOnly && (
            <>
              <button
                type="button"
                aria-label={t("plugins.githubCheck")}
                title={t("plugins.githubCheck")}
                disabled={githubBusy}
                onClick={() => onGithubRefresh(repository.id)}
                className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-muted hover:bg-line/40 hover:text-fg disabled:opacity-50"
              >
                <RefreshCw className={`h-3.5 w-3.5 ${githubBusy ? "animate-spin" : ""}`} aria-hidden="true" />
              </button>
              <button
                type="button"
                aria-label={t("plugins.githubRemove")}
                title={t("plugins.githubRemove")}
                disabled={githubBusy}
                onClick={() => onGithubRemove(repository.id)}
                className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-muted hover:bg-line/40 hover:text-rose disabled:opacity-50"
              >
                <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            </>
          )}
          {active && preferenceSchema && !readOnly && (
            <button
              type="button"
              aria-label={t("plugins.preferencesOpen", { name })}
              title={t("plugins.preferencesTitle")}
              onClick={() => onOpenPreferences(code)}
              className="inline-flex h-8 w-8 items-center justify-center rounded-lg text-muted hover:bg-line/40 hover:text-fg"
            >
              <Settings className="h-4 w-4" aria-hidden="true" />
            </button>
          )}
        </div>
      </div>

      <div className="flex flex-1 flex-col gap-3 px-4 pb-4 pt-3">
        {description ? (
          <p className="line-clamp-3 text-xs leading-relaxed text-muted" title={description}>{description}</p>
        ) : (
          <p className="text-xs text-faint">{t("plugins.metadataUnavailable")}</p>
        )}
        {status?.installation_error && (
          <div role="alert" className="space-y-1 rounded-lg border border-rose/35 bg-rose/5 px-3 py-2 text-xs text-rose">
            <p className="font-medium">{t("plugins.installationFailed")}</p>
            <p className="break-words">{status.installation_error}</p>
            {!active && !readOnly && (
              <Button variant="outline" disabled={busyCode !== null} onClick={() => onRetry(code)}>
                {t("common.retry")}
              </Button>
            )}
          </div>
        )}
        {status?.sandbox && !readOnly && (active || status.installation_error) && (
          <label className="flex items-start gap-2 text-xs text-muted">
            <input
              type="checkbox"
              className="mt-0.5"
              checked={status.sandbox_off !== true}
              disabled={busyCode !== null}
              onChange={(event) => onSandbox(code, event.target.checked)}
            />
            <span>{t("plugins.sandboxSwitch")}</span>
          </label>
        )}
        <ScreenshotStrip name={name} screenshots={screenshots} />

        {hasRequiredLicense && activationUsage && machineUsageState && machineUsageCount && (
          <div className="space-y-1.5 rounded-lg border border-line bg-raised/45 px-3 py-2" role="group" aria-label={t("plugins.activationUsage.label")}>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-medium text-fg">{machineUsageCount}</span>
              <Badge tone={machineUsageTone}>{t(`plugins.activationUsage.${machineUsageState}`)}</Badge>
            </div>
            <div
              role="progressbar"
              aria-label={t("plugins.activationUsage.label")}
              aria-valuemin={0}
              aria-valuemax={activationUsage.max}
              aria-valuenow={Math.min(activationUsage.active, activationUsage.max)}
              aria-valuetext={machineUsageCount}
              className="h-1 overflow-hidden rounded-full bg-line"
            >
              <div
                className={machineLimitReached ? "h-full rounded-full bg-rose" : "h-full rounded-full bg-aqua"}
                style={{ width: `${Math.min(100, activationUsage.active / activationUsage.max * 100)}%` }}
              />
            </div>
          </div>
        )}

        <dl className="grid grid-cols-2 gap-x-3 gap-y-2 text-xs">
          {version && (
            <div>
              <dt className="eyebrow mb-0.5 text-[0.6rem]">{t("plugins.version")}</dt>
              <dd className="font-mono text-fg">{version}</dd>
            </div>
          )}
          {hasLicense && licenseExpiresAt && (
            <div>
              <dt className="eyebrow mb-0.5 text-[0.6rem]">{t("plugins.licenseExpires")}</dt>
              <dd className="text-fg">{licenseExpiresAt}</dd>
            </div>
          )}
        </dl>

        {contactSales ? (
          <div className="flex flex-wrap gap-1.5" aria-label={t("plugins.pricing")}>
            <Badge tone="neutral">{t("plugins.priceOnRequest")}</Badge>
          </div>
        ) : terms.length > 0 && (
          <div className="space-y-1.5">
            <div className="flex flex-wrap gap-1.5" aria-label={t("plugins.pricing")}>
              {promotion && <Badge tone="aqua">{t("plugins.promotion.badge", { percent: promotion.percent })}</Badge>}
              {terms.map((term) => (
                <Badge key={term.interval} tone={term.sale ? "aqua" : "neutral"}>
                  {term.sale && <s className="mr-1 opacity-60">{term.full}</s>}
                  {t(term.interval === "year" ? "plugins.annualPrice" : "plugins.monthlyPrice", { price: term.sale ?? term.full ?? "" })}
                </Badge>
              ))}
            </div>
            {promotion && (
              <p className="text-xs text-aqua">
                {t("plugins.promotion.note", { date: promotionEnd(promotion, locale), percent: promotion.percent, appliesTo: promotion.applies_to, payments: promotion.payments ?? 0 })}
              </p>
            )}
          </div>
        )}

        {repository && !readOnly && (releases.length === 0 || updates.length > 0 || repository.check_error || githubFailedId === repository.id) && (
          <div className="space-y-2 rounded-lg border border-line bg-raised/30 p-2.5">
            {releases.length === 0 ? (
              <p className="text-xs text-muted">{t("plugins.githubNoCompatibleReleases")}</p>
            ) : updates.length > 0 && (
              <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
                <label className="min-w-0 flex-1">
                  <span className="sr-only">{t("plugins.githubReleaseSelect")}</span>
                  <Select
                    compact
                    aria-label={t("plugins.githubReleaseSelect")}
                    value={selectedRelease}
                    onChange={(event) => setSelectedRelease(event.target.value)}
                  >
                    {updates.map((item, index) => (
                      <option key={item.release_id} value={item.release_id}>
                        {[
                          item.tag_name,
                          item.prerelease ? t("plugins.githubPrerelease") : null,
                          index === 0 ? t("plugins.githubLatest") : null,
                          formatDateTime(item.published_at, locale, false),
                        ].filter(Boolean).join(" · ")}
                      </option>
                    ))}
                  </Select>
                </label>
                <Button
                  variant="primary"
                  className="shrink-0 whitespace-nowrap"
                  disabled={!chosen || sourceConflict || licensedConflict}
                  loading={githubBusy}
                  icon={<Download className="h-3.5 w-3.5" />}
                  onClick={() => chosen && onGithubInstall(repository, chosen, true)}
                >
                  {t("plugins.githubUpdate")}
                </Button>
              </div>
            )}
            {chosen?.changelog && (
              <p className="line-clamp-3 whitespace-pre-wrap break-words text-[0.7rem] leading-relaxed text-faint">{chosen.changelog}</p>
            )}
            {repository.check_error && <p role="alert" className="break-words text-xs text-rose">{t("plugins.githubCheckFailed")} {repository.check_error}</p>}
            {githubFailedId === repository.id && <p role="alert" className="break-words text-xs text-rose">{t("plugins.githubInstallFailed")} {githubFailureMessage}</p>}
          </div>
        )}

        {/* A demonstration visitor sees what is installed, never how to change it. */}
        <div className={readOnly ? "hidden" : "mt-auto flex flex-wrap gap-2"}>
          {active && status?.public_install !== true && !localOnlyDevelopmentInstall && (
            <>
              <Button variant="outline" loading={busyCode === code} icon={<RefreshCw className="h-3.5 w-3.5" />} onClick={() => onRefresh(code)}>
                {t("plugins.refresh")}
              </Button>
              <Button variant="outline" loading={busyCode === code} icon={<XCircle className="h-3.5 w-3.5" />} onClick={() => onDeactivate(code)}>
                {t("plugins.deactivate")}
              </Button>
            </>
          )}
          {localOnlyDevelopmentInstall && (
            <Button variant="outline" loading={busyCode === code} icon={<XCircle className="h-3.5 w-3.5" />} onClick={() => onDeactivate(code)}>
              {t("plugins.devUninstall")}
            </Button>
          )}
          {active && status?.public_install === true && (
            <Button variant="outline" loading={busyCode === code} icon={<XCircle className="h-3.5 w-3.5" />} onClick={() => onDeactivate(code)}>
              {t("plugins.githubUninstall")}
            </Button>
          )}
          {repository && latest && !installedFromThisRepository && (
            <Button
              variant="primary"
              disabled={sourceConflict || licensedConflict}
              loading={githubBusy}
              icon={<Download className="h-3.5 w-3.5" />}
              onClick={() => onGithubInstall(repository, latest, false)}
            >
              {t("plugins.githubInstall")}
            </Button>
          )}
          {!active && !repository && entry?.github_url && (
            <Button
              variant="primary"
              loading={githubBusyId === catalogInstallId}
              icon={<Download className="h-3.5 w-3.5" />}
              onClick={() => onInstallLatest(entry.github_url!)}
            >
              {t("plugins.githubInstall")}
            </Button>
          )}
          {developmentSource && (
            <Button
              variant="outline"
              disabled={developmentBusyRepository !== null}
              loading={developmentBusy}
              icon={<Hammer className="h-3.5 w-3.5" aria-hidden="true" />}
              onClick={() => onDevelopmentBuild(developmentSource)}
            >
              {developmentBusy
                ? t("plugins.devBuilding")
                : developmentSource.active ? t("plugins.devRebuildInstall") : t("plugins.devInstall")}
            </Button>
          )}
          {onManageCluster && (
            <Button
              variant="outline"
              icon={<Server className="h-3.5 w-3.5" aria-hidden="true" />}
              data-testid={`plugin-cluster-${code}`}
              onClick={onManageCluster}
            >
              {t("plugins.cluster.button")}
            </Button>
          )}
          {entry?.coming_soon && !active && (
            <Badge tone="iris">{t("plugins.comingSoon")}</Badge>
          )}
          {!active && hasRequiredLicense && licenseStatusAvailable && entry && !entry.coming_soon && !hasLicense && (
            <Button
              variant="ghost"
              type="button"
              icon={contactSales ? <MessageSquare className="h-4 w-4" /> : <ExternalLink className="h-4 w-4" />}
              className="plugin-buy-button focus-visible:ring-2 focus-visible:ring-iris focus-visible:ring-offset-2 focus-visible:ring-offset-surface"
              onClick={() => onBuy(entry)}
            >
              {t(contactSales ? "plugins.contactSales" : "plugins.buy")}
            </Button>
          )}
        </div>

        {cluster && onManageCluster && (
          <button
            type="button"
            data-testid={`plugin-cluster-summary-${code}`}
            onClick={onManageCluster}
            className="text-left text-[0.7rem] text-muted underline-offset-2 hover:text-fg hover:underline"
          >
            {t("plugins.cluster.summary", { installed: cluster.installed, total: cluster.total })}
            {cluster.updates > 0 && ` · ${t("plugins.cluster.summaryUpdates", { count: cluster.updates })}`}
          </button>
        )}
        {deactivateFailedCode === code && (
          <p role="alert" className="text-xs text-rose">{t("plugins.deactivateFailed")}</p>
        )}
        {githubFailedId === catalogInstallId && (
          <p role="alert" className="break-words text-xs text-rose">{t("plugins.githubInstallFailed")} {githubFailureMessage}</p>
        )}
        {developmentSuccess && <p role="status" className="text-xs text-aqua">{developmentSuccess}</p>}
        {developmentFailure && <p role="alert" className="break-words text-xs text-rose">{developmentFailure}</p>}

        {active && status?.available_update && !readOnly && (
          <div className="space-y-2 rounded-lg border border-iris/35 bg-iris/8 px-3 py-2.5" role="status">
            <p className="text-xs font-medium text-fg">
              {t("plugins.updateAvailable", { version: status.available_update.version })}
            </p>
            <p className="font-mono text-[0.68rem] text-muted">
              {t("plugins.updateRelease", { release_id: status.available_update.release_id })}
            </p>
            {status.available_update.changelog && (
              <p className="text-[0.7rem] leading-relaxed text-muted">{status.available_update.changelog}</p>
            )}
            <Button
              variant="primary"
              loading={busyCode === code}
              icon={<Download className="h-3.5 w-3.5" />}
              onClick={() => onApplyUpdate(code, status.available_update!.release_id)}
            >
              {t("plugins.updateApply")}
            </Button>
            {updateFailedCode === code && (
              <p role="alert" className="text-xs text-rose">{t("plugins.updateApplyFailed")}</p>
            )}
          </div>
        )}
      </div>
    </Panel>
  );
}

function GithubSourceCard({
  busy,
  failed,
  failureMessage,
  listError,
  onAdd,
}: {
  busy: boolean;
  failed: boolean;
  failureMessage: string | null;
  listError: Error | null;
  onAdd: (repositoryUrl: string) => void;
}) {
  const { t } = useI18n();
  const [repositoryUrl, setRepositoryUrl] = useState("");
  return (
    <Panel>
      <PanelHeader
        eyebrow="GitHub"
        title={t("plugins.githubSourceTitle")}
        subtitle={t("plugins.githubSourceDescription")}
        actions={<GitBranch className="h-5 w-5 text-iris" />}
      />
      <form
        className="space-y-3 px-5 py-4"
        onSubmit={(event) => {
          event.preventDefault();
          onAdd(repositoryUrl.trim());
          setRepositoryUrl("");
        }}
      >
        <label className="block">
          <span className="sr-only">{t("plugins.githubRepositoryLabel")}</span>
          <Input
            type="url"
            value={repositoryUrl}
            onChange={(event) => setRepositoryUrl(event.target.value)}
            placeholder="https://github.com/owner/repository"
            aria-label={t("plugins.githubRepositoryLabel")}
            autoComplete="url"
            required
          />
        </label>
        <Button variant="outline" type="submit" loading={busy}>
          {t("plugins.githubSourceRegister")}
        </Button>
        {listError && (
          <p role="alert" className="break-words text-xs text-rose">{t("plugins.githubListFailed")} {listError.message}</p>
        )}
        {failed && (
          <p role="alert" className="text-xs text-rose">
            {t("plugins.githubSourceFailed")}
            {failureMessage && <span className="mt-1 block break-words">{failureMessage}</span>}
          </p>
        )}
      </form>
    </Panel>
  );
}

export function Plugins() {
  const { t, locale } = useI18n();
  // A demonstration visitor browses the catalog and what is installed, read-only.
  const readOnly = isDemoUser();
  const queryClient = useQueryClient();
  const plugins = usePlugins();
  const catalog = usePublicPluginCatalog();
  const githubRepositories = useGithubRepositories();
  const node = useNode();
  // An admin manages the plugins of the workers that delegated their
  // management, one plugin at a time, from each card's Cluster dialog.
  const liveCluster = useCluster();
  const isAdmin = node.data?.profile === "admin" && !readOnly;
  const machines: ClusterMachine[] = isAdmin
    ? clusterMachines(liveCluster.data?.peers, node.data?.hostname ?? t("plugins.cluster.thisMachine"))
    : [];
  const managedCount = machines.filter((machine) => machine.nodeId !== null && !machine.withheld).length;
  const clusterReads = useMachinesPlugins(machines, managedCount > 0);
  const [clusterCode, setClusterCode] = useState<string | null>(null);
  // Local development builds install on this machine only, so every profile
  // gets them; `pom_dev_mode` is what turns them on.
  const developmentEnabled = node.data?.pom_dev_mode === true;
  const developmentSources = useDevelopmentPluginSources(developmentEnabled);
  // `?tab=` picks a tab (old links); Services moved to Pieces.
  const [searchParams] = useSearchParams();
  const askedTab = searchParams.get("tab");
  const [chosenTab, setTab] = useState<"catalog" | "develop">(askedTab === "develop" ? "develop" : "catalog");
  const tab = chosenTab;
  const [search, setSearch] = useState("");
  // Narrow screens open license activation or adding from GitHub in a dialog.
  const [sheet, setSheet] = useState<"license" | "github" | null>(null);
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(1);
  useEffect(() => {
    const timer = setTimeout(() => {
      setQuery(search.trim());
      setPage(1);
    }, 300);
    return () => clearTimeout(timer);
  }, [search]);
  // The license server searches and pages the store; the whole catalog above
  // still decides activation and names the plugins a key granted.
  // The example plugin is listed apart, in the Develop tab, so the store leaves it out
  // of the page and its total and every page fills its rows. A visitor has no Develop tab.
  const storePage = usePublicPluginCatalog({ q: query || undefined, page, perPage: PAGE_SIZE, ...(readOnly ? {} : { exclude: [EXAMPLE_PLUGIN_CODE] }) });
  const examplePlugin = usePublicPlugin(EXAMPLE_PLUGIN_CODE);
  const [licenseKey, setLicenseKey] = useState("");
  const [activateBusy, setActivateBusy] = useState(false);
  const [activateError, setActivateError] = useState(false);
  const [activatedCodes, setActivatedCodes] = useState<string[] | null>(null);
  const [busyCode, setBusyCode] = useState<string | null>(null);
  const [updateFailedCode, setUpdateFailedCode] = useState<string | null>(null);
  const [githubBusyId, setGithubBusyId] = useState<string | null>(null);
  const [githubFailedId, setGithubFailedId] = useState<string | null>(null);
  const [githubFailureMessage, setGithubFailureMessage] = useState<string | null>(null);
  const [developmentBusyRepository, setDevelopmentBusyRepository] = useState<string | null>(null);
  const [developmentFailure, setDevelopmentFailure] = useState<{ repository: string; error: DevelopmentPluginError } | null>(null);
  const [developmentResult, setDevelopmentResult] = useState<DevelopmentPluginRebuildResult | null>(null);
  const [installTarget, setInstallTarget] = useState<{ repository: GithubRepository; release: GithubRepositoryRelease; update: boolean; trusted: boolean } | null>(null);
  const [preferencesCode, setPreferencesCode] = useState<string | null>(null);
  const [preferencesError, setPreferencesError] = useState<string | null>(null);
  const [deactivateTarget, setDeactivateTarget] = useState<string | null>(null);
  const [sandboxOffTarget, setSandboxOffTarget] = useState<string | null>(null);
  const [sandboxError, setSandboxError] = useState<string | null>(null);
  const [deactivateFailedCode, setDeactivateFailedCode] = useState<string | null>(null);
  const updatesCheck = useUpdatesCheck();

  async function refreshPluginData() {
    await Promise.all([
      plugins.refetch(),
      queryClient.invalidateQueries({ queryKey: keys.pluginUi }),
    ]);
  }

  async function activate(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const key = licenseKey.trim();
    if (!key) {
      setActivateError(true);
      return;
    }
    setActivateBusy(true);
    setActivateError(false);
    setActivatedCodes(null);
    try {
      const response = await api.post<{ activated: string[] }>("/api/ui/plugins/activate", {
        license_key: key,
      });
      setLicenseKey("");
      setActivatedCodes(response.activated);
      await refreshPluginData();
    } catch {
      setActivateError(true);
      await refreshPluginData();
    } finally {
      setActivateBusy(false);
    }
  }

  async function refresh(code: string) {
    setBusyCode(code);
    try {
      await api.post(`/api/ui/plugins/${encodeURIComponent(code)}/refresh`);
    } finally {
      await refreshPluginData();
      setBusyCode(null);
    }
  }

  async function retryStart(code: string) {
    setBusyCode(code);
    try {
      await api.post(`/api/ui/plugins/${encodeURIComponent(code)}/retry`);
    } catch {
      // The card shows the new reason (`installation_error`) after the refresh.
    } finally {
      await refreshPluginData();
      setBusyCode(null);
    }
  }

  async function setSandbox(code: string, enabled: boolean) {
    setBusyCode(code);
    setSandboxError(null);
    try {
      await api.post(`/api/ui/plugins/${encodeURIComponent(code)}/sandbox`, { enabled });
    } catch (error) {
      setSandboxError(error instanceof Error ? error.message : String(error));
    } finally {
      setSandboxOffTarget(null);
      await refreshPluginData();
      setBusyCode(null);
    }
  }

  async function deactivate(code: string) {
    setBusyCode(code);
    setDeactivateFailedCode(null);
    try {
      await api.post(`/api/ui/plugins/${encodeURIComponent(code)}/deactivate`);
      setDeactivateTarget(null);
    } catch {
      setDeactivateFailedCode(code);
    } finally {
      await refreshPluginData();
      setBusyCode(null);
    }
  }

  async function applyUpdate(code: string, releaseId: string) {
    setBusyCode(code);
    setUpdateFailedCode(null);
    try {
      await api.post(`/api/ui/plugins/${encodeURIComponent(code)}/update/apply`, { release_id: releaseId });
    } catch {
      setUpdateFailedCode(code);
    } finally {
      await refreshPluginData();
      setBusyCode(null);
    }
  }

  async function runGithubAction(id: string, action: () => Promise<unknown>) {
    setGithubBusyId(id);
    setGithubFailedId(null);
    setGithubFailureMessage(null);
    try {
      await action();
    } catch (error) {
      setGithubFailedId(id);
      setGithubFailureMessage(error instanceof Error ? error.message : null);
    } finally {
      await Promise.all([githubRepositories.refetch(), refreshPluginData()]);
      setGithubBusyId(null);
    }
  }

  async function rebuildDevelopmentPlugin(source: DevelopmentPluginSource) {
    setDevelopmentBusyRepository(source.repository);
    setDevelopmentFailure(null);
    setDevelopmentResult(null);
    try {
      const result = await api.post<DevelopmentPluginRebuildResult>(
        `/api/ui/plugins/dev-sources/${encodeURIComponent(source.repository)}/rebuild-install`,
      );
      setDevelopmentResult(result);
      await Promise.all([developmentSources.refetch(), refreshPluginData()]);
    } catch (error) {
      setDevelopmentFailure({ repository: source.repository, error: developmentError(error) });
    } finally {
      setDevelopmentBusyRepository(null);
    }
  }

  function developmentErrorText(error: DevelopmentPluginError): string {
    let message: string;
    switch (error.code) {
      case "development_disabled": message = t("plugins.devDisabled"); break;
      case "unknown_repository": message = t("plugins.devUnknownRepository"); break;
      case "mount_missing": message = t("plugins.devMountMissing"); break;
      case "invalid_source": message = t("plugins.devInvalidSource"); break;
      case "plugin_not_active": message = t("plugins.devPluginInactive"); break;
      case "build_failed": message = t("plugins.devBuildFailed", { stage: error.stage ?? "build" }); break;
      case "artifact_missing": message = t("plugins.devArtifactMissing"); break;
      case "install_failed": message = t("plugins.devInstallFailed"); break;
      default: message = t("plugins.devUnknownFailure");
    }
    return typeof error.exit_code === "number"
      ? `${message} ${t("plugins.devExitCode", { code: error.exit_code })}`
      : message;
  }

  async function savePreferences(code: string, preferences: PluginPreferences) {
    setBusyCode(code);
    setPreferencesError(null);
    try {
      await api.post(`/api/ui/plugins/${encodeURIComponent(code)}/preferences`, { preferences });
      setPreferencesCode(null);
    } catch (error) {
      // The node's message says what it refused (nonexistent directory, unknown
      // key...); the generic text alone did not let anything be fixed.
      setPreferencesError(error instanceof Error ? error.message : "");
    } finally {
      await refreshPluginData();
      setBusyCode(null);
    }
  }

  const publicEntries = catalog.data?.plugins ?? [];
  const localStatuses = plugins.data ?? [];
  const repositories = githubRepositories.data ?? [];
  const localByCode = new Map(localStatuses.map((plugin) => [plugin.code, plugin]));
  const repositoryByCode = new Map(repositories.map((repository) => [repository.manifest.plugin_code, repository]));
  const developmentByCode = new Map((developmentEnabled ? developmentSources.data?.sources ?? [] : [])
    .map((source) => [source.plugin_code, source]));
  const licenseStatusByCode = new Map<string, PluginStatus>();
  for (const source of localStatuses) {
    if (source.licensed_plugins.includes(source.code)) licenseStatusByCode.set(source.code, source);
  }
  for (const source of [...localStatuses].sort((left, right) => Number(right.active) - Number(left.active) || left.code.localeCompare(right.code))) {
    for (const code of new Set(source.licensed_plugins)) {
      if (!licenseStatusByCode.has(code)) licenseStatusByCode.set(code, source);
    }
  }
  const shouldShowActivation = publicEntries.some((entry) => {
    if (entry.requires_license !== true) return false;
    const status = localByCode.get(entry.code);
    const licensed = status?.active === true
      && (status.public_install === true
        || status.licensed_plugins.includes(entry.code)
        || status.development_install !== true);
    return !licensed || status?.state === "expired" || status?.state === "revoked";
  });
  // One card per `plugin_code`: commercial catalog, GitHub repository and active
  // local state add up in the same card when they are about the same plugin. The
  // page comes from the license-server; what only exists on this node (registered
  // repository or active plugin outside the store) goes on the first page, filtered by the search.
  const pageEntries = storePage.data?.plugins ?? [];
  const catalogCodes = new Set([...publicEntries, ...pageEntries].map((entry) => entry.code));
  const needle = query.toLowerCase();
  const matchesQuery = (code: string, name?: string | null) =>
    !needle || code.toLowerCase().includes(needle) || (name ?? "").toLowerCase().includes(needle);
  const codes: string[] = [];
  const addCode = (code: string) => {
    if (!codes.includes(code)) codes.push(code);
  };
  pageEntries.forEach((entry) => addCode(entry.code));
  // What only this node knows (a mounted source, a registered repository, an active plugin
  // outside the store) is a list of its own below the store, so it never skews a page.
  const localCodes: string[] = [];
  const addLocal = (code: string) => {
    if (!codes.includes(code) && !localCodes.includes(code)) localCodes.push(code);
  };
  [...developmentByCode.values()]
    .filter((source) => !catalogCodes.has(source.plugin_code) && matchesQuery(source.plugin_code, source.display_name))
    .forEach((source) => addLocal(source.plugin_code));
  repositories
    .filter((repository) => !catalogCodes.has(repository.manifest.plugin_code)
      && matchesQuery(repository.manifest.plugin_code, repository.manifest.display_name))
    .forEach((repository) => addLocal(repository.manifest.plugin_code));
  localStatuses
    .filter((status) => status.active && !catalogCodes.has(status.code) && matchesQuery(status.code))
    .forEach((status) => addLocal(status.code));
  const cardFor = (code: string) => ({
    code,
    entry: pageEntries.find((entry) => entry.code === code)
      ?? publicEntries.find((entry) => entry.code === code)
      ?? (code === EXAMPLE_PLUGIN_CODE ? examplePlugin.data ?? null : null),
    status: localByCode.get(code) ?? null,
    repository: repositoryByCode.get(code) ?? null,
    licenseStatus: licenseStatusByCode.get(code) ?? localByCode.get(code) ?? null,
  });
  // The example plugin lives in the "Develop your plugin" tab (an older store that ignores
  // `exclude` may still send it). A visitor has no Develop tab, so it joins the list there.
  const listed = (code: string) => readOnly || code !== EXAMPLE_PLUGIN_CODE;
  const cards = codes.filter(listed).map(cardFor);
  const localCards = localCodes.filter(listed).map(cardFor);
  const total = storePage.data?.total ?? null;
  const pageCount = total === null ? 1 : Math.max(1, Math.ceil(total / PAGE_SIZE));
  // Previous / Next, drawn above and below the list.
  const pagination = (where: "top" | "bottom") => pageCount > 1 && (
    <nav aria-label={t("plugins.pagination")} data-testid={`plugins-pagination-${where}`} className="flex items-center justify-between gap-3">
      <Button
        variant="outline"
        disabled={page <= 1 || storePage.isFetching}
        icon={<ChevronLeft className="h-3.5 w-3.5" />}
        onClick={() => setPage(page - 1)}
      >
        {t("plugins.pagePrevious")}
      </Button>
      <p className="text-xs text-muted" aria-live={where === "bottom" ? "polite" : undefined}>{t("plugins.pageStatus", { page, pages: pageCount })}</p>
      <Button
        variant="outline"
        disabled={page >= pageCount || storePage.isFetching}
        onClick={() => setPage(page + 1)}
      >
        {t("plugins.pageNext")}
        <ChevronRight className="ml-1 h-3.5 w-3.5" aria-hidden="true" />
      </Button>
    </nav>
  );
  const licenseStatusAvailable = !plugins.isLoading && !plugins.isError && plugins.data !== undefined;
  const targetOs = node.data?.system.os ?? null;
  const targetArch = node.data?.system.arch ?? null;
  const deactivateCard = deactivateTarget ? cardFor(deactivateTarget) : undefined;
  const deactivateName = deactivateCard?.entry?.display_name ?? deactivateCard?.repository?.manifest.display_name ?? deactivateTarget ?? "";
  const uninstallingPublicPlugin = deactivateCard?.status?.public_install === true;
  const uninstallingLocalDevelopmentPlugin = Boolean(
    deactivateCard?.status?.development_install
      && !deactivateCard.status.public_install
      && !deactivateCard.status.licensed_plugins.includes(deactivateCard.code),
  );
  const preferencesCard = preferencesCode ? cardFor(preferencesCode) : undefined;
  const preferencesSchema = preferencesCard?.status?.preferences_schema ?? null;
  const exampleCard = cardFor(EXAMPLE_PLUGIN_CODE);
  const addRepository = (repositoryUrl: string) => void runGithubAction("add", () => api.post("/api/ui/plugins/github-repositories", {
    repository_url: repositoryUrl,
  }));

  /** The install dialog's permissions: what the release asks for and whether an update asks for more. */
  function installSandboxNote(target: { repository: GithubRepository; update: boolean }) {
    const next = target.repository.manifest.sandbox ?? null;
    const installed = cardFor(target.repository.manifest.plugin_code)?.status?.sandbox ?? null;
    const widens = target.update && sandboxWidens(installed, next);
    if (!next && !widens) return null;
    return (
      <div data-testid="install-sandbox-note" className={`rounded-lg border px-3 py-2.5 text-xs text-fg ${widens ? "border-amber/40 bg-amber/10" : "border-line bg-raised/40"}`}>
        <p className="font-medium">{t(widens ? "plugins.sandboxWidensTitle" : "plugins.sandboxAsks")}</p>
        <ul className="mt-1 list-disc space-y-0.5 pl-4 text-muted">
          {(next ? sandboxPermissions(next, t) : [t("plugins.sandboxLeaves")]).map((line) => <li key={line}>{line}</li>)}
        </ul>
      </div>
    );
  }

  /** The install dialog's routes: the public routes the release's engine registers, and whether an update adds to them. */
  function installEngineRoutesNote(target: { repository: GithubRepository; update: boolean }) {
    const code = target.repository.manifest.plugin_code;
    const next = target.repository.manifest.engine_routes ?? null;
    if (!next?.list.length) return null;
    const widens = target.update && engineRoutesWiden(cardFor(code)?.status?.engine_routes ?? null, next);
    return (
      <div data-testid="install-engine-routes-note" className={`rounded-lg border px-3 py-2.5 text-xs text-fg ${widens ? "border-amber/40 bg-amber/10" : "border-line bg-raised/40"}`}>
        <p className="font-medium">{t(widens ? "plugins.engineRoutesWidenTitle" : "plugins.engineRoutesTitle")}</p>
        <p className="mt-0.5 text-muted">{t("plugins.engineRoutesHint")}</p>
        <ul className="mt-1.5 space-y-1">
          {next.list.map((route) => (
            <li key={route.path}>
              <code className="font-mono text-[0.7rem] text-fg">{engineRoutePath(code, route)}</code>
              {route.description && <span className="ml-1.5 text-muted">{route.description}</span>}
              <span className="block text-[0.68rem] text-faint">{engineRouteDetail(route, t)}</span>
            </li>
          ))}
        </ul>
      </div>
    );
  }

  /** Registers a catalog plugin's repository and installs its newest release
   * for this node; only an unverified plugin asks first. */
  async function installLatest(code: string, repositoryUrl: string, trusted: boolean) {
    const id = `add:${code}`;
    setGithubBusyId(id);
    setGithubFailedId(null);
    setGithubFailureMessage(null);
    try {
      const repository = await api.post<GithubRepository>("/api/ui/plugins/github-repositories", {
        repository_url: repositoryUrl,
      });
      const newest = Array.isArray(repository?.releases) ? compatibleReleases(repository)[0] : undefined;
      if (!newest) {
        setGithubFailedId(id);
        setGithubFailureMessage(t("plugins.githubNoCompatibleReleases"));
        return;
      }
      // A plugin that declares a sandbox or engine routes shows what it asks for first.
      if (trusted && !repository.manifest.sandbox && !repository.manifest.engine_routes?.list.length) {
        await api.post(`/api/ui/plugins/github-repositories/${encodeURIComponent(repository.id)}/install`, {
          release_id: newest.release_id,
        });
      } else {
        setInstallTarget({ repository, release: newest, update: false, trusted });
      }
    } catch (error) {
      setGithubFailedId(id);
      setGithubFailureMessage(error instanceof Error ? error.message : null);
    } finally {
      await Promise.all([githubRepositories.refetch(), refreshPluginData()]);
      setGithubBusyId(null);
    }
  }

  /** How many of the managed machines hold `code`, and how many can update. */
  function clusterSummary(code: string, repositoryUrl: string | null, requiresLicense: boolean) {
    const live = machines.filter((machine) => !machine.withheld);
    let installed = 0;
    let updates = 0;
    for (const machine of live) {
      const read = clusterReads.get(machine.nodeId ?? "self")?.data;
      if (!read) continue;
      const state = machinePlugin(code, repositoryUrl, requiresLicense, read.statuses, read.repositories);
      if (state.version) installed += 1;
      if (state.version && state.action) updates += 1;
    }
    return { installed, total: live.length, updates };
  }

  function renderCard({ code, entry, status, repository, licenseStatus }: ReturnType<typeof cardFor>) {
    const repositoryUrl = repository?.repository_url ?? entry?.github_url ?? null;
    const requiresLicense = entry?.requires_license === true && !repository;
    return (
      <PluginCard
        key={code}
        cluster={managedCount > 0 ? clusterSummary(code, repositoryUrl, requiresLicense) : null}
        onManageCluster={managedCount > 0 && (repositoryUrl || requiresLicense) ? () => setClusterCode(code) : undefined}
        code={code}
        entry={entry}
        status={status}
        repository={repository}
        licenseStatus={licenseStatus}
        licenseStatusAvailable={licenseStatusAvailable}
        busyCode={busyCode}
        githubBusyId={githubBusyId}
        githubFailedId={githubFailedId}
        githubFailureMessage={githubFailureMessage}
        updateFailedCode={updateFailedCode}
        deactivateFailedCode={deactivateFailedCode}
        locale={locale}
        targetOs={targetOs}
        targetArch={targetArch}
        onRefresh={(target) => void refresh(target)}
        onRetry={(target) => void retryStart(target)}
        onSandbox={(target, enabled) => enabled ? void setSandbox(target, true) : setSandboxOffTarget(target)}
        onDeactivate={(target) => {
          setDeactivateFailedCode(null);
          setDeactivateTarget(target);
        }}
        onApplyUpdate={(target, releaseId) => void applyUpdate(target, releaseId)}
        onOpenPreferences={(target) => {
          setPreferencesError(null);
          setPreferencesCode(target);
        }}
        onBuy={(target) => salesByContact(target)
          ? navigateToPluginContact(target.code, { locale })
          : navigateToPluginPurchase(target.code, { locale })}
        onGithubRefresh={(id) => void runGithubAction(id, () => api.post(`/api/ui/plugins/github-repositories/${encodeURIComponent(id)}/refresh`))}
        onGithubRemove={(id) => void runGithubAction(id, () => api.del(`/api/ui/plugins/github-repositories/${encodeURIComponent(id)}`))}
        // Only the POM team's own plugins skip the unverified-code warning.
        onGithubInstall={(target, release, update) => {
          const trusted = entry?.pom_team === true;
          // A POM team plugin installs its latest release at once; anything
          // else (and every update) is confirmed first, and so is a plugin
          // that declares a sandbox, so the operator sees what it asks for.
          if (trusted && !update && !target.manifest.sandbox && !target.manifest.engine_routes?.list.length) {
            void runGithubAction(target.id, () => api.post(`/api/ui/plugins/github-repositories/${encodeURIComponent(target.id)}/install`, {
              release_id: release.release_id,
            }));
          } else {
            setInstallTarget({ repository: target, release, update, trusted });
          }
        }}
        onInstallLatest={(repositoryUrl) => void installLatest(code, repositoryUrl, entry?.pom_team === true)}
        developmentSource={developmentByCode.get(code) ?? null}
        developmentBusyRepository={developmentBusyRepository}
        developmentSuccess={developmentResult && developmentResult.plugin_code === code
          ? t("plugins.devSucceeded", { name: developmentByCode.get(code)?.display_name ?? code, duration: developmentResult.build_ms })
          : null}
        developmentFailure={developmentFailure && developmentByCode.get(code)?.repository === developmentFailure.repository
          ? developmentErrorText(developmentFailure.error)
          : null}
        onDevelopmentBuild={(source) => void rebuildDevelopmentPlugin(source)}
      />
    );
  }

  const activationPanel = (
              <Panel>
                <PanelHeader
                  eyebrow={t("plugins.activationEyebrow")}
                  title={t("plugins.formTitle")}
                  subtitle={t("plugins.formSubtitle")}
                  actions={<KeyRound className="h-5 w-5 text-iris" />}
                />
                <form className="space-y-3 px-5 py-4" onSubmit={(event) => void activate(event)}>
                  <label className="block">
                    <span className="mb-1.5 block text-[0.8rem] font-medium text-muted">{t("plugins.licenseKeyLabel")}</span>
                    <Input
                      type="password"
                      name="plugin-license-key"
                      autoComplete="off"
                      aria-label={t("plugins.licenseKeyLabel")}
                      placeholder={t("plugins.licenseKeyPlaceholder")}
                      value={licenseKey}
                      onChange={(event) => setLicenseKey(event.target.value)}
                    />
                  </label>
                  {activateError && <p role="alert" className="text-xs text-rose">{t("plugins.activationFailed")}</p>}
                  {activatedCodes && activatedCodes.length > 0 && (
                    <p role="status" className="text-xs text-aqua">
                      {t("plugins.activationSucceeded", {
                        plugins: activatedCodes.map((code) => publicEntries.find((entry) => entry.code === code)?.display_name ?? code).join(", "),
                      })}
                    </p>
                  )}
                  <Button variant="primary" type="submit" loading={activateBusy} icon={<ShieldCheck className="h-3.5 w-3.5" />}>
                    {t("plugins.activate")}
                  </Button>
                  <p className="text-xs leading-relaxed text-faint">{t("plugins.keyPrivacy")}</p>
                </form>
              </Panel>
  );
  const githubPanel = (
    <GithubSourceCard
              busy={githubBusyId === "add"}
              failed={githubFailedId === "add"}
              failureMessage={githubFailureMessage}
              listError={githubRepositories.error}
              onAdd={addRepository}
            />
  );

  return (
    <div className="flex h-full min-h-0 min-w-0 flex-col">
      <FullBleedHeader
        title={t("plugins.title")}
        subtitle={readOnly ? t("demo.readOnly") : t("plugins.subtitle")}
        actions={readOnly ? undefined : (
          <div className="flex flex-wrap items-center gap-2">
          {tab === "catalog" && <Button
            variant="outline"
            loading={updatesCheck.checking}
            icon={<RefreshCw className="h-3.5 w-3.5" />}
            aria-label={t("plugins.updatesCheck")}
            title={t("plugins.updatesCheck")}
            onClick={() => void updatesCheck.run()}
          >
            <span className="hidden sm:inline">{t("plugins.updatesCheck")}</span>
          </Button>}
          {/* Narrow screens: license activation and adding from GitHub as icons, in a dialog. */}
          {tab === "catalog" && shouldShowActivation && (
            <Button variant="outline" className="lg:hidden" data-testid="plugins-open-activation" aria-label={t("plugins.formTitle")} title={t("plugins.formTitle")} icon={<KeyRound className="h-3.5 w-3.5" />} onClick={() => setSheet("license")} />
          )}
          {tab === "catalog" && (
            <Button variant="outline" className="lg:hidden" data-testid="plugins-open-github" aria-label={t("plugins.githubSourceTitle")} title={t("plugins.githubSourceTitle")} icon={<GitBranch className="h-3.5 w-3.5" />} onClick={() => setSheet("github")} />
          )}
          </div>
        )}
      />
      <Modal open={sheet !== null} title={sheet === "github" ? t("plugins.githubSourceTitle") : t("plugins.formTitle")} titleHidden footer={null} onClose={() => setSheet(null)}>
        {sheet === "license" ? activationPanel : sheet === "github" ? githubPanel : null}
      </Modal>
      {clusterCode && (() => {
        const card = cardFor(clusterCode);
        const repositoryUrl = card?.repository?.repository_url ?? card?.entry?.github_url ?? null;
        return (
          <PluginClusterDialog
            open
            code={clusterCode}
            name={card?.entry?.display_name ?? card?.repository?.manifest.display_name ?? clusterCode}
            repositoryUrl={repositoryUrl}
            requiresLicense={card?.entry?.requires_license === true && !card?.repository}
            machines={machines}
            onClose={() => setClusterCode(null)}
          />
        );
      })()}
      {!readOnly && <Tabs
        label={t("plugins.tabsLabel")}
        value={tab}
        onChange={setTab}
        items={[
          { value: "catalog" as const, label: t("plugins.tabCatalog") },
          { value: "develop" as const, label: t("plugins.tabDevelop") },
        ]}
      />}

      {/* The search stays at the top while the apps scroll under it. */}
      {tab === "catalog" && (
        <div className="shrink-0 border-b border-line px-5 py-3">
          <label className="relative block lg:max-w-[calc(100%-22.25rem)]">
            <span className="sr-only">{t("plugins.searchLabel")}</span>
            <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-faint" aria-hidden="true" />
            <Input
              type="search"
              value={search}
              onChange={(event) => setSearch(event.target.value)}
              placeholder={t("plugins.searchPlaceholder")}
              aria-label={t("plugins.searchLabel")}
              className="pl-9"
              autoComplete="off"
            />
          </label>
        </div>
      )}
      <div className="min-h-0 min-w-0 flex-1 overflow-auto px-5 py-5">
        {tab === "catalog" && managedCount > 0 && (
          <div data-testid="plugins-cluster-banner" className="mb-4 flex items-center gap-2 rounded-lg border border-iris/30 bg-iris/8 px-3 py-2 text-xs text-fg">
            <Server className="h-4 w-4 shrink-0 text-iris" aria-hidden="true" />
            <span>{t("plugins.cluster.banner", { count: managedCount })}</span>
          </div>
        )}
        {tab === "catalog" ? (
        <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,21rem)]">
          <div className="order-2 min-w-0 space-y-4 lg:order-1">
            {pagination("top")}
            {storePage.isLoading && (
              <div role="status" aria-label={t("plugins.catalogLoading")} className="grid gap-4 xl:grid-cols-2">
                <Skeleton className="h-44 w-full" />
                <Skeleton className="h-44 w-full" />
              </div>
            )}
            {storePage.isError && (
              <ErrorState title={t("plugins.catalogError")} error={storePage.error} onRetry={() => void storePage.refetch()} />
            )}
            {plugins.isError && (
              <ErrorState title={t("plugins.licenseStatusError")} error={plugins.error} onRetry={() => void refreshPluginData()} />
            )}
            {githubRepositories.isLoading && repositories.length === 0 && (
              <p role="status" className="text-sm text-muted">{t("plugins.githubRepositoriesLoading")}</p>
            )}

            {cards.length > 0 && (
              <div className="grid gap-4 xl:grid-cols-2">
                {cards.map(renderCard)}
              </div>
            )}

            {!storePage.isLoading && !storePage.isError && licenseStatusAvailable && !githubRepositories.isLoading
              && cards.length === 0 && localCards.length === 0 && (
              <Panel>
                <Empty
                  icon={<Package className="h-5 w-5" />}
                  title={query ? t("plugins.searchEmpty", { query }) : t("plugins.catalogEmpty")}
                />
              </Panel>
            )}

            {pagination("bottom")}

            {localCards.length > 0 && (
              <section aria-labelledby="plugins-local-title" data-testid="plugins-local" className="space-y-3 border-t border-line pt-4">
                <div>
                  <h2 id="plugins-local-title" className="text-sm font-semibold text-fg">{t("plugins.localTitle")}</h2>
                  <p className="text-xs text-muted">{t("plugins.localSubtitle")}</p>
                </div>
                <div className="grid gap-4 xl:grid-cols-2">
                  {localCards.map(renderCard)}
                </div>
              </section>
            )}
          </div>

          <div className="order-1 min-w-0 space-y-4 self-start lg:order-2">
            {/* Below `lg` these two open from icons in the header, so the
                apps found by the search come first. */}
            {shouldShowActivation && !readOnly && <div className="hidden lg:block">{activationPanel}</div>}
            {!readOnly && <div className="hidden lg:block">{githubPanel}</div>}
            {developmentEnabled && (developmentSources.isError
              || (developmentSources.data && (!developmentSources.data.mount_available || developmentSources.data.sources.length === 0))) && (
              <Panel>
                <PanelHeader
                  eyebrow="Development"
                  title={t("plugins.devTitle")}
                  actions={<Hammer className="h-5 w-5 text-iris" aria-hidden="true" />}
                />
                <div className="px-5 py-4">
                  {developmentSources.isError ? (
                    <p role="alert" className="text-xs text-rose">{t("plugins.devListFailed")}</p>
                  ) : !developmentSources.data?.mount_available ? (
                    <p role="status" className="text-xs text-muted">{t("plugins.devMountMissing")}</p>
                  ) : (
                    <p role="status" className="text-xs text-muted">{t("plugins.devNoSources")}</p>
                  )}
                </div>
              </Panel>
            )}
          </div>
        </div>
        ) : (
        <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,21rem)]">
          <div className="min-w-0 space-y-4">
            <Panel className="border-iris/40 bg-iris/5">
              <PanelHeader
                eyebrow={t("plugins.developEyebrow")}
                title={t("plugins.developTitle")}
                subtitle={t("plugins.developDescription")}
                actions={<Sparkles className="h-5 w-5 text-iris" aria-hidden="true" />}
              />
              <div className="space-y-4 px-5 py-4">
                {exampleCard.entry || exampleCard.repository || developmentByCode.has(EXAMPLE_PLUGIN_CODE) ? (
                  <div className="max-w-xl">{renderCard(exampleCard)}</div>
                ) : (
                  <div className="space-y-2">
                    {examplePlugin.isLoading && <p role="status" className="text-xs text-muted">{t("plugins.catalogLoading")}</p>}
                    <Button
                      variant="primary"
                      loading={githubBusyId === `add:${EXAMPLE_PLUGIN_CODE}`}
                      icon={<Download className="h-3.5 w-3.5" />}
                      onClick={() => void installLatest(EXAMPLE_PLUGIN_CODE, EXAMPLE_PLUGIN_REPOSITORY, true)}
                    >
                      {t("plugins.githubInstall")}
                    </Button>
                    {githubFailedId === `add:${EXAMPLE_PLUGIN_CODE}` && (
                      <p role="alert" className="break-words text-xs text-rose">{t("plugins.githubSourceFailed")} {githubFailureMessage}</p>
                    )}
                  </div>
                )}
                <a
                  className="inline-flex items-center gap-1.5 text-xs font-medium text-iris underline"
                  href={EXAMPLE_PLUGIN_REPOSITORY}
                  target="_blank"
                  rel="noreferrer"
                >
                  <BookOpen className="h-3.5 w-3.5" aria-hidden="true" />
                  {t("plugins.developSource")}
                </a>
              </div>
            </Panel>
          </div>
          <div className="min-w-0 space-y-4 self-start">
            <Panel>
              <PanelHeader
                eyebrow={t("plugins.publishEyebrow")}
                title={t("plugins.publishTitle")}
                subtitle={t("plugins.publishDescription")}
                actions={<Upload className="h-5 w-5 text-iris" aria-hidden="true" />}
              />
              <div className="space-y-3 px-5 py-4">
                <p className="text-xs leading-relaxed text-muted">{t("plugins.publishReview")}</p>
                <a
                  className="inline-flex items-center gap-1.5 rounded-lg bg-iris px-3 py-2 text-xs font-medium text-white hover:bg-iris/90 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris focus-visible:ring-offset-2 focus-visible:ring-offset-surface"
                  href={PUBLISH_PLUGIN_URL}
                  target="_blank"
                  rel="noreferrer"
                >
                  <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
                  {t("plugins.publishLink")}
                </a>
              </div>
            </Panel>
          </div>
        </div>
        )}
      </div>

      {updatesCheck.dialog}
      {preferencesCard && preferencesSchema && (
        <PreferencesDialog
          open
          name={preferencesCard.entry?.display_name ?? preferencesCard.repository?.manifest.display_name ?? preferencesCard.code}
          schema={preferencesSchema}
          saved={preferencesCard.status?.preferences ?? null}
          busy={busyCode === preferencesCard.code}
          error={preferencesError}
          onSave={(preferences) => void savePreferences(preferencesCard.code, preferences)}
          onClose={() => setPreferencesCode(null)}
        />
      )}
      <Confirm
        open={installTarget !== null}
        title={installTarget
          ? t(installTarget.update ? "plugins.githubUpdateConfirmTitle" : "plugins.githubInstallConfirmTitle", { name: installTarget.repository.manifest.display_name })
          : ""}
        description={installTarget ? (
          <div className="space-y-3">
            <p>{t(installTarget.update ? "plugins.githubInstallConfirmDescription" : "plugins.githubInstallLatestDescription", { version: installTarget.release.tag_name })}</p>
            {installSandboxNote(installTarget)}
            {installEngineRoutesNote(installTarget)}
            {!installTarget.trusted && (
              <div role="alert" className="flex gap-2 rounded-lg border border-amber/40 bg-amber/10 px-3 py-2.5 text-xs text-fg">
                <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-amber" aria-hidden="true" />
                <div>
                  <p className="font-medium">{t("plugins.unverifiedTitle")}</p>
                  <p className="mt-1 leading-relaxed text-muted">{t("plugins.unverifiedWarning")}</p>
                </div>
              </div>
            )}
          </div>
        ) : ""}
        confirmLabel={installTarget?.update ? t("plugins.githubUpdate") : t("plugins.githubInstall")}
        busy={installTarget !== null && githubBusyId === installTarget.repository.id}
        onConfirm={() => {
          if (!installTarget) return;
          const { repository, release } = installTarget;
          setInstallTarget(null);
          void runGithubAction(repository.id, () => api.post(`/api/ui/plugins/github-repositories/${encodeURIComponent(repository.id)}/install`, {
            release_id: release.release_id,
          }));
        }}
        onCancel={() => setInstallTarget(null)}
      />
      <Confirm
        open={deactivateTarget !== null}
        title={uninstallingPublicPlugin
          ? t("plugins.githubUninstallConfirmTitle", { name: deactivateName })
          : uninstallingLocalDevelopmentPlugin
            ? t("plugins.devUninstallConfirmTitle", { name: deactivateName })
            : t("plugins.deactivateConfirmTitle", { name: deactivateName })}
        description={uninstallingPublicPlugin
          ? t("plugins.githubUninstallConfirmDescription")
          : uninstallingLocalDevelopmentPlugin
            ? t("plugins.devUninstallConfirmDescription")
            : t("plugins.deactivateConfirmDescription")}
        confirmLabel={uninstallingPublicPlugin
          ? t("plugins.githubUninstall")
          : uninstallingLocalDevelopmentPlugin ? t("plugins.devUninstall") : t("plugins.deactivate")}
        tone="danger"
        busy={deactivateTarget !== null && busyCode === deactivateTarget}
        onConfirm={() => deactivateTarget && void deactivate(deactivateTarget)}
        onCancel={() => setDeactivateTarget(null)}
      />
      <Confirm
        open={sandboxOffTarget !== null}
        title={t("plugins.sandboxOffTitle")}
        description={t("plugins.sandboxOffDescription")}
        confirmLabel={t("plugins.sandboxOffConfirm")}
        tone="danger"
        busy={sandboxOffTarget !== null && busyCode === sandboxOffTarget}
        onConfirm={() => sandboxOffTarget && void setSandbox(sandboxOffTarget, false)}
        onCancel={() => setSandboxOffTarget(null)}
      />
      <Modal
        open={sandboxError !== null}
        title={t("plugins.sandboxChangeFailed")}
        footer={<Button variant="ghost" onClick={() => setSandboxError(null)}>{t("common.close")}</Button>}
        onClose={() => setSandboxError(null)}
      >
        <p className="break-words">{sandboxError}</p>
      </Modal>
    </div>
  );
}
