/**
 * The node's own questions (`pom.ask_user`) shown in the Chat while its turn
 * waits on them: the model called the tool in this conversation, so the
 * person answers here as well as in the bell. The answer goes to the same
 * notice (`POST /api/ui/notifications/:id/answer`); the first one wins.
 */
import { useState } from "react";
import { MessageCircleQuestion } from "lucide-react";
import { api, ApiError } from "../lib/api";
import { useI18n } from "../i18n/provider";
import { markPluginNoticeAnswered, usePluginNotices, type PluginNotice } from "../lib/pluginInbox";
import { NoticeAnswer, type NoticeAnswerBody } from "./NoticeAnswer";

const CORE_ORIGIN = "pom";

function open(notice: PluginNotice): boolean {
  if (notice.code !== CORE_ORIGIN || notice.source !== "local" || notice.answered) return false;
  if (!notice.actions?.length && !notice.allowText) return false;
  return !notice.expiresAt || Date.parse(notice.expiresAt) > Date.now();
}

/** Open questions raised after `since` (the turn's start, ms). */
export function ChatPendingQuestions({ since }: { since: number }) {
  const notices = usePluginNotices().filter((notice) => open(notice) && Date.parse(notice.createdAt) >= since - 5000);
  if (notices.length === 0) return null;
  return (
    <div className="space-y-2">
      {notices.map((notice) => <Question key={notice.id} notice={notice} />)}
    </div>
  );
}

function Question({ notice }: { notice: PluginNotice }) {
  const { t } = useI18n();
  const [sending, setSending] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [details, setDetails] = useState(false);

  async function answer(body: NoticeAnswerBody, label: string) {
    setSending(true);
    setFailed(null);
    try {
      await api.post(`/api/ui/notifications/${encodeURIComponent(notice.id)}/answer`, body);
      markPluginNoticeAnswered(notice.id, body.action ?? body.actions?.[0] ?? "text", label);
    } catch (error) {
      if (error instanceof ApiError && (error.status === 409 || error.status === 404)) markPluginNoticeAnswered(notice.id, "expired");
      else setFailed(error instanceof Error ? error.message : String(error));
    } finally {
      setSending(false);
    }
  }

  return (
    <div data-testid="chat-pending-question" className="rounded-xl border border-amber/30 bg-amber/[0.06] px-3 py-2.5">
      <div className="flex items-center gap-1.5 text-xs font-medium text-amber">
        <MessageCircleQuestion className="h-3.5 w-3.5" aria-hidden="true" />
        <span>{t("chat.modelAsks")}</span>
      </div>
      <p className="mt-1 whitespace-pre-wrap break-words text-sm text-fg">{notice.title}</p>
      {notice.body && (
        details ? (
          <p className="mt-1 whitespace-pre-wrap break-words text-xs leading-relaxed text-muted">{notice.body}</p>
        ) : (
          <button type="button" onClick={() => setDetails(true)} className="mt-1 text-[0.7rem] font-medium text-iris hover:underline">
            {t("notifications.moreDetails")}
          </button>
        )
      )}
      <div className="mt-2">
        <NoticeAnswer
          options={notice.actions ?? []}
          multiple={notice.multiple}
          allowText={notice.allowText}
          disabled={sending}
          onAnswer={(body, label) => void answer(body, label)}
        />
      </div>
      {failed && <p className="mt-1.5 text-xs text-rose">{failed}</p>}
    </div>
  );
}
