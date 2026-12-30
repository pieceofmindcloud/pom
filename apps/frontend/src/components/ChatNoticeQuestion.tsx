/**
 * A plugin's question (an agent's `ask_user`) answered in the Chat: the
 * event carries the notice the bell also shows (`notice: {id, actions,
 * body}`, added by the node to a confirmation's event), and a button here
 * answers that same notice (`POST /api/ui/notifications/:id/answer`). The
 * first answer wins, from here or from the bell.
 */
import { useState } from "react";
import { MessageCircleQuestion } from "lucide-react";
import { api, ApiError } from "../lib/api";
import { useI18n } from "../i18n/provider";
import type { PluginEvent } from "../lib/mcpClient";
import { readNoticeOptions, type NoticeOption } from "../lib/pluginEvents";
import { autoAnsweredLabel } from "../lib/autoApprove";
import { NoticeAnswer, type NoticeAnswerBody } from "./NoticeAnswer";

export interface EventNotice {
  id: string;
  actions: NoticeOption[];
  body?: string;
  multiple?: boolean;
  allowText?: boolean;
}

/** The confirmation an event carries, when it is one. */
export function noticeOf(event: PluginEvent): EventNotice | undefined {
  const notice = (event.payload as { notice?: unknown } | null)?.notice as (Partial<EventNotice> & { allow_text?: unknown }) | undefined;
  if (!notice || typeof notice.id !== "string" || !Array.isArray(notice.actions)) return undefined;
  const actions = readNoticeOptions(notice.actions);
  const allowText = notice.allow_text === true;
  if (actions.length === 0 && !allowText) return undefined;
  return {
    id: notice.id,
    actions,
    body: typeof notice.body === "string" ? notice.body : undefined,
    ...(notice.multiple === true && { multiple: true }),
    ...(allowText && { allowText: true }),
  };
}

type State = { kind: "open" } | { kind: "sending" } | { kind: "answered"; label: string; auto?: boolean } | { kind: "closed" } | { kind: "failed"; message: string };

export function ChatNoticeQuestion({ event, notice }: { event: PluginEvent; notice: EventNotice }) {
  const { t } = useI18n();
  // Auto-approve may have answered it as it arrived (`lib/autoApprove.ts`).
  const [state, setState] = useState<State>(() => {
    const label = event.autoApproved ?? autoAnsweredLabel(notice.id);
    return label ? { kind: "answered", label, auto: true } : { kind: "open" };
  });
  const [showAuto, setShowAuto] = useState(false);
  const payload = (event.payload ?? {}) as { name?: unknown; summary?: unknown };
  const who = typeof payload.name === "string" ? payload.name : event.plugin;
  const question = notice.body ?? (typeof payload.summary === "string" ? payload.summary : "");

  async function answer(body: NoticeAnswerBody, label: string) {
    setState({ kind: "sending" });
    try {
      await api.post(`/api/ui/notifications/${encodeURIComponent(notice.id)}/answer`, body);
      setState({ kind: "answered", label });
    } catch (error) {
      // 409: answered elsewhere (the bell, another tab) or expired.
      if (error instanceof ApiError && (error.status === 409 || error.status === 404)) setState({ kind: "closed" });
      else setState({ kind: "failed", message: error instanceof Error ? error.message : String(error) });
    }
  }

  // Answered by auto-approve: one quiet line, the request folded behind it.
  if (state.kind === "answered" && state.auto) {
    return (
      <div data-testid="chat-notice-auto" className="mt-2 text-xs text-muted">
        <button
          type="button"
          aria-expanded={showAuto}
          onClick={() => setShowAuto((value) => !value)}
          className="inline-flex items-center gap-1.5 hover:text-fg"
        >
          <MessageCircleQuestion className="h-3 w-3" aria-hidden="true" />
          <span>{t("chatPlugins.asks", { name: who })}</span>
          <span aria-hidden="true">·</span>
          <span>{t("chatPlugins.autoAnswered", { option: state.label })}</span>
        </button>
        {showAuto && question && (
          <p className="mt-1 max-h-48 overflow-y-auto overscroll-y-contain whitespace-pre-wrap break-words rounded-lg border border-line px-2.5 py-1.5 font-mono text-[0.7rem] text-muted">{question}</p>
        )}
      </div>
    );
  }

  return (
    <div data-testid="chat-notice-question" className="mt-3 rounded-xl border border-amber/30 bg-amber/[0.06] px-3 py-2.5">
      <div className="flex items-center gap-1.5 text-xs font-medium text-amber">
        <MessageCircleQuestion className="h-3.5 w-3.5" aria-hidden="true" />
        <span>{t("chatPlugins.asks", { name: who })}</span>
      </div>
      {question && (
        <p className="mt-1 max-h-48 overflow-y-auto overscroll-y-contain whitespace-pre-wrap break-words text-sm text-fg">{question}</p>
      )}
      {state.kind === "answered" ? (
        <p className="mt-2 text-xs text-muted">
          {t(state.auto ? "chatPlugins.autoAnswered" : "chatPlugins.answered", { option: state.label })}
        </p>
      ) : state.kind === "closed" ? (
        <p className="mt-2 text-xs text-muted">{t("chatPlugins.answerClosed")}</p>
      ) : (
        <div className="mt-2">
          <NoticeAnswer
            options={notice.actions}
            multiple={notice.multiple}
            allowText={notice.allowText}
            disabled={state.kind === "sending"}
            onAnswer={(body, label) => void answer(body, label)}
          />
        </div>
      )}
      {state.kind === "failed" && <p className="mt-1.5 text-xs text-rose">{state.message}</p>}
    </div>
  );
}
