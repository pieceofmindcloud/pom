/**
 * Whom this machine relays for (`/api/ui/network/relay`, applied live by the
 * node once saved); an option the command line fixed for this run is shown
 * but cannot be changed here. The choices are drawn as the quick setup draws
 * its questions: the same cards in the wizard and in Network settings, both
 * holding them as a draft until their Save (`useMachineNetwork`). Both draw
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
import { ArrowLeftRight, BookOpen, Check, EyeOff, Globe2, Network, Save, TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import type { ReactNode } from "react";
import { KeyValue, Panel, PanelHeader, SaveBar } from "./ui";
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

/** `on` hosts wherever the machine can (an admin of a public network the
 * internet reaches); an older node may still answer `auto`, the same thing. */
export type DirectoryHostMode = "on" | "off" | "auto";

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
  /** An admin of a public network, the only machine that hosts (network
   * privacy spec, 6.2). */
  public_role?: boolean;
}

/**
 * "Help other machines find public networks": whether this machine hosts the
 * public directory (spec 2026-12-13, section 6), read from the node. Draws
 * nothing when the node does not answer.
 */
/** An older node's `auto` is the `on` that replaced it. */
function sameAsOn(status: DirectoryHostStatus): DirectoryHostStatus {
  const on = (mode: DirectoryHostMode): DirectoryHostMode => (mode === "auto" ? "on" : mode);
  return { ...status, mode: on(status.mode), effective: on(status.effective) };
}

export function useDirectoryHost(enabled = true) {
  const [status, setStatus] = useState<DirectoryHostStatus | null>(null);
  useEffect(() => {
    if (!enabled) return;
    let cancelled = false;
    void api
      .get<DirectoryHostStatus>("/api/ui/network/directory-host")
      .then((loaded) => {
        if (!cancelled) setStatus(sameAsOn(loaded));
      })
      // Without an answer there is nothing true to show.
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [enabled]);
  return [status, setStatus] as const;
}

/** The directory choice as the screen edits it. */
export type DirectoryChoice = Pick<DirectoryHostStatus, "mode" | "services">;

function relayChoiceOf(status: RelayStatus): RelayChoice {
  return { everyone: status.everyone, cluster: status.cluster, transfers: status.transfers, anonymous: status.anonymous ?? false };
}

function sameServices(a: DirectoryServices, b: DirectoryServices): boolean {
  return DIRECTORY_SERVICES.every((service) => a[service] === b[service]);
}

/**
 * This machine's relay and directory choices as a draft: edited on screen,
 * sent only by `save` (the screen's `SaveBar`), dropped by `discard`. Each
 * part is posted only when it changed; a part the node refuses stays in the
 * draft, with the node's reason in a toast.
 */
export function useMachineNetwork(enabled = true) {
  const { t } = useI18n();
  const toast = useToast();
  const [relayStatus, setRelayStatus] = useRelayStatus(enabled);
  const [directoryStatus, setDirectoryStatus] = useDirectoryHost(enabled);
  const [relayDraft, setRelayDraft] = useState<RelayChoice | null>(null);
  const [directoryDraft, setDirectoryDraft] = useState<DirectoryChoice | null>(null);
  const relay = relayDraft ?? (relayStatus ? relayChoiceOf(relayStatus) : null);
  const directory = directoryDraft ?? (directoryStatus ? { mode: directoryStatus.mode, services: directoryStatus.services } : null);
  const relayChanged = Boolean(relayStatus && relayDraft && RELAY_OPTIONS.some((option) => relayDraft[option] !== relayChoiceOf(relayStatus)[option]));
  const modeChanged = Boolean(directoryStatus && directoryDraft && directoryDraft.mode !== directoryStatus.mode);
  const servicesChanged = Boolean(directoryStatus && directoryDraft && !sameServices(directoryDraft.services, directoryStatus.services));

  /** Sends what changed; true when every part the node was asked took it. */
  async function save(): Promise<boolean> {
    let saved = true;
    if (relayChanged && relayDraft) {
      try {
        setRelayStatus(await api.post<RelayStatus>("/api/ui/network/relay", relayDraft));
        setRelayDraft(null);
      } catch (e) {
        toast.fromError(t("network.relaySaveFailed"), e);
        saved = false;
      }
    }
    if ((modeChanged || servicesChanged) && directoryDraft) {
      try {
        setDirectoryStatus(sameAsOn(
          await api.post<DirectoryHostStatus>("/api/ui/network/directory-host", {
            ...(modeChanged ? { mode: directoryDraft.mode } : {}),
            ...(servicesChanged ? { services: directoryDraft.services } : {}),
          }),
        ));
        setDirectoryDraft(null);
      } catch (e) {
        toast.fromError(t("network.directoryHostSaveFailed"), e);
        saved = false;
      }
    }
    return saved;
  }

  return {
    relayStatus,
    directoryStatus,
    relay,
    directory,
    dirty: relayChanged || modeChanged || servicesChanged,
    setRelay: (option: RelayOption, checked: boolean) => relay && setRelayDraft({ ...relay, [option]: checked }),
    setDirectory: (change: Partial<DirectoryChoice>) => directory && setDirectoryDraft({ ...directory, ...change }),
    save,
    discard: () => {
      setRelayDraft(null);
      setDirectoryDraft(null);
    },
  };
}

export type MachineNetwork = ReturnType<typeof useMachineNetwork>;

const RELAY_OPTIONS: RelayOption[] = ["everyone", "cluster", "transfers", "anonymous"];

export function DirectoryHostChoice({ status, value, onChange, disabled = false }: {
  /** What the node saved and does now. */
  status: DirectoryHostStatus;
  /** The choice on screen, saved or not. */
  value: DirectoryChoice;
  onChange: (change: Partial<DirectoryChoice>) => void;
  disabled?: boolean;
}) {
  const { t } = useI18n();
  const on = (status.fixed ? status.effective : value.mode) !== "off";
  const locked = disabled || status.fixed;
  // Why this machine cannot host now, whatever the switch says: the parts
  // wait, locked, and come alive by themselves once it can.
  const cannot = status.state === "needs_public_admin" || status.state === "unreachable" ? status.state : null;
  return (
    <div className="space-y-2 rounded-lg border border-line px-3 py-3" data-testid="directory-host">
      {/* `relative` holds the hidden input inside its card (see the parts below). */}
      <label className={`relative flex items-start gap-3 ${locked ? "" : "cursor-pointer"}`}>
        <input
          type="checkbox"
          className="sr-only"
          data-testid="directory-host-switch"
          checked={on}
          disabled={locked}
          onChange={(event) => onChange({ mode: event.target.checked ? "on" : "off" })}
        />
        <span className={`mt-0.5 shrink-0 ${status.state === "hosting" ? "text-iris" : "text-faint"}`}><BookOpen className="h-5 w-5" /></span>
        <span className="min-w-0 flex-1">
          <span className="block text-sm font-medium text-fg">{t("network.directoryHost")}</span>
          <span className="mt-0.5 block text-xs leading-relaxed text-muted">{status.fixed ? t("network.relayFixed") : t("network.directoryHostHint")}</span>
        </span>
        <span className={`mt-1 flex h-4 w-4 shrink-0 items-center justify-center rounded border ${on ? "border-iris bg-iris text-white" : "border-line"} ${locked ? "opacity-60" : ""}`}>{on && <Check className="h-3 w-3" />}</span>
      </label>
      {on && cannot && (
        <p className="flex items-start gap-2 text-xs text-amber sm:ml-8" data-testid="directory-host-cannot">
          <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />{t(`network.directoryHostCannot.${cannot}`)}
        </p>
      )}
      <div className="space-y-1.5 sm:ml-8" data-testid="directory-services">
        {DIRECTORY_SERVICES.map((service) => {
          const checked = value.services[service];
          // Nothing to pick while it hosts nothing: off, or unable to.
          const off = disabled || !on || cannot !== null;
          return (
            // `relative` holds the hidden input inside its card: placed higher up
            // the page, focusing it on a click scrolled the window off its content.
            <label key={service} className={`relative flex items-start gap-3 rounded-lg border px-3 py-2 transition-colors ${checked ? "border-iris/50 bg-iris/[0.08]" : "border-line"} ${off ? "opacity-60" : "cursor-pointer hover:border-line-strong"}`}>
              <input
                type="checkbox"
                className="sr-only"
                data-testid={`directory-service-${service}`}
                checked={checked}
                disabled={off}
                onChange={(event) => onChange({ services: { ...value.services, [service]: event.target.checked } })}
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
 * This machine's relay and directory choices, drawn from a `useMachineNetwork`
 * draft: Network settings' form holds it beside the network's and saves both
 * with its one `SaveBar`. `section` replaces the panel frame with the caller's
 * own section, drawn only once the node answered, so a form never shows a
 * question with nothing under it.
 */
export function MachineNetworkChoices({ machine, disabled = false, section }: {
  machine: MachineNetwork;
  disabled?: boolean;
  section?: (content: ReactNode) => ReactNode;
}) {
  const { t } = useI18n();
  const { profile } = useProfile();
  const { relayStatus: status, relay, directoryStatus, directory } = machine;
  const directoryChoice = directoryStatus && directory
    ? <DirectoryHostChoice status={directoryStatus} value={directory} disabled={disabled} onChange={machine.setDirectory} />
    : null;

  // An admin behind a NAT relays for nobody, but still learns how many
  // visitors relay anonymously for its network.
  const visitorRelayCount = status?.anonymous_relays ?? 0;
  const visitorRelays = profile === "admin" && status ? (
    <KeyValue label={t("network.relayVisitors")}>
      <span data-testid="relay-visitors">{t("network.relayVisitorsCount", { count: visitorRelayCount })}</span>
    </KeyValue>
  ) : null;
  let content: ReactNode;
  if (!canRelay(status) || !relay) {
    // Not reachable: no relay to choose, but hosting the directory for the
    // machines that do reach this one is still the operator's choice.
    const shownRelays = visitorRelayCount > 0 ? visitorRelays : null;
    if (!shownRelays && !directoryChoice) return null;
    content = (
      <div className="space-y-2">
        {shownRelays}
        {directoryChoice}
      </div>
    );
  } else {
    content = (
      <div className="space-y-2">
        <RelayChoices value={relay} status={status} disabled={disabled} anonymousOffered={profile === "visitor"} onChange={machine.setRelay} t={t} />
        {visitorRelays}
        {directoryChoice}
      </div>
    );
  }
  return section ? section(content) : <Panel><PanelHeader title={t("network.relayTitle")} subtitle={t("network.relaySubtitle")} /><div className="px-5 py-4">{content}</div></Panel>;
}

/**
 * The same choices on their own, for a machine that does not edit the
 * network: a panel with its own `SaveBar`.
 */
export function RelayOptions() {
  const { t } = useI18n();
  const toast = useToast();
  const machine = useMachineNetwork();
  const [saving, setSaving] = useState(false);

  async function save() {
    setSaving(true);
    try {
      if (await machine.save()) toast.success(t("network.relaySaved"), t("network.relaySavedDetail"));
    } finally {
      setSaving(false);
    }
  }

  return (
    <MachineNetworkChoices
      machine={machine}
      disabled={saving}
      section={(content) => (
        <Panel>
          <PanelHeader title={t("network.relayTitle")} subtitle={t("network.relaySubtitle")} />
          <div className="px-5 py-4">{content}</div>
          <SaveBar dirty={machine.dirty} saving={saving} saveLabel={t("network.relaySave")} icon={<Save className="h-3.5 w-3.5" />} onSave={() => void save()} onDiscard={machine.discard} />
        </Panel>
      )}
    />
  );
}
