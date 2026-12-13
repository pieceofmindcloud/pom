/**
 * A network's timeline (`GET /api/ui/memberships/journal/:id`): what this
 * machine saw happen in one network, newest first - the join and its
 * approval, vouches granted, renewed or lapsed, admins in and out of sight,
 * trust document changes, revocations, expiry, bans, key renewals and the
 * errors met on the way. The node writes the summaries in English; an entry
 * that repeated shows how many times and when it last did.
 */
import { useState } from "react";
import { AlertTriangle, CircleAlert, Info } from "lucide-react";
import { Modal } from "./Confirm";
import { Button } from "./ui";
import { useI18n } from "../i18n/provider";
import { useNetworkJournal, type NetworkJournalEntry } from "../lib/queries";

const LEVEL_STYLE: Record<NetworkJournalEntry["level"], { icon: typeof Info; tone: string }> = {
  info: { icon: Info, tone: "text-sky" },
  warn: { icon: AlertTriangle, tone: "text-amber" },
  error: { icon: CircleAlert, tone: "text-rose" },
};

/** The error text an entry's detail carries, if any. */
export function detailError(detail: NetworkJournalEntry["detail"]): string | null {
  if (!detail || typeof detail !== "object") return null;
  const error = (detail as Record<string, unknown>).error;
  return typeof error === "string" && error ? error : null;
}

function JournalRow({ entry, locale }: { entry: NetworkJournalEntry; locale: string }) {
  const { t } = useI18n();
  const { icon: Icon, tone } = LEVEL_STYLE[entry.level] ?? LEVEL_STYLE.info;
  const at = new Date(entry.at_ms).toLocaleString(locale);
  const error = detailError(entry.detail);
  return (
    <li data-testid="journal-entry" data-level={entry.level} data-kind={entry.kind} className="flex gap-2 border-t border-line py-2 first:border-t-0">
      <Icon className={`mt-0.5 h-4 w-4 shrink-0 ${tone}`} aria-label={t(`networkJournal.level.${entry.level}`)} />
      <div className="min-w-0 flex-1">
        <p className="break-words text-sm text-fg">{entry.summary}</p>
        {error && <p className="mt-0.5 break-words font-mono text-[0.7rem] text-muted">{error}</p>}
        <p className="mt-0.5 text-[0.7rem] text-faint">
          <time dateTime={new Date(entry.at_ms).toISOString()}>{at}</time>
          {entry.repeats > 0 && (
            <span data-testid="journal-repeats">
              {" · "}
              {t("networkJournal.repeats", { count: entry.repeats, last: new Date(entry.last_at_ms).toLocaleString(locale) })}
            </span>
          )}
        </p>
      </div>
    </li>
  );
}

/** The timeline itself, for a dialog or a panel. */
export function NetworkJournal({ networkId }: { networkId: string }) {
  const { t, locale } = useI18n();
  const journal = useNetworkJournal(networkId);
  const [problemsOnly, setProblemsOnly] = useState(false);
  const entries = (journal.data?.entries ?? []).filter((entry) => !problemsOnly || entry.level !== "info");
  return (
    <div className="grid gap-3" data-testid="network-journal">
      <label className="flex items-center gap-2 text-xs text-muted">
        <input type="checkbox" data-testid="journal-problems-only" checked={problemsOnly} onChange={(e) => setProblemsOnly(e.target.checked)} />
        {t("networkJournal.problemsOnly")}
      </label>
      {journal.isLoading ? (
        <p className="text-sm text-muted">{t("networkJournal.loading")}</p>
      ) : journal.isError ? (
        <p className="text-sm text-rose">{t("networkJournal.failed")}</p>
      ) : entries.length === 0 ? (
        <p data-testid="journal-empty" className="text-sm text-muted">{t(problemsOnly ? "networkJournal.noProblems" : "networkJournal.empty")}</p>
      ) : (
        <ol className="max-h-[60vh] overflow-y-auto overscroll-y-contain pr-1">
          {entries.map((entry) => <JournalRow key={entry.id} entry={entry} locale={locale} />)}
        </ol>
      )}
    </div>
  );
}

/** The timeline in a window, opened from a network's row. */
export function NetworkJournalDialog({ networkId, name, onClose }: { networkId: string | null; name: string; onClose: () => void }) {
  const { t } = useI18n();
  if (!networkId) return null;
  return (
    <Modal open size="lg" title={t("networkJournal.title", { name })} onClose={onClose} footer={<Button variant="ghost" onClick={onClose}>{t("common.close")}</Button>}>
      <NetworkJournal networkId={networkId} />
    </Modal>
  );
}
