/**
 * The answer controls of a notice with options, shared by the bell and the
 * Chat: one button per option for a single choice (the recommended one marked
 * and first in weight), toggles plus "Send" when more than one may be chosen
 * (`multiple`), and a text field when the question takes a free answer
 * (`allowText`, the node's `pom.ask_user`). `onAnswer` gets the body of
 * `POST /api/ui/notifications/:id/answer` and how the answer reads.
 */
import { useState, type FormEvent } from "react";
import { Check } from "lucide-react";
import clsx from "clsx";
import { useI18n } from "../i18n/provider";
import type { NoticeOption } from "../lib/pluginEvents";

export interface NoticeAnswerBody {
  action?: string;
  actions?: string[];
  text?: string;
}

export function NoticeAnswer({
  options,
  multiple = false,
  allowText = false,
  disabled = false,
  onAnswer,
}: {
  options: NoticeOption[];
  multiple?: boolean;
  allowText?: boolean;
  disabled?: boolean;
  onAnswer: (body: NoticeAnswerBody, label: string) => void;
}) {
  const { t } = useI18n();
  const [chosen, setChosen] = useState<string[]>([]);
  const [text, setText] = useState("");
  const labelOf = (id: string) => options.find((option) => option.id === id)?.label ?? id;
  const plain = !multiple && !allowText;
  // Options written as sentences, or many of them, stack as full-width rows that wrap.
  const stacked = options.length > 4 || options.some((option) => option.label.length > 40);

  const toggle = (id: string) =>
    setChosen((current) => (multiple ? (current.includes(id) ? current.filter((item) => item !== id) : [...current, id]) : current[0] === id ? [] : [id]));

  function send(event?: FormEvent) {
    event?.preventDefault();
    const words = text.trim();
    if (chosen.length === 0 && !words) return;
    const ordered = options.map((option) => option.id).filter((id) => chosen.includes(id));
    const label = [...ordered.map(labelOf), ...(words ? [`"${words}"`] : [])].join(", ");
    onAnswer(
      {
        ...(ordered.length === 1 && !multiple ? { action: ordered[0] } : ordered.length ? { actions: ordered } : {}),
        ...(words && { text: words }),
      },
      label,
    );
  }

  return (
    <form onSubmit={send} className="flex w-full flex-col gap-1.5" data-testid="notice-answer">
      {options.length > 0 && (
        <div className={stacked ? "flex flex-col gap-1.5" : "flex flex-wrap gap-1.5"}>
          {options.map((option) => {
            const on = chosen.includes(option.id);
            return (
              <button
                key={option.id}
                type="button"
                disabled={disabled}
                aria-pressed={plain ? undefined : on}
                onClick={() => (plain ? onAnswer({ action: option.id }, option.label) : toggle(option.id))}
                className={clsx(
                  stacked
                    ? "flex w-full items-start gap-2 whitespace-normal break-words rounded-lg border px-3 py-2 text-left text-xs font-medium leading-relaxed"
                    : "inline-flex items-center gap-1 rounded-full border px-3 py-1 text-xs font-medium",
                  "transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris disabled:opacity-50",
                  on ? "border-iris bg-iris/15 text-fg" : option.recommended ? "border-iris/60 bg-surface text-fg hover:bg-iris/10" : "border-line bg-surface text-fg hover:bg-line/40",
                )}
              >
                {on && <Check className={clsx("h-3 w-3", stacked && "mt-0.5 shrink-0")} aria-hidden="true" />}
                {stacked ? <span className="min-w-0 flex-1">{option.label}</span> : option.label}
                {option.recommended && <span className={clsx("text-[0.65rem] font-normal text-iris", stacked && "shrink-0")}>{t("notifications.noticeRecommended")}</span>}
              </button>
            );
          })}
        </div>
      )}
      {!plain && (
        <div className="flex items-center gap-1.5">
          {allowText && (
            <input
              type="text"
              value={text}
              disabled={disabled}
              maxLength={4000}
              onChange={(event) => setText(event.target.value)}
              placeholder={t(options.length ? "notifications.noticeOtherAnswer" : "notifications.noticeYourAnswer")}
              aria-label={t(options.length ? "notifications.noticeOtherAnswer" : "notifications.noticeYourAnswer")}
              className="min-w-0 flex-1 rounded-md border border-line bg-surface px-2 py-1 text-xs text-fg placeholder:text-faint focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
            />
          )}
          <button
            type="submit"
            disabled={disabled || (chosen.length === 0 && !text.trim())}
            className="rounded-md bg-iris px-3 py-1 text-xs font-medium text-white transition-opacity hover:opacity-90 disabled:opacity-40"
          >
            {t("notifications.noticeSend")}
          </button>
        </div>
      )}
    </form>
  );
}
