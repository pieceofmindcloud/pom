/**
 * The visitors' reports of failed checks, on the principal's Participants
 * screen (visitor verification spec, 6): each report with the visitor, the
 * model, what the visitor's check found, the machines that ran the answer
 * when this node stamped it, and "Re-run here", which runs the same check on
 * this machine (`POST /api/ui/answer-reports/:rid/rerun`). Nothing here bans
 * or refunds: a confirmed report names the machines to look at, and blocking
 * one stays the Participants list's own action.
 *
 * Reads `GET /api/ui/answer-reports`; drawn only on the principal, and only
 * while answers are stamped or reports are kept.
 */
import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RotateCw, ShieldAlert } from "lucide-react";
import { api } from "../lib/api";
import { useI18n } from "../i18n/provider";
import { useToast } from "../lib/toast";
import { Badge, Button, Panel, PanelHeader, type Tone } from "./ui";

interface RouteStep {
  node_id: string;
  name: string | null;
  start_layer: number;
  end_layer: number;
}

export interface AnswerReport {
  rid: string;
  visitor: string;
  visitor_name: string | null;
  entry: string;
  entry_name: string | null;
  model: string;
  created_at: number;
  reported_at: number;
  outcome: "fail" | "tampered" | "missing";
  detail: { reason?: string; verdict?: { strength?: string } } | null;
  can_rerun: boolean;
  running: boolean;
  route: RouteStep[] | null;
  rerun: { outcome: "confirmed" | "not_confirmed" | "cannot"; detail: { outcome?: string; detail?: { reason?: string } } | null; at: number | null } | null;
}

export interface AnswerReportsView {
  principal: boolean;
  attestations: boolean;
  reports: AnswerReport[];
}

const RERUN_TONE: Record<string, Tone> = { confirmed: "rose", not_confirmed: "lime", cannot: "neutral" };

function short(id: string): string {
  return id.length > 12 ? `${id.slice(0, 12)}…` : id;
}

function when(seconds: number | null | undefined): string {
  return seconds ? new Date(seconds * 1000).toLocaleString() : "-";
}

export function useAnswerReports(enabled: boolean) {
  return useQuery<AnswerReportsView>({
    queryKey: ["answer-reports"],
    queryFn: () => api.get<AnswerReportsView>("/api/ui/answer-reports"),
    enabled,
    refetchInterval: (query) => (query.state.data?.reports.some((r) => r.running) ? 3_000 : 30_000),
  });
}

function ReportLine({ report }: { report: AnswerReport }) {
  const { t } = useI18n();
  const toast = useToast();
  const queryClient = useQueryClient();
  const [busy, setBusy] = useState(false);
  const sampled = report.detail?.verdict?.strength === "likely";

  async function rerun() {
    setBusy(true);
    try {
      await api.post(`/api/ui/answer-reports/${encodeURIComponent(report.rid)}/rerun`);
      await queryClient.invalidateQueries({ queryKey: ["answer-reports"] });
    } catch (error) {
      toast.fromError(t("answerReports.rerunFailed"), error);
    } finally {
      setBusy(false);
    }
  }

  const rerunReason = report.rerun?.detail?.detail?.reason;
  return (
    <li className="grid gap-1.5 py-3" data-testid="answer-report" data-outcome={report.outcome}>
      <div className="flex flex-wrap items-center gap-2 text-sm">
        <span className="w-40 shrink-0 text-xs text-muted">{when(report.reported_at)}</span>
        <span className="min-w-0 flex-1 truncate text-fg">{report.model}</span>
        <Badge tone="rose">{t(`answerReports.outcome.${report.outcome}`)}{sampled ? ` · ${t("verification.strength.likely")}` : ""}</Badge>
        {report.rerun && !report.running && (
          <Badge tone={RERUN_TONE[report.rerun.outcome] ?? "neutral"} data-testid="answer-report-rerun">
            {t(`answerReports.rerun.${report.rerun.outcome}`)}
          </Badge>
        )}
        {report.running ? (
          <span className="text-xs text-aqua">{t("answerReports.running")}</span>
        ) : (
          <Button
            size="sm"
            variant="outline"
            icon={<RotateCw className="h-3.5 w-3.5" />}
            disabled={!report.can_rerun || busy}
            title={report.can_rerun ? undefined : t("answerReports.noMaterial")}
            onClick={() => void rerun()}
            data-testid="answer-report-rerun-button"
          >
            {t("answerReports.rerunHere")}
          </Button>
        )}
      </div>
      <div className="grid gap-0.5 text-xs text-muted">
        <span>{t("answerReports.visitor", { name: report.visitor_name || short(report.visitor) })}</span>
        <span>{t("answerReports.entry", { name: report.entry_name || short(report.entry) })}</span>
        {report.detail?.reason && <span>{report.detail.reason}</span>}
        {report.route ? (
          <span data-testid="answer-report-route">
            {t("answerReports.route", {
              machines: report.route.map((step) => `${step.name || short(step.node_id)} (${step.start_layer}-${step.end_layer - 1})`).join(" → "),
            })}
          </span>
        ) : (
          <span className="text-faint">{t("answerReports.routeUnknown")}</span>
        )}
        {report.rerun && !report.running && rerunReason && <span>{rerunReason}</span>}
        {report.rerun?.outcome === "confirmed" && <span className="text-rose">{t("answerReports.confirmedHint")}</span>}
      </div>
    </li>
  );
}

export function AnswerReportsPanel({ shown }: { shown: boolean }) {
  return shown ? <Reports /> : null;
}

function Reports() {
  const { t } = useI18n();
  const reports = useAnswerReports(true);
  const data = reports.data;
  if (!data?.principal) return null;
  if (!data.attestations && data.reports.length === 0) return null;
  return (
    <Panel data-testid="answer-reports">
      <PanelHeader title={t("answerReports.title")} subtitle={t("answerReports.subtitle")} />
      {data.reports.length === 0 ? (
        <p className="flex items-center gap-2 px-5 pb-4 text-sm text-muted">
          <ShieldAlert className="h-4 w-4" aria-hidden="true" />
          {t("answerReports.none")}
        </p>
      ) : (
        <ul className="divide-y divide-line px-5 pb-2">{data.reports.map((report) => <ReportLine key={report.rid} report={report} />)}</ul>
      )}
    </Panel>
  );
}
