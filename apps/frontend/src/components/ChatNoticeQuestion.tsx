/**
 * A plugin's question (an agent's `ask_user`) answered in the Chat: the
 * event carries the notice the bell also shows (`notice: {id, actions,
 * body}`, added by the node to a confirmation's event), and a button here
 * answers that same notice (`POST /api/ui/notifications/:id/answer`). The
 * first answer wins, from here or from the bell.
 */
import { useState } from "react";
import { MessageCircleQuestion } from "lucide-react";
import clsx from "clsx";
import { api, ApiError } from "../lib/api";
import { useI18n } from "../i18n/provider";
import type { PluginEvent } from "../lib/mcpClient";

export interface EventNotice {
  id: string;
  actions: { id: string; label: string }[];
  body?: string;
}

/** The confirmation an event carries, when it is one. */
export function noticeOf(event: PluginEvent): EventNotice | undefined {
  const notice = (event.payload as { notice?: unknown } | null)?.notice as Partial<EventNotice> | undefined;
  if (!notice || typeof notice.id !== "string" || !Array.isArray(notice.actions)) return undefined;
  const actions = notice.actions.filter(
    (action): action is { id: string; label: string } => typeof action?.id === "string" && typeof action?.label === "string",
  );
  if (actions.length === 0) return undefined;
  return { id: notice.id, actions, body: typeof notice.body === "string" ? notice.body : undefined };
}

type State = { kind: "open" } | { kind: "sending" } | { kind: "answered"; label: string } | { kind: "closed" } | { kind: "failed"; message: string };

export function ChatNoticeQuestion({ event, notice }: { event: PluginEvent; notice: EventNotice }) {
  const { t } = useI18n();
  const [state, setState] = useState<State>({ kind: "open" });
  const payload = (event.payload ?? {}) as { name?: unknown; summary?: unknown };
  const who = typeof payload.name === "string" ? payload.name : event.plugin;
  const question = notice.body ?? (typeof payload.summary === "string" ? payload.summary : "");

  async function answer(action: { id: string; label: string }) {
    setState({ kind: "sending" });
    try {
      await api.post(`/api/ui/notifications/${encodeURIComponent(notice.id)}/answer`, { action: action.id });
      setState({ kind: "answered", label: action.label });
    } catch (error) {
      // 409: answered elsewhere (the bell, another tab) or expired.
      if (error instanceof ApiError && (error.status === 409 || error.status === 404)) setState({ kind: "closed" });
      else setState({ kind: "failed", message: error instanceof Error ? error.message : String(error) });
    }
  }

  return (
    <div data-testid="chat-notice-question" className="mt-3 rounded-xl border border-amber/30 bg-amber/[0.06] px-3 py-2.5">
      <div className="flex items-center gap-1.5 text-xs font-medium text-amber">
        <MessageCircleQuestion className="h-3.5 w-3.5" aria-hidden="true" />
        <span>{t("chatPlugins.asks", { name: who })}</span>
      </div>
      {question && <p className="mt-1 whitespace-pre-wrap text-sm text-fg">{question}</p>}
      {state.kind === "answered" ? (
        <p className="mt-2 text-xs text-muted">{t("chatPlugins.answered", { option: state.label })}</p>
      ) : state.kind === "closed" ? (
        <p className="mt-2 text-xs text-muted">{t("chatPlugins.answerClosed")}</p>
      ) : (
        <div className="mt-2 flex flex-wrap gap-1.5">
          {notice.actions.map((action) => (
            <button
              key={action.id}
              type="button"
              disabled={state.kind === "sending"}
              onClick={() => void answer(action)}
              className={clsx(
                "rounded-full border border-amber/40 bg-surface px-3 py-1 text-xs font-medium text-fg transition-colors hover:bg-amber/[0.12] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-amber disabled:opacity-50",
              )}
            >
              {action.label}
            </button>
          ))}
        </div>
      )}
      {state.kind === "failed" && <p className="mt-1.5 text-xs text-rose">{state.message}</p>}
    </div>
  );
}
