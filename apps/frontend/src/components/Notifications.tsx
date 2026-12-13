/**
 * What this node is busy with right now — and what it has just finished.
 *
 * Everything listed here is read back from the node — slicing runs from
 * `GET /api/ui/jobs`, transfers from `GET /api/transfer/jobs`, pending offers
 * from `GET /api/transfer/offers`. None of it is browser state, so reloading
 * the page in the middle of a 17-minute transfer shows the same bar at the same
 * percentage instead of losing it.
 *
 * The bell lists **both directions** and also the recent outcome
 * (`isWorthNotifying`). Before, it showed only what was in progress, and the
 * result - completed, failed, refused - vanished from the screen the instant it
 * happened: whoever received saw the bar move and then nothing, whoever sent
 * got no notice at all that the other end had accepted or refused.
 */
import { NoticeAnswer, type NoticeAnswerBody } from "./NoticeAnswer";
import { reloadPanel } from "../lib/windowFrame";
import clsx from "clsx";
import { AnimatePresence, motion } from "framer-motion";
import {
  ArrowLeftRight,
  Bell,
  Blocks,
  Check,
  CheckCircle2,
  Download,
  Inbox,
  Info,
  ListX,
  Scissors,
  Settings2,
  ShieldAlert,
  Upload,
  UserPlus,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router-dom";
import { api } from "../lib/api";
import { bytes, duration, rate, since } from "../lib/format";
import { dismissEndedMembership, useAdminAccess, useJobs, useMemberships, useNetworkNotices, useOffers, useTransfers } from "../lib/queries";
import { dismissNetworkNotices, markNetworkNoticesSeen, readDismissedNetworkNotices, readSeenNetworkNotices } from "../lib/networkNotices";
import { NetworkJournalDialog } from "./NetworkJournal";
import {
  dismissDefaultPasswordNotice,
  markDefaultPasswordNoticeRead,
  useDefaultPasswordNoticeState,
} from "../lib/defaultPasswordNotice";
import { delegationLabel } from "../lib/adminDelegation";
import { admissionsApi, retryWaitMinutes, useAdmissionRequests, useAdmissions, type AdmissionRecord } from "../lib/admissions";
import { useProfile } from "../lib/profile";
import { useToast } from "../lib/toast";
import { isFinishedTransfer, isWorthNotifying } from "../lib/transferStatus";
import { dismissJob, markJobsSeen, readDismissedJobs, readSeenJobs, recentlyFinishedJobs } from "../lib/finishedJobs";
import { transferHash, transferTitle } from "../lib/transferLabel";
import type {
  AdminTransferOffer,
  NetworkOffer,
  TransferJob,
  TransferOffer,
} from "../lib/types";
import { Badge, Button, Empty, Progress } from "./ui";
import {
  answerPendingPluginConfirm,
  dismissPluginNotice,
  markPluginNoticeAnswered,
  markPluginNoticesRead,
  usePendingPluginConfirms,
  usePluginNotices,
  type PluginNotice,
} from "../lib/pluginInbox";
import { pluginDisplayName } from "../lib/pluginUi";
import { modelSearchRoute } from "../lib/modelSearch";
import { useI18n } from "../i18n/provider";

/** What an admin needs to decide on a candidate, in one line. */
function admissionDetail(record: AdmissionRecord, t: (key: string, values?: Record<string, string | number>) => string): string {
  const { card } = record;
  const gigabytes = (mb: number) => `${(mb / 1024).toFixed(mb >= 10 * 1024 ? 0 : 1)} GB`;
  const vram = card.gpus.reduce((sum, gpu) => sum + (gpu.vram_total_mb ?? 0), 0);
  return [
    t(`network.enrollment.${record.role}`),
    delegationLabel(record, t),
    card.relayed == null ? null : t(card.relayed ? "lobby.connectionRelayed" : "lobby.connectionDirect"),
    card.rtt_ms == null ? null : t("lobby.latency", { value: card.rtt_ms }),
    card.cpu_count > 0 ? t("lobby.cpuCount", { count: card.cpu_count }) : null,
    card.ram_total_mb > 0 ? t("lobby.ramTotal", { value: gigabytes(card.ram_total_mb) }) : null,
    card.gpus.length === 0
      ? t("lobby.noGpu")
      : `${card.gpus.map((gpu) => gpu.name).join(", ")}${vram > 0 ? ` (${gigabytes(vram)} VRAM)` : ""}`,
  ].filter(Boolean).join(" · ");
}

/** Icon, tone and status key of a transfer, in one place. */
function transferLook(job: TransferJob) {
  if (job.state === "done") {
    return { icon: <CheckCircle2 className="h-3.5 w-3.5" />, tone: "aqua" as const };
  }
  if (job.state === "failed") {
    return { icon: <X className="h-3.5 w-3.5" />, tone: "rose" as const };
  }
  if (job.state === "cancelled") {
    return { icon: <X className="h-3.5 w-3.5" />, tone: "amber" as const };
  }
  return {
    icon:
      job.direction === "sending" ? (
        <Upload className="h-3.5 w-3.5" />
      ) : (
        <Download className="h-3.5 w-3.5" />
      ),
    tone: "aqua" as const,
  };
}

function Row({
  icon,
  title,
  aside,
  detail,
  progress,
  tone,
  footer,
}: {
  icon: React.ReactNode;
  title: string;
  /** Secondary identification - the short hash of a slice. */
  aside?: string | null;
  detail?: string;
  progress?: number | null;
  tone?: "iris" | "aqua" | "amber" | "rose";
  footer?: React.ReactNode;
}) {
  const { t } = useI18n();
  // A long question (an agent's ask_user) folds: two lines of title, three of
  // detail; a click on the text or "More details" opens it whole.
  const long = title.length > 90 || (detail?.length ?? 0) > 180;
  const [open, setOpen] = useState(false);
  const folded = long && !open;
  return (
    <div className="flex gap-3 px-4 py-3">
      <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-line bg-raised text-muted">
        {icon}
      </div>
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline gap-2">
          <p
            className={clsx(
              "text-[0.83rem] font-medium text-fg",
              long ? (folded ? "line-clamp-2 cursor-pointer break-words" : "cursor-pointer whitespace-pre-wrap break-words") : "truncate",
            )}
            title={long ? undefined : title}
            onClick={long ? () => setOpen((value) => !value) : undefined}
          >
            {title}
          </p>
          {aside && (
            <span className="shrink-0 font-mono text-[0.68rem] text-faint" title={aside}>
              {aside}
            </span>
          )}
        </div>
        {detail && (
          <p className={clsx("mt-0.5 text-xs leading-relaxed text-muted", long ? (folded ? "line-clamp-3 break-words" : "whitespace-pre-wrap break-words") : "break-path")}>
            {detail}
          </p>
        )}
        {long && (
          <button
            type="button"
            onClick={() => setOpen((value) => !value)}
            aria-expanded={open}
            className="mt-1 text-[0.7rem] font-medium text-iris hover:underline"
          >
            {open ? t("notifications.lessDetails") : t("notifications.moreDetails")}
          </button>
        )}
        {progress !== undefined && (
          <Progress value={progress} tone={tone ?? "iris"} className="mt-2" />
        )}
        {footer && <div className="mt-2 flex items-center gap-2">{footer}</div>}
      </div>
    </div>
  );
}

type AuthorityOffer = AdminTransferOffer;

function isAuthorityOffer(offer: NetworkOffer): offer is AuthorityOffer {
  return offer.kind === "principal_transfer";
}

function isSliceOffer(offer: NetworkOffer): offer is TransferOffer {
  return !offer.kind || offer.kind === "slice";
}

/** Whether a confirmation notice still takes an answer. */
function noticeOpen(notice: PluginNotice): boolean {
  if (notice.answered) return false;
  return !notice.expiresAt || Date.parse(notice.expiresAt) > Date.now();
}

/**
 * Answers a confirmation notice (`POST /api/ui/notifications/:id/answer`).
 * The first answer wins: a `409` means another tab answered or it expired.
 */
async function answerNotice(id: string, body: NoticeAnswerBody, label?: string) {
  try {
    await api.post(`/api/ui/notifications/${encodeURIComponent(id)}/answer`, body);
    markPluginNoticeAnswered(id, body.action ?? body.actions?.[0] ?? "text", label);
  } catch (error) {
    const status = (error as { status?: unknown } | null)?.status;
    if (status === 409 || status === 404) {
      markPluginNoticeAnswered(id, "expired");
    }
  }
}

function noticeIcon(notice: PluginNotice) {
  switch (notice.level) {
    case "success":
      return <CheckCircle2 className="h-3.5 w-3.5 text-aqua" />;
    case "warning":
      return <Info className="h-3.5 w-3.5 text-amber" />;
    case "error":
      return <X className="h-3.5 w-3.5 text-rose" />;
    default:
      return <Info className="h-3.5 w-3.5" />;
  }
}

function isPendingOffer(offer: NetworkOffer): boolean {
  return !offer.status || offer.status === "pending";
}

export function Notifications({ variant = "popover", open: centerOpen = false, onCount }: {
  /** `center`: drawn as a widget of the Notification Center, which says when it is open. */
  variant?: "popover" | "center";
  open?: boolean;
  /** The unread count, for the button that opens the Notification Center. */
  onCount?: (count: number) => void;
} = {}) {
  const { t, locale } = useI18n();
  const [ownOpen, setOwnOpen] = useState(false);
  const open = variant === "center" ? centerOpen : ownOpen;
  const setOpen = (next: boolean | ((was: boolean) => boolean)) => setOwnOpen(next);
  const ref = useRef<HTMLDivElement>(null);
  const navigate = useNavigate();
  const toast = useToast();

  const { profile } = useProfile();
  // A visitor holds no model: its node refuses the job and transfer routes.
  const holdsModels = Boolean(profile) && profile !== "visitor";
  const jobs = useJobs(holdsModels);
  const transfers = useTransfers(holdsModels);
  const offers = useOffers(holdsModels);
  // Machines asking to join this network (for its admin), and the answers to
  // what this machine asked of other networks.
  // Any admin approves a machine; a secondary's decision goes to the principal.
  const admissions = useAdmissions(profile === "admin");
  const admissionRequests = useAdmissionRequests();
  const pendingAdmissions = (admissions.data ?? []).filter((record) => record.status === "pending");
  // An answer to something this machine asked. A standing approval (it was
  // admitted before) answers nothing and is shown in the lobby instead.
  const answeredRequests = (admissionRequests.data ?? []).filter((request) => request.status !== "pending" && !request.standing);
  // Networks that ended this machine's membership: banned, or a visitor's
  // approval expired after a day unseen. Kept until dismissed.
  const memberships = useMemberships();
  const endedMemberships = memberships.data?.ended ?? [];
  async function dismissEnded(networkId: string) {
    try {
      await dismissEndedMembership(networkId);
      await memberships.refetch();
    } catch (e) {
      toast.fromError(t("notifications.endedDismissFailed"), e);
    }
  }
  // What a network's admins changed about this machine's standing there
  // (settings, the deployments it may see, whether it may use the models),
  // from the networks' timelines. Unread until the bell opens; removed here only.
  const networkNotices = useNetworkNotices();
  const [seenNetworkNotices, setSeenNetworkNotices] = useState<ReadonlySet<number>>(() => readSeenNetworkNotices());
  const [dismissedNetworkNotices, setDismissedNetworkNotices] = useState<ReadonlySet<number>>(() => readDismissedNetworkNotices());
  const shownNetworkNotices = (networkNotices.data ?? []).filter((notice) => !dismissedNetworkNotices.has(notice.id));
  const unreadNetworkNotices = shownNetworkNotices.filter((notice) => !seenNetworkNotices.has(notice.id));
  const [timeline, setTimeline] = useState<{ id: string; name: string } | null>(null);
  const [joinKey, setJoinKey] = useState<string | null>(null);
  async function joinApproved(key: string) {
    setJoinKey(key);
    try {
      await admissionsApi.join(key);
      window.setTimeout(() => reloadPanel(), 1500);
    } catch (e) {
      toast.fromError(t("lobby.joinFailed"), e);
      setJoinKey(null);
    }
  }

  const running = (jobs.data?.jobs ?? []).filter((j) => j.state === "running");
  // What just ended (a deploy, a slicing run) stays with its outcome, unread
  // until the bell is opened (`lib/finishedJobs.ts`).
  const [seenJobs, setSeenJobs] = useState<ReadonlySet<string>>(() => readSeenJobs());
  const [dismissedJobs, setDismissedJobs] = useState<ReadonlySet<string>>(() => readDismissedJobs());
  const finished = recentlyFinishedJobs(jobs.data?.jobs ?? []).filter((j) => !dismissedJobs.has(j.id));
  const unreadFinished = finished.filter((j) => !seenJobs.has(j.id));
  // What is in progress **and** what has just finished: the outcome is the half of the
  // notification that was missing, in both directions.
  const moving = (transfers.data?.jobs ?? []).filter((transfer) => isWorthNotifying(transfer));
  const waiting = offers.data?.offers ?? [];
  const sliceOffers = waiting.filter(isSliceOffer);
  const authorityOffers = waiting.filter(isAuthorityOffer);
  // Plugin questions (`notification.confirm`): wait here like an
  // offer, and the answer goes back to the window of the plugin that asked.
  const pluginConfirms = usePendingPluginConfirms();
  // Plugin notices (`notification.notify`): message only. They count while
  // unread and become read when the bell is opened; the "new" highlight applies
  // to this opening.
  const pluginNotices = usePluginNotices();
  const unreadNotices = pluginNotices.filter((notice) => !notice.read).length;
  const [freshNotices, setFreshNotices] = useState<ReadonlySet<string>>(new Set());
  // The default administrative password: one notice per start of the node
  // (`boot_id`). Read when the bell opens, gone once dismissed; ignoring it is
  // allowed, so it never blocks anything.
  const access = useAdminAccess();
  const bootId = access.data?.boot_id ?? "";
  const passwordNoticeState = useDefaultPasswordNoticeState(bootId);
  const passwordNotice = Boolean(access.data?.default_password) && passwordNoticeState !== "dismissed";
  const passwordNoticeUnread = passwordNotice && passwordNoticeState === "unread";
  const [passwordNoticeFresh, setPasswordNoticeFresh] = useState(false);
  const count = running.length + unreadFinished.length + moving.length + waiting.length + pluginConfirms.length + unreadNotices
    + pendingAdmissions.length + answeredRequests.length + endedMemberships.length
    + unreadNetworkNotices.length + (passwordNoticeUnread ? 1 : 0);
  const hasItems = passwordNotice
    || running.length + finished.length + moving.length + waiting.length + pluginConfirms.length + pluginNotices.length
      + pendingAdmissions.length + answeredRequests.length + endedMemberships.length + shownNetworkNotices.length > 0;

  useEffect(() => {
    if (!open) {
      setPasswordNoticeFresh(false);
      return;
    }
    if (!passwordNoticeUnread) return;
    setPasswordNoticeFresh(true);
    markDefaultPasswordNoticeRead(bootId);
  }, [open, passwordNoticeUnread, bootId]);

  useEffect(() => {
    if (!open || unreadNetworkNotices.length === 0) return;
    setSeenNetworkNotices(markNetworkNoticesSeen(unreadNetworkNotices.map((notice) => notice.id)));
  }, [open, unreadNetworkNotices]);

  useEffect(() => {
    if (!open || unreadFinished.length === 0) return;
    setSeenJobs(markJobsSeen(unreadFinished.map((job) => job.id)));
  }, [open, unreadFinished]);

  useEffect(() => {
    if (!open || unreadNotices === 0) return;
    setFreshNotices((current) => new Set([
      ...current,
      ...pluginNotices.filter((notice) => !notice.read).map((notice) => notice.id),
    ]));
    markPluginNoticesRead();
  }, [open, unreadNotices, pluginNotices]);

  useEffect(() => {
    if (!open) setFreshNotices(new Set());
  }, [open]);

  useEffect(() => onCount?.(count), [count, onCount]);

  useEffect(() => {
    if (!open || variant === "center") return;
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
  }, [open, variant]);

  async function answerOffer(offer: NetworkOffer, accept: boolean) {
    try {
      await api.post(`/api/transfer/offers/${offer.id}/${accept ? "accept" : "reject"}`);
      const kind = offer.kind ?? "slice";
      toast.success(
        accept
          ? kind === "principal_transfer"
            ? t("notifications.principalTransferAccepted")
            : t("notifications.transferStarted")
          : kind === "principal_transfer"
            ? t("notifications.principalTransferRejected")
            : t("notifications.offerRejected"),
      );
      void offers.refetch();
      void transfers.refetch();
    } catch (e) {
      toast.fromError(t("notifications.offerFailed"), e);
    }
  }

  // What can go without an answer: finished jobs, plugin notices, ended
  // memberships and the default-password notice. Offers, questions,
  // admissions and running work stay until they are answered or end.
  const clearable = finished.length + pluginNotices.length + endedMemberships.length + shownNetworkNotices.length + (passwordNotice ? 1 : 0);
  const clearAll = () => {
    let dismissed: ReadonlySet<string> = dismissedJobs;
    for (const job of finished) dismissed = dismissJob(job.id);
    setDismissedJobs(dismissed);
    for (const notice of pluginNotices) dismissPluginNotice(notice.id);
    if (passwordNotice) dismissDefaultPasswordNotice(bootId);
    for (const ended of endedMemberships) void dismissEnded(ended.network_id);
    if (shownNetworkNotices.length > 0) setDismissedNetworkNotices(dismissNetworkNotices(shownNetworkNotices.map((notice) => notice.id)));
  };
  const downloadsRoute = modelSearchRoute();
  const go = (path: string) => {
    setOpen(false);
    navigate(path);
  };
  const footerIcon = "flex h-7 w-7 items-center justify-center rounded-md text-muted transition-colors hover:bg-line/40 hover:text-fg disabled:opacity-40 disabled:hover:bg-transparent";

  const content = (
    <>
            <div className="flex items-center justify-between border-b border-line px-4 py-3">
              <span className="font-display text-sm font-semibold text-fg">
                {t("notifications.title")}
              </span>
              <Badge tone={count ? "iris" : "neutral"} mono>
                {count}
              </Badge>
            </div>

            <div className="max-h-[26rem] divide-y divide-line overflow-y-auto">
              {!hasItems && (
                <Empty icon={<Inbox className="h-5 w-5" />} title={t("notifications.empty")}>
                  {t("notifications.emptyDetail")}
                </Empty>
              )}

              {passwordNotice && (
                <div data-testid="default-password-notice">
                  <Row
                    icon={<ShieldAlert className="h-3.5 w-3.5 text-amber" />}
                    title={t("notifications.defaultPasswordTitle")}
                    detail={t("firstRun.defaultPasswordNotice")}
                    footer={
                      <>
                        {passwordNoticeFresh && <Badge tone="iris">{t("notifications.pluginNoticeNew")}</Badge>}
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() => {
                            setOpen(false);
                            navigate("/config/password");
                          }}
                        >
                          {t("firstRun.defaultPasswordChange")}
                        </Button>
                        <button
                          type="button"
                          onClick={() => dismissDefaultPasswordNotice(bootId)}
                          aria-label={t("notifications.pluginNoticeDismiss")}
                          title={t("notifications.pluginNoticeDismiss")}
                          className="ml-auto inline-flex h-6 w-6 items-center justify-center rounded-md text-faint hover:bg-line/40 hover:text-fg"
                        >
                          <X className="h-3.5 w-3.5" aria-hidden="true" />
                        </button>
                      </>
                    }
                  />
                </div>
              )}

              {pendingAdmissions.map((record) => (
                <div key={record.node_id} data-testid={`admission-${record.node_id}`}>
                  <Row
                    icon={<UserPlus className="h-3.5 w-3.5 text-aqua" />}
                    title={t("notifications.admissionTitle", { name: record.card.hostname || record.node_id.slice(0, 12) })}
                    aside={record.node_id.slice(0, 12)}
                    detail={admissionDetail(record, t)}
                    footer={
                      <>
                        {/* The decision is taken inside the candidate's thread, after talking. */}
                        <Button size="sm" variant="primary" onClick={() => { setOpen(false); navigate(`/network-chat?lobby=${encodeURIComponent(record.node_id)}`); }}>
                          {t("notifications.admissionTalk")}
                        </Button>
                      </>
                    }
                  />
                </div>
              ))}

              {endedMemberships.map((ended) => (
                <div key={ended.network_id} data-testid={`membership-ended-${ended.network_id}`}>
                  <Row
                    icon={<UserPlus className="h-3.5 w-3.5 text-rose" />}
                    title={t(ended.reason === "expired" ? "notifications.membershipExpired" : "notifications.membershipBanned", { name: ended.name })}
                    detail={t(ended.reason === "expired" ? "notifications.membershipExpiredDetail" : "notifications.membershipBannedDetail")}
                    footer={
                      <>
                        {ended.reason === "expired" && (
                          <Button size="sm" variant="primary" onClick={() => { setOpen(false); navigate("/networks"); }}>
                            {t("notifications.membershipAskAgain")}
                          </Button>
                        )}
                        <Button size="sm" variant="ghost" onClick={() => void dismissEnded(ended.network_id)}>
                          {t("notifications.dismiss")}
                        </Button>
                      </>
                    }
                  />
                </div>
              ))}

              {shownNetworkNotices.map((notice) => (
                <div key={notice.id} data-testid={`network-notice-${notice.id}`}>
                  <Row
                    icon={<Settings2 className="h-3.5 w-3.5 text-sky" />}
                    title={t("notifications.networkNotice", { name: notice.network_name })}
                    detail={notice.summary}
                    footer={
                      <>
                        <Button size="sm" variant="primary" onClick={() => setTimeline({ id: notice.network_id, name: notice.network_name })}>
                          {t("networkJournal.open")}
                        </Button>
                        <Button size="sm" variant="ghost" onClick={() => setDismissedNetworkNotices(dismissNetworkNotices([notice.id]))}>
                          {t("notifications.dismiss")}
                        </Button>
                      </>
                    }
                  />
                </div>
              ))}

              {answeredRequests.map((request) => (
                <div key={request.key} data-testid={`admission-answer-${request.key}`}>
                  <Row
                    icon={<UserPlus className={clsx("h-3.5 w-3.5", request.status === "approved" ? "text-lime" : "text-rose")} />}
                    title={t(request.status === "approved" ? "notifications.requestApproved" : "notifications.requestRejected", { name: request.name || request.key })}
                    detail={
                      request.status === "approved"
                        ? t("lobby.joinDetail")
                        : retryWaitMinutes(request.retry_at) > 0
                          ? t("lobby.admissionRejectedWait", { minutes: retryWaitMinutes(request.retry_at) })
                          : t("lobby.admissionRejectedMayAsk")
                    }
                    footer={
                      <>
                        {request.status === "approved" && (
                          <Button size="sm" variant="primary" loading={joinKey === request.key} onClick={() => void joinApproved(request.key)}>
                            {t("lobby.joinNow")}
                          </Button>
                        )}
                        <Button size="sm" variant="ghost" onClick={() => void admissionsApi.forget(request.key).then(() => admissionRequests.refetch())}>
                          {t("notifications.pluginNoticeDismiss")}
                        </Button>
                      </>
                    }
                  />
                </div>
              ))}

              {pluginNotices.map((notice) => (
                <Row
                  key={notice.id}
                  icon={noticeIcon(notice)}
                  title={notice.title}
                  aside={pluginDisplayName(notice.code, locale)}
                  detail={notice.body || undefined}
                  footer={
                    <>
                      {notice.actions && noticeOpen(notice) && (notice.multiple || notice.allowText || notice.actions.some((action) => action.recommended) ? (
                        <NoticeAnswer
                          options={notice.actions}
                          multiple={notice.multiple}
                          allowText={notice.allowText}
                          onAnswer={(body, label) => void answerNotice(notice.id, body, label)}
                        />
                      ) : notice.actions.map((action, index) => (
                        <Button
                          key={action.id}
                          size="sm"
                          variant={index === 0 ? "primary" : "ghost"}
                          onClick={() => void answerNotice(notice.id, { action: action.id })}
                        >
                          {action.label}
                        </Button>
                      )))}
                      {notice.actions && !noticeOpen(notice) && (
                        <span className="text-xs text-muted">
                          {notice.answered && notice.answered !== "expired"
                            ? t("notifications.pluginNoticeAnswered", {
                              action: notice.answeredLabel ?? notice.actions.find((action) => action.id === notice.answered)?.label ?? notice.answered,
                            })
                            : t("notifications.pluginNoticeExpired")}
                        </span>
                      )}
                      {freshNotices.has(notice.id) && <Badge tone="iris">{t("notifications.pluginNoticeNew")}</Badge>}
                      <span className="font-mono text-[0.7rem] text-faint">
                        {t(notice.source === "network" ? "notifications.pluginNoticeNetwork" : "notifications.pluginNoticeLocal")} · {since(notice.createdAt)}
                      </span>
                      <button
                        type="button"
                        onClick={() => dismissPluginNotice(notice.id)}
                        aria-label={t("notifications.pluginNoticeDismiss")}
                        title={t("notifications.pluginNoticeDismiss")}
                        className="ml-auto inline-flex h-6 w-6 items-center justify-center rounded-md text-faint hover:bg-line/40 hover:text-fg"
                      >
                        <X className="h-3.5 w-3.5" aria-hidden="true" />
                      </button>
                    </>
                  }
                />
              ))}

              {pluginConfirms.map((confirm) => (
                <Row
                  key={confirm.id}
                  icon={<Blocks className="h-3.5 w-3.5" />}
                  title={confirm.request.title}
                  aside={pluginDisplayName(confirm.code, locale)}
                  detail={confirm.request.body || t("notifications.pluginConfirmDetail", { plugin: pluginDisplayName(confirm.code, locale) })}
                  footer={
                    <>
                      <Button
                        size="sm"
                        variant={confirm.request.tone === "danger" ? "danger" : "primary"}
                        icon={<Check className="h-3.5 w-3.5" />}
                        onClick={() => answerPendingPluginConfirm(confirm.id, "accepted")}
                      >
                        {confirm.request.acceptLabel || t("notifications.accept")}
                      </Button>
                      <Button
                        size="sm"
                        variant="ghost"
                        icon={<X className="h-3.5 w-3.5" />}
                        onClick={() => answerPendingPluginConfirm(confirm.id, "cancelled")}
                      >
                        {confirm.request.cancelLabel || t("notifications.reject")}
                      </Button>
                    </>
                  }
                />
              ))}

              {running.map((j) => (
                <Row
                  key={j.id}
                  icon={<Scissors className="h-3.5 w-3.5" />}
                  title={j.title ?? j.step}
                  detail={j.message ? j.message : undefined}
                  progress={j.progress}
                  footer={
                    <span className="font-mono text-[0.7rem] text-faint">
                      {t("notifications.started")} {since(j.started_at)}
                    </span>
                  }
                />
              ))}

              {finished.map((j) => (
                <Row
                  key={j.id}
                  icon={j.state === "done" ? <CheckCircle2 className="h-3.5 w-3.5" /> : <X className="h-3.5 w-3.5" />}
                  tone={j.state === "done" ? "aqua" : "rose"}
                  title={j.title ?? j.step}
                  // The reason is the half that matters when it failed; a
                  // finished job's last step says nothing new.
                  detail={j.state === "failed" && j.message ? j.message : undefined}
                  footer={
                    <>
                      <span className="font-mono text-[0.7rem] text-faint">
                        {t(j.state === "done" ? "notifications.jobDone" : "notifications.jobFailed")}{" "}
                        {j.finished_at ? since(j.finished_at) : ""}
                      </span>
                      <button
                        type="button"
                        onClick={() => setDismissedJobs(dismissJob(j.id))}
                        aria-label={t("notifications.jobDismiss")}
                        title={t("notifications.jobDismiss")}
                        className="ml-auto inline-flex h-6 w-6 items-center justify-center rounded-md text-faint hover:bg-line/40 hover:text-fg"
                      >
                        <X className="h-3.5 w-3.5" aria-hidden="true" />
                      </button>
                    </>
                  }
                />
              ))}

              {moving.map((job) => {
                const look = transferLook(job);
                const done = isFinishedTransfer(job.state);
                return (
                  <Row
                    key={job.id}
                    icon={look.icon}
                    title={transferTitle(job)}
                    aside={transferHash(job.name)}
                    detail={[
                      t(
                        job.direction === "sending"
                          ? "notifications.transferTo"
                          : "notifications.transferFrom",
                        { host: job.peer_host },
                      ),
                      // The reason matters when it went wrong, and the step while
                      // it runs. On a `done` the detail is the destination path -
                      // noise for a summary, and the Transfers screen has it.
                      job.state === "done" ? "" : job.detail,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                    // A finished transfer has no bar: it is no longer
                    // running, and a bar stuck at 100% suggests that it is.
                    progress={
                      done
                        ? undefined
                        : job.bytes_total > 0
                          ? (job.bytes_done / job.bytes_total) * 100
                          : null
                    }
                    tone={look.tone}
                    footer={
                      <span className="font-mono text-[0.7rem] text-faint">
                        {done
                          ? t(`notifications.state.${job.state}`, {
                              size: bytes(job.bytes_total),
                            })
                          : t("notifications.downloadProgress", {
                              done: bytes(job.bytes_done),
                              total: bytes(job.bytes_total),
                              rate: rate(job.bytes_per_sec),
                              remaining: job.eta_secs != null ? duration(job.eta_secs) : "",
                            })}
                      </span>
                    }
                  />
                );
              })}

              {sliceOffers.map((o) => (
                <Row
                  key={o.id}
                  icon={<Inbox className="h-3.5 w-3.5" />}
                  // What is being offered is the title; who offers and
                  // how much it weighs are the subtitle. Otherwise, "atena wants to
                  // send qwen3:8b · L0-15" does not fit on one line and the range of
                  // layers - the information that decides - is precisely what the
                  // ellipsis eats.
                  title={transferTitle({
                    name: o.name,
                    model_label: o.pom?.model.label,
                    start_layer: o.start_layer,
                    end_layer: o.end_layer,
                  })}
                  aside={transferHash(o.name)}
                  // The full path on the source machine filled five
                  // lines of the panel and does not help to decide. The size does: it is
                  // what one agrees to write to disk. The path stays on the
                  // Transfers screen, where there is width for it.
                  detail={t("notifications.offerTitle", {
                    host: o.from_host,
                    size: bytes(o.size_bytes),
                  })}
                  footer={
                    isPendingOffer(o) ? (
                      <>
                        <Button
                          size="sm"
                          variant="primary"
                          icon={<Check className="h-3.5 w-3.5" />}
                          onClick={() => void answerOffer(o, true)}
                        >
                          {t("notifications.accept")}
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          icon={<X className="h-3.5 w-3.5" />}
                          onClick={() => void answerOffer(o, false)}
                        >
                          {t("notifications.reject")}
                        </Button>
                      </>
                    ) : undefined
                  }
                />
              ))}

              {authorityOffers.map((offer) => {
                const pending = isPendingOffer(offer);
                return (
                  <Row
                    key={offer.id}
                    icon={<Inbox className="h-3.5 w-3.5" />}
                    title={
                      pending
                        ? t("notifications.principalTransferTitle")
                        : offer.status === "accepted"
                          ? t("notifications.principalTransferAccepted")
                          : t("notifications.principalTransferRejected")
                    }
                    detail={
                      pending
                        ? t("notifications.principalTransferDetail", { host: offer.from_host })
                        : offer.status === "accepted"
                          ? t("notifications.principalTransferAcceptedDetail", { host: offer.from_host })
                          : t("notifications.principalTransferRejectedDetail", { host: offer.from_host })
                    }
                    tone="iris"
                    footer={
                      pending ? (
                        <>
                          <Button
                            size="sm"
                            variant="primary"
                            icon={<Check className="h-3.5 w-3.5" />}
                            onClick={() => void answerOffer(offer, true)}
                          >
                            {t("notifications.accept")}
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            icon={<X className="h-3.5 w-3.5" />}
                            onClick={() => void answerOffer(offer, false)}
                          >
                            {t("notifications.reject")}
                          </Button>
                        </>
                      ) : undefined
                    }
                  />
                );
              })}
            </div>

            <div className="flex items-center gap-1 border-t border-line px-2 py-1.5">
              {authorityOffers.length > 0 && (
                <button onClick={() => go("/config/administration")} className="rounded-md px-2 py-1 text-[0.8rem] text-muted transition-colors hover:bg-line/40 hover:text-fg">
                  {t("notifications.viewAdministration")}
                </button>
              )}
              <button type="button" className={footerIcon} onClick={() => go("/transfers")} aria-label={t("notifications.allTransfers")} title={t("notifications.allTransfers")}>
                <ArrowLeftRight className="h-4 w-4" />
              </button>
              {downloadsRoute && (
                <button type="button" className={footerIcon} onClick={() => go(`${downloadsRoute}?tab=downloads`)} aria-label={t("notifications.downloads")} title={t("notifications.downloads")}>
                  <Download className="h-4 w-4" />
                </button>
              )}
              <button
                type="button"
                data-testid="notifications-clear-all"
                className={clsx(footerIcon, "ml-auto")}
                disabled={clearable === 0}
                onClick={clearAll}
                aria-label={t("notifications.clearAll")}
                title={t("notifications.clearAll")}
              >
                <ListX className="h-4 w-4" />
              </button>
            </div>
    </>
  );

  // Outside the popover, which closes on a click elsewhere: the timeline
  // stays open over the screen once it is asked for.
  const timelineDialog = timeline
    ? <NetworkJournalDialog networkId={timeline.id} name={timeline.name} onClose={() => setTimeline(null)} />
    : null;

  if (variant === "center") {
    // Nothing to show: no card at all in the Notification Center.
    if (!open || !hasItems) return timelineDialog;
    return (
      <>
        <section data-testid="center-notifications" className="pom-widget overflow-hidden">
          {content}
        </section>
        {timelineDialog}
      </>
    );
  }

  return (
    <div className="relative" ref={ref}>
      <button
        onClick={() => setOpen((o) => !o)}
        aria-label={t("notifications.activityAria", { count })}
        aria-expanded={open}
        className={clsx(
          "relative flex h-6 w-7 items-center justify-center rounded-md transition-colors duration-150",
          open ? "bg-fg/15 text-fg" : "text-fg/85 hover:bg-fg/10 hover:text-fg",
        )}
      >
        <Bell className="h-[15px] w-[15px]" />
        {count > 0 && (
          <span className="absolute -right-0.5 -top-0.5 flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-[#ff3b30] px-[3px] text-[0.55rem] font-semibold leading-none text-white">
            {count}
          </span>
        )}
      </button>

      <AnimatePresence>
        {open && (
          <motion.div
            initial={{ opacity: 0, y: -6, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: -6, scale: 0.98 }}
            transition={{ duration: 0.16, ease: [0.22, 1, 0.36, 1] }}
            className="fixed right-3 top-9 z-50 w-[min(24rem,calc(100vw-1.5rem))] origin-top-right sm:absolute sm:right-0 sm:top-8 overflow-hidden rounded-xl border border-line bg-surface shadow-lift"
          >
            {content}
          </motion.div>
        )}
      </AnimatePresence>
      {timelineDialog}
    </div>
  );
}
