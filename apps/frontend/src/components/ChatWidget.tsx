/**
 * One widget of a Chat answer: a fenced ```openui-lang block drawn by OpenUI's
 * renderer with the Chat's library (`lib/chatWidgetsLibrary.ts`).
 *
 * Loaded lazily by `Markdown.tsx` (OpenUI and its styles are a large chunk),
 * only inside the Chat (`ChatWidgetContext`). The widget follows the panel's
 * theme: OpenUI's tokens point at the panel's CSS variables, scoped to the
 * widget's own wrapper so nothing outside it changes.
 *
 * What a widget can do is bounded here: `@ToAssistant` becomes the Chat's next
 * turn (`ChatWidgetHost.sendTurn`), `@OpenUrl` opens only an http(s) address
 * in a new tab, and there is no tool provider, so `Query`/`Mutation` reach
 * nothing. Form values live in the page while it is open; they are not saved
 * with the conversation.
 */
import "../lib/chatWidgetsNoDevtools";
import "@openuidev/react-ui/components.css";
import { BuiltinActionType, Renderer, type ActionEvent } from "@openuidev/react-lang";
import { ThemeProvider } from "@openuidev/react-ui";
import { Component, useCallback, useMemo, useState, type ReactNode } from "react";
import { safeWidgetUrl, widgetTurn, type ChatWidgetHost } from "../lib/chatWidgets";
import { widgetLibrary } from "../lib/chatWidgetsLibrary";
import { useTheme } from "../lib/theme";

const rgb = (token: string, alpha?: number) => (alpha === undefined ? `rgb(var(--${token}))` : `rgb(var(--${token}) / ${alpha})`);

/**
 * OpenUI's colour and font tokens mapped onto the panel's. The variables
 * change with the panel's theme, so the same object serves both modes; the
 * mode still picks OpenUI's defaults for the tokens not mapped here.
 */
const POM_THEME = {
  background: rgb("ink"),
  foreground: rgb("surface"),
  popoverBackground: rgb("raised"),
  sunkLight: rgb("raised", 0.6),
  sunk: rgb("raised"),
  textNeutralPrimary: rgb("fg"),
  textNeutralSecondary: rgb("muted"),
  textNeutralTertiary: rgb("faint"),
  textNeutralLink: rgb("iris"),
  textBrand: rgb("iris"),
  textAccentPrimary: rgb("iris"),
  interactiveAccentDefault: rgb("iris"),
  interactiveAccentHover: rgb("iris", 0.85),
  interactiveAccentPressed: rgb("iris", 0.75),
  interactiveAccentDisabled: rgb("iris", 0.4),
  borderDefault: rgb("line"),
  borderInteractive: rgb("line-strong"),
  borderAccent: rgb("iris", 0.5),
  fontBody: `"IBM Plex Sans", system-ui, sans-serif`,
  fontLabel: `"IBM Plex Sans", system-ui, sans-serif`,
  fontNumbers: `"IBM Plex Sans", system-ui, sans-serif`,
  fontHeading: `"Space Grotesk Variable", "Space Grotesk", system-ui, sans-serif`,
  fontCode: `"JetBrains Mono Variable", "JetBrains Mono", ui-monospace, monospace`,
};

/** The selector OpenUI's theme variables are written to: the widget's own wrapper. */
const SCOPE = "pom-openui";

/** The widget's source, shown when it cannot be drawn: the answer is never lost. */
function Source({ code }: { code: string }) {
  return (
    <pre className="my-3 max-w-full overflow-x-auto rounded-lg border border-line bg-ink p-3.5 font-mono text-[0.8rem] leading-relaxed text-muted">
      <code>{code}</code>
    </pre>
  );
}

class WidgetBoundary extends Component<{ code: string; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  componentDidUpdate(previous: { code: string }) {
    // The block grows while the answer streams: a program that failed half
    // written may draw once complete.
    if (this.state.failed && previous.code !== this.props.code) this.setState({ failed: false });
  }
  render() {
    return this.state.failed ? <Source code={this.props.code} /> : this.props.children;
  }
}

export default function ChatWidget({ code, host }: { code: string; host: ChatWidgetHost }) {
  const { theme } = useTheme();
  const library = useMemo(() => widgetLibrary(), []);
  // Nothing drawable yet (the block just opened, or the program is broken): show the text.
  const [empty, setEmpty] = useState(false);
  const { sendTurn, disabled } = host;

  const onAction = useCallback(
    (event: ActionEvent) => {
      if (event.type === BuiltinActionType.OpenUrl) {
        const url = safeWidgetUrl(event.params?.url);
        if (url) window.open(url, "_blank", "noopener,noreferrer");
        return;
      }
      if (event.type === BuiltinActionType.ContinueConversation) {
        if (disabled) return;
        const turn = widgetTurn(event.humanFriendlyMessage, event.formState, event.params?.context);
        if (turn) sendTurn(turn);
      }
      // Any other action names nothing this Chat offers.
    },
    [disabled, sendTurn],
  );

  return (
    <WidgetBoundary code={code}>
      <div className={`${SCOPE} my-3 min-w-0 max-w-full`} data-testid="chat-widget" aria-disabled={disabled || undefined}>
        <ThemeProvider mode={theme} lightTheme={POM_THEME} darkTheme={POM_THEME} cssSelector={`.${SCOPE}`}>
          <Renderer
            response={code}
            library={library}
            isStreaming={host.streaming}
            onAction={onAction}
            onParseResult={(result) => setEmpty(!result?.root)}
          />
        </ThemeProvider>
        {empty && !host.streaming && <Source code={code} />}
      </div>
    </WidgetBoundary>
  );
}
