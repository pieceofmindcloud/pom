/**
 * Visitor verification on a joined network's page (spec
 * `2026-12-28-visitor-verification-design.md`, section 11): whether this
 * machine checks that network's answers, the network's status, the counts,
 * the daily ask budget and the checks, newest first.
 *
 * Reads `GET /api/ui/memberships/{id}/verification`; the switch and the
 * budget save through `PUT /api/ui/memberships/{id}` and apply at once, with
 * no rejoin. Nothing here is sent to the network.
 */
import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ShieldCheck } from "lucide-react";
import { api } from "../lib/api";
import { keys } from "../lib/queries";
import { useI18n } from "../i18n/provider";
import { useToast } from "../lib/toast";
import { Badge, Button, Panel, PanelHeader, Skeleton, type Tone } from "./ui";

export type VerificationStatus =
  | "verified"
  | "not_checked_here"
  | "not_checked_yet"
  | "cannot_check_here"
  | "failing"
  | "suspicious";

interface Miss {
  position: number;
  emitted: number;
  best: number;
  gap: number;
}

interface CheckRow {
  rid: string;
  model: string;
  created_at: number;
  asked_at: number | null;
  checked_at: number | null;
  outcome: string | null;
  decoy: boolean;
  detail: {
    reason?: string;
    elapsed_ms?: number;
    model_identity?: string;
    verdict?: { strength?: string; positions?: number; misses?: Miss[]; z?: number };
  } | null;
  /** When the network's principal took this failure's report. */
  reported_at?: number | null;
  /** Why the principal refused the report, when it did. */
  report_note?: string | null;
}

const REPORTED = new Set(["fail", "tampered", "missing"]);

/** Where a failed check's report stands: taken by the principal, refused,
 * or waiting for the principal to be in sight; null for any other check. */
export function reportState(row: Pick<CheckRow, "outcome" | "decoy" | "reported_at" | "report_note">): "reported" | "refused" | "pending" | null {
  if (!row.outcome || !REPORTED.has(row.outcome)) return null;
  if (row.report_note) return "refused";
  return row.reported_at ? "reported" : "pending";
}

export interface VerificationView {
  network_id: string;
  attestations: boolean;
  verify_answers: boolean;
  asks_per_day: number;
  status: VerificationStatus;
  last_check_at: number | null;
  counts: Record<string, number>;
  checks: CheckRow[];
}

/** Whether a network's signed card says it stamps the answers it gives
 * visitors (`NetworkCard.attestations`, absent when off). */
export function stampsAnswers(card: unknown): boolean {
  return typeof card === "object" && card !== null && (card as { attestations?: unknown }).attestations === true;
}

export const STATUS_TONE: Record<VerificationStatus, Tone> = {
  verified: "lime",
  not_checked_here: "neutral",
  not_checked_yet: "neutral",
  cannot_check_here: "neutral",
  failing: "rose",
  suspicious: "amber",
};

export function useVerification(networkId: string) {
  return useQuery<VerificationView>({
    queryKey: ["memberships", "verification", networkId],
    queryFn: () => api.get<VerificationView>(`/api/ui/memberships/${encodeURIComponent(networkId)}/verification`),
    enabled: networkId !== "",
    refetchInterval: 30_000,
  });
}

function when(seconds: number | null | undefined): string {
  return seconds ? new Date(seconds * 1000).toLocaleString() : "-";
}

function CheckLine({ row }: { row: CheckRow }) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const outcome = row.decoy && row.outcome === "asked" ? "decoy" : row.outcome ?? "waiting";
  const tone: Tone = outcome === "pass" ? "lime" : outcome === "fail" || outcome === "tampered" || outcome === "missing" ? "rose" : "neutral";
  const misses = row.detail?.verdict?.misses ?? [];
  const report = reportState(row);
  return (
    <li className="py-2" data-testid="verification-check" data-outcome={outcome}>
      <button type="button" className="flex w-full items-center gap-3 text-left text-sm" onClick={() => setOpen(!open)}>
        <span className="w-40 shrink-0 text-xs text-muted">{when(row.checked_at ?? row.asked_at)}</span>
        <span className="min-w-0 flex-1 truncate text-fg">{row.model}</span>
        {row.detail?.verdict?.strength && <span className="text-xs text-faint">{t(`verification.strength.${row.detail.verdict.strength}`)}</span>}
        {report && <span className="text-xs text-faint" data-testid="verification-report">{t(`verification.report.${report}`)}</span>}
        <Badge tone={tone}>{t(`verification.outcome.${outcome}`)}</Badge>
      </button>
      {open && (
        <div className="mt-2 grid gap-1 rounded-lg border border-line px-3 py-2 text-xs text-muted">
          {row.detail?.model_identity && <span>{t("verification.detail.model", { identity: row.detail.model_identity })}</span>}
          {row.detail?.verdict?.positions != null && <span>{t("verification.detail.positions", { count: row.detail.verdict.positions })}</span>}
          {row.detail?.elapsed_ms != null && <span>{t("verification.detail.elapsed", { seconds: (row.detail.elapsed_ms / 1000).toFixed(1) })}</span>}
          {row.detail?.verdict?.z != null && <span>{t("verification.detail.z", { z: row.detail.verdict.z.toFixed(2) })}</span>}
          {row.detail?.reason && <span>{row.detail.reason}</span>}
          {report === "refused" && <span>{t("verification.reportRefused", { reason: row.report_note ?? "" })}</span>}
          {misses.map((miss) => (
            <span key={miss.position} data-testid="verification-miss">
              {t("verification.detail.miss", { position: miss.position, sent: miss.emitted, best: miss.best, gap: miss.gap.toFixed(2) })}
            </span>
          ))}
        </div>
      )}
    </li>
  );
}

export function VerificationPanel({ networkId, visitor }: { networkId: string; visitor: boolean }) {
  const { t } = useI18n();
  const toast = useToast();
  const queryClient = useQueryClient();
  const view = useVerification(visitor ? networkId : "");
  const [budget, setBudget] = useState<string>("");
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    if (view.data) setBudget(String(view.data.asks_per_day));
  }, [view.data?.asks_per_day]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!visitor) return null;
  if (!view.data) return <Skeleton className="h-32" />;
  const data = view.data;
  if (!data.attestations && (data.counts.stamped ?? 0) === 0) {
    return (
      <Panel data-testid="verification-panel">
        <PanelHeader title={t("verification.title")} />
        <p className="px-5 pb-4 text-sm text-muted">{t("verification.notOffered")}</p>
      </Panel>
    );
  }

  async function save(change: { verify_answers?: boolean; asks_per_day?: number }) {
    setSaving(true);
    try {
      await api.put(`/api/ui/memberships/${encodeURIComponent(networkId)}`, change);
      await queryClient.invalidateQueries({ queryKey: ["memberships", "verification", networkId] });
      await queryClient.invalidateQueries({ queryKey: keys.memberships });
    } catch (error) {
      toast.fromError(t("verification.saveFailed"), error);
    } finally {
      setSaving(false);
    }
  }

  const asks = Number(budget);
  const budgetValid = budget.trim() !== "" && Number.isInteger(asks) && asks >= 0;
  const count = (key: string) => data.counts[key] ?? 0;

  return (
    <Panel data-testid="verification-panel">
      <PanelHeader
        title={t("verification.title")}
        subtitle={t("verification.subtitle")}
        actions={<Badge tone={STATUS_TONE[data.status]} data-testid="verification-status">{t(`verification.status.${data.status}`)}</Badge>}
      />
      <div className="grid gap-4 px-5 pb-4">
        <label className="flex items-start gap-3 rounded-lg border border-line px-3 py-2.5">
          <input
            type="checkbox"
            className="mt-1"
            data-testid="verification-verify"
            checked={data.verify_answers}
            disabled={saving}
            onChange={(event) => void save({ verify_answers: event.target.checked })}
          />
          <span>
            <span className="block text-sm text-fg">{t("verification.verify")}</span>
            <span className="block text-xs text-faint">{t("verification.verifyHint")}</span>
          </span>
        </label>
        <p className="text-xs text-muted">{t("verification.lastCheck", { at: when(data.last_check_at) })}</p>
        <div className="flex flex-wrap gap-x-5 gap-y-1 text-xs text-muted" data-testid="verification-counts">
          <span>{t("verification.count.stamped", { count: count("stamped") })}</span>
          <span>{t("verification.count.asked", { count: count("asked"), decoys: count("decoys") })}</span>
          <span>{t("verification.count.pass", { count: count("pass") })}</span>
          <span>{t("verification.count.fail", { count: count("fail") + count("tampered") })}</span>
          <span>{t("verification.count.missing", { count: count("missing") })}</span>
          <span>{t("verification.count.cannot", { count: count("cannot") })}</span>
        </div>
        <div className="grid gap-1">
          <label className="text-sm text-fg" htmlFor="verification-budget">{t("verification.budget")}</label>
          <div className="flex items-center gap-2">
            <input
              id="verification-budget"
              data-testid="verification-budget"
              type="number"
              min={0}
              className="w-28 rounded-md border border-line bg-raised px-2 py-1 text-sm text-fg"
              value={budget}
              onChange={(event) => setBudget(event.target.value)}
            />
            <Button
              size="sm"
              variant="outline"
              disabled={!budgetValid || asks === data.asks_per_day || saving}
              onClick={() => void save({ asks_per_day: asks })}
            >
              {t("verification.budgetSave")}
            </Button>
          </div>
          <span className="text-xs text-faint">{t(budgetValid && asks === 0 ? "verification.budgetOff" : "verification.budgetHint")}</span>
        </div>
        {data.checks.length > 0 && (
          <section>
            <h3 className="eyebrow mb-1 flex items-center gap-1"><ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />{t("verification.checks")}</h3>
            <ul className="divide-y divide-line">{data.checks.map((row) => <CheckLine key={row.rid} row={row} />)}</ul>
          </section>
        )}
      </div>
    </Panel>
  );
}

interface VerificationWork {
  queued: number;
  running: boolean;
  checks_last_day: number;
  rerun_ms_last_day: number;
}

/** My Machine: the verification work this machine did for its memberships
 * (`GET /api/ui/memberships/verification-work`). Drawn only while some
 * visitor membership checks its answers. */
export function VerificationWorkCard({ shown }: { shown: boolean }) {
  return shown ? <WorkCard /> : null;
}

function WorkCard() {
  const { t } = useI18n();
  const work = useQuery<VerificationWork>({
    queryKey: ["memberships", "verification-work"],
    queryFn: () => api.get<VerificationWork>("/api/ui/memberships/verification-work"),
    refetchInterval: 30_000,
  });
  if (!work.data) return null;
  return (
    <Panel data-testid="verification-work">
      <PanelHeader title={t("verification.workTitle")} subtitle={t("verification.workSubtitle")} />
      <div className="flex flex-wrap gap-x-5 gap-y-1 px-5 pb-4 text-xs text-muted">
        <span>{t("verification.work.checks", { count: work.data.checks_last_day })}</span>
        <span>{t("verification.work.time", { minutes: (work.data.rerun_ms_last_day / 60_000).toFixed(1) })}</span>
        <span>{t("verification.work.queued", { count: work.data.queued })}</span>
        {work.data.running && <span className="text-aqua">{t("verification.work.running")}</span>}
      </div>
    </Panel>
  );
}
