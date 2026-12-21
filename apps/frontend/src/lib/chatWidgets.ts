/**
 * Widgets in Chat answers (OpenUI).
 *
 * With widgets on, the Chat sends the model a system prompt that teaches the
 * OpenUI Lang (`https://github.com/thesysdev/openui`): the model answers in
 * markdown as always and, when a layout reads better than prose (figures,
 * comparisons, steps, choices), adds a fenced ```openui-lang block. The
 * Markdown renderer hands that block to `components/ChatWidget.tsx`, which
 * draws it with OpenUI's chat component library.
 *
 * This module stays light: the library lives in `chatWidgetsLibrary.ts`,
 * loaded only when an answer carries a widget; the prompt a message sends is
 * the text generated from it (`chatWidgetsPrompt.generated.ts`).
 */
import { createContext, useContext } from "react";

/** The fence languages a widget block is written in (the prompt asks for the first). */
export const WIDGET_FENCE_LANGUAGES = ["openui-lang", "openui"] as const;

/** Whether a fenced code block's class (`language-<lang>`) marks a widget. */
export function isWidgetFence(className: string | undefined): boolean {
  if (!className) return false;
  return WIDGET_FENCE_LANGUAGES.some((lang) => className.split(/\s+/).includes(`language-${lang}`));
}

const FENCE = /^\s{0,3}(```|~~~)/;
const ROOT = /^\s*root\s*=\s*[A-Z]\w*\(/;
const STATEMENT = /^\s*[A-Za-z_$][\w$]*\s*=\s*\S/;

/**
 * The answer with each openui-lang program the model wrote outside a fence
 * put inside one. Smaller models often drop the fence the prompt asks for,
 * and the widget then showed as raw `root = Card(...)` text. A program is a
 * run of `name = ...` lines holding a `root = Component(` line; text inside
 * a fence is never touched.
 */
export function fenceBareWidgets(text: string): string {
  if (!/root\s*=/.test(text)) return text;
  const lines = text.split("\n");
  const out: string[] = [];
  let inFence = false;
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (FENCE.test(line)) inFence = !inFence;
    if (inFence || !ROOT.test(line)) {
      out.push(line);
      i += 1;
      continue;
    }
    // Statements just before root belong to the program too.
    const before: string[] = [];
    while (out.length > 0 && STATEMENT.test(out[out.length - 1]) && !FENCE.test(out[out.length - 1])) before.unshift(out.pop()!);
    let end = i + 1;
    for (let next = end; next < lines.length; next += 1) {
      if (STATEMENT.test(lines[next])) end = next + 1;
      else if (lines[next].trim() !== "") break;
    }
    out.push("```" + WIDGET_FENCE_LANGUAGES[0], ...before, ...lines.slice(i, end), "```");
    i = end;
  }
  return out.join("\n");
}

/** A button of a widget asked to continue the conversation. */
export interface WidgetTurn {
  /** What the conversation shows as the person's message. */
  visibleText: string;
  /** What the model reads: the same text plus the form values, if any. */
  requestContent: string;
}

/**
 * What a widget needs from the Chat around it. Absent (null) outside the
 * Chat: a widget block elsewhere stays a code block.
 */
export interface ChatWidgetHost {
  /** The answer is still arriving: the widget draws what it has, and its forms wait. */
  streaming: boolean;
  /** A widget's `@ToAssistant`: send it as the next turn. False when the Chat cannot take a turn now. */
  sendTurn: (turn: WidgetTurn) => void;
  /** The Chat cannot take a turn now (another answer is streaming): buttons stay inert. */
  disabled?: boolean;
}

export const ChatWidgetContext = createContext<ChatWidgetHost | null>(null);

export const useChatWidgetHost = () => useContext(ChatWidgetContext);

/**
 * The form values of a widget as the model reads them: field name to value,
 * without the renderer's bookkeeping (`componentType`). OpenUI keeps form
 * state as `{ form: { field: { value, componentType } } }` and bindings as
 * `$name: value`.
 */
export function plainFormValues(state: Record<string, unknown> | undefined): Record<string, unknown> | undefined {
  if (!state) return undefined;
  const out: Record<string, unknown> = {};
  for (const [key, entry] of Object.entries(state)) {
    if (entry && typeof entry === "object" && !Array.isArray(entry)) {
      const fields: Record<string, unknown> = {};
      for (const [field, slot] of Object.entries(entry as Record<string, unknown>)) {
        fields[field] = slot && typeof slot === "object" && "value" in (slot as object) ? (slot as { value: unknown }).value : slot;
      }
      out[key] = fields;
    } else {
      out[key] = entry;
    }
  }
  return Object.keys(out).length > 0 ? out : undefined;
}

/**
 * The turn a widget's `@ToAssistant(message, context?)` sends. The person sees
 * the button's message; the model also gets the form's values and the
 * action's context, which is what the widget was built to collect.
 */
export function widgetTurn(message: string, formState?: Record<string, unknown>, context?: unknown): WidgetTurn | null {
  const visibleText = message.trim();
  const values = plainFormValues(formState);
  const extra: string[] = [];
  if (values) extra.push(`Form values: ${JSON.stringify(values)}`);
  if (context !== undefined && context !== null && context !== "") extra.push(`Context: ${JSON.stringify(context)}`);
  if (!visibleText && extra.length === 0) return null;
  const shown = visibleText || extra.join("\n");
  return {
    visibleText: shown,
    requestContent: extra.length > 0 && visibleText ? `${visibleText}\n\n${extra.join("\n")}` : shown,
  };
}

/** Only web addresses open from a widget: no `javascript:`, `data:` or relative paths into the panel. */
export function safeWidgetUrl(raw: unknown): string | null {
  if (typeof raw !== "string") return null;
  try {
    const url = new URL(raw);
    return url.protocol === "http:" || url.protocol === "https:" ? url.toString() : null;
  } catch {
    return null;
  }
}

let promptLoad: Promise<string> | null = null;

/** The system prompt that teaches the model the widgets, built once per page. */
export function widgetSystemPrompt(): Promise<string> {
  promptLoad ??= import("./chatWidgetsPrompt.generated").then((module) => module.WIDGET_SYSTEM_PROMPT).catch((error) => {
    promptLoad = null;
    throw error;
  });
  return promptLoad;
}
