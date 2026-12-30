/**
 * SDK that POM hands to plugin screens (`globalThis.__POM_HOST__`).
 *
 * A plugin screen is an ES module bundled by the plugin itself. It does **not**
 * load a second copy of React: the imports of `react`, `react-dom`,
 * `react/jsx-runtime`, `@tanstack/react-query` and POM's design kit are
 * replaced, at bundling time, by reads of this object. That way hooks and
 * contexts (language, theme, QueryClient) are the application's own and the
 * screen inherits the look without copying the design system. The surface is
 * versioned (`version`): it only grows in a compatible way. Version 2 added the
 * `pom-plugin-events/v1` protocol (`events`, `notifications`, `plugin(code)`
 * and `context()`); see `lib/pluginEvents.ts`. Version 3 adds the basic
 * `TelemetryLine` and the `chat.telemetry` slot contract (`lib/chatTelemetry.ts`);
 * `ExecutionTelemetry` now renders that basic line. Version 4 adds
 * `plugin(code).rpc(op, params)`, the plugin's own read/write API. Version 5
 * adds `ui.Tabs`, the panel's tab row (theme tokens `--tab-*`). Version 6 adds
 * `ready()`, the screen's "finished rendering" signal: until a plugin screen gives
 * it, POM keeps the pieces animation in place of the screen (`lib/pluginReady.ts`).
 * Version 7 adds `plugin(code).loader`, POM's official loader and installer over
 * the plugin's screen (`loader.*` commands and the `loader.retry` event; see
 * `lib/pluginLoader.ts`).
 * Version 8 adds `api.post`, a same-origin POST to the node's API with the
 * panel's own credentials, so a plugin screen can act on the node routes it
 * draws (the Hugging Face plugin starts downloads and saves the token).
 * Version 9 adds `components.Terminal`, the panel's log terminal (the one the
 * cluster console and the Logs screen draw): `lines` are strings or
 * `{ source, time, level, text }`, with follow and copy built in, so a plugin
 * showing its engine's output never draws a terminal of its own.
 * Version 10 adds `plugin(code).window.setActions(actions, onAction)`: up to
 * four icon buttons on the right of the screen's window title bar (or of the
 * top bar in full screen mode), so a screen's preferences never float over
 * its content (`lib/windowActions.ts`). It returns the function that removes them.
 * Version 11 adds `plugin(code).audio` (`models()`, `transcribe(blob, {model,
 * language})`: the network's speech-to-text models through this node's chat
 * key, `lib/chatAudio.ts`) and `plugin(code).chat.send(text, {submit})`, which
 * hands text to the POM Chat as a turn or into the composer (`lib/chatInbox.ts`).
 * Version 12 adds `plugin(code).chat.ask(text, {model})`, a turn answered
 * without the Chat screen that resolves with the reply (`lib/chatAsk.ts`),
 * `plugin(code).voice.leader(onChange)`, whether this tab is the browser's one
 * that listens to the microphone (`lib/voiceLeader.ts`), and the shell slot
 * `shell.overlay`, mounted once over every screen (`components/ShellOverlay.tsx`).
 * Version 13 adds `plugin(code).speech` (`voices()`, `speak(text, {voice,
 * speed})` -> WAV blob): the network's text to speech voices through this
 * node's chat key (`lib/chatSpeech.ts`, the TTS plugin).
 * Version 14 adds the `shell.toolbar` and `shell.dock` slots
 * (`components/ShellSlots.tsx`) and `chat.ask`'s `system` instruction.
 * Version 15 adds `chat.send`'s `said` and `onTool` options
 * (`lib/chatInbox.ts`). Version 16 adds `plugin(code).engine.call` and
 * `plugin(code).engine.models` for inference-engine routes and model pickers,
 * and `plugin(code).llm.turn`, one micro-turn of a full-duplex voice call on
 * the model the Chat would use, whatever engine serves it (`lib/chatEngine.ts`,
 * `POST /v1/turn`).
 * Version 17 adds `api.del` and `api.postRaw` (a file as the body) and
 * `branding` (`current()`, `reload()`): the panel's branding, which the logs
 * plugin's Branding screen edits (`lib/brand.ts`).
 */
import * as React from "react";
import * as ReactDOM from "react-dom";
import * as jsxRuntime from "react/jsx-runtime";
import * as reactQuery from "@tanstack/react-query";
import * as ui from "../components/ui";
import * as format from "./format";
import { Modal } from "../components/Confirm";
import { TelemetryLine, type TelemetryLineProps } from "../components/TelemetryLine";
import { Markdown } from "../components/Markdown";
import { Terminal } from "../components/Terminal";
import { api, postRaw } from "./api";
import { brand, isBranded, reloadBranding, storageKey } from "./brand";
import { useCluster } from "./queries";
import { useTheme } from "./theme";
import { useI18n } from "../i18n/provider";
import { getActiveLocale } from "../i18n/locales";
import {
  lastPluginEvent,
  PLUGIN_EVENT_DOM,
  PLUGIN_EVENTS_PROTOCOL,
  PLUGIN_REQUEST_DOM,
  scopedPluginApi,
  subscribePluginEvents,
} from "./pluginEvents";
import { signalPluginReady } from "./pluginReady";

export const PLUGIN_HOST_VERSION = 17;

/**
 * Compatibility for plugins built against host version 2, which rendered the
 * POM's detailed `ExecutionTelemetry`. That view moved into the plugin that
 * owns it; older bundles now get the basic line instead of a crash.
 */
function ExecutionTelemetryCompat(props: TelemetryLineProps) {
  return React.createElement(TelemetryLine, { trace: props.trace, timings: props.timings, source: props.source });
}

export function buildPluginHost() {
  return {
    version: PLUGIN_HOST_VERSION,
    React,
    ReactDOM,
    jsxRuntime,
    reactQuery,
    ui,
    format,
    components: { Modal, ExecutionTelemetry: ExecutionTelemetryCompat, TelemetryLine, Markdown, Terminal },
    hooks: { useI18n, useTheme, useCluster },
    api: { get: api.get, post: api.post, del: api.del, postRaw },
    /** The panel's branding: what is on screen, and read it again after a save. */
    branding: {
      current: () => ({ custom: isBranded(), name: brand.name, tagline: brand.tagline }),
      reload: reloadBranding,
    },
    storageKey,
    /** Events and commands contract between POM and plugins. */
    protocol: {
      name: PLUGIN_EVENTS_PROTOCOL,
      domEvent: PLUGIN_EVENT_DOM,
      domRequest: PLUGIN_REQUEST_DOM,
    },
    /** Current language and theme, for whoever mounts outside the host's React. */
    context: () => ({
      locale: getActiveLocale(),
      theme: document.documentElement.dataset.theme === "light" ? "light" : "dark",
    }),
    events: { subscribe: subscribePluginEvents, last: lastPluginEvent },
    /** Plugin-scoped API: filtered events and commands signed by the code. */
    plugin: scopedPluginApi,
    /**
     * "My screen finished rendering": POM takes the pieces animation away and
     * shows the screen. Call it once the first content is really on screen (after
     * the first data settles, not on the first render). A screen that never calls
     * it is shown anyway, after a short wait.
     */
    ready: signalPluginReady,
  };
}

export type PluginHost = ReturnType<typeof buildPluginHost>;

/** Installs the SDK once; idempotent. */
export function installPluginHost(): PluginHost {
  const scope = globalThis as unknown as { __POM_HOST__?: PluginHost };
  scope.__POM_HOST__ ??= buildPluginHost();
  return scope.__POM_HOST__;
}
