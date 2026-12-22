/**
 * The chat.
 *
 * It talks to the cluster the same way any other client does — `POST
 * /v1/chat/completions` with `stream: true`, using the dedicated API key owned
 * by this UI, so what shows up here is exactly what a harness would get. No
 * separate inference path or shortcut through the local node.
 */
import clsx from "clsx";
import { AnimatePresence, motion } from "framer-motion";
import {
  ArrowUp,
  BookOpen,
  Boxes,
  Check,
  Cpu,
  KeyRound,
  Radar,
  ChevronDown,
  Copy,
  Database,
  Image as ImageIcon,
  Download,
  History,
  MessageCircle,
  Mic,
  MicOff,
  Leaf,
  ShieldCheck,
  Paperclip,
  Puzzle,
  Volume2,
  Workflow,
  Wrench,
  Pencil,
  Plus,
  Square,
  TriangleAlert,
  X,
} from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Markdown } from "../components/Markdown";
import { FileViewer } from "../components/FileViewer";
import { FileOpenContext, type ViewerTarget } from "../lib/fileViewer";
import { confirmReason, type ConfirmReason } from "../lib/toolTrust";
import { PluginEventCard } from "../components/PluginEventCard";
import { eventBelongsTo, eventTurnText } from "../lib/chatEvents";
import { traceChat } from "../lib/trace";
import { ChatPendingQuestions } from "../components/ChatPendingQuestions";
import { ChatNoticeQuestion, noticeOf } from "../components/ChatNoticeQuestion";
import { storageKey } from "../lib/brand";
import { useWindowFrame } from "../lib/inlineWindow";
import { MentionText, PluginChips, PluginMentionList, mentionMatches, mentionQuery, withMention } from "../components/PluginMention";
import { ChatToolConfirm } from "../components/ChatToolConfirm";
import { APPROVE_ACTION, isAutoAnsweredEvent, markAutoAnswered, useAutoApprove } from "../lib/autoApprove";
import { markPluginNoticeAutoAnswered } from "../lib/pluginInbox";
import { api } from "../lib/api";
import { useChatMcp } from "../lib/chatMcp";
import { splitVoice } from "../lib/chatVoice";
import { CLOSE_TOOL, OPEN_TOOL, openAiTools, type McpTool, type PluginEvent } from "../lib/mcpClient";
import { applyPluginOps, type AgentTurnContext, type ChatToolRun, type PluginOps, type ToolRoundResult } from "../lib/chatStore";
import { chatAgentKey } from "../lib/types";
import type { AcpSessionInfo } from "../lib/acp/connection";
import { agentPrompt, listAgentSessions, loadAgentTranscript, runAgentTurn, setPermissionAsker } from "../lib/acp/agentChat";
import { ChatSessionList } from "../components/ChatSessionList";
import { ChatHero } from "../components/ChatHero";
import { MissingPiece } from "../components/MissingPiece";
import { Link, useLocation, useNavigate } from "react-router-dom";
import { canAccessRoute } from "../lib/access";
import { modelSearchRoute } from "../lib/modelSearch";
import { ChatWaitingLine } from "../components/ChatWaitingLine";
import { PluginSlot, usePluginSlot } from "../components/PluginSlot";
import { TelemetryLine } from "../components/TelemetryLine";
import { InferenceHeadChoice } from "../components/InferenceHeadChoice";
import { Badge, Button } from "../components/ui";
import { isNearBottom } from "../lib/chatScroll";
import { ChatWidgetContext, widgetSystemPrompt, type ChatWidgetHost, type WidgetTurn } from "../lib/chatWidgets";
import { copyText } from "../lib/clipboard";
import {
  CHAT_TELEMETRY_SLOT,
  type ChatTelemetryEnvironment,
  type ChatTelemetryQuestion,
  type ChatTelemetrySlotProps,
} from "../lib/chatTelemetry";
import type { ResolvedPluginSlot } from "../lib/pluginUi";
import {
  ChatSessionProvider,
  hasConversations,
  newId,
  titleFrom,
  turnsOnly,
  useChatSessionController,
  useOptionalChatSessionController,
  type ChatAttachment,
  type ChatMessage,
  type ChatRequestPart,
  type ChatSession,
} from "../lib/chatStore";
import {
  imageBudgetBytes,
  ImageResizeLimitError,
  resizeImageForVision,
} from "../lib/imageResize";
import { NativeDictation, nativeDictationAvailable } from "../lib/nativeDictation";
import { MAX_OCR_PAGES, MAX_PDF_BYTES, MAX_PDF_PAGES, PdfReadError, isPdfFile, readPdfAsText, type PdfProgress } from "../lib/pdfDocument";
import { ms, num } from "../lib/format";
import type { GenerationTimings, RequestTrace } from "../lib/chatStream";
import {
  useChatTelemetryNetwork,
  useChatAgents,
  useChatCapabilities,
  useConnection,
  useLocalCatalog,
  useCluster,
  useNode,
  usePeerRuntimes,
  useInferenceHeads,
  useServableModels,
} from "../lib/queries";
import { useStableRecord } from "../lib/stableRecord";
import { awaitingModels, connectionStuck, isConnecting } from "../lib/connection";
import type { ChatImageWorkflow, ConnectionStatus } from "../lib/types";
import { chatModelOptions, providerModels, remoteLabel, remoteModels, type RemoteModel } from "../lib/chatModels";
import { useToast } from "../lib/toast";
import { ChatImageGrid } from "../components/ChatImageGrid";
import { startChatImage } from "../lib/chatImage";
import { audioModels, isAudioFile, MAX_AUDIO_BYTES, transcribe } from "../lib/chatAudio";
import { chatEventTurnStarted, chatToolsStarted, chatTurnRefused, chatTurnStarted, chatTurnsSettled, subscribeChatInbox, type ChatInboxMessage } from "../lib/chatInbox";
import { generateImageTool, imageCallOf, sizeFor, workflowCallOf, workflowTools, type ToolCall } from "../lib/chatImageTool";
import { WorkflowForm, type WorkflowValues } from "../components/WorkflowForm";
import { useI18n } from "../i18n/provider";
import type { ClusterView, PeerRuntime } from "../lib/types";
import { isWholeModel } from "../lib/types";
import { useProfile } from "../lib/profile";

export type { ChatTelemetryEnvironment } from "../lib/chatTelemetry";
export { OpenNativeChatWindowButton } from "../components/OpenNativeChatWindowButton";

function isTextFile(file: File): boolean {
  if (file.type.startsWith("text/")) return true;
  return /\.(c|cc|cpp|css|csv|go|h|hpp|html?|ini|java|js|json|jsx|log|md|py|rs|sh|sql|toml|ts|tsx|txt|xml|yaml|yml)$/i.test(file.name);
}

function attachmentFormat(attachment: ChatAttachment): string {
  if (attachment.kind === "image") return "IMG";
  const extension = attachment.name.match(/\.([^.]+)$/)?.[1];
  if (extension) return extension.slice(0, 6).toUpperCase();
  return "TXT";
}

type SpeechRecognitionResultLike = {
  isFinal: boolean;
  [index: number]: { transcript: string };
};

type SpeechRecognitionEventLike = {
  resultIndex: number;
  results: ArrayLike<SpeechRecognitionResultLike>;
};

type SpeechRecognitionLike = {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  onresult: ((event: SpeechRecognitionEventLike) => void) | null;
  onerror: ((event: { error?: string; message?: string }) => void) | null;
  onend: (() => void) | null;
  start: () => void;
  stop: () => void;
};

type SpeechRecognitionConstructor = new () => SpeechRecognitionLike;

type SpeechWindow = Window & {
  SpeechRecognition?: SpeechRecognitionConstructor;
  webkitSpeechRecognition?: SpeechRecognitionConstructor;
};

/**
 * What the model reads when it calls a tool it was not given (a server's
 * name as a tool, `DeepWiki`): the tools it has, the ones whose name holds
 * what it asked for first, and how to reach another group.
 */
export function unknownToolText(name: string, offered: string[]): string {
  const wanted = name.toLowerCase().replace(/[^a-z0-9]/g, "");
  const flat = (tool: string) => tool.toLowerCase().replace(/[^a-z0-9]/g, "");
  const close = wanted ? offered.filter((tool) => flat(tool).includes(wanted)) : [];
  const rest = offered.filter((tool) => !close.includes(tool));
  const listed = [...close, ...rest].slice(0, 40);
  return (
    `unknown tool ${name}: call one of the tools you were given, by its exact name` +
    (close.length ? ` (for "${name}": ${close.join(", ")})` : "") +
    `. Tools: ${listed.join(", ")}${offered.length > listed.length ? ", ..." : ""}.` +
    " A plugin or MCP server group (mcp-<id>) that is not open: call pom__open_plugin with its code first, or pom__plugins to list them."
  );
}

function speechRecognitionConstructor(): SpeechRecognitionConstructor | undefined {
  if (typeof window === "undefined") return undefined;
  if (nativeDictationAvailable()) return NativeDictation;
  // Browsers only hand the microphone to a secure page (HTTPS or localhost):
  // on plain HTTP the recognizer exists and every attempt fails, so the
  // button would be there and never work.
  if (window.isSecureContext === false) return undefined;
  const speechWindow = window as SpeechWindow;
  return speechWindow.SpeechRecognition ?? speechWindow.webkitSpeechRecognition;
}

function speechLanguage(locale: string): string {
  return locale === "pt-BR" ? "pt-BR" : "en-US";
}

function estimatedAttachmentBytes(attachment: ChatAttachment): number {
  return attachment.size ?? new TextEncoder().encode(attachment.data).byteLength;
}


/**
 * Something that happened to the conversation, on the line where it happened.
 *
 * Drawn as a rule with a label sitting on it rather than a bubble: it is not a
 * turn, and giving it the shape of one would make the transcript claim somebody
 * said it.
 */
function EventMark({ message }: { message: ChatMessage }) {
  return (
    <motion.div
      initial={{ opacity: 0 }}
      animate={{ opacity: 1 }}
      transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
      className="flex items-center gap-3"
      role="note"
    >
      <span className="h-px flex-1 bg-line" />
      <span className="flex shrink-0 items-center gap-1.5 rounded-full border border-line bg-raised px-2.5 py-1 text-[0.7rem] text-muted">
        <Boxes className="h-3 w-3 text-faint" />
        {message.content}
      </span>
      <span className="h-px flex-1 bg-line" />
    </motion.div>
  );
}

/** The plugin tools the model called for this answer, each foldable to its arguments and result. */
/** Event turns the Chat may send in a row before it waits for the person again. */
const MAX_EVENT_TURNS = 4;

/** How many of the conversation's last user turns were the Chat's own event turns. */
/** How long a plugin's turn may wait for the Chat to have a model and be free. */
const INBOX_WAIT_MS = 120_000;

/**
 * The request a plugin made on the person's behalf (a voice routine's step):
 * a closed chip under what they said, so the conversation reads as what was
 * said and what was answered. The chip opens to the text the model received.
 */
function DelegatedRequest({ request }: { request: { text: string; from: string } }) {
  const { t } = useI18n();
  return (
    <details className="mt-1 max-w-[min(42rem,85%)] text-[0.72rem] text-muted" data-testid="chat-delegated-request">
      <summary className="ml-auto flex w-fit cursor-pointer select-none items-center gap-1 rounded-full border border-line bg-raised/60 px-2 py-0.5 text-faint hover:text-muted">
        <Workflow className="h-3 w-3" />
        {t("chat.delegatedRequest", { plugin: request.from })}
      </summary>
      <p className="mt-1 whitespace-pre-wrap rounded-lg border border-line bg-raised/40 px-3 py-2">
        <MentionText text={request.text} />
      </p>
    </details>
  );
}

function eventTurnsInARow(messages: ChatMessage[]): number {
  let count = 0;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index];
    if (message.role !== "user") continue;
    if (!message.eventTurn) break;
    count += 1;
  }
  return count;
}

type ActivityKey = "thinking" | "tools" | "events" | "voice";

/**
 * What happened behind an answer, closed above it: the model's thinking, the
 * tools it called and the plugin events it answered, one chip each, drawn only
 * when there is something in it. A chip opens its panel below the row.
 */
function AnswerActivity({ message, live, voice = [] }: { message: ChatMessage; live: boolean; voice?: string[] }) {
  const { t } = useI18n();
  const [open, setOpen] = useState<ActivityKey | null>(null);
  const runs = message.toolRuns ?? [];
  const events = message.pluginEvents ?? [];
  const thinking = Boolean(message.reasoning);
  if (!thinking && runs.length === 0 && events.length === 0 && voice.length === 0) return null;
  const toggle = (key: ActivityKey) => setOpen((current) => (current === key ? null : key));
  const thinkingLive = live && !message.content && runs.length === 0;
  const failed = runs.some((run) => run.isError);
  return (
    <div className="mb-3" data-testid="answer-activity">
      <div className="flex flex-wrap items-center gap-1.5">
        {thinking && (
          <ActivityChip active={open === "thinking"} onClick={() => toggle("thinking")} testId="chat-thinking" live={thinkingLive}>
            <span>{t(thinkingLive ? "chat.thinkingLive" : "chat.thinkingDone")}</span>
            {(message.reasoningTokens ?? 0) > 0 && (
              <span className="font-mono text-[0.68rem] opacity-80" data-testid="chat-thinking-tokens">{t("chat.thinkingTokens", { count: message.reasoningTokens ?? 0 })}</span>
            )}
          </ActivityChip>
        )}
        {runs.length > 0 && (
          <ActivityChip active={open === "tools"} onClick={() => toggle("tools")} testId="chat-tool-calls" live={live && !message.content} warn={failed}>
            <Wrench className="h-3 w-3" aria-hidden="true" />
            <span>{t("chatPlugins.toolCalls", { count: runs.length })}</span>
          </ActivityChip>
        )}
        {voice.length > 0 && (
          <ActivityChip active={open === "voice"} onClick={() => toggle("voice")} testId="chat-voice" live={live}>
            <Volume2 className="h-3 w-3" aria-hidden="true" />
            <span>{t("chat.voice")}</span>
          </ActivityChip>
        )}
        {events.length > 0 && (
          <ActivityChip active={open === "events"} onClick={() => toggle("events")} testId="chat-events">
            <Puzzle className="h-3 w-3" aria-hidden="true" />
            <span>{t("chatPlugins.events", { count: events.length })}</span>
          </ActivityChip>
        )}
      </div>
      <AnimatePresence initial={false}>
        {open && (
          <motion.div
            key={open}
            initial={{ height: 0, opacity: 0 }}
            animate={{ height: "auto", opacity: 1 }}
            exit={{ height: 0, opacity: 0 }}
            transition={{ duration: 0.2 }}
            className="overflow-hidden"
          >
            <div className="mt-2 rounded-xl border border-iris/20 bg-iris/[0.04] px-3 py-2.5 text-sm text-muted">
              {open === "thinking" && <Markdown>{message.reasoning ?? ""}</Markdown>}
              {open === "tools" && <ToolRuns runs={runs} />}
              {open === "voice" && (
                <div className="flex flex-col gap-1.5" data-testid="chat-voice-parts">
                  {voice.map((part, index) => <p key={index}>{part}</p>)}
                </div>
              )}
              {open === "events" && (
                <div className="flex flex-col gap-1.5">
                  {events.map((event, index) => <PluginEventCard key={index} event={event} />)}
                </div>
              )}
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

/** The questions among these events (an agent's ask_user), answered with buttons in the conversation. */
function NoticeQuestions({ events, calm = false }: { events: PluginEvent[]; calm?: boolean }) {
  // Calm mode keeps only what still waits for the person: an approval
  // auto-approve answered is not drawn there.
  return (
    <>
      {events.map((event, index) => {
        const notice = noticeOf(event);
        if (!notice || (calm && isAutoAnsweredEvent(event))) return null;
        return <ChatNoticeQuestion key={notice.id ?? index} event={event} notice={notice} />;
      })}
    </>
  );
}

const CALM_KEY = storageKey("chat.calm");

/** Calm mode: only the conversation - no thinking, tools, events or telemetry. Kept per browser. */
function useCalmMode(): [boolean, (next: boolean) => void] {
  const [calm, setCalm] = useState(() => {
    try {
      return window.localStorage.getItem(CALM_KEY) === "1";
    } catch {
      return false;
    }
  });
  const change = (next: boolean) => {
    setCalm(next);
    try {
      window.localStorage.setItem(CALM_KEY, next ? "1" : "0");
    } catch {
      /* the choice lasts for this page only */
    }
  };
  return [calm, change];
}

/** Plugin events that answer nothing: one closed Events chip in the conversation. */
function EventsGroup({ events, calm }: { events: PluginEvent[]; calm?: boolean }) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  if (calm) return events.some((event) => noticeOf(event) && !isAutoAnsweredEvent(event)) ? <div><NoticeQuestions events={events} calm /></div> : null;
  return (
    <div data-testid="chat-events-group">
      <ActivityChip active={open} onClick={() => setOpen((value) => !value)} testId="chat-events">
        <Puzzle className="h-3 w-3" aria-hidden="true" />
        <span>{t("chatPlugins.events", { count: events.length })}</span>
      </ActivityChip>
      {open && (
        <div className="mt-2 flex flex-col gap-1.5 rounded-xl border border-iris/20 bg-iris/[0.04] px-3 py-2.5">
          {events.map((event, index) => <PluginEventCard key={index} event={event} />)}
        </div>
      )}
      <NoticeQuestions events={events} />
    </div>
  );
}

function ActivityChip({ active, onClick, testId, live, warn, children }: { active: boolean; onClick: () => void; testId: string; live?: boolean; warn?: boolean; children: React.ReactNode }) {
  return (
    <button
      type="button"
      aria-expanded={active}
      onClick={onClick}
      data-testid={testId}
      className={clsx(
        "inline-flex items-center gap-1.5 rounded-full border px-3 py-1 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris",
        warn ? "border-rose/30 bg-rose/[0.05] text-rose hover:bg-rose/[0.1]" : "border-iris/25 bg-iris/[0.05] text-iris hover:bg-iris/[0.1]",
      )}
    >
      {live && (
        <span className="flex gap-0.5" aria-hidden="true">
          {[0, 1, 2].map((i) => (
            <span key={i} className="h-1 w-1 rounded-full bg-current" style={{ animation: "pulse-soft 1.2s ease-in-out infinite", animationDelay: `${i * 0.16}s` }} />
          ))}
        </span>
      )}
      {children}
      <ChevronDown className={clsx("h-3 w-3 transition-transform", active && "rotate-180")} aria-hidden="true" />
    </button>
  );
}

function ToolRuns({ runs }: { runs: ChatToolRun[] }) {
  const { t } = useI18n();
  return (
    <div className="flex flex-col gap-1" data-testid="tool-runs">
      {runs.map((run, index) => (
        <details key={index} className={clsx("rounded-md border px-2 py-1 text-[0.7rem]", run.isError ? "border-rose/30 text-rose" : "border-line text-muted")}>
          <summary className="cursor-pointer font-mono">{t("chatPlugins.toolRun", { tool: run.name })}</summary>
          <pre className="mt-1 max-h-40 overflow-auto whitespace-pre-wrap break-words font-mono text-faint">{run.arguments}</pre>
          <pre className="mt-1 max-h-60 overflow-auto whitespace-pre-wrap break-words font-mono text-fg">{run.result}</pre>
        </details>
      ))}
    </div>
  );
}

function ModelIntroMark({ model }: { model: string }) {
  const { t } = useI18n();
  return <EventMark message={{ id: "model-at-start", role: "event", content: t("chat.modelAtStart", { model }), at: "" }} />;
}

/** The answer budget sent with a provider's model (`model@provider`). */
const PROVIDER_MAX_TOKENS = 16384;

export function ChatError({ message, kind }: { message: string; kind?: "payment_required" }) {
  const { t } = useI18n();
  const [copied, setCopied] = useState(false);

  const copy = async () => {
    // The message remains selectable when the copy fails.
    if (!(await copyText(message))) return;
    setCopied(true);
    window.setTimeout(() => setCopied(false), 1600);
  };

  return (
    <div
      role="alert"
      className="mt-2 min-w-0 rounded-lg border border-rose/30 bg-rose/[0.07] px-3 py-2.5"
    >
      <div className="flex items-start justify-between gap-3">
        <div className="flex min-w-0 items-start gap-2.5">
          <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose" />
          {kind === "payment_required" ? (
            <div className="min-w-0">
              <p className="text-[0.82rem] font-medium text-fg">{t("chat.outOfCredit")}</p>
              <p className="mt-0.5 text-[0.75rem] text-muted">
                {t("chat.outOfCreditHint")}{" "}
                <Link to="/config/credit" className="text-iris underline">{t("chat.outOfCreditLink")}</Link>
              </p>
            </div>
          ) : (
            <p className="text-[0.82rem] font-medium text-fg">{t("chat.serverError")}</p>
          )}
        </div>
        <button
          type="button"
          onClick={() => void copy()}
          aria-label={t("chat.copyError")}
          className="flex shrink-0 items-center gap-1.5 rounded-md border border-line bg-surface px-2 py-1 text-[0.7rem] text-muted transition-colors hover:text-fg"
        >
          {copied ? <Check className="h-3 w-3 text-aqua" /> : <Copy className="h-3 w-3" />}
          {copied ? t("chat.errorCopied") : t("chat.copyError")}
        </button>
      </div>
      <p className="break-path mt-2 max-h-72 overflow-auto whitespace-pre-wrap select-text rounded-md border border-rose/20 bg-ink/40 px-2.5 py-2 text-[0.82rem] leading-relaxed text-muted">
        {message}
      </p>
    </div>
  );
}

interface ChatTelemetryCapture {
  messageId: string;
  trace: RequestTrace;
  timings?: GenerationTimings;
  source?: string;
  cluster: ClusterView | null;
}

interface ChatTelemetrySnapshot extends ChatTelemetryCapture {
  environment?: ChatTelemetryEnvironment;
}

export function Bubble({
  message,
  streaming,
  onAsk,
  onWidgetTurn,
  widgetsDisabled = false,
  calm = false,
  analysisDisabled = false,
  telemetryPlugin = null,
  telemetryEnvironment,
  telemetryTrace,
  telemetryTimings,
  telemetrySource,
}: {
  message: ChatMessage;
  streaming: boolean;
  /** Sends a follow-up turn on behalf of the telemetry plugin. */
  onAsk?: (question: ChatTelemetryQuestion) => void;
  /** Sends the turn a widget's button asked for (`@ToAssistant`). Absent: widgets draw as code. */
  onWidgetTurn?: (turn: WidgetTurn) => void;
  /** The Chat cannot take a turn now: widget buttons stay inert. */
  widgetsDisabled?: boolean;
  analysisDisabled?: boolean;
  /** The plugin claiming the `chat.telemetry` slot, when one is active. */
  telemetryPlugin?: ResolvedPluginSlot | null;
  telemetryEnvironment?: ChatTelemetryEnvironment;
  /** The final stream capture can arrive one render before the transcript patch. */
  telemetryTrace?: RequestTrace;
  /** The final stream timings can arrive with the trace before the transcript patch. */
  telemetryTimings?: GenerationTimings;
  /** The final stream source can arrive with the trace before the transcript patch. */
  telemetrySource?: string;
  /** Calm mode: the conversation only. */
  calm?: boolean;
}) {
  const { t } = useI18n();
  const { profile } = useProfile();
  const showTelemetry = profile !== "visitor" && !calm;
  const trace = message.trace ?? telemetryTrace;
  const timings = message.timings ?? telemetryTimings;
  const source = message.source ?? telemetrySource;
  // What a widget in this answer may do: draw while streaming, and send its buttons as turns.
  const widgetHost = useMemo<ChatWidgetHost | null>(
    () => (onWidgetTurn ? { streaming, sendTurn: onWidgetTurn, disabled: widgetsDisabled } : null),
    [onWidgetTurn, streaming, widgetsDisabled],
  );
  // Calm mode keeps the conversation only: no "model changed to" marks between the turns.
  if (message.role === "event") {
    if (message.pluginEvent) return calm && isAutoAnsweredEvent(message.pluginEvent) ? null : <PluginEventCard event={message.pluginEvent} />;
    return calm ? null : <EventMark message={message} />;
  }
  // The Chat's own turn that handed plugin events to the model: the answer shows them.
  if (message.eventTurn) return null;
  const isUser = message.role === "user";
  // the voice assistant's spoken parts ([voice]...[/voice]) are a chip, not text
  const spoken = isUser ? { text: message.content, voice: [] } : splitVoice(message.content);
  return (
    <motion.div
      initial={{ opacity: 0, y: 6 }}
      animate={{ opacity: 1, y: 0 }}
      transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
      className={clsx("flex min-w-0 gap-3", isUser && "justify-end")}
    >
      {isUser && message.delegated && !message.content && !message.attachments?.length ? (
        <DelegatedRequest request={message.delegated} />
      ) : isUser ? (
        <div className="flex max-w-[min(42rem,85%)] flex-col items-end">
        <div className="max-w-full rounded-2xl rounded-br-md border border-line bg-raised px-4 py-2.5">
          {message.content && (
            <p className="whitespace-pre-wrap text-[0.9rem] leading-relaxed text-fg">
              <MentionText text={message.content} />
            </p>
          )}
          {message.attachments?.map((attachment) => attachment.kind === "image" ? (
            <figure key={attachment.id} className={clsx(message.content && "mt-3", "max-w-full")}>
              <img
                src={attachment.data}
                alt={t("chat.attachmentAlt", { name: attachment.name })}
                className="max-h-[28rem] max-w-full rounded-xl border border-line object-contain"
              />
              <figcaption className="mt-1.5 flex min-w-0 items-center gap-1.5 text-[0.7rem] text-faint" title={attachment.name}>
                <span className="min-w-0 truncate">{attachment.name}</span>
                {attachment.resized && (
                  <span className="shrink-0 rounded border border-amber/25 bg-amber/[0.08] px-1 py-0.5 text-[0.62rem] text-amber" title={t("chat.attachmentResized")}>
                    {t("chat.attachmentResized")}
                  </span>
                )}
              </figcaption>
            </figure>
          ) : (
            <div key={attachment.id} className={clsx(message.content && "mt-2", "flex items-center gap-2 text-[0.75rem] text-muted")}>
              <Paperclip className="h-3.5 w-3.5 shrink-0 text-faint" />
              <span className="truncate" title={attachment.name}>{attachment.name}</span>
            </div>
          ))}
        </div>
        {message.delegated && <DelegatedRequest request={message.delegated} />}
        </div>
      ) : (
        <div className="min-w-0 flex-1">
          {!calm && <AnswerActivity message={message} live={streaming} voice={spoken.voice} />}
          {/* a reply made only of spoken parts still shows them in calm mode */}
          {(spoken.text || (calm && spoken.voice.length > 0)) && (
            <ChatWidgetContext.Provider value={widgetHost}>
              <Markdown>{spoken.text || spoken.voice.join("\n\n")}</Markdown>
            </ChatWidgetContext.Provider>
          )}
          {message.pluginEvents && <NoticeQuestions events={message.pluginEvents} calm={calm} />}
          {message.imageProgress && (
            <div className="py-2" data-testid="chat-image-progress">
              <MissingPiece
                compact
                variant="loading"
                title={t("chatImage.generating")}
                detail={message.imageProgress.of > 0 ? t("chatImage.progress", { step: message.imageProgress.step, of: message.imageProgress.of }) : undefined}
              />
            </div>
          )}
          {message.images && message.images.length > 0 && <ChatImageGrid images={message.images} />}
          {message.imagePrompt && (
            <details className="mt-1.5 text-[0.72rem] text-muted" data-testid="chat-image-prompt">
              <summary className="cursor-pointer select-none text-faint hover:text-muted">{t("chatImage.prompt")}</summary>
              <p className="mt-1 whitespace-pre-wrap">{message.imagePrompt}</p>
            </details>
          )}
          {message.error && (
            <ChatError message={message.error} kind={message.errorKind} />
          )}
          {showTelemetry && !trace && !timings && source && (
            <p className="mt-2 font-mono text-[0.68rem] text-faint">{source}</p>
          )}
          {showTelemetry && !trace && !timings && message.tokensPerSecond != null && (
            <div className="mt-2 flex flex-wrap items-center gap-2 font-mono text-[0.68rem] text-faint">
              <span>{t("chat.legacyTotalSpeed", { value: num(message.tokensPerSecond, 1) })}{message.tokensGenerated != null && ` · ${message.tokensGenerated} ${t("chat.tokensUnit")}`}{message.durationMs != null && ` · ${ms(message.durationMs)}`}</span>
            </div>
          )}
          {showTelemetry && (trace || timings) && (
            <TelemetryLine trace={trace} timings={timings} source={source} className="mt-2">
              {trace && telemetryPlugin && !streaming && (
                <PluginSlot<ChatTelemetrySlotProps>
                  resolved={telemetryPlugin}
                  props={{
                    messageId: message.id,
                    trace,
                    timings,
                    source,
                    environment: telemetryEnvironment,
                    model: trace.model,
                    onAsk,
                    askDisabled: analysisDisabled || streaming,
                  }}
                />
              )}
            </TelemetryLine>
          )}
        </div>
      )}
    </motion.div>
  );
}

/**
 * What to do when the network serves no model, for whoever may deploy one:
 * download a model, deploy it, talk. The step this machine is at is the
 * highlighted one, with its link; the ones done are checked.
 */
function NoModelSteps({ hasLocalModel }: { hasLocalModel: boolean }) {
  const { t } = useI18n();
  const current = hasLocalModel ? 1 : 0;
  const steps = [
    // Without the Hugging Face plugin there is no search screen: Plugins offers it.
    { key: "download", to: modelSearchRoute() ?? "/plugins", icon: Download },
    { key: "deploy", to: "/deploy", icon: Boxes },
    { key: "talk", to: null, icon: MessageCircle },
  ] as const;
  return (
    <ol className="mx-auto mt-5 grid w-full max-w-md gap-2 text-left" data-testid="no-model-steps">
      {steps.map((step, index) => {
        const done = index < current;
        const active = index === current;
        const Icon = step.icon;
        const body = (
          <>
            <span className={clsx(
              "flex h-7 w-7 shrink-0 items-center justify-center rounded-full border text-xs font-semibold",
              done ? "border-lime/50 bg-lime/10 text-lime" : active ? "border-iris bg-iris text-white" : "border-line text-faint",
            )}>
              {done ? <Check className="h-3.5 w-3.5" /> : index + 1}
            </span>
            <span className="min-w-0 flex-1">
              <span className={clsx("block text-sm font-medium", active ? "text-fg" : "text-muted")}>{t(`chat.noModelStep.${step.key}`)}</span>
              <span className="block text-xs text-faint">{t(`chat.noModelStep.${step.key}Detail`)}</span>
            </span>
            <Icon className={clsx("h-4 w-4 shrink-0", active ? "text-iris" : "text-faint")} />
          </>
        );
        const tone = clsx(
          "flex items-center gap-3 rounded-xl border px-3 py-2.5 transition-colors",
          active ? "border-iris/50 bg-iris/[0.08] hover:bg-iris/[0.12]" : "border-line",
        );
        return (
          <li key={step.key} data-step={step.key} data-state={done ? "done" : active ? "current" : "next"}>
            {active && step.to ? <Link to={step.to} className={tone}>{body}</Link> : <div className={tone}>{body}</div>}
          </li>
        );
      })}
    </ol>
  );
}

/**
 * The way into a network, step by step, while this node is still on it: right
 * after a join or a boot there are no models yet, and the screen used to say
 * the network serves none. A step that lasts past `CONNECTION_STUCK_AFTER_SECS`
 * says why it may be stuck.
 */
function ConnectingSteps({ status }: { status: ConnectionStatus }) {
  const { t } = useI18n();
  const current = status.phase === "discovering" ? 0 : status.phase === "authenticating" ? 1 : 2;
  const steps = [
    { key: "discover", icon: Radar },
    { key: "authenticate", icon: KeyRound },
    { key: "models", icon: Cpu },
  ] as const;
  const stuck = connectionStuck(status);
  return (
    <>
      <ol className="mx-auto mt-5 grid w-full max-w-md gap-2 text-left" data-testid="connecting-steps">
        {steps.map((step, index) => {
          const done = index < current;
          const active = index === current;
          const Icon = step.icon;
          return (
            <li key={step.key} data-step={step.key} data-state={done ? "done" : active ? "current" : "next"}>
              <div className={clsx(
                "flex items-center gap-3 rounded-xl border px-3 py-2.5",
                active ? "border-iris/50 bg-iris/[0.08]" : "border-line",
              )}>
                <span className={clsx(
                  "flex h-7 w-7 shrink-0 items-center justify-center rounded-full border text-xs font-semibold",
                  done ? "border-lime/50 bg-lime/10 text-lime" : active ? "border-iris bg-iris text-white" : "border-line text-faint",
                )}>
                  {done ? <Check className="h-3.5 w-3.5" /> : index + 1}
                </span>
                <span className="min-w-0 flex-1">
                  <span className={clsx("block text-sm font-medium", active ? "text-fg" : "text-muted")}>{t(`connection.step.${step.key}`)}</span>
                  <span className="block text-xs text-faint">{t(`connection.step.${step.key}Detail`)}</span>
                </span>
                <Icon className={clsx("h-4 w-4 shrink-0", active ? "animate-pulse text-iris" : "text-faint")} />
              </div>
            </li>
          );
        })}
      </ol>
      {stuck && (
        <div className="mx-auto mt-4 w-full max-w-md rounded-xl border border-amber/40 bg-amber/[0.07] px-3 py-2.5 text-left text-xs text-muted" data-testid="connection-stuck">
          <p className="flex items-center gap-1.5 font-medium text-amber">
            <TriangleAlert className="h-3.5 w-3.5 shrink-0" />
            {t("connection.stuckTitle")}
          </p>
          <p className="mt-1">{t(`connection.stuck.${status.phase}`)}</p>
          {status.last_error && <p className="mt-1 break-words font-mono text-[0.7rem] text-faint">{status.last_error}</p>}
          <Link to="/public-networks" className="mt-2 inline-block font-medium text-iris hover:underline">{t("connection.openNetworks")}</Link>
        </div>
      )}
    </>
  );
}

/** How many invitations `chat.prompt.<n>` has in `messages.csv`. */
const PROMPT_PLACEHOLDERS = 6;

/**
 * The composer's invitation, in the tone of the waiting lines: one per
 * conversation, picked from its id, so it does not change while typing.
 */
export function promptPlaceholderKey(sessionId: string): string {
  let hash = 0;
  for (const char of sessionId) hash = (hash * 31 + char.charCodeAt(0)) >>> 0;
  return `chat.prompt.${(hash % PROMPT_PLACEHOLDERS) + 1}`;
}

/**
 * The conversation's name, edited where it is read.
 *
 * The captain names a thread after the model he is testing so he can come back
 * to it when reading the telemetry, and a name he cannot change is a name he
 * will not use. Clicking the title turns it into the field — no pencil to hunt
 * for, no dialog. Escape abandons the edit, Enter and blur keep it, and an
 * empty name is a no-op rather than a nameless conversation.
 */
function TitleField({
  title,
  onRename,
}: {
  title: string;
  onRename: (next: string) => void;
}) {
  const { t } = useI18n();
  const [editing, setEditing] = useState(false);
  const [draft, setDraft] = useState(title);
  const field = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (editing) field.current?.select();
  }, [editing]);

  function commit() {
    const next = draft.trim();
    if (next && next !== title) onRename(next);
    setEditing(false);
  }

  if (editing) {
    return (
      <input
        ref={field}
        value={draft}
        aria-label={t("chat.renameAria")}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            commit();
          }
          if (e.key === "Escape") {
            e.preventDefault();
            setDraft(title);
            setEditing(false);
          }
        }}
        // Sized and weighted exactly like the heading it replaces, so the row
        // does not jump when it swaps in.
        className="h-7 w-full min-w-0 max-w-[22rem] rounded-md border border-iris/60 bg-ink px-2 font-display text-[0.95rem] font-semibold text-fg outline-none ring-2 ring-iris/20"
      />
    );
  }

  return (
    <button
      type="button"
      title={t("chat.renameHint")}
      onClick={() => {
        setDraft(title);
        setEditing(true);
      }}
      className="group flex h-7 min-w-0 items-center gap-1.5 rounded-md px-2 -mx-2 text-left transition-colors duration-150 hover:bg-line/40 focus:outline-none focus-visible:ring-2 focus-visible:ring-iris/40"
    >
      <h1 className="truncate font-display text-[0.95rem] font-semibold text-fg">{title}</h1>
      <Pencil className="h-3 w-3 shrink-0 text-transparent transition-colors duration-150 group-hover:text-faint group-focus-visible:text-faint" />
    </button>
  );
}

/**
 * Which machines answer the next message.
 *
 * Under the composer, not up in the title bar: it is part of writing the
 * message, and every change to it is written into the transcript so a thread
 * that switched model halfway still reads correctly later.
 */
/**
 * Retrieval for this conversation: off, every collection, or one of them.
 * A database icon next to the model picker; it lights up while retrieval is
 * on, and its menu opens upward because the composer sits at the bottom.
 */
/** Generate image: off (the LLM answers) or one of the ComfyUI workflows the network offers. */
/** The largest base image ComfyUI takes (the plugin's limit). */
const MAX_BASE_IMAGE_BYTES = 16 * 1024 * 1024;

/** The sizes Generate image offers; empty = the workflow's own default. */
export const IMAGE_SIZES = ["", "1024x1024", "1216x832", "832x1216", "1344x768", "1328x1328"] as const;

/**
 * Generate image, as a menu like retrieval's: the answer (text, or one of the
 * ComfyUI workflows the network offers) and the size of the image.
 */
type ImageMode = "auto" | "text" | "always";

/** A run of a published workflow in words: its name and the values given (an image as a mark). */
export function describeRun(workflow: ChatImageWorkflow, values: Record<string, unknown>): string {
  const lines = (workflow.params ?? [])
    .filter((param) => values[param.key] != null && values[param.key] !== "")
    .map((param) => `- ${param.label}: ${param.type === "image" ? "🖼" : String(values[param.key])}`);
  return [`**${workflow.name}**`, ...lines].join("\n");
}

function ImageMenu({
  mode,
  workflow,
  workflows,
  size,
  onChange,
  onRun,
}: {
  mode: ImageMode;
  workflow: string;
  workflows: ChatImageWorkflow[];
  size: string;
  onChange: (change: { mode?: ImageMode; workflow?: string; size?: string }) => void;
  /** Opens the form of a published workflow with parameters. */
  onRun: (workflow: ChatImageWorkflow) => void;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (event: MouseEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("mousedown", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [open]);
  const enabled = mode !== "text";
  const current = workflows.find((w) => w.id === workflow);
  const sizeLabel = (value: string) => (value ? value.replace("x", " × ") : t("chatImage.sizeDefault"));
  const item = "flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-[0.78rem] text-fg hover:bg-line/40";
  return (
    <div ref={root} className="relative shrink-0">
      <button
        type="button"
        aria-label={t("chatImage.toggle")}
        aria-pressed={enabled}
        aria-haspopup="menu"
        aria-expanded={open}
        title={enabled ? t(mode === "auto" ? "chatImage.onAuto" : "chatImage.on", { workflow: current?.name ?? "", size: sizeLabel(size) }) : t("chatImage.toggleHint")}
        onClick={() => setOpen(!open)}
        className={clsx(
          "inline-flex h-8 w-8 items-center justify-center rounded-lg border transition-colors duration-150 focus:outline-none focus-visible:ring-2 focus-visible:ring-iris/25",
          enabled ? "border-aqua/50 bg-aqua/[0.1] text-aqua" : "border-line bg-raised text-faint hover:border-line-strong hover:text-muted",
        )}
      >
        <ImageIcon className="h-3.5 w-3.5" />
      </button>
      {open && (
        <div role="menu" aria-label={t("chatImage.toggle")} className="absolute bottom-full left-0 z-20 mb-1.5 max-h-80 w-60 overflow-y-auto rounded-lg border border-line bg-raised p-1 shadow-lg">
          <p className="px-2 pb-1 pt-1.5 text-[0.62rem] font-semibold uppercase tracking-[0.1em] text-faint">{t("chatImage.answer")}</p>
          {(["auto", "text", "always"] as ImageMode[]).map((value) => (
            <button key={value} type="button" role="menuitemradio" aria-checked={mode === value} onClick={() => onChange({ mode: value })} className={item}>
              <span className={clsx("h-1.5 w-1.5 shrink-0 rounded-full", mode === value ? "bg-aqua" : "bg-transparent")} />
              <span className="min-w-0">
                <span className="block">{t(`chatImage.mode.${value}`)}</span>
                <span className="block text-[0.64rem] text-faint">{t(`chatImage.mode.${value}Hint`)}</span>
              </span>
            </button>
          ))}
          {enabled && (
            <>
              {workflows.length > 1 && (
                <>
                  <p className="mt-1 border-t border-line px-2 pb-1 pt-2 text-[0.62rem] font-semibold uppercase tracking-[0.1em] text-faint">{t("chatImage.workflow")}</p>
                  {workflows.map((w) => (
                    <button key={w.id} type="button" role="menuitemradio" aria-checked={workflow === w.id} onClick={() => onChange({ workflow: w.id })} className={item}>
                      <span className={clsx("h-1.5 w-1.5 shrink-0 rounded-full", workflow === w.id ? "bg-aqua" : "bg-transparent")} />
                      <span className="min-w-0 truncate">{w.name}</span>
                    </button>
                  ))}
                </>
              )}
              <p className="mt-1 border-t border-line px-2 pb-1 pt-2 text-[0.62rem] font-semibold uppercase tracking-[0.1em] text-faint">{t("chatImage.size")}</p>
              {IMAGE_SIZES.map((value) => (
                <button key={value || "default"} type="button" role="menuitemradio" aria-checked={size === value} onClick={() => { onChange({ size: value }); setOpen(false); }} className={item}>
                  <span className={clsx("h-1.5 w-1.5 shrink-0 rounded-full", size === value ? "bg-aqua" : "bg-transparent")} />
                  <span className="font-mono text-[0.74rem]">{sizeLabel(value)}</span>
                </button>
              ))}
              {current?.inputs?.includes("image") && <p className="px-2 py-1.5 text-[0.66rem] text-faint">{t("chatImage.baseHint")}</p>}
            </>
          )}
          {workflows.some((w) => w.params?.length) && (
            <>
              <p className="mt-1 border-t border-line px-2 pb-1 pt-2 text-[0.62rem] font-semibold uppercase tracking-[0.1em] text-faint" title={t("chatImage.functionsHint")}>{t("chatImage.functions")}</p>
              {workflows.filter((w) => w.params?.length).map((w) => (
                <button key={`run-${w.id}`} type="button" role="menuitem" onClick={() => { setOpen(false); onRun(w); }} className={item} title={w.description || undefined}>
                  <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-transparent" />
                  <span className="min-w-0 truncate">{t("chatImage.runWorkflow", { workflow: w.name })}</span>
                </button>
              ))}
            </>
          )}
        </div>
      )}
    </div>
  );
}

function RagMenu({
  enabled,
  collection,
  collections,
  onChange,
}: {
  enabled: boolean;
  collection: string;
  collections: string[];
  onChange: (enabled: boolean, collection: string) => void;
}) {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const outside = (event: MouseEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", outside);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("mousedown", outside);
      document.removeEventListener("keydown", escape);
    };
  }, [open]);
  const options = [
    { key: "off", label: t("chat.ragOff"), on: false, name: "" },
    { key: "all", label: t("chat.ragCollectionAll"), on: true, name: "" },
    ...collections.map((name) => ({ key: `c:${name}`, label: name, on: true, name })),
  ];
  const current = !enabled ? "off" : collection ? `c:${collection}` : "all";
  return (
    <div ref={root} className="relative shrink-0">
      <button
        type="button"
        aria-label={t("chat.ragToggle")}
        aria-pressed={enabled}
        aria-haspopup="menu"
        aria-expanded={open}
        title={enabled ? t("chat.ragOn", { collection: collection || t("chat.ragCollectionAll") }) : t("chat.ragToggleHint")}
        onClick={() => setOpen(!open)}
        className={clsx(
          "inline-flex h-8 w-8 items-center justify-center rounded-lg border transition-colors duration-150 focus:outline-none focus-visible:ring-2 focus-visible:ring-iris/25",
          enabled
            ? "border-aqua/50 bg-aqua/[0.1] text-aqua"
            : "border-line bg-raised text-faint hover:border-line-strong hover:text-muted",
        )}
      >
        <Database className="h-3.5 w-3.5" />
      </button>
      {open && (
        <div
          role="menu"
          aria-label={t("chat.ragCollection")}
          className="absolute bottom-full left-0 z-20 mb-1.5 max-h-64 w-56 overflow-y-auto rounded-lg border border-line bg-raised p-1 shadow-lg"
        >
          {options.map((option) => (
            <button
              key={option.key}
              type="button"
              role="menuitemradio"
              aria-checked={current === option.key}
              onClick={() => {
                onChange(option.on, option.name);
                setOpen(false);
              }}
              className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-[0.78rem] text-fg hover:bg-line/40"
            >
              <Check className={clsx("h-3.5 w-3.5 shrink-0 text-aqua", current !== option.key && "invisible")} />
              <span className="min-w-0 truncate">{option.label}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

function ModelPicker({
  value,
  options,
  remote,
  onChange,
}: {
  value: string;
  options: string[];
  remote: ReadonlyMap<string, RemoteModel>;
  onChange: (next: string) => void;
}) {
  const { t } = useI18n();
  if (options.length === 0) {
    return value ? (
      <span className="inline-flex h-8 items-center gap-2 rounded-lg border border-line bg-raised px-2.5 font-mono text-[0.75rem] text-muted">
        <Boxes className="h-3.5 w-3.5 text-faint" />
        {value}
      </span>
    ) : null;
  }
  return (
    <div className="group relative inline-flex h-8 min-w-0 items-center rounded-lg border border-line bg-raised transition-colors duration-150 hover:border-line-strong focus-within:border-iris focus-within:ring-2 focus-within:ring-iris/25">
      <Boxes className="pointer-events-none absolute left-2.5 h-3.5 w-3.5 text-faint transition-colors duration-150 group-hover:text-muted" />
      <select
        value={value}
        aria-label={t("chat.model")}
        onChange={(e) => onChange(e.target.value)}
        // `appearance-none` so the pill is ours; the arrow below replaces the
        // platform one, which sat outside this border on every OS.
        className="h-8 w-full min-w-0 max-w-[18rem] cursor-pointer appearance-none truncate bg-transparent pl-8 pr-7 text-[0.78rem] text-fg focus:outline-none"
      >
        {options.map((m) => {
          const unreachable = remote.get(m)?.status === "unreachable";
          return (
            <option key={m} value={m} disabled={unreachable && m !== value}>
              {remoteLabel(m, remote)}
              {unreachable ? ` (${t("chat.networkUnreachable")})` : ""}
            </option>
          );
        })}
      </select>
      <ChevronDown className="pointer-events-none absolute right-2 h-3.5 w-3.5 text-faint transition-colors duration-150 group-hover:text-muted" />
    </div>
  );
}

function ChatScreen() {
  // The router's address, not the browser's: inline in a dock window the screen has a router of its own.
  const location = useLocation();
  const navigate = useNavigate();
  const { t, locale } = useI18n();
  const { profile } = useProfile();
  // The workspace file open beside the conversation (`components/FileViewer.tsx`).
  // `n` remounts the viewer on every open, so a new page replaces the last.
  const [viewedFile, setViewed] = useState<{ target: ViewerTarget; n: number } | null>(null);
  const setViewedFile = useCallback((target: ViewerTarget) => setViewed((last) => ({ target, n: (last?.n ?? 0) + 1 })), []);
  const showTelemetry = profile !== "visitor";
  const historyLivesInMainMenu = profile === "visitor";
  const {
    sessions,
    session,
    setSession,
    upsert,
    selectSession,
    startNew: startNewSession,
    deleteSession: removeSession,
    registerBeforeChange,
    streamingSessionId,
    lastStreamResult,
    startStream,
    stopStream,
    applyStreamPluginOps,
  } = useChatSessionController();
  const connection = useConnection();
  // Plugin tools through MCP: the conversation's `@` picks, events as cards.
  const sessionRef = useRef(session);
  sessionRef.current = session;
  const [calm, setCalm] = useCalmMode();
  // Auto-approve: what would ask first runs at once (`lib/autoApprove.ts`).
  const [autoApprove, setAutoApprove] = useAutoApprove();
  const autoApproveRef = useRef(autoApprove);
  autoApproveRef.current = autoApprove;
  const windowFrame = useWindowFrame();
  const pendingEvents = useRef<PluginEvent[]>([]);
  const sendRef = useRef<((options: { events: PluginEvent[] } | WidgetTurn) => Promise<unknown>) | null>(null);
  /**
   * A widget's button (`@ToAssistant`): its message is the person's next turn.
   * Stable across renders: it reaches every answer's widgets through context,
   * and a new function each render would redraw every answer on every token.
   */
  const sendWidgetTurn = useCallback((turn: WidgetTurn) => {
    void sendRef.current?.(turn);
  }, []);
  const [eventTick, setEventTick] = useState(0);
  const onPluginEvent = useCallback((event: PluginEvent) => {
    const open = (sessionRef.current.openPlugins ?? []).includes(event.plugin);
    traceChat(open ? "chat.event.received" : "chat.event.not_open", sessionRef.current.id, `${event.plugin} ${event.type}${open ? "" : " (plugin not open here)"}`, { event });
    if (!open) return;
    // A plugin's approval notice (an `approve` action) is answered here at once.
    const notice = noticeOf(event);
    const approve = notice?.actions.find((action) => action.id === APPROVE_ACTION);
    if (notice && approve && autoApproveRef.current) {
      markAutoAnswered(notice.id, approve.label);
      // The bell takes it as answered and read: no toast, no unread count.
      markPluginNoticeAutoAnswered(notice.id, approve.id, approve.label);
      traceChat("chat.event.auto_approved", sessionRef.current.id, `${event.plugin} ${event.type}: ${approve.label}`, { event });
      void api.post(`/api/ui/notifications/${encodeURIComponent(notice.id)}/answer`, { action: approve.id }).catch(() => undefined);
      // Saved with the conversation, so a reload still knows it was answered.
      pendingEvents.current.push({ ...event, autoApproved: approve.label });
      setEventTick((tick) => tick + 1);
      return;
    }
    pendingEvents.current.push(event);
    setEventTick((tick) => tick + 1);
  }, []);
  const mcp = useChatMcp(session.openPlugins ?? [], onPluginEvent);
  const [toolConfirm, setToolConfirm] = useState<{ tool: string; args: string; reason: ConfirmReason; resolve: (ok: boolean) => void } | null>(null);
  // Right after the token, the network's models are seconds away: ask often.
  const models = useServableModels(isConnecting(connection.data) || awaitingModels(connection.data));
  const cluster = useCluster();
  const node = useNode();
  const toast = useToast();

  const remote = useMemo(() => remoteModels(models.data ?? []), [models.data]);
  const providers = useMemo(() => providerModels(models.data ?? []), [models.data]);
  const available = useMemo(
    // `/v1/models` is the source of the servable names (a deployment by its
    // `deployment_name`); the node's and the cluster's model labels are only
    // the fallback while it has not answered, or they bring the `.gguf` back.
    () => chatModelOptions(
      models.data && models.data.length > 0
        ? models.data.map((m) => m.id)
        : [
            ...(node.data?.active_model ? [node.data.active_model] : []),
            ...(cluster.data?.model_inventory.filter((entry) => entry.complete).map((entry) => entry.model_id) ?? []),
          ],
      remote,
    ),
    [cluster.data?.model_inventory, models.data, node.data?.active_model, remote],
  );

  const [draft, setDraft] = useState("");
  const [attachments, setAttachments] = useState<ChatAttachment[]>([]);
  // what the person attached in the composer (a plugin's turn sends none)
  const composerAttachments = attachments;
  const [dragActive, setDragActive] = useState(false);
  const [telemetryCapture, setTelemetryCapture] = useState<ChatTelemetryCapture | null>(null);
  const [telemetrySnapshots, setTelemetrySnapshots] = useState<Record<string, ChatTelemetrySnapshot>>({});
  const [headChoice, setHeadChoice] = useState<{ model: string; nodeId: string | null }>({
    model: "",
    nodeId: null,
  });
  const thread = useRef<HTMLDivElement>(null);
  const autoFollow = useRef(true);
  const composer = useRef<HTMLTextAreaElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  const dragDepth = useRef(0);
  const recognition = useRef<SpeechRecognitionLike | null>(null);
  const speechBaseDraft = useRef("");
  const speechTranscript = useRef("");
  const [listening, setListening] = useState(false);
  const pdfReading = useRef<AbortController | null>(null);
  const [pdfProgress, setPdfProgress] = useState<(PdfProgress & { name: string }) | null>(null);

  useEffect(
    () => registerBeforeChange((kind) => {
      setTelemetryCapture(null);
      if (kind === "new") {
        setDraft("");
        setAttachments([]);
      }
    }),
    [registerBeforeChange],
  );

  const telemetryNodeIds = useMemo(
    () => Array.from(new Set(telemetryCapture?.trace.hops.map((hop) => hop.node_id) ?? [])).sort(),
    [telemetryCapture],
  );
  // The per-node environment only feeds the plugin's detailed telemetry.
  const telemetryPlugin = usePluginSlot(CHAT_TELEMETRY_SLOT);
  const environmentWanted = showTelemetry && telemetryCapture != null && telemetryPlugin != null;
  const telemetryNetwork = useChatTelemetryNetwork(telemetryNodeIds, environmentWanted, telemetryCapture?.messageId);
  const runtimeQueries = usePeerRuntimes(telemetryNodeIds, environmentWanted, telemetryCapture?.messageId);
  const runtimeByNode = useStableRecord(
    Object.fromEntries(
      telemetryNodeIds.map((nodeId, index) => [nodeId, runtimeQueries[index]?.data]),
    ) as Record<string, PeerRuntime | undefined>,
  );
  const runtimesLoading = runtimeQueries.some((query) => query.isLoading);
  const telemetryEnvironment = useMemo<ChatTelemetryEnvironment | undefined>(
    () => telemetryCapture
      ? {
          snapshotCaptured: true,
          cluster: telemetryCapture.cluster,
          network: telemetryNetwork.data,
          networkLoading: telemetryNetwork.isLoading,
          networkError: telemetryNetwork.isError,
          runtimes: runtimeByNode,
          runtimesLoading,
        }
      : undefined,
    [
      telemetryCapture,
      telemetryNetwork.data,
      telemetryNetwork.isLoading,
      telemetryNetwork.isError,
      runtimeByNode,
      runtimesLoading,
    ],
  );

  useEffect(() => {
    if (!telemetryCapture || !telemetryEnvironment) return;
    setTelemetrySnapshots((previous) => {
      const current = previous[telemetryCapture.messageId];
      if (
        current?.trace === telemetryCapture.trace &&
        current?.timings === telemetryCapture.timings &&
        current?.source === telemetryCapture.source &&
        current?.cluster === telemetryCapture.cluster &&
        current?.environment === telemetryEnvironment
      ) return previous;
      return {
        ...previous,
        [telemetryCapture.messageId]: {
          ...telemetryCapture,
          environment: telemetryEnvironment,
        },
      };
    });
  }, [telemetryCapture, telemetryEnvironment]);

  // Keep the response metadata by message immediately, before the environment
  // query settles. The transcript normally stores the same values, but the
  // capture is the authoritative bridge across separate React commits.
  useEffect(() => {
    if (!showTelemetry || lastStreamResult?.sessionId !== session.id) return;
    const capture: ChatTelemetryCapture = {
      messageId: lastStreamResult.messageId,
      trace: lastStreamResult.trace,
      timings: lastStreamResult.timings,
      source: lastStreamResult.source,
      cluster: lastStreamResult.cluster,
    };
    setTelemetryCapture(capture);
    setTelemetrySnapshots((previous) => {
      const current = previous[capture.messageId];
      if (
        current?.trace === capture.trace &&
        current?.timings === capture.timings &&
        current?.source === capture.source &&
        current?.cluster === capture.cluster
      ) return previous;
      return { ...previous, [capture.messageId]: { ...current, ...capture } };
    });
  }, [lastStreamResult, session.id, showTelemetry]);

  // A session with no model yet takes whatever the network is serving.
  const model = session.model && available.includes(session.model)
    ? session.model
    : available[0] ?? node.data?.active_model ?? cluster.data?.active_model ?? "";
  const chatCapabilities = useChatCapabilities(model);
  const streaming = streamingSessionId === session.id;
  // When this turn began: a question the model raised in it is shown under the answer.
  const [turnStartedAt, setTurnStartedAt] = useState(0);
  useEffect(() => {
    if (streaming) setTurnStartedAt(Date.now());
  }, [streaming]);
  // Plugin events wait for the stream to end: a stream publishes its own copy
  // of the session and would drop a row added under it.
  useEffect(() => {
    if (streamingSessionId || pendingEvents.current.length === 0) return;
    const arrived = pendingEvents.current.splice(0);
    let current = sessionRef.current;
    // The rest only join the last answer's Events block.
    const showOnly = (shown: PluginEvent[]) => {
      if (shown.length === 0) return;
      const lastAnswer = current.messages.map((message) => message.role).lastIndexOf("assistant");
      const messages = lastAnswer >= 0
        ? current.messages.map((message, index) => index === lastAnswer ? { ...message, pluginEvents: [...(message.pluginEvents ?? []), ...shown] } : message)
        : [
            ...current.messages,
            ...shown.map((event) => ({ id: newId(), role: "event" as const, content: `${event.plugin} ${event.type}`, pluginEvent: event, at: new Date().toISOString() })),
          ];
      current = { ...current, messages };
      setSession(current);
      upsert(current);
    };
    // An approval auto-approve already answered leaves the person nothing to
    // decide: it never wakes the model, which would only narrate it.
    const answered = arrived.filter(isAutoAnsweredEvent);
    const events = arrived.filter((event) => !isAutoAnsweredEvent(event));
    if (answered.length > 0) traceChat("chat.event.shown", current.id, `${answered.length} auto-approved event(s) only shown`, { events: answered });
    if (events.length === 0) {
      showOnly(answered);
      return;
    }
    // Events of what this conversation started go back to the model, which
    // answers the person; a chain of them stops after a few unanswered turns.
    const ours = events.some((event) => eventBelongsTo(event, current.messages));
    const inARow = eventTurnsInARow(current.messages);
    if (ours && inARow < MAX_EVENT_TURNS && sendRef.current) {
      traceChat("chat.event.answered", current.id, `${events.length} event(s) go back to the model: ${events.map((event) => `${event.plugin} ${event.type}`).join(", ")}`, { events });
      // The answered approvals join the reply once that turn ends.
      pendingEvents.current.unshift(...answered);
      void sendRef.current({ events });
      return;
    }
    traceChat("chat.event.shown", current.id, `${events.length} event(s) only shown (${ours ? `${inARow} event turns in a row` : "not this conversation's"})`, { events, ours });
    showOnly([...answered, ...events]);
  }, [eventTick, streamingSessionId, setSession, upsert]);

  // `@` lists the plugins with tools: arrows move, Enter or Tab picks, Esc closes.
  const typedMention = mentionQuery(draft);
  const [mentionIndex, setMentionIndex] = useState(0);
  const [mentionClosed, setMentionClosed] = useState<string | null>(null);
  const mention = typedMention !== null && mentionClosed !== draft ? typedMention : null;
  const mentionShown = mention === null ? [] : mentionMatches(mcp.plugins, mention);
  const mentionOpen = mention !== null;
  useEffect(() => setMentionIndex(0), [mention]);
  // Opening the list reads it again (and reconnects a Chat whose MCP session failed).
  const { refresh: refreshMcp } = mcp;
  useEffect(() => {
    if (mentionOpen) refreshMcp();
  }, [mentionOpen, refreshMcp]);
  function pickPlugin(code: string) {
    // The `@code` stays in the text, so the message says which plugin it called.
    setDraft(withMention(draft, code));
    const open = session.openPlugins ?? [];
    if (!open.includes(code)) changeOpenPlugins({ open: [code] });
    composer.current?.focus();
  }

  function askToolConfirm(tool: string, args: string, reason: ConfirmReason = "destructive"): Promise<boolean> {
    return new Promise((resolve) => setToolConfirm({ tool, args, reason, resolve }));
  }

  /** A chip picked or removed: through the stream when one is writing this conversation. */
  function changeOpenPlugins(ops: PluginOps) {
    if (applyStreamPluginOps(session.id, ops)) return;
    const updated = applyPluginOps(session, ops);
    setSession(updated);
    if (updated.messages.length > 0) upsert(updated);
  }

  /** The model called plugin tools: run each through MCP and hand the results back for the next round. */
  async function runMcpTools(
    calls: ToolCall[],
    patch: (change: Partial<ChatMessage>) => void,
    holder: { byName: Map<string, McpTool> },
    imageTools: unknown[],
    runs: ChatToolRun[],
    streamSessionId: string,
  ): Promise<ToolRoundResult> {
    // `currentTools` may have connected again this turn (the node restarted).
    const client = mcp.getClient() ?? mcp.client;
    const ids = calls.map((_, index) => `call_${runs.length + index}`);
    const messages: unknown[] = [{
      role: "assistant",
      content: "",
      tool_calls: calls.map((call, index) => ({ id: ids[index], type: "function", function: { name: call.name, arguments: call.arguments || "{}" } })),
    }];
    let changed = false;
    const ops: Required<PluginOps> = { open: [], close: [] };
    for (const [index, call] of calls.entries()) {
      const tool = holder.byName.get(call.name);
      let result: string;
      let isError = false;
      if (!tool || !client) {
        result = unknownToolText(call.name, [...holder.byName.keys()]);
        isError = true;
      } else {
        let args: unknown = {};
        try {
          args = JSON.parse(call.arguments || "{}");
        } catch {
          /* the tool reports the missing arguments */
        }
        // After a web page or a remote server's answer, a tool that acts asks first (`lib/toolTrust.ts`).
        const reason = confirmReason(tool.name, Boolean(tool.destructive), runs.map((run) => run.name));
        const allowed = !reason || autoApproveRef.current || await askToolConfirm(tool.name, call.arguments || "{}", reason);
        if (!allowed) {
          result = t("chatPlugins.denied");
          isError = true;
        } else {
          try {
            const answer = await client.call(tool.name, args);
            result = answer.text;
            isError = answer.isError;
          } catch (error) {
            result = error instanceof Error ? error.message : String(error);
            isError = true;
          }
        }
        if (!isError && (tool.name === OPEN_TOOL || tool.name === CLOSE_TOOL)) {
          changed = true;
          const code = (args as { code?: unknown })?.code;
          if (typeof code === "string" && code) {
            if (tool.name === OPEN_TOOL) {
              mcp.markOpened(code);
              ops.open.push(code);
              ops.close = ops.close.filter((item) => item !== code);
            } else {
              mcp.markClosed(code);
              ops.close.push(code);
              ops.open = ops.open.filter((item) => item !== code);
            }
          }
        }
      }
      runs.push({ name: tool?.name ?? call.name, arguments: call.arguments, result, isError });
      traceChat("chat.tool", sessionRef.current.id, `${tool?.name ?? call.name}${isError ? " (error)" : ""}`, { name: tool?.name ?? call.name, arguments: call.arguments, result: result.slice(0, 4000), isError });
      messages.push({ role: "tool", tool_call_id: ids[index], content: result });
    }
    patch({ toolRuns: [...runs] });
    if (changed && client) {
      const next = openAiTools(await client.listTools());
      holder.byName = next.byName;
      // Shown conversation is the streaming one: follow at once, so the plugin's events are taken during the stream.
      if (sessionRef.current.id === streamSessionId) sessionRef.current = applyPluginOps(sessionRef.current, ops);
      return { messages, tools: [...imageTools, ...next.tools], pluginOps: ops };
    }
    return { messages };
  }
  // Another network's model (plan task 6.3) is planned there: this network's
  // heads and coverage say nothing about it.
  const remoteModel = remote.has(model);
  // A provider's model has no head on this network: nothing to choose or to deploy.
  const offNetworkModel = remoteModel || providers.has(model);
  const headQuery = useInferenceHeads(model, Boolean(model) && !offNetworkModel);
  // the machine the person pinned; none (Auto, the default) leaves the gateway to balance the heads
  const selectedInferenceHead = headQuery.data?.candidates.some(
    (candidate) => candidate.node_id === headChoice.nodeId && headChoice.model === model,
  )
    ? headChoice.nodeId
    : null;

  useEffect(() => {
    const element = thread.current;
    if (element && autoFollow.current) element.scrollTop = element.scrollHeight;
  }, [session.messages, streaming]);

  useEffect(() => () => {
    recognition.current?.stop();
    recognition.current = null;
    pdfReading.current?.abort();
  }, []);

  const grow = useCallback(() => {
    const el = composer.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, []);

  // A provider's model reads the images itself (OpenAI's `image_url` parts);
  // a model that cannot see them is refused by the provider, with its message.
  const visionAvailable = providers.has(model) || chatCapabilities.data?.vision === "supported";
  const thinkingAvailable = chatCapabilities.data?.thinking === "supported";
  const thinkingEnabled = session.thinkingEnabled ?? thinkingAvailable;
  // Widgets (OpenUI): on unless this conversation turned them off. An ACP
  // agent writes its own answers, so the switch is not drawn for one.
  const widgetsEnabled = session.widgetsEnabled ?? true;
  // The switch only exists while the network has a RAG server; without one
  // there is nothing to turn off.
  const ragAvailable = chatCapabilities.data?.rag === "supported";
  // Off until the person asks for it: retrieved context is prompt the
  // pipeline has to process on every question.
  const ragEnabled = session.ragEnabled ?? false;
  const ragCollections = chatCapabilities.data?.rag_collections ?? [];
  // Generate image: on while the conversation names a workflow the network still offers.
  const imageWorkflows = chatCapabilities.data?.image_workflows ?? [];
  // Automatic unless the conversation chose otherwise; a conversation from
  // before the modes that named a workflow kept every message an image.
  const imageMode: ImageMode = session.imageMode ?? (session.imageWorkflow ? "always" : "auto");
  const chosenWorkflow = imageWorkflows.find((w) => w.id === session.imageWorkflow) ?? imageWorkflows[0] ?? null;
  // The workflow images use now: none in Text only.
  const imageWorkflow = imageMode === "text" ? null : chosenWorkflow;
  const offerImageTool = imageMode === "auto" && imageWorkflow != null;
  const [imageBusy, setImageBusy] = useState(false);
  const [formWorkflow, setFormWorkflow] = useState<ChatImageWorkflow | null>(null);
  // An ACP agent of this machine (Goose) answers the Chat when a plugin serves
  // one: the same composer, its sessions in the conversation list. The
  // operator's only - an agent runs commands on the machine.
  const chatAgents = useChatAgents();
  const agent = profile === "visitor" ? null : chatAgents.data?.agents?.[0] ?? null;
  const agentKey = agent ? chatAgentKey(agent) : null;
  const agentReady = agent?.status === "ready";
  const [agentSessions, setAgentSessions] = useState<AcpSessionInfo[]>([]);
  useEffect(() => {
    if (!agent || !agentReady) {
      setAgentSessions([]);
      return;
    }
    let alive = true;
    listAgentSessions(agent)
      .then((listed) => alive && setAgentSessions(listed))
      .catch(() => undefined);
    return () => {
      alive = false;
    };
    // The list is read again when a turn ends (it may have made a session).
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [agentKey, agentReady, streamingSessionId]);
  // The agent's permission requests use the Chat's tool confirmation.
  useEffect(
    () =>
      setPermissionAsker(
        (request) => {
          if (autoApproveRef.current) {
            const option = request.options.find((entry) => entry.kind.startsWith("allow"));
            if (option) return Promise.resolve(option.optionId);
          }
          return new Promise<string | null>((resolve) =>
            setToolConfirm({
              tool: request.toolCall.title ?? "",
              reason: "destructive",
              args: JSON.stringify((request.toolCall as { rawInput?: unknown }).rawInput ?? {}, null, 2),
              resolve: (ok) => {
                const option = request.options.find((entry) => entry.kind.startsWith(ok ? "allow" : "reject"));
                resolve(option?.optionId ?? null);
              },
            }),
          );
        },
      ),
    [],
  );
  // A collection that no longer exists is not asked for.
  const ragCollection =
    session.ragCollection && ragCollections.includes(session.ragCollection) ? session.ragCollection : "";
  const servedModel = models.data?.find((candidate) => candidate.id === model);
  const contextLength = servedModel?.context_length
    ?? servedModel?.max_input_tokens
    ?? (node.data?.active_model === model ? node.data?.config?.n_ctx : undefined);

  function pdfRefusal(error: unknown): string {
    if (!(error instanceof PdfReadError)) return error instanceof Error ? error.message : String(error);
    switch (error.code) {
      case "too_large":
        return t("chat.pdfTooLarge", { megabytes: MAX_PDF_BYTES / (1024 * 1024) });
      case "too_many_pages":
        return t("chat.pdfTooManyPages", { pages: error.count ?? 0, limit: MAX_PDF_PAGES });
      case "too_many_scanned_pages":
        return t("chat.pdfTooManyScanned", { pages: error.count ?? 0, limit: MAX_OCR_PAGES });
      case "password":
        return t("chat.pdfPassword");
      case "invalid":
        return t("chat.pdfInvalid");
      case "empty":
        return t("chat.pdfEmpty");
    }
  }

  async function addFiles(files: FileList | File[]) {
    const selectedFiles = Array.from(files);
    const hasPdf = selectedFiles.some(isPdfFile);
    if (hasPdf && pdfReading.current) {
      toast.error(t("chat.fileRejected"), t("chat.pdfBusy"));
      return;
    }
    const pdfController = hasPdf ? new AbortController() : null;
    if (pdfController) pdfReading.current = pdfController;
    const currentBytes = attachments.reduce((total, attachment) => total + estimatedAttachmentBytes(attachment), 0);
    const added: ChatAttachment[] = [];
    for (const [index, file] of selectedFiles.entries()) {
      const usedBytes = currentBytes + added.reduce((total, attachment) => total + estimatedAttachmentBytes(attachment), 0);
      // Before the size check below: what reaches the model is the text, not the file.
      if (isPdfFile(file)) {
        try {
          const pdf = await readPdfAsText(file, {
            signal: pdfController?.signal,
            onProgress: (progress) => setPdfProgress({ ...progress, name: file.name }),
          });
          const size = new TextEncoder().encode(pdf.text).byteLength;
          if (contextLength != null && usedBytes + size > imageBudgetBytes(contextLength)) {
            toast.error(
              t("chat.attachmentTooLarge"),
              t("chat.attachmentTooLargeDetail", { bytes: usedBytes + size, context: contextLength }),
            );
            continue;
          }
          added.push({
            id: newId(),
            name: file.name,
            kind: "text",
            data: pdf.text,
            mediaType: "text/plain",
            size,
            ocrPages: pdf.ocrPages,
          });
        } catch (error) {
          if ((error as { name?: string } | null)?.name !== "AbortError") {
            toast.error(t("chat.fileRejected"), `${file.name}: ${pdfRefusal(error)}`);
          }
        }
        continue;
      }
      // An audio file reaches the model as its transcript (the Whisper plugin).
      if (isAudioFile(file)) {
        if (file.size > MAX_AUDIO_BYTES) {
          toast.error(t("chat.fileRejected"), t("chatAudio.tooLarge", { name: file.name }));
          continue;
        }
        try {
          const models = await audioModels();
          if (models.length === 0) {
            toast.error(t("chat.fileRejected"), t("chatAudio.noModel"));
            continue;
          }
          toast.info(t("chatAudio.transcribing", { name: file.name }));
          const transcript = await transcribe(file, models[0]);
          const text = t("chatAudio.transcriptOf", { name: file.name }) + "\n\n" + transcript.text;
          const size = new TextEncoder().encode(text).byteLength;
          if (contextLength != null && usedBytes + size > imageBudgetBytes(contextLength)) {
            toast.error(
              t("chat.attachmentTooLarge"),
              t("chat.attachmentTooLargeDetail", { bytes: usedBytes + size, context: contextLength }),
            );
            continue;
          }
          added.push({ id: newId(), name: `${file.name}.txt`, kind: "text", data: text, mediaType: "text/plain", size });
        } catch (error) {
          toast.error(t("chatAudio.failed"), `${file.name}: ${error instanceof Error ? error.message : String(error)}`);
        }
        continue;
      }
      // The image goes to ComfyUI rather than to the LLM when every message is
      // an image, or when the LLM cannot see it (the tool may then use it).
      const imageIsBase = imageWorkflow != null && (imageMode === "always" || !visionAvailable);
      if (file.type.startsWith("image/") && imageIsBase && imageWorkflow && (imageWorkflow.inputs == null || imageWorkflow.inputs.includes("image"))) {
        // The base of image to image: it goes to ComfyUI as it is, not to the
        // LLM, so neither vision nor the context budget apply.
        if (!["image/png", "image/jpeg"].includes(file.type) || file.size > MAX_BASE_IMAGE_BYTES) {
          toast.error(t("chat.imageRejected"), t("chatImage.baseTooLarge"));
          continue;
        }
        const data = await new Promise<string>((resolve, reject) => {
          const reader = new FileReader();
          reader.onload = () => resolve(String(reader.result));
          reader.onerror = () => reject(reader.error);
          reader.readAsDataURL(file);
        });
        added.push({ id: newId(), name: file.name, kind: "image", data, mediaType: file.type, size: file.size, resized: false });
        continue;
      }
      if (file.type.startsWith("image/") && imageIsBase) {
        // Generate image is on, but this workflow lists no base image input:
        // the LLM's vision has nothing to do with it.
        toast.error(t("chat.imageRejected"), t("chatImage.noBase"));
        continue;
      }
      if (file.type.startsWith("image/")) {
        if (!visionAvailable) {
          toast.error(t("chat.imageRejected"), t("chat.imageVisionUnavailable"));
          continue;
        }
        try {
          const remainingImages = selectedFiles
            .slice(index)
            .filter((selectedFile) => selectedFile.type.startsWith("image/")).length;
          const availableBytes = contextLength == null
            ? undefined
            : Math.floor(imageBudgetBytes(contextLength, usedBytes) / Math.max(1, remainingImages));
          const image = await resizeImageForVision(file, availableBytes);
          added.push({
            id: newId(),
            name: file.name,
            kind: "image",
            data: image.data,
            mediaType: image.data.startsWith("data:image/jpeg") ? "image/jpeg" : file.type,
            size: image.size,
            resized: image.resized,
          });
        } catch (error) {
          const detail = error instanceof ImageResizeLimitError
            ? t("chat.imageContextTooSmallDetail", { context: contextLength ?? 0 })
            : error instanceof Error ? error.message : String(error);
          toast.error(t("chat.imageRejected"), detail);
        }
        continue;
      }
      if (
        contextLength != null
        && usedBytes + file.size > imageBudgetBytes(contextLength)
      ) {
        toast.error(
          t("chat.attachmentTooLarge"),
          t("chat.attachmentTooLargeDetail", {
            bytes: usedBytes + file.size,
            context: contextLength,
          }),
        );
        continue;
      }
      if (isTextFile(file)) {
        try {
          added.push({
            id: newId(),
            name: file.name,
            kind: "text",
            data: await file.text(),
            mediaType: file.type,
            size: file.size,
          });
        } catch (error) {
          toast.error(t("chat.fileRejected"), error instanceof Error ? error.message : String(error));
        }
        continue;
      }
      try {
        added.push({
          id: newId(),
          name: file.name,
          kind: "file",
          data: await file.text(),
          mediaType: file.type || "application/octet-stream",
          size: file.size,
        });
      } catch (error) {
        toast.error(t("chat.fileRejected"), error instanceof Error ? error.message : String(error));
      }
    }
    if (pdfController) {
      if (pdfReading.current === pdfController) pdfReading.current = null;
      setPdfProgress(null);
    }
    if (added.length > 0) setAttachments((current) => [...current, ...added]);
  }

  const speechSupported = speechRecognitionConstructor() != null;

  function stopDictation() {
    recognition.current?.stop();
    recognition.current = null;
    setListening(false);
  }

  function startDictation() {
    const Constructor = speechRecognitionConstructor();
    if (!Constructor) return;
    recognition.current?.stop();
    const instance = new Constructor();
    speechBaseDraft.current = draft.trim();
    speechTranscript.current = "";
    instance.lang = speechLanguage(locale);
    instance.continuous = true;
    instance.interimResults = true;
    instance.onresult = (event) => {
      let interim = "";
      for (let index = event.resultIndex; index < event.results.length; index += 1) {
        const result = event.results[index];
        const text = result?.[0]?.transcript ?? "";
        if (result?.isFinal) {
          speechTranscript.current = [speechTranscript.current, text].filter(Boolean).join(" ");
        } else {
          interim += text;
        }
      }
      const transcript = [speechTranscript.current, interim].filter(Boolean).join(" ");
      const next = [speechBaseDraft.current, transcript].filter(Boolean).join(" ");
      setDraft(next);
      window.requestAnimationFrame(grow);
    };
    instance.onerror = (event) => {
      recognition.current = null;
      setListening(false);
      // Silence, or the person stopping it, is not a failure to report.
      if (event?.error === "no-speech" || event?.error === "aborted") return;
      const denied = event?.error === "denied" || event?.error === "not-allowed" || event?.error === "service-not-allowed";
      toast.error(t("chat.dictationFailed"), denied ? t("chat.dictationDenied") : event?.message || event?.error || t("chat.dictationUnavailable"));
    };
    instance.onend = () => {
      recognition.current = null;
      setListening(false);
    };
    recognition.current = instance;
    setListening(true);
    instance.start();
  }

  function hasFiles(dataTransfer: DataTransfer): boolean {
    return Array.from(dataTransfer.types).includes("Files");
  }

  function handleDragEnter(event: React.DragEvent<HTMLDivElement>) {
    event.preventDefault();
    if (!hasFiles(event.dataTransfer)) return;
    dragDepth.current += 1;
    setDragActive(true);
  }

  function handleDragOver(event: React.DragEvent<HTMLDivElement>) {
    event.preventDefault();
    if (!hasFiles(event.dataTransfer)) return;
    event.dataTransfer.dropEffect = "copy";
    setDragActive(true);
  }

  function handleDragLeave(event: React.DragEvent<HTMLDivElement>) {
    event.preventDefault();
    dragDepth.current = Math.max(0, dragDepth.current - 1);
    if (dragDepth.current === 0) setDragActive(false);
  }

  function handleDrop(event: React.DragEvent<HTMLDivElement>) {
    event.preventDefault();
    dragDepth.current = 0;
    setDragActive(false);
    if (event.dataTransfer.files.length === 0) {
      toast.error(t("chat.fileRejected"), t("chat.dropRejectedDetail"));
      return;
    }
    void addFiles(event.dataTransfer.files);
  }

  /** The LLM called generate_image: run the workflow on its reply with the prompt it wrote. */
  async function runImageTool(
    calls: ToolCall[],
    patch: (change: Partial<ChatMessage>) => void,
    workflow: ChatImageWorkflow,
    sent: ChatAttachment[],
  ) {
    const call = imageCallOf(calls);
    if (!call) {
      const run = workflowCallOf(calls, imageWorkflows);
      if (!run) return;
      const imageParam = run.workflow.params?.find((param) => param.type === "image");
      const attached = run.useAttachedImage && imageParam ? sent.find((attachment) => attachment.kind === "image") : undefined;
      const params = { ...run.params, ...(attached && imageParam ? { [imageParam.key]: attached.data } : {}) };
      patch({ imagePrompt: describeRun(run.workflow, params), imageProgress: { step: 0, of: 0 } });
      try {
        const images = await startChatImage({
          workflowId: run.workflow.id,
          nodeId: run.workflow.node_id,
          prompt: typeof params.prompt === "string" ? params.prompt : "",
          params,
          onProgress: (step, of) => patch({ imageProgress: { step, of } }),
        });
        patch({ images, imageProgress: undefined });
      } catch (error) {
        patch({ imageProgress: undefined, error: error instanceof Error ? error.message : String(error) });
      }
      return;
    }
    const base = call.useAttachedImage && (workflow.inputs == null || workflow.inputs.includes("image"))
      ? sent.find((attachment) => attachment.kind === "image")
      : undefined;
    const { width, height } = sizeFor(call.aspect, session.imageSize ?? "");
    patch({ imagePrompt: call.prompt, imageProgress: { step: 0, of: 0 } });
    try {
      const images = await startChatImage({
        workflowId: workflow.id,
        nodeId: workflow.node_id,
        prompt: call.prompt,
        width,
        height,
        image: base?.data,
        onProgress: (step, of) => patch({ imageProgress: { step, of } }),
      });
      patch({ images, imageProgress: undefined });
    } catch (error) {
      patch({ imageProgress: undefined, error: error instanceof Error ? error.message : String(error) });
    }
  }

  /** Generate image: the message goes to the chosen ComfyUI workflow instead of the LLM. */
  async function sendImage(text: string, workflow: ChatImageWorkflow) {
    // An attached image is the base of image to image, when the workflow takes one.
    const base = attachments.find((attachment) => attachment.kind === "image");
    if (base && workflow.inputs != null && !workflow.inputs.includes("image")) {
      toast.error(t("chat.imageRejected"), t("chatImage.noBase"));
      return;
    }
    const [width, height] = (session.imageSize ?? "").split("x").map(Number);
    const user: ChatMessage = { id: newId(), role: "user", content: text, attachments: base ? [base] : undefined, at: new Date().toISOString() };
    const reply: ChatMessage = { id: newId(), role: "assistant", content: "", imageProgress: { step: 0, of: 0 }, at: new Date().toISOString() };
    let live: ChatSession = {
      ...session,
      title: session.titled || turnsOnly(session.messages).length > 0 ? session.title : titleFrom(text),
      messages: [...session.messages, user, reply],
    };
    const patch = (change: Partial<ChatMessage>) => {
      live = { ...live, messages: live.messages.map((m) => (m.id === reply.id ? { ...m, ...change } : m)) };
      setSession(live);
    };
    setSession(live);
    setDraft("");
    setAttachments([]);
    autoFollow.current = true;
    setImageBusy(true);
    try {
      const images = await startChatImage({
        workflowId: workflow.id,
        nodeId: workflow.node_id,
        prompt: text,
        width: width || undefined,
        height: height || undefined,
        image: base?.data,
        onProgress: (step, of) => patch({ imageProgress: { step, of } }),
      });
      patch({ content: "", images, imageProgress: undefined });
    } catch (error) {
      patch({ content: "", imageProgress: undefined, error: error instanceof Error ? error.message : String(error) });
    } finally {
      setImageBusy(false);
      upsert(live);
    }
  }

  /** The form of a published workflow ran: a user turn naming it and its values, a reply with the outputs. */
  async function runWorkflowForm(workflow: ChatImageWorkflow, values: WorkflowValues) {
    setFormWorkflow(null);
    const text = describeRun(workflow, values);
    const user: ChatMessage = { id: newId(), role: "user", content: text, at: new Date().toISOString() };
    const reply: ChatMessage = { id: newId(), role: "assistant", content: "", imageProgress: { step: 0, of: 0 }, at: new Date().toISOString() };
    let live: ChatSession = {
      ...session,
      title: session.titled || turnsOnly(session.messages).length > 0 ? session.title : titleFrom(workflow.name),
      messages: [...session.messages, user, reply],
    };
    const patch = (change: Partial<ChatMessage>) => {
      live = { ...live, messages: live.messages.map((m) => (m.id === reply.id ? { ...m, ...change } : m)) };
      setSession(live);
    };
    setSession(live);
    autoFollow.current = true;
    setImageBusy(true);
    try {
      const images = await startChatImage({
        workflowId: workflow.id,
        nodeId: workflow.node_id,
        prompt: typeof values.prompt === "string" ? values.prompt : "",
        params: values,
        onProgress: (step, of) => patch({ imageProgress: { step, of } }),
      });
      patch({ images, imageProgress: undefined });
    } catch (error) {
      patch({ imageProgress: undefined, error: error instanceof Error ? error.message : String(error) });
    } finally {
      setImageBusy(false);
      upsert(live);
    }
  }

  // Text a plugin hands to the Chat (`lib/chatInbox.ts`, the Whisper plugin's
  // voice commands): a turn, or the composer.
  // A plugin's turn waits its time: the Chat just opened (no model yet), or it
  // is answering. One at a time, each after the previous one's reply.
  const inboxQueue = useRef<Array<{ message: ChatInboxMessage; since: number }>>([]);
  const inboxBusy = useRef(false);
  const [inboxTick, setInboxTick] = useState(0);
  useEffect(
    () =>
      subscribeChatInbox((message) => {
        if (!message.submit) {
          setDraft((current) => (current ? `${current} ${message.text}` : message.text));
          return;
        }
        inboxQueue.current.push({ message, since: Date.now() });
        setInboxTick((tick) => tick + 1);
      }),
    [],
  );
  // ... and once the plugin tools are known, or a turn would go without them
  const chatTakesTurns = !streaming && Boolean(model || agent) && !pdfProgress && mcp.ready;
  useEffect(() => {
    const head = inboxQueue.current[0];
    if (!head || inboxBusy.current) return;
    if (!chatTakesTurns) {
      const left = INBOX_WAIT_MS - (Date.now() - head.since);
      const timer = window.setTimeout(() => {
        if (inboxQueue.current[0] !== head) return;
        inboxQueue.current.shift();
        chatTurnRefused(head.message, model || agent ? "the Chat stayed busy answering" : "no model is served");
        setInboxTick((tick) => tick + 1);
      }, Math.max(0, left));
      return () => window.clearTimeout(timer);
    }
    inboxQueue.current.shift();
    inboxBusy.current = true;
    const answer = head.message.answer;
    const release = () => {
      inboxBusy.current = false;
      setInboxTick((tick) => tick + 1);
    };
    const message: ChatInboxMessage = {
      ...head.message,
      answer: (reply) => {
        answer?.(reply);
        release();
      },
    };
    traceChat("chat.inbox.turn", session.id, `turn from ${message.from}: ${message.text}`, { text: message.text, plugin: message.from });
    void send({ visibleText: message.text, inbox: message }).then(
      (started) => {
        if (!started) chatTurnRefused(message, "the Chat did not take the turn");
      },
      (error) => chatTurnRefused(message, error instanceof Error ? error.message : String(error)),
    );
    // `send` is this render's: it sees the model and the stream state checked above
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [inboxTick, chatTakesTurns]);
  // A reply a plugin waits for is handed back once its stream ended.
  useEffect(() => {
    chatTurnsSettled((sessionId, replyId) => {
      const found = (sessionId === session.id ? session : sessions.find((item) => item.id === sessionId))
        ?.messages.find((message) => message.id === replyId);
      return found ? { content: found.content, error: found.error } : undefined;
    }, streamingSessionId);
  }, [session, sessions, streamingSessionId]);

  /** Sends a turn; resolves true when one started (a plugin's message waits for its reply). */
  async function send(options?: { visibleText?: string; requestContent?: string; events?: PluginEvent[]; inbox?: ChatInboxMessage }): Promise<boolean> {
    const events = options?.events;
    if (events) {
      if (streaming || (!model && !agent)) return false;
      const text = eventTurnText(events);
      const eventReply: ChatMessage = { id: newId(), role: "assistant", content: "", pluginEvents: events, at: new Date().toISOString() };
      chatEventTurnStarted(eventReply.id, session.id);
      await startTurn({
        user: { id: newId(), role: "user", content: "", requestContent: text, eventTurn: true, at: new Date().toISOString() },
        reply: eventReply,
        titleText: text,
        sentAttachments: [],
        // No tools on an event turn: the person may have caused the event
        // (closed an agent's tab), and a model that could act would redo the
        // task on its own. It only tells the person; acting waits for them.
        withoutTools: true,
      });
      return true;
    }
    const text = options?.visibleText ?? draft.trim();
    if (imageMode === "always" && imageWorkflow && !options) {
      if (!text || imageBusy) return false;
      await sendImage(text, imageWorkflow);
      return true;
    }
    // A plugin's turn (a voice command) leaves what the person is typing and attaching alone.
    const inbox = options?.inbox;
    const attachments = inbox ? [] : composerAttachments;
    if ((!text && attachments.length === 0) || streaming || (!model && !agent) || pdfProgress) return false;
    if (listening) stopDictation();
    // In Automatic mode an image the LLM cannot see is still the base the
    // tool may use: it is described to the LLM in text instead.
    const blindBase = offerImageTool && !visionAvailable
      ? attachments.find((attachment) => attachment.kind === "image")
      : undefined;
    if (!blindBase && attachments.some((attachment) => attachment.kind === "image") && !visionAvailable) {
      toast.error(t("chat.imageRejected"), t("chat.imageVisionUnavailable"));
      return false;
    }

    const requestParts: ChatRequestPart[] = [];
    if (text) requestParts.push({ type: "text", text });
    if (blindBase) requestParts.push({ type: "text", text: t("chatImage.attachedForTool") });
    for (const attachment of attachments) {
      if (attachment.kind === "image" && blindBase) continue;
      if (attachment.kind === "image") {
        requestParts.push({ type: "image_url", image_url: { url: attachment.data } });
      } else {
        requestParts.push({
          type: "text",
          text: t("chat.filePrompt", { name: attachment.name, content: attachment.data }),
        });
      }
    }
    const requestContent = options?.requestContent ?? (
      inbox?.instruction
        ? `${text}\n\n(${inbox.instruction})`
        : requestParts.length === 1 && requestParts[0].type === "text"
          ? requestParts[0].text
          : requestParts
    );
    const titleText = inbox?.said || text || t("chat.attachments");

    // A request made on the person's behalf shows what they said, with the request in a chip.
    const said = inbox?.said;
    const user: ChatMessage = {
      id: newId(),
      role: "user",
      content: said ?? text,
      attachments,
      requestContent,
      ...(said !== undefined ? { delegated: { text, from: inbox!.from } } : {}),
      at: new Date().toISOString(),
    };
    const reply: ChatMessage = {
      id: newId(),
      role: "assistant",
      content: "",
      at: new Date().toISOString(),
    };
    if (inbox) {
      chatTurnStarted(inbox, reply.id, session.id);
    } else {
      setDraft("");
      setAttachments([]);
    }
    await startTurn({ user, reply, titleText, sentAttachments: attachments });
    return true;
  }

  /** Streams one turn: the user message (typed, or the Chat's own event turn) and the reply placeholder. */
  async function startTurn({ user, reply, titleText, sentAttachments, withoutTools = false }: { user: ChatMessage; reply: ChatMessage; titleText: string; sentAttachments: ChatAttachment[]; withoutTools?: boolean }) {
    // Snapshot the turns before this one: the request carries the conversation,
    // and the placeholder reply must not travel with it.
    const history = [...session.messages, user];
    let live: ChatSession = {
      ...session,
      model,
      modelAtStart: session.modelAtStart ?? model,
      // A name the operator typed outranks the one we would guess from the
      // first thing they said.
      title:
        session.titled || turnsOnly(session.messages).length > 0
          ? session.title
          : titleFrom(titleText),
      thinkingEnabled,
      messages: [...history, reply],
    };
    setSession(live);
    setTelemetryCapture(null);
    // Plugin tools: the built-in `pom.*` ones plus the tools of the plugins
    // this conversation opened with `@` (the server lists exactly those).
    let mcpTools: McpTool[] = [];
    if (!agent && mcp.client && mcp.plugins.length > 0) {
      try {
        mcpTools = await mcp.currentTools();
      } catch {
        mcpTools = [];
      }
    }
    const mcpSet = openAiTools(mcpTools);
    const holder = { byName: mcpSet.byName };
    const toolRuns: ChatToolRun[] = [];
    const imageTools: unknown[] = offerImageTool && imageWorkflow ? [generateImageTool, ...workflowTools(imageWorkflows)] : [];
    const allTools = withoutTools ? [] : [...imageTools, ...mcpSet.tools];
    // The widgets' prompt goes as a system message; a failure to load it only costs the widgets.
    let system: string | undefined;
    if (widgetsEnabled && !agent) {
      try {
        system = await widgetSystemPrompt();
      } catch {
        system = undefined;
      }
    }
    autoFollow.current = true;
    window.requestAnimationFrame(grow);

    startStream({
      session: live,
      history,
      replyId: reply.id,
      model,
      // The answer's whole budget is the model's output capacity (`/v1/models`);
      // the deployment's `max_new_tokens` is only the size of one backend leg,
      // and as the total it cut a reasoning model off before it answered.
      // A provider's model gets a long answer's budget of its own: the node's
      // leg size cut its answers short, and no limit at all made OpenRouter
      // reserve the model's whole output against the account's credits (402).
      maxTokens: providers.has(model)
        ? PROVIDER_MAX_TOKENS
        : models.data?.find((entry) => entry.id === model)?.max_tokens ?? node.data?.config?.max_new_tokens,
      // Sent only when the user picked a head: the default shown above is not a pin, so the planner
      // chooses among the heads by their cost and queue.
      inferenceHead: headChoice.model === model ? headChoice.nodeId ?? undefined : undefined,
      thinkingEnabled,
      system,
      ragEnabled: ragAvailable ? ragEnabled : undefined,
      ragCollection: ragAvailable && ragCollection ? ragCollection : undefined,
      ...(allTools.length > 0
        ? {
            tools: allTools,
            onToolCalls: async (calls: ToolCall[], patch: (change: Partial<ChatMessage>) => void) => {
              // A plugin's turn hears each call before it runs (the voice assistant says it).
              chatToolsStarted(live.id, calls);
              // Each call to its own runner: plugin calls through MCP, the rest to Generate image.
              const pluginCalls = calls.filter((call) => holder.byName.has(call.name));
              const otherCalls = calls.filter((call) => !holder.byName.has(call.name));
              if (otherCalls.length > 0 && imageTools.length > 0 && imageWorkflow) await runImageTool(otherCalls, patch, imageWorkflow, sentAttachments);
              if (pluginCalls.length > 0) return runMcpTools(pluginCalls, patch, holder, imageTools, toolRuns, live.id);
            },
          }
        : {}),
      emptyResponseMessage: providers.has(model) ? t("chat.emptyProviderResponse") : t("chat.emptyResponse"),
      interruptedMessage: t("chat.interrupted"),
      cluster: cluster.data ?? null,
      onUnauthorized: () => toast.error(t("chat.keyRejected"), t("chat.keyRejectedDetail")),
      ...(agent
        ? {
            agentTurn: async ({ signal, patch, update }: AgentTurnContext) => {
              const key = chatAgentKey(agent);
              await runAgentTurn({
                agent,
                sessionId: live.agent?.key === key ? live.agent.sessionId : undefined,
                prompt: agentPrompt(user, live.openPlugins ?? []),
                model,
                thinking: thinkingAvailable ? thinkingEnabled : undefined,
                signal,
                onSession: (sessionId) => update((current) => ({ ...current, agent: { key, sessionId } })),
                onReply: (reply) => patch(reply),
              });
            },
          }
        : {}),
    });
  }

  sendRef.current = send;


  function askAboutTelemetry(question: ChatTelemetryQuestion) {
    void send(question);
  }

  /**
   * Switch the model, and say so in the transcript.
   *
   * The mark is only written once the thread has turns in it: on an empty
   * conversation there is nothing for the change to be *between*, and a
   * transcript that opens with "model changed to X" before anybody spoke reads
   * like a bug.
   */
  function chooseModel(next: string) {
    if (!next || next === model) return;
    const changed = turnsOnly(session.messages).length > 0;
    const updated: ChatSession = {
      ...session,
      model: next,
      modelAtStart: changed ? session.modelAtStart : next,
      messages: changed
        ? [
            ...session.messages,
            {
              id: newId(),
              role: "event",
              content: t("chat.modelChanged", { model: next }),
              at: new Date().toISOString(),
            },
          ]
        : session.messages,
    };
    setSession(updated);
    autoFollow.current = true;
    // Straight to storage: the operator may switch model and walk away, and a
    // thread that only saves on send would lose both the choice and its mark.
    if (updated.messages.length > 0) upsert(updated);
  }

  // `/chat?model=` (POM Cloud's "Use in Chat"): picks that model once it is
  // servable, then leaves the address. A remote pick may name the network
  // only by its label (`model@label`), so an exact id wins, else the first
  // servable id of that network.
  const [askedModel, setAskedModel] = useState(() => new URLSearchParams(location.search).get("model"));
  // A window already open on the Chat moves to `?model=` (`useOpenScreen`): pick it up.
  useEffect(() => {
    const asked = new URLSearchParams(location.search).get("model");
    if (asked) setAskedModel(asked);
  }, [location.search]);
  useEffect(() => {
    if (!askedModel || available.length === 0) return;
    const at = askedModel.lastIndexOf("@");
    const label = at > 0 ? askedModel.slice(at + 1) : null;
    const pick = available.includes(askedModel)
      ? askedModel
      : label
        ? available.find((id) => remote.get(id)?.network === label)
        : undefined;
    if (pick) chooseModel(pick);
    setAskedModel(null);
    const params = new URLSearchParams(location.search);
    if (params.has("model")) {
      params.delete("model");
      const search = params.toString();
      navigate({ pathname: location.pathname, search: search ? `?${search}` : "" }, { replace: true });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [askedModel, available]);

  function rename(next: string) {
    const updated: ChatSession = { ...session, title: next, titled: true };
    setSession(updated);
    if (updated.messages.length > 0) upsert(updated);
  }

  /** An agent session not held here is read from the agent (its replayed history) first. */
  function pickSession(picked: ChatSession) {
    if (!agent || !picked.agent || picked.messages.length > 0) {
      selectSession(picked);
      return;
    }
    loadAgentTranscript(agent, picked.agent.sessionId)
      .then((messages) => {
        const loaded: ChatSession = { ...picked, model: model || null, messages };
        upsert(loaded);
        selectSession(loaded);
      })
      .catch((reason: unknown) => toast.error(t("chat.agent.loadFailed", { name: agent.name }), reason instanceof Error ? reason.message : String(reason)));
  }

  function deleteChatSession(id: string) {
    setTelemetrySnapshots((previous) => {
      if (!(id in previous)) return previous;
      const next = { ...previous };
      delete next[id];
      return next;
    });
    removeSession(id, model || null);
  }

  function startNewChat() {
    setDraft("");
    setAttachments([]);
    setTelemetryCapture(null);
    startNewSession(model || null);
  }

  // A network serving only image models still has something to talk to: Generate image.
  const noModel = available.length === 0 && !node.data?.active_model && !cluster.data?.active_model && imageWorkflows.length === 0;
  // No models yet because this node is still on its way into its network, or
  // just got in, not because the network serves none.
  const connecting = noModel && (isConnecting(connection.data) || awaitingModels(connection.data));
  const canDeploy = canAccessRoute("/deploy", profile);
  // Who may deploy is told the next step: download a model first if this
  // machine has none, deploy it otherwise. Asked only on that screen.
  const localCatalog = useLocalCatalog(noModel && canDeploy);
  const hasLocalModel = Boolean(localCatalog.data?.models.some(isWholeModel) || localCatalog.data?.shard_sets.length);
  // The most recent conversation with turns, to reopen the history from the empty screen.
  const latestConversation = sessions.find((item) => item.messages.length > 0) ?? null;
  const firstTraceModel = session.messages.find((message) => message.trace?.model)?.trace?.model;
  const modelAtStart = session.modelAtStart ?? firstTraceModel ?? session.model ?? model;

  /*
   * The composer is one element in two places: centred under the opening
   * screen while the conversation is empty, and at the bottom once it has
   * turns. The shared `layoutId` makes the first message carry it down.
   */
  const composerBox = (
    <motion.div layoutId="chat-composer" transition={{ duration: 0.45, ease: [0.22, 1, 0.36, 1] }} className="mx-auto w-full max-w-3xl">
            {pdfProgress && (
              <div role="status" className="mb-2 flex items-center gap-2 text-xs text-muted">
                <span className="min-w-0 truncate">
                  {pdfProgress.phase === "ocr"
                    ? t("chat.pdfReadingOcr", { name: pdfProgress.name, page: pdfProgress.page, pages: pdfProgress.pages })
                    : t("chat.pdfReading", { name: pdfProgress.name })}
                </span>
                <button
                  type="button"
                  onClick={() => pdfReading.current?.abort()}
                  className="shrink-0 rounded px-1 text-faint underline hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
                >
                  {t("chat.pdfCancel")}
                </button>
              </div>
            )}
            {attachments.length > 0 && (
              <div className="mb-2 flex flex-wrap gap-1.5">
                {attachments.map((attachment) => (
                  <span
                    key={attachment.id}
                    className="flex max-w-full items-center gap-2 rounded-lg border border-line bg-raised px-1.5 py-1.5 text-[0.65rem] text-muted"
                  >
                    {attachment.kind === "image" ? (
                      <img
                        src={attachment.data}
                        alt={t("chat.attachmentThumbnail", { name: attachment.name })}
                        className="h-10 w-10 shrink-0 rounded-md border border-line object-cover"
                      />
                    ) : (
                      <span
                        aria-label={t("chat.attachmentFormatAria", { format: attachmentFormat(attachment) })}
                        className="flex h-10 w-10 shrink-0 items-center justify-center rounded-md border border-aqua/30 bg-aqua/[0.08] px-1 text-center font-mono text-[0.58rem] font-semibold uppercase text-aqua"
                      >
                        {attachmentFormat(attachment)}
                      </span>
                    )}
                    <span className="max-w-[16rem] truncate" title={attachment.name}>{attachment.name}</span>
                    {(attachment.ocrPages ?? 0) > 0 && (
                      <span className="shrink-0 rounded border border-amber/25 bg-amber/[0.08] px-1 py-0.5 text-[0.62rem] text-amber" title={t("chat.pdfOcrBadgeTitle", { pages: attachment.ocrPages ?? 0 })}>
                        {t("chat.pdfOcrBadge")}
                      </span>
                    )}
                    {attachment.resized && (
                      <span className="shrink-0 rounded border border-amber/25 bg-amber/[0.08] px-1 py-0.5 text-[0.62rem] text-amber" title={t("chat.attachmentResized")}>
                        {t("chat.attachmentResized")}
                      </span>
                    )}
                    <button
                      type="button"
                      aria-label={t("chat.removeAttachment", { name: attachment.name })}
                      onClick={() => setAttachments((current) => current.filter((item) => item.id !== attachment.id))}
                      className="rounded p-0.5 text-faint hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
                    >
                      <X className="h-3 w-3" />
                    </button>
                  </span>
                ))}
              </div>
            )}
            <PluginChips
              codes={session.openPlugins ?? []}
              onRemove={(code) => changeOpenPlugins({ close: [code] })}
            />
            {toolConfirm && (
              <ChatToolConfirm
                request={toolConfirm}
                onAnswer={(ok) => {
                  toolConfirm.resolve(ok);
                  setToolConfirm(null);
                }}
                onAlwaysAllow={() => {
                  setAutoApprove(true);
                  toolConfirm.resolve(true);
                  setToolConfirm(null);
                }}
              />
            )}
            <div
              role="group"
              aria-label={t("chat.messageFieldAria")}
              onDragEnter={handleDragEnter}
              onDragOver={handleDragOver}
              onDragLeave={handleDragLeave}
              onDrop={handleDrop}
              className={clsx(
                "relative flex items-end gap-2 border bg-ink transition-colors duration-150 focus-within:border-iris/60 focus-within:ring-2 focus-within:ring-iris/20",
                // Alone on the opening screen the box is the whole page, so it is drawn larger.
                session.messages.length === 0 ? "rounded-2xl p-3 shadow-lift" : "rounded-xl p-2",
                dragActive ? "border-iris bg-iris/[0.08] ring-2 ring-iris/30" : "border-line",
              )}
            >
              {mention !== null && (
                <PluginMentionList plugins={mcp.plugins} query={mention} active={mentionIndex} onPick={pickPlugin} />
              )}
              {dragActive && (
                <div
                  aria-live="polite"
                  className="pointer-events-none absolute inset-1 z-10 flex items-center justify-center rounded-lg border border-dashed border-iris bg-ink/90 px-4 text-center text-sm font-medium text-iris shadow-lift"
                >
                  {t("chat.dropHint")}
                </div>
              )}
              <input
                ref={fileInput}
                type="file"
                multiple
                className="hidden"
                onChange={(event) => {
                  const files = event.currentTarget.files;
                  if (files) void addFiles(files);
                  event.currentTarget.value = "";
                }}
              />
              <div className="flex shrink-0 items-center gap-1">
                <button
                  type="button"
                  aria-label={t("chat.attach")}
                  title={t("chat.attach")}
                  onClick={() => fileInput.current?.click()}
                  className="rounded-md p-1.5 text-faint transition-colors hover:bg-raised hover:text-fg focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris"
                >
                  <Paperclip className="h-4 w-4" />
                </button>
              </div>
              <textarea
                ref={composer}
                data-guide="chat-input"
                rows={1}
                value={draft}
                placeholder={t(promptPlaceholderKey(session.id))}
                onChange={(e) => {
                  setDraft(e.target.value);
                  grow();
                }}
                onKeyDown={(e) => {
                  if (mention !== null && mentionShown.length > 0) {
                    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                      e.preventDefault();
                      const step = e.key === "ArrowDown" ? 1 : -1;
                      setMentionIndex((index) => (index + step + mentionShown.length) % mentionShown.length);
                      return;
                    }
                    if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
                      e.preventDefault();
                      pickPlugin(mentionShown[Math.min(mentionIndex, mentionShown.length - 1)].code);
                      return;
                    }
                  }
                  if (mention !== null && e.key === "Escape") {
                    e.preventDefault();
                    setMentionClosed(draft);
                    return;
                  }
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault();
                    void send();
                  }
                }}
                className={clsx(
                  "max-h-[220px] flex-1 resize-none bg-transparent px-2 py-1.5 leading-relaxed text-fg placeholder:text-faint focus:outline-none",
                  session.messages.length === 0 ? "min-h-[5.5rem] text-base" : "min-h-[2.25rem] text-[0.9rem]",
                )}
              />
              {streaming ? (
                <Button
                  variant="outline"
                  icon={<Square className="h-3.5 w-3.5" />}
                  onClick={stopStream}
                >
                  {t("chat.stop")}
                </Button>
              ) : (
                <>
                  {thinkingAvailable && (
                    <Button
                      size="sm"
                      variant={thinkingEnabled ? "outline" : "ghost"}
                      aria-pressed={thinkingEnabled}
                      aria-label={t("chat.thinkToggle")}
                      title={t("chat.thinkToggleHint")}
                      onClick={() => {
                        const next = !thinkingEnabled;
                        const updated = { ...session, thinkingEnabled: next };
                        setSession(updated);
                        upsert(updated);
                      }}
                      className={clsx(
                        "shrink-0",
                        thinkingEnabled ? "border-iris/50 bg-iris/[0.08] text-iris" : "text-faint",
                      )}
                    >
                      {t("chat.thinkToggle")}
                    </Button>
                  )}
                  {!agent && (
                    <Button
                      size="sm"
                      variant={widgetsEnabled ? "outline" : "ghost"}
                      aria-pressed={widgetsEnabled}
                      aria-label={t("chat.widgetsToggle")}
                      title={t("chat.widgetsToggleHint")}
                      data-testid="chat-widgets-toggle"
                      onClick={() => {
                        const updated = { ...session, widgetsEnabled: !widgetsEnabled };
                        setSession(updated);
                        upsert(updated);
                      }}
                      className={clsx(
                        "shrink-0",
                        widgetsEnabled ? "border-iris/50 bg-iris/[0.08] text-iris" : "text-faint",
                      )}
                    >
                      {t("chat.widgetsToggle")}
                    </Button>
                  )}
                  {speechSupported && (
                    <button
                      type="button"
                      aria-label={listening ? t("chat.dictationStop") : t("chat.dictationStart")}
                      title={listening ? t("chat.dictationStop") : t("chat.dictationStart")}
                      onClick={listening ? stopDictation : startDictation}
                      className={clsx(
                        "rounded-md p-1.5 transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris",
                        listening ? "bg-rose/15 text-rose" : "text-faint hover:bg-raised hover:text-fg",
                      )}
                    >
                      {listening ? <MicOff className="h-4 w-4" /> : <Mic className="h-4 w-4" />}
                    </button>
                  )}
                  <Button
                    variant="primary"
                    disabled={(!draft.trim() && attachments.length === 0) || pdfProgress != null}
                    onClick={() => void send()}
                    aria-label={t("chat.send")}
                    className="w-9 px-0"
                  >
                    <ArrowUp className="h-4 w-4" />
                  </Button>
                </>
              )}
            </div>
            {/* Under the box, on the same baseline: what answers on the left,
                how to send on the right. */}
            <div className="mt-2 flex flex-wrap items-center justify-between gap-x-4 gap-y-2">
              <div className="flex min-w-0 items-center gap-2">
                <ModelPicker value={model} options={available} remote={remote} onChange={chooseModel} />
                {chatCapabilities.data?.image === "supported" && (
                  <ImageMenu
                    mode={imageMode}
                    workflow={chosenWorkflow?.id ?? ""}
                    workflows={imageWorkflows}
                    size={session.imageSize ?? ""}
                    onChange={(change) => {
                      const updated = {
                        ...session,
                        imageMode: change.mode ?? imageMode,
                        imageWorkflow: change.workflow ?? chosenWorkflow?.id,
                        imageSize: change.size === undefined ? session.imageSize : change.size || undefined,
                      };
                      setSession(updated);
                      upsert(updated);
                    }}
                    onRun={setFormWorkflow}
                  />
                )}
                {ragAvailable && (
                  <RagMenu
                    enabled={ragEnabled}
                    collection={ragCollection}
                    collections={ragCollections}
                    onChange={(enabled, collection) => {
                      const updated = { ...session, ragEnabled: enabled, ragCollection: collection || undefined };
                      setSession(updated);
                      upsert(updated);
                    }}
                  />
                )}
              </div>
              <p className="text-[0.7rem] text-faint">{t("chat.composerHint")}</p>
            </div>
            {model && !offNetworkModel && (
              <InferenceHeadChoice
                model={model}
                response={headQuery.data}
                loading={headQuery.isLoading}
                failed={headQuery.isError}
                selectedNodeId={selectedInferenceHead}
                onChange={(nodeId) => setHeadChoice({ model, nodeId })}
              />
            )}
    </motion.div>
  );
  const empty = session.messages.length === 0;
  // The agent's sessions this browser does not hold yet join the list.
  const listed = useMemo(() => {
    if (!agent || agentSessions.length === 0) return sessions;
    const key = chatAgentKey(agent);
    const held = new Set(sessions.flatMap((entry) => (entry.agent ? [entry.agent.sessionId] : [])));
    const extra: ChatSession[] = agentSessions
      .filter((info) => !held.has(info.sessionId))
      .map((info) => ({
        id: `agent:${info.sessionId}`,
        title: info.title || agent.name,
        model: null,
        agent: { key, sessionId: info.sessionId },
        messages: [],
        updatedAt: info.updatedAt ?? new Date(0).toISOString(),
      }));
    return [...sessions, ...extra].sort((left, right) => right.updatedAt.localeCompare(left.updatedAt));
  }, [sessions, agentSessions, agent]);
  const showHistory = listed.length > sessions.length || hasConversations(sessions);
  // The composer remounts in its new place; the focus follows it there.
  const wasEmpty = useRef(empty);
  useEffect(() => {
    if (wasEmpty.current && !empty && document.activeElement === document.body) composer.current?.focus();
    wasEmpty.current = empty;
  }, [empty]);

  return (
    <FileOpenContext.Provider value={setViewedFile}>
    <div className="flex h-full min-h-0">
      {formWorkflow && (
        <WorkflowForm
          workflow={formWorkflow}
          open
          onClose={() => setFormWorkflow(null)}
          onRun={(values) => void runWorkflowForm(formWorkflow, values)}
        />
      )}
      {!historyLivesInMainMenu && showHistory && (
        <ChatSessionList
          sessions={listed}
          activeId={session.id}
          onPick={pickSession}
          agentName={agent?.name}
          onNew={startNewChat}
          onDelete={deleteChatSession}
        />
      )}

      <div className="flex min-w-0 flex-1 flex-col">
        {/* An empty conversation has no title to show: the opening screen is the page. */}
        {!empty && (
        <div className="flex h-14 shrink-0 items-center justify-between gap-3 border-b border-line px-4 sm:px-6">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <TitleField
              // A conversation nobody has spoken in has no name to keep, so it
              // shows what the screen is instead of an empty title to rename.
              title={session.messages.length ? session.title : t("chat.title")}
              onRename={rename}
            />
            {!offNetworkModel && chatCapabilities.data?.coverage === "incomplete" && (
              <Badge tone="amber">{t("chat.incomplete")}</Badge>
            )}
            {!offNetworkModel && chatCapabilities.data?.coverage === "unavailable" && (
              <Badge tone="amber">{t("chat.coverageUnavailable")}</Badge>
            )}
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <button
              type="button"
              aria-pressed={calm}
              onClick={() => setCalm(!calm)}
              title={t(calm ? "chat.calmOff" : "chat.calmOn")}
              data-testid="chat-calm-toggle"
              className={clsx(
                "inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris",
                calm ? "border-iris/40 bg-iris/[0.1] text-iris" : "border-line text-muted hover:text-fg",
              )}
            >
              <Leaf className="h-3.5 w-3.5" aria-hidden="true" />
              <span className="hidden sm:inline">{t("chat.calm")}</span>
            </button>
            <button
              type="button"
              aria-pressed={autoApprove}
              onClick={() => setAutoApprove(!autoApprove)}
              title={t(autoApprove ? "chat.autoApproveOff" : "chat.autoApproveOn")}
              data-testid="chat-auto-approve-toggle"
              className={clsx(
                "inline-flex h-8 items-center gap-1.5 rounded-lg border px-2.5 text-xs font-medium transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-iris",
                autoApprove ? "border-amber/40 bg-amber/[0.1] text-amber" : "border-line text-muted hover:text-fg",
              )}
            >
              <ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />
              <span className="hidden sm:inline">{t("chat.autoApprove")}</span>
            </button>
            {!historyLivesInMainMenu && showHistory && (
              <Button
                size="sm"
                variant="ghost"
                icon={<Plus className="h-3.5 w-3.5" />}
                onClick={startNewChat}
                className="md:hidden"
              >
                {t("chat.newShort")}
              </Button>
            )}
          </div>
        </div>
        )}

        {empty ? (
          <div className="flex min-h-0 flex-1 flex-col items-center justify-center overflow-y-auto px-4 py-8 sm:px-6" data-testid="chat-empty">
            {connecting ? (
              <MissingPiece
                variant="loading"
                title={node.data?.network_name ? t("connection.title", { name: node.data.network_name }) : t("connection.titleUnnamed")}
                detail={t(`connection.phase.${connection.data!.phase}`)}
              >
                <ConnectingSteps status={connection.data!} />
              </MissingPiece>
            ) : noModel ? (
              // Nothing to talk to: no composer, no RAG, only what is missing.
              <MissingPiece
                title={t("chat.noModel")}
                detail={t(!canDeploy ? "chat.noModelAskAdmin" : hasLocalModel ? "chat.noModelDeployNext" : "chat.noModelDownloadNext")}
              >
                {canDeploy && <NoModelSteps hasLocalModel={hasLocalModel} />}
                <div className="mt-5 flex flex-wrap items-center justify-center gap-2">
                  {latestConversation && (
                    <Button size="sm" variant="outline" icon={<History className="h-3.5 w-3.5" />} onClick={() => selectSession(latestConversation)}>
                      {t("chat.noModelHistory")}
                    </Button>
                  )}
                  <Link to="/documentation" className="inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-[0.8rem] font-medium text-muted transition-colors hover:bg-line/40 hover:text-fg">
                    <BookOpen className="h-3.5 w-3.5" />
                    {t("chat.noModelHowItWorks")}
                  </Link>
                </div>
              </MissingPiece>
            ) : (
              <>
                <ChatHero />
                {composerBox}
              </>
            )}
          </div>
        ) : (
          <>
        <div ref={thread} onScroll={(event) => { autoFollow.current = isNearBottom(event.currentTarget); }} className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
          <div className="mx-auto w-full max-w-3xl px-4 py-6 sm:px-6">
              <div className="space-y-6">
                <AnimatePresence initial={false}>
                  {/* Calm mode keeps the conversation only: the model's name is not drawn in it. */}
                  {modelAtStart && !calm && <ModelIntroMark model={modelAtStart} />}
                  {session.messages.map((m, index, all) => {
                    // Plugin event rows (events with no answer to join, or
                    // saved by an earlier release) fold into one Events chip.
                    if (m.pluginEvent) {
                      if (all[index - 1]?.pluginEvent) return null;
                      const run: PluginEvent[] = [];
                      for (let next = index; next < all.length && all[next].pluginEvent; next += 1) run.push(all[next].pluginEvent!);
                      return <EventsGroup key={m.id} events={run} calm={calm} />;
                    }
                    const telemetry = telemetryCapture?.messageId === m.id
                      ? { ...telemetrySnapshots[m.id], ...telemetryCapture, environment: telemetryEnvironment }
                      : telemetrySnapshots[m.id];
                    return (
                      <Bubble
                        key={m.id}
                        message={m}
                        streaming={streaming && m.id === session.messages[session.messages.length - 1]?.id}
                        onAsk={askAboutTelemetry}
                        onWidgetTurn={sendWidgetTurn}
                        widgetsDisabled={streaming || (!model && !agent)}
                        calm={calm}
                        analysisDisabled={streaming || !model}
                        telemetryPlugin={showTelemetry ? telemetryPlugin : null}
                        telemetryTrace={telemetry?.trace}
                        telemetryTimings={telemetry?.timings}
                        telemetrySource={telemetry?.source}
                        telemetryEnvironment={telemetry?.environment}
                      />
                    );
                  })}
                </AnimatePresence>
                {/* The model's own question (pom.ask_user) waits for the person here, as in the bell. */}
                {streaming && <ChatPendingQuestions since={turnStartedAt} />}
                {/* A model that is thinking already shows it in its own line. */}
                {streaming &&
                  !session.messages[session.messages.length - 1]?.content &&
                  !session.messages[session.messages.length - 1]?.reasoning && (
                    <ChatWaitingLine asleep={chatCapabilities.data?.asleep === true} />
                  )}
              </div>
          </div>
        </div>

        <div
          className="shrink-0 border-t border-line bg-surface/80 px-4 py-3 backdrop-blur-md sm:px-6"
          // In full screen the dock floats over the screen's foot: the bar keeps above it.
          style={windowFrame.framed ? undefined : { paddingBottom: "calc(0.75rem + var(--pom-dock-space, 0px))" }}
        >
          {noModel ? (
            <p className="mx-auto w-full max-w-3xl text-center text-sm text-muted" data-testid="chat-no-model-bar">{t(connecting ? "connection.badge" : "chat.noModel")}</p>
          ) : composerBox}
        </div>
          </>
        )}
      </div>
      {viewedFile && <FileViewer key={viewedFile.n} target={viewedFile.target} onClose={() => setViewed(null)} />}
    </div>
    </FileOpenContext.Provider>
  );
}

/** Direct consumers such as focused route tests still get an isolated chat. */
export function Chat() {
  const controller = useOptionalChatSessionController();
  const ai = controller ? (
    <ChatScreen />
  ) : (
    <ChatSessionProvider>
      <ChatScreen />
    </ChatSessionProvider>
  );
  return (
    <div className="flex h-full min-h-0 flex-col gap-3">
      <div className="min-h-0 flex-1">{ai}</div>
    </div>
  );
}
