/**
 * The top bar's networks icon, beside the Notification Center (plan task
 * 6.2): a wifi-style icon whose popover lists the own network and each
 * network this machine joined (`GET /api/ui/memberships`), with its role,
 * link state and peers, Timeline for each (`NetworkJournalDialog`) and Leave
 * for a joined one. Drawn only when the
 * machine is in at least one network besides its own; the own network alone
 * is already the top bar's network badge.
 */
import clsx from "clsx";
import { AnimatePresence, motion } from "framer-motion";
import { History, LogOut, Server, Wifi, WifiOff } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useI18n } from "../../i18n/provider";
import { api } from "../../lib/api";
import { keys, useMemberships, type RemoteMembershipView } from "../../lib/queries";
import { Confirm } from "../Confirm";
import { membershipRole } from "../MembershipsPanel";
import { NetworkJournalDialog } from "../NetworkJournal";
import { useOpenScreen } from "./systemApps";

const STATE_TONE: Record<string, string> = {
  connected: "bg-lime",
  alone: "bg-lime",
  connecting: "bg-amber",
  unreachable: "bg-rose",
};

export function NetworksMenu() {
  const openScreen = useOpenScreen();
  const { t } = useI18n();
  const memberships = useMemberships();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const [leaving, setLeaving] = useState<RemoteMembershipView | null>(null);
  const [busy, setBusy] = useState(false);
  const [timeline, setTimeline] = useState<{ id: string; name: string } | null>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onClick = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", onClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onClick);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const data = memberships.data;
  if (!data || data.remote.length === 0) return null;
  const troubled = data.remote.some((m) => m.state !== "connected");
  // The network this machine works for, delegated or not: the icon says so
  // without opening it (need-to-know workers spec, 12.6).
  const working = data.remote.find((m) => m.role === "worker" || m.serving) ?? null;
  const title = working
    ? t(working.delegated ? "memberships.workerInDelegated" : "memberships.workerIn", { name: working.label || working.name })
    : t("memberships.title");

  const leave = async () => {
    if (!leaving) return;
    setBusy(true);
    try {
      await api.del(`/api/ui/memberships/${encodeURIComponent(leaving.network_id)}`);
      await queryClient.invalidateQueries({ queryKey: keys.memberships });
    } finally {
      setBusy(false);
      setLeaving(null);
    }
  };

  // The timeline opens in a window of its own: the popover closes on any
  // click outside it, the window's included.
  const timelineButton = (networkId: string, name: string, testId: string) => (
    <button
      type="button"
      data-testid={testId}
      title={t("networkJournal.open")}
      aria-label={t("networkJournal.open")}
      onClick={() => {
        setOpen(false);
        setTimeline({ id: networkId, name });
      }}
      className="shrink-0 rounded-md p-1 text-muted hover:bg-fg/10 hover:text-fg"
    >
      <History className="h-3.5 w-3.5" />
    </button>
  );

  // The row's name opens that network's settings page: the own network's
  // information, or the joined network's own page.
  const row = (name: string, role: string, state: string, peers: number | null, testId: string, page: string, action?: React.ReactNode, serving = false) => (
    <li key={testId} data-testid={testId} data-state={state} className="flex items-center gap-2.5 rounded-xl px-2 py-1.5 hover:bg-fg/5">
      <span className={clsx("h-2 w-2 shrink-0 rounded-full", STATE_TONE[state] ?? "bg-faint")} />
      <button
        type="button"
        data-testid={`${testId}-open`}
        title={t("memberships.openPage")}
        onClick={() => {
          setOpen(false);
          openScreen(page);
        }}
        className="min-w-0 flex-1 text-left"
      >
        <div className="truncate text-[0.8rem] font-medium text-fg">
          {name}
          {serving && <span data-testid={`${testId}-serving`} className="ml-1.5 rounded-full bg-lime/15 px-1.5 py-0.5 text-[0.6rem] text-lime">{t("memberships.serving")}</span>}
        </div>
        <div className="truncate text-[0.66rem] text-muted">
          {t(`memberships.role.${role}`)} · {t(`memberships.state.${state}`)}
          {/* A visitor sees a network's models, not how many machines it has. */}
          {peers != null && <> · {t("memberships.peers", { count: peers })}</>}
        </div>
      </button>
      {action}
    </li>
  );

  return (
    <div className="relative" ref={ref}>
      <button
        onClick={() => setOpen((o) => !o)}
        data-testid="topbar-networks"
        title={title}
        aria-label={title}
        aria-expanded={open}
        className={clsx(
          "relative flex h-6 w-7 items-center justify-center rounded-md transition-colors duration-150",
          open ? "bg-fg/15 text-fg" : "text-fg/85 hover:bg-fg/10 hover:text-fg",
        )}
      >
        {troubled ? <WifiOff className="h-4 w-4" /> : <Wifi className="h-4 w-4" />}
        {troubled && <span className="absolute -right-0.5 -top-0.5 h-2.5 w-2.5 rounded-full bg-amber" />}
        {working && <Server data-testid="topbar-networks-worker" aria-hidden="true" className="absolute -bottom-0.5 -right-0.5 h-2.5 w-2.5 rounded-sm bg-surface text-lime" />}
      </button>
      <AnimatePresence>
        {open && (
          <motion.div
            initial={{ opacity: 0, y: -6, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: -6, scale: 0.98 }}
            data-testid="networks-popover"
            className="absolute right-0 top-8 z-50 w-72 rounded-2xl border border-line bg-surface/95 p-2 shadow-xl backdrop-blur"
          >
            <p className="px-2 pb-1 text-[0.72rem] font-semibold uppercase tracking-wide text-muted">{t("memberships.title")}</p>
            {/* One column the popover's width: an auto column grows to the
                longest name, the truncation never applies and the row's
                buttons fall outside the popover. */}
            <ul className="grid grid-cols-1 gap-0.5">
              {row(
                data.own.name || t("memberships.ownNetwork"),
                data.own.role,
                data.own.state,
                data.own.peers,
                "network-own",
                "/config/network",
                timelineButton(data.own.network_id, data.own.name || t("memberships.ownNetwork"), "network-timeline-own"),
                !data.worker_network_id,
              )}
              {data.remote.map((m) =>
                row(
                  m.label,
                  membershipRole(m),
                  m.state,
                  m.peers,
                  `network-${m.network_id}`,
                  `/config/networks/${encodeURIComponent(m.network_id)}`,
                  <>
                    {timelineButton(m.network_id, m.label || m.name, `network-timeline-${m.network_id}`)}
                    <button
                      type="button"
                      data-testid={`network-leave-${m.network_id}`}
                      title={t("memberships.leave")}
                      aria-label={t("memberships.leave")}
                      onClick={() => setLeaving(m)}
                      className="shrink-0 rounded-md p-1 text-muted hover:bg-fg/10 hover:text-rose"
                    >
                      <LogOut className="h-3.5 w-3.5" />
                    </button>
                  </>,
                  m.serving,
                ),
              )}
            </ul>
          </motion.div>
        )}
      </AnimatePresence>
      <Confirm
        open={leaving !== null}
        title={t("memberships.leaveTitle", { name: leaving?.label ?? "" })}
        description={t("memberships.leaveDetail")}
        confirmLabel={t("memberships.leave")}
        tone="danger"
        busy={busy}
        onConfirm={leave}
        onCancel={() => setLeaving(null)}
      />
      {timeline && <NetworkJournalDialog networkId={timeline.id} name={timeline.name} onClose={() => setTimeline(null)} />}
    </div>
  );
}
