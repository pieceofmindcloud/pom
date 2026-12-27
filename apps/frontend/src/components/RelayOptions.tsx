/**
 * Whom this machine relays for. Switches applied live by the node
 * (`/api/ui/network/relay`); an option the command line fixed for this run is
 * shown but cannot be changed here. The choices are drawn as the quick setup
 * draws its questions: the same cards in the wizard, which saves them at the
 * end, and in Network settings, which saves each change at once. Both draw
 * nothing while the internet does not reach this machine (`reachable`, from
 * the NAT report or a configured public address): behind a NAT it cannot relay for
 * anyone, so there is nothing to choose. A visitor gets a fourth choice:
 * relaying anonymously for its network (`anonymous`), where the relay admits
 * anyone holding an admin's pass and never learns who. An admin sees how
 * many visitors relay that way. Below them, whether this machine hosts the
 * public directory for other networks and which of its three parts it
 * serves (`DirectoryHostChoice`, `/api/ui/network/directory-host`), drawn
 * whether or not it is reachable.
 */
import { ArrowLeftRight, BookOpen, Check, EyeOff, Globe2, Network } from "lucide-react";
import { useEffect, useState } from "react";
import type { ReactNode } from "react";
import { KeyValue, Panel, PanelHeader } from "./ui";
import { api } from "../lib/api";
import { useToast } from "../lib/toast";
import { useI18n } from "../i18n/provider";
import { useProfile } from "../lib/profile";

export interface RelayStatus {
  everyone: boolean;
  cluster: boolean;
  transfers: boolean;
  fixed: { everyone: boolean; no_cluster: boolean; no_transfers: boolean };
  reachable: boolean;
  serving: boolean;
  /** Relays for anyone holding a pass of its network, without knowing who. */
  anonymous: boolean;
  anonymous_serving: boolean;
  /** The visitors' anonymous relays this node holds passes for. */
  anonymous_relays: number;
  /** iroh is off on this machine (the saved `--no-iroh`): it serves no relay
   * of any kind, whatever the options say (spec 2026-11-15). */
  direct_only: boolean;
  /** This machine may relay for everyone: an admin of a public network
   * (network privacy spec, 6.2). Absent from an older node: read as allowed. */
  public_role?: boolean;
}

export type RelayOption = "everyone" | "cluster" | "transfers" | "anonymous";
export type RelayChoice = Pick<RelayStatus, RelayOption>;

type Translate = (key: string, values?: Record<string, string | number>) => string;

/** What the node is doing with the options, in one line. */
export function relayStateKey(status: RelayStatus): string {
  if (status.direct_only) return "network.relayStateDirectOnly";
  if (status.everyone) return "network.relayStateEveryone";
  if (!status.cluster) return "network.relayStateOff";
  return status.reachable ? "network.relayStateCluster" : "network.relayStateUnreachable";
}

/** Whether this machine can act as a relay at all: the internet reaches it. */
export function canRelay(status: RelayStatus | null): status is RelayStatus {
  return Boolean(status?.reachable);
}

/** The relay status as this machine reports it, or `null` while unknown or unavailable. */
export function useRelayStatus(enabled = true) {
  const [status, setStatus] = useState<RelayStatus | null>(null);
  useEffect(() => {
    if (!enabled) return;
    let cancelled = false;
    void api
      .get<RelayStatus>("/api/ui/network/relay")
      .then((loaded) => {
        if (!cancelled) setStatus(loaded);
      })
      // Without an answer there is nothing true to show; the choices stay out.
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [enabled]);
  return [status, setStatus] as const;
}

/**
 * The three relay choices as cards. Relaying for any network carries the
 * "Recommended" badge: the more machines relay, the better networks behind
 * routers reach each other.
 */
export function RelayChoices({ value, status, onChange, disabled = false, anonymousOffered = false, publicRole, t }: {
  value: RelayChoice;
  /** Overrides `status.public_role`: the quick setup knows the visibility it is about to save. */
  publicRole?: boolean;
  /** Offer the anonymous relay (a visitor's choice). */
  anonymousOffered?: boolean;
  /** The node's report: fixed options and whether the internet reaches it. */
  status: RelayStatus;
  onChange: (option: RelayOption, checked: boolean) => void;
  disabled?: boolean;
  t: Translate;
}) {
  // Relaying for everyone is a public role: only an admin of a public network
  // takes it, and the node refuses it otherwise. One already on can be turned off.
  const mayRelayForEveryone = publicRole ?? status.public_role ?? true;
  const rows: { option: RelayOption; icon: ReactNode; label: string; hint: string; fixed: boolean; off: boolean; badge?: string }[] = [
    {
      option: "everyone",
      icon: <Globe2 className="h-5 w-5" />,
      label: t("network.relayEveryone"),
      hint: mayRelayForEveryone ? t("network.relayEveryoneHint") : t("network.relayEveryoneNeedsPublic"),
      fixed: status.fixed.everyone,
      off: !mayRelayForEveryone && !value.everyone,
      badge: mayRelayForEveryone ? t("quickSetup.recommended") : undefined,
    },
    { option: "cluster", icon: <Network className="h-5 w-5" />, label: t("network.relayCluster"), hint: t("network.relayClusterHint"), fixed: status.fixed.no_cluster, off: false },
    // Nothing to allow when the machine relays for nobody of its network.
    { option: "transfers", icon: <ArrowLeftRight className="h-5 w-5" />, label: t("network.relayTransfers"), hint: t("network.relayTransfersHint"), fixed: status.fixed.no_transfers, off: !value.cluster },
    ...(anonymousOffered
      ? [{ option: "anonymous" as const, icon: <EyeOff className="h-5 w-5" />, label: t("network.relayAnonymous"), hint: t("network.relayAnonymousHint"), fixed: false, off: false }]
      : []),
  ];
  return (
    <div className="space-y-2" data-testid="relay-choices">
      {rows.map((row) => {
        const checked = value[row.option];
        // The mode holds every relay option: a node with iroh off serves no
        // relay of any kind, whatever the saved choices say (spec 2026-11-15).
        const locked = disabled || row.fixed || row.off || status.direct_only;
        return (
          // `relative` holds the hidden input inside its card: placed higher up
          // the page, focusing it on a click scrolled the window off its content.
          <label key={row.option} className={`relative flex items-start gap-3 rounded-lg border px-3 py-3 transition-colors ${row.option === "transfers" ? "sm:ml-8" : ""} ${checked ? "border-iris/50 bg-iris/[0.08]" : "border-line"} ${locked ? "opacity-60" : "cursor-pointer hover:border-line-strong"}`}>
            <input type="checkbox" className="sr-only" data-testid={`relay-${row.option}`} checked={checked} disabled={locked} onChange={(event) => onChange(row.option, event.target.checked)} />
            <span className={`mt-0.5 shrink-0 ${checked ? "text-iris" : "text-faint"}`}>{row.icon}</span>
            <span className="min-w-0 flex-1">
              <span className="flex flex-wrap items-center gap-2 text-sm font-medium text-fg">{row.label}{row.badge && <span className="rounded-full border border-lime/40 px-1.5 py-px text-[0.62rem] font-normal text-lime">{row.badge}</span>}</span>
              <span className="mt-0.5 block text-xs leading-relaxed text-muted">{status.direct_only ? t("network.relayDirectOnly") : row.fixed ? t("network.relayFixed") : row.hint}</span>
            </span>
            <span className={`mt-1 flex h-4 w-4 shrink-0 items-center justify-center rounded border ${checked ? "border-iris bg-iris text-white" : "border-line"}`}>{checked && <Check className="h-3 w-3" />}</span>
          </label>
        );
      })}
      <KeyValue label={t("network.relayStatus")}>
        <span data-testid="relay-state">{t(relayStateKey({ ...status, ...value }))}</span>
      </KeyValue>
    </div>
  );
}

export type DirectoryHostMode = "auto" | "on" | "off";

/** The parts of hosting, each switched on its own. */
export interface DirectoryServices {
  /** Other networks' records: kept, answered, taken and synced. */
  records: boolean;
  /** The list of the other hosts this machine knows. */
  hosts: boolean;
  /** The pkarr relay for machines the DHT does not answer. */
  pkarr_relay: boolean;
}

const DIRECTORY_SERVICES: (keyof DirectoryServices)[] = ["records", "hosts", "pkarr_relay"];

export interface DirectoryHostStatus {
  /** The saved choice. */
  mode: DirectoryHostMode;
  /** The choice in force: the command line's when `fixed`. */
  effective: DirectoryHostMode;
  fixed: boolean;
  /** What it serves while it hosts. */
  services: DirectoryServices;
  state: "hosting" | "not_hosting" | "unreachable" | "needs_public_admin" | "nothing_served";
  /** Listed on the DHT rendezvous, where other machines find hosts. */
  announces: boolean;
  hosts_known: number;
  /** An admin of a public network: the only machine `on` is saved for
   * (network privacy spec, 6.2). Absent from an older node: read as allowed. */
  public_role?: boolean;
}

const DIRECTORY_MODES: DirectoryHostMode[] = ["auto", "on", "off"];

/**
 * "Help other machines find public networks": whether this machine hosts the
 * public directory (spec 2026-12-13, section 6). Saved live; locked with the
 * reason while the command line fixed it. Draws nothing when the node does
 * not answer.
 */
export function useDirectoryHost() {
  const [status, setStatus] = useState<DirectoryHostStatus | null>(null);
  useEffect(() => {
    let cancelled = false;
    void api
      .get<DirectoryHostStatus>("/api/ui/network/directory-host")
      .then((loaded) => {
        if (!cancelled) setStatus(loaded);
      })
      // Without an answer there is nothing true to show.
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);
  return [status, setStatus] as const;
}

export function DirectoryHostChoice({ status, onSaved }: { status: DirectoryHostStatus; onSaved: (saved: DirectoryHostStatus) => void }) {
  const { t } = useI18n();
  const toast = useToast();
  const [saving, setSaving] = useState(false);

  async function save(change: { mode: DirectoryHostMode } | { services: DirectoryServices }) {
    setSaving(true);
    try {
      onSaved(await api.post<DirectoryHostStatus>("/api/ui/network/directory-host", change));
      toast.success(t("network.relaySaved"), t("network.directoryHostSaved"));
    } catch (e) {
      toast.fromError(t("network.relaySaveFailed"), e);
    } finally {
      setSaving(false);
    }
  }

  const shown = status.fixed ? status.effective : status.mode;
  const locked = saving || status.fixed;
  // `on` is a public role: the node refuses it elsewhere, so it is not offered.
  // One already saved stays drawn so it can be left.
  const onRefused = status.public_role === false && shown !== "on";
  return (
    <div className="space-y-2 rounded-lg border border-line px-3 py-3" data-testid="directory-host">
      <div className="flex items-start gap-3">
        <span className={`mt-0.5 shrink-0 ${status.state === "hosting" ? "text-iris" : "text-faint"}`}><BookOpen className="h-5 w-5" /></span>
        <span className="min-w-0 flex-1">
          <span className="block text-sm font-medium text-fg">{t("network.directoryHost")}</span>
          <span className="mt-0.5 block text-xs leading-relaxed text-muted">{status.fixed ? t("network.relayFixed") : t("network.directoryHostHint")}</span>
        </span>
      </div>
      <div className="flex flex-wrap gap-1.5 sm:ml-8" role="radiogroup" aria-label={t("network.directoryHost")}>
        {DIRECTORY_MODES.map((mode) => (
          <button
            key={mode}
            type="button"
            role="radio"
            aria-checked={shown === mode}
            data-testid={`directory-host-${mode}`}
            disabled={locked || (mode === "on" && onRefused)}
            title={mode === "on" && onRefused ? t("network.directoryHostOnNeedsPublic") : undefined}
            onClick={() => mode !== status.mode && void save({ mode })}
            className={`rounded-md border px-2.5 py-1 text-xs transition-colors ${shown === mode ? "border-iris/50 bg-iris/[0.08] text-fg" : "border-line text-muted"} ${locked || (mode === "on" && onRefused) ? "opacity-60" : "hover:border-line-strong"}`}
          >
            {t(`network.directoryHostMode.${mode}`)}
          </button>
        ))}
      </div>
      <div className="space-y-1.5 sm:ml-8" data-testid="directory-services">
        {DIRECTORY_SERVICES.map((service) => {
          const checked = status.services[service];
          // Off hosts nothing, so there is nothing to pick.
          const off = saving || shown === "off";
          return (
            <label key={service} className={`relative flex items-start gap-3 rounded-lg border px-3 py-2 transition-colors ${checked ? "border-iris/50 bg-iris/[0.08]" : "border-line"} ${off ? "opacity-60" : "cursor-pointer hover:border-line-strong"}`}>
              <input
                type="checkbox"
                className="sr-only"
                data-testid={`directory-service-${service}`}
                checked={checked}
                disabled={off}
                onChange={(event) => void save({ services: { ...status.services, [service]: event.target.checked } })}
              />
              <span className="min-w-0 flex-1">
                <span className="block text-sm text-fg">{t(`network.directoryService.${service}`)}</span>
                <span className="mt-0.5 block text-xs leading-relaxed text-muted">{t(`network.directoryServiceHint.${service}`)}</span>
              </span>
              <span className={`mt-1 flex h-4 w-4 shrink-0 items-center justify-center rounded border ${checked ? "border-iris bg-iris text-white" : "border-line"}`}>{checked && <Check className="h-3 w-3" />}</span>
            </label>
          );
        })}
      </div>
      <KeyValue label={t("network.relayStatus")}>
        <span data-testid="directory-host-state">{t(`network.directoryHostState.${status.state}`)}</span>
      </KeyValue>
    </div>
  );
}

/**
 * The live editor: each change goes to the node at once. `section` replaces
 * the panel frame with the caller's own section, drawn only once the node
 * answered, so a form never shows a question with nothing under it.
 */
export function RelayOptions({ section }: { section?: (content: ReactNode) => ReactNode }) {
  const { t } = useI18n();
  const toast = useToast();
  const { profile } = useProfile();
  const [status, setStatus] = useRelayStatus();
  const [directory, setDirectory] = useDirectoryHost();
  const [saving, setSaving] = useState(false);
  const directoryChoice = directory ? <DirectoryHostChoice status={directory} onSaved={setDirectory} /> : null;

  // An admin behind a NAT relays for nobody, but still learns how many
  // visitors relay anonymously for its network.
  const visitorRelayCount = status?.anonymous_relays ?? 0;
  const visitorRelays = profile === "admin" && status ? (
    <KeyValue label={t("network.relayVisitors")}>
      <span data-testid="relay-visitors">{t("network.relayVisitorsCount", { count: visitorRelayCount })}</span>
    </KeyValue>
  ) : null;
  if (!canRelay(status)) {
    // Not reachable: no relay to choose, but hosting the directory for the
    // machines that do reach this one is still the operator's choice.
    const shownRelays = visitorRelayCount > 0 ? visitorRelays : null;
    if (!shownRelays && !directoryChoice) return null;
    const content = (
      <div className="space-y-2">
        {shownRelays}
        {directoryChoice}
      </div>
    );
    return section ? section(content) : <Panel><PanelHeader title={t("network.relayTitle")} subtitle={t("network.relaySubtitle")} /><div className="px-5 py-4">{content}</div></Panel>;
  }

  async function save(option: RelayOption, value: boolean) {
    if (!status) return;
    setSaving(true);
    try {
      const saved = await api.post<RelayStatus>("/api/ui/network/relay", {
        everyone: status.everyone,
        cluster: status.cluster,
        transfers: status.transfers,
        anonymous: status.anonymous ?? false,
        [option]: value,
      });
      setStatus(saved);
      toast.success(t("network.relaySaved"), t("network.relaySavedDetail"));
    } catch (e) {
      toast.fromError(t("network.relaySaveFailed"), e);
    } finally {
      setSaving(false);
    }
  }

  const choices = (
    <>
      <RelayChoices value={status} status={status} disabled={saving} anonymousOffered={profile === "visitor"} onChange={(option, checked) => void save(option, checked)} t={t} />
      {visitorRelays}
      {directoryChoice}
    </>
  );
  if (section) {
    return section(
      <div className="space-y-2">
        {choices}
        <p className="text-xs text-faint">{t("quickSetup.relayLive")}</p>
      </div>,
    );
  }
  return (
    <Panel>
      <PanelHeader title={t("network.relayTitle")} subtitle={t("network.relaySubtitle")} />
      <div className="px-5 py-4">{choices}</div>
    </Panel>
  );
}
