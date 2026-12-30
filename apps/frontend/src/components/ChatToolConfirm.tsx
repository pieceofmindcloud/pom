/**
 * A tool that asks first (a destructive one, or one that acts after outside
 * text, `lib/toolTrust.ts`), asked inside the conversation instead of a
 * dialog: the arguments are folded to one line and open in a box that
 * scrolls, so a long command never pushes the buttons off the screen.
 * "Always allow" turns the Chat's auto-approve on (`lib/autoApprove.ts`) and
 * runs this one.
 */
import { useState } from "react";
import { ChevronDown, ChevronRight, ShieldAlert } from "lucide-react";
import clsx from "clsx";
import { useI18n } from "../i18n/provider";
import type { ConfirmReason } from "../lib/toolTrust";

export interface ToolConfirmRequest {
  tool: string;
  args: string;
  reason: ConfirmReason;
}

/** The arguments as people read them: pretty JSON when they are JSON. */
export function readableArgs(args: string): string {
  try {
    const value = JSON.parse(args);
    if (value && typeof value === "object" && Object.keys(value).length === 0) return "";
    return JSON.stringify(value, null, 2);
  } catch {
    return args.trim();
  }
}

export function ChatToolConfirm({
  request,
  onAnswer,
  onAlwaysAllow,
}: {
  request: ToolConfirmRequest;
  onAnswer: (ok: boolean) => void;
  onAlwaysAllow: () => void;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const args = readableArgs(request.args);
  const firstLine = args.split("\n").find((line) => line.trim() && line.trim() !== "{")?.trim() ?? "";
  return (
    <div
      role="alertdialog"
      aria-label={t("chatPlugins.confirmTitle", { tool: request.tool })}
      data-testid="chat-tool-confirm"
      className="mb-2 rounded-xl border border-rose/30 bg-rose/[0.06] px-3 py-2.5"
    >
      <div className="flex items-center gap-1.5 text-sm font-medium text-fg">
        <ShieldAlert className="h-4 w-4 shrink-0 text-rose" aria-hidden="true" />
        <span className="min-w-0 break-words">{t("chatPlugins.confirmTitle", { tool: request.tool })}</span>
      </div>
      <p className="mt-1 text-xs text-muted">
        {t(request.reason === "untrusted" ? "chatPlugins.confirmUntrustedShort" : "chatPlugins.confirmDestructive")}
      </p>
      {args && (
        <div className="mt-2">
          <button
            type="button"
            aria-expanded={open}
            onClick={() => setOpen(!open)}
            className="flex w-full min-w-0 items-center gap-1 text-left text-xs text-muted hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
          >
            {open ? <ChevronDown className="h-3.5 w-3.5 shrink-0" aria-hidden="true" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />}
            <span className="shrink-0">{t("chatPlugins.confirmArgs")}</span>
            {!open && <code className="min-w-0 truncate font-mono text-faint">{firstLine}</code>}
          </button>
          {open && (
            <pre
              data-testid="chat-tool-confirm-args"
              className="mt-1 max-h-48 overflow-auto overscroll-y-contain whitespace-pre-wrap break-all rounded-lg border border-line bg-ink/40 p-2 font-mono text-[0.7rem] text-fg"
            >
              {args}
            </pre>
          )}
        </div>
      )}
      <div className="mt-2.5 flex flex-wrap items-center justify-end gap-2">
        <button
          type="button"
          onClick={onAlwaysAllow}
          title={t("chatPlugins.confirmAlwaysHint")}
          className="mr-auto rounded-lg px-2 py-1 text-xs text-muted hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
        >
          {t("chatPlugins.confirmAlways")}
        </button>
        <button
          type="button"
          onClick={() => onAnswer(false)}
          className="rounded-lg border border-line px-3 py-1 text-xs font-medium text-muted hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
        >
          {t("chatPlugins.confirmDeny")}
        </button>
        <button
          type="button"
          autoFocus
          onClick={() => onAnswer(true)}
          className={clsx(
            "rounded-lg border border-rose/40 bg-rose/[0.12] px-3 py-1 text-xs font-medium text-rose",
            "hover:bg-rose/[0.2] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris",
          )}
        >
          {t("chatPlugins.confirmRun")}
        </button>
      </div>
    </div>
  );
}
