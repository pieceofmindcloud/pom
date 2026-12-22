/**
 * Bridge between the POM shell and the plugins (`pom-plugin-events/v1`).
 *
 * Publishes the current language and theme whenever they change, relays to the screens the
 * events the node publishes (`GET /api/ui/plugins/events`: deployment
 * started, model serving or stopped, preferences saved, messages between
 * plugins), shows the notices a plugin's own process raises (`plugin.notice`)
 * in the bell and as a toast, executes the
 * commands the plugins ask for (local notice, notice to the network, Accept/Refuse
 * confirmation in the bell or in a dialog) and turns each plugin notice that
 * arrives over the network into a toast and a `notification.received` event. It draws nothing
 * besides the confirmation dialog. The protocol itself is in
 * `lib/pluginEvents.ts`.
 */
import { useEffect, useRef, useState } from "react";
import { api, postNetworkChat } from "../lib/api";
import { addPendingPluginConfirm, addPluginNotice, markPluginNoticeAnswered, markPluginNoticeAutoAnswered, pluginNotices } from "../lib/pluginInbox";
import { APPROVE_ACTION, autoAnsweredLabel, readAutoApprove } from "../lib/autoApprove";
import {
  forwardNodeEvent,
  installPluginCommandExecutor,
  readNodeNotice,
  readNoticeAnswer,
  listenForPluginCommands,
  publishPluginEvent,
  type ConfirmRequest,
  type NotifyRequest,
} from "../lib/pluginEvents";
import { pluginDisplayName, pluginUiSnapshot } from "../lib/pluginUi";
import { useNetworkChat, useNode } from "../lib/queries";
import { useNetworkChatOpen } from "../lib/networkChatUnread";
import { randomId } from "../lib/id";
import { useTheme } from "../lib/theme";
import { useToast } from "../lib/toast";
import { useI18n } from "../i18n/provider";
import { Modal } from "./Confirm";
import { Button } from "./ui";
import { isUserSession } from "../lib/session";

/** Interval for reading the node's events for the plugin screens. */
const NODE_EVENTS_POLL_MS = 3000;
/** How long a toast for an approval waits for the Chat's auto-approve to answer it. */
const AUTO_APPROVE_TOAST_GRACE_MS = 4000;

interface PendingConfirm {
  code: string;
  request: ConfirmRequest;
  resolve: (action: "accepted" | "cancelled") => void;
}

/**
 * Only the language and the theme, for a dock window (`?pom-window=1`): the
 * plugin screen in it follows a change made in the shell, while the notices,
 * toasts and commands stay with the shell's one `PluginBridge`.
 */
export function PluginContextBridge() {
  const { locale } = useI18n();
  const { theme } = useTheme();
  useEffect(() => {
    publishPluginEvent("locale.changed", { locale });
  }, [locale]);
  useEffect(() => {
    publishPluginEvent("theme.changed", { theme });
  }, [theme]);
  return null;
}

export function PluginBridge() {
  const { t, locale } = useI18n();
  const { theme } = useTheme();
  const toast = useToast();
  const node = useNode();
  // A visitor the network keeps out of its Chat gets no plugin notices there.
  const chat = useNetworkChat("network", useNetworkChatOpen());
  const [pending, setPending] = useState<PendingConfirm[]>([]);
  const seenNotices = useRef<Set<string> | null>(null);
  const nodeId = node.data?.node_id ?? null;

  useEffect(() => {
    publishPluginEvent("locale.changed", { locale });
  }, [locale]);

  useEffect(() => {
    publishPluginEvent("theme.changed", { theme });
  }, [theme]);

  // The executor always reads the latest values without being reinstalled.
  const latest = useRef({ toast, nodeId, locale, t });
  latest.current = { toast, nodeId, locale, t };

  useEffect(() => {
    installPluginCommandExecutor({
      isPlugin: (code) => pluginUiSnapshot().some((plugin) => plugin.code === code),
      notify: async (code: string, request: NotifyRequest) => {
        const { toast: show, nodeId: sender, locale: currentLocale, t: translate } = latest.current;
        const name = pluginDisplayName(code, currentLocale);
        if (request.scope === "network") {
          if (!sender) throw new Error("node_unavailable");
          await postNetworkChat({
            action: {
              kind: "plugin_notice",
              message_id: randomId(),
              room_id: "network",
              sender_node_id: sender,
              recipient_node_id: null,
              plugin_code: code,
              title: request.title,
              body: request.body ?? "",
              level: request.level ?? "info",
              sent_at: new Date().toISOString(),
            },
          });
          show.info(translate("pluginEvents.networkSent", { plugin: name }), request.title);
          return;
        }
        const level = request.level ?? "info";
        // The notice also stays in the bell as unread, without buttons.
        addPluginNotice({
          id: randomId(),
          code,
          title: request.title,
          body: request.body,
          level,
          createdAt: new Date().toISOString(),
          source: "local",
        });
        show[level](`${name}: ${request.title}`, request.body);
      },
      confirm: (code: string, request: ConfirmRequest) =>
        new Promise((resolve) => {
          if (request.display === "dialog") {
            setPending((queue) => [...queue, { code, request, resolve }]);
            return;
          }
          // Like a transfer offer: the request stays in the bell until the
          // person accepts or refuses; the toast only says that it arrived.
          const { toast: show, locale: currentLocale, t: translate } = latest.current;
          addPendingPluginConfirm(
            { id: randomId(), code, request, createdAt: new Date().toISOString() },
            resolve,
          );
          show.info(translate("pluginEvents.confirmWaiting", { plugin: pluginDisplayName(code, currentLocale) }), request.title);
        }),
    });
    const stop = listenForPluginCommands();
    return () => {
      stop();
      installPluginCommandExecutor(null);
    };
  }, []);

  // Node events. The first read only learns the current sequence.
  useEffect(() => {
    let after: number | null = null;
    let stopped = false;
    // A notice a plugin's own process raised (`POST /api/plugin-host/notify`):
    // shown like the screen's local `notification.notify`. True when handled.
    const showNodeNotice = (value: unknown): boolean => {
      const notice = readNodeNotice(value);
      if (notice === undefined) return false;
      if (notice === null) return true;
      const { toast: show, locale: currentLocale } = latest.current;
      const id = notice.id ?? randomId();
      const toastIt = () => show[notice.level](`${pluginDisplayName(notice.code, currentLocale)}: ${notice.title}`, notice.body);
      const approve = notice.actions?.find((action) => action.id === APPROVE_ACTION);
      // An approval the Chat's auto-approve answered: in the bell as answered
      // and read, with no toast (`lib/autoApprove.ts`).
      const auto = notice.id ? autoAnsweredLabel(notice.id) : undefined;
      addPluginNotice({ ...notice, id, source: "local" });
      if (auto && approve) {
        markPluginNoticeAutoAnswered(id, approve.id, auto);
        return true;
      }
      // With auto-approve on, an open Chat usually answers it within a moment:
      // the toast waits for that and is dropped once it is answered.
      if (approve && readAutoApprove()) {
        window.setTimeout(() => {
          if (!pluginNotices().some((item) => item.id === id && item.answered)) toastIt();
        }, AUTO_APPROVE_TOAST_GRACE_MS);
        return true;
      }
      toastIt();
      return true;
    };
    const poll = async () => {
      // A signed-in person has no node events (`user_may_call`).
      if (isUserSession()) return;
      try {
        const query = after === null ? "" : `?after=${after}`;
        const response = await api.get<{ latest?: unknown; events?: unknown }>(`/api/ui/plugins/events${query}`);
        if (stopped) return;
        if (Array.isArray(response.events)) {
          for (const item of response.events as Array<{ event?: unknown }>) {
            const answer = readNoticeAnswer(item.event);
            if (answer) markPluginNoticeAnswered(answer.noticeId, answer.action);
            if (!showNodeNotice(item.event)) forwardNodeEvent(item.event);
          }
        }
        if (typeof response.latest === "number") after = response.latest;
      } catch {
        // No permission or node unavailable: the screens carry on without these events.
      }
    };
    void poll();
    const timer = window.setInterval(() => void poll(), NODE_EVENTS_POLL_MS);
    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
  }, []);

  // Plugin notices received from the network. All of them go into the bell (those already seen
  // on a previous visit go in as read); on the first read there is no toast
  // or event, so as not to present old notices again on every reload.
  const notices = chat.data?.notices;
  useEffect(() => {
    if (!notices) return;
    const firstRead = seenNotices.current === null;
    seenNotices.current ??= new Set();
    for (const notice of notices) {
      if (seenNotices.current.has(notice.messageId)) continue;
      seenNotices.current.add(notice.messageId);
      const code = notice.pluginCode ?? "*";
      const level = notice.level ?? "info";
      const fresh = addPluginNotice({
        id: notice.messageId,
        code,
        title: notice.title ?? "",
        body: notice.text ?? undefined,
        level,
        createdAt: notice.sentAt,
        source: "network",
        senderNodeId: notice.senderNodeId,
      });
      if (firstRead) continue;
      publishPluginEvent(
        "notification.received",
        {
          message_id: notice.messageId,
          plugin_code: code,
          title: notice.title ?? "",
          body: notice.text ?? "",
          level,
          sender_node_id: notice.senderNodeId,
          sent_at: notice.sentAt,
        },
        code,
      );
      if (!fresh || notice.senderNodeId === nodeId) continue;
      toast[level](`${pluginDisplayName(code, locale)}: ${notice.title ?? ""}`, notice.text ?? undefined);
    }
  }, [notices, nodeId, locale, toast]);

  const current = pending[0];
  const answer = (action: "accepted" | "cancelled") => {
    if (!current) return;
    current.resolve(action);
    setPending((queue) => queue.slice(1));
  };

  return (
    <Modal
      open={current !== undefined}
      title={current?.request.title ?? ""}
      onClose={() => answer("cancelled")}
      footer={
        <>
          <Button variant="ghost" onClick={() => answer("cancelled")}>
            {current?.request.cancelLabel || t("common.cancel")}
          </Button>
          <Button
            variant={current?.request.tone === "danger" ? "danger" : "primary"}
            onClick={() => answer("accepted")}
          >
            {current?.request.acceptLabel || t("pluginEvents.accept")}
          </Button>
        </>
      }
    >
      {current && (
        <>
          <p className="eyebrow mb-2">{pluginDisplayName(current.code, locale)}</p>
          {current.request.body && <p className="whitespace-pre-wrap">{current.request.body}</p>}
        </>
      )}
    </Modal>
  );
}
