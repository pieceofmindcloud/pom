// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { ChatWidgetContext, type ChatWidgetHost } from "../lib/chatWidgets";
import { Markdown } from "./Markdown";

const ANSWER = [
  "Here are the steps:",
  "",
  "```openui-lang",
  "root = Card([header, steps, buttons])",
  'header = CardHeader("Install the CLI", "Two steps")',
  "steps = Steps([s1, s2])",
  's1 = StepsItem("Download", "Get the package.")',
  's2 = StepsItem("Install", "Run the installer.")',
  "buttons = Buttons([more])",
  'more = Button("Tell me more", @ToAssistant("Tell me more about the installer"), "primary")',
  "```",
  "",
  "That is all.",
].join("\n");

/** Each test may wait this long: drawing OpenUI's first widget takes seconds on a CI runner. */
const SLOW = 15_000;
const FIND = { timeout: 10_000 };

afterEach(cleanup);

// The widget is a lazy chunk with OpenUI's whole library: load it once here,
// so no single test pays the import inside the default 5 s.
beforeAll(async () => {
  await import("./ChatWidget");
}, 60_000);

function renderIn(host: ChatWidgetHost | null) {
  return render(
    <ChatWidgetContext.Provider value={host}>
      <Markdown>{ANSWER}</Markdown>
    </ChatWidgetContext.Provider>,
  );
}

describe("a widget in a Chat answer", () => {
  it("is drawn inside the Chat, between the answer's text", { timeout: SLOW }, async () => {
    renderIn({ streaming: false, sendTurn: () => {} });
    const widget = await screen.findByTestId("chat-widget", {}, FIND);
    await waitFor(() => expect(widget.textContent).toContain("Install the CLI"), FIND);
    expect(widget.textContent).toContain("Run the installer.");
    expect(screen.getByText("Here are the steps:")).toBeTruthy();
    expect(screen.getByText("That is all.")).toBeTruthy();
    expect(widget.textContent).not.toContain("root = Card");
  });

  it("sends its button as the next turn", { timeout: SLOW }, async () => {
    const sendTurn = vi.fn();
    renderIn({ streaming: false, sendTurn });
    const button = await screen.findByRole("button", { name: "Tell me more" }, FIND);
    fireEvent.click(button);
    expect(sendTurn).toHaveBeenCalledWith({
      visibleText: "Tell me more about the installer",
      requestContent: "Tell me more about the installer",
    });
  });

  it("keeps its buttons inert while the Chat cannot take a turn", { timeout: SLOW }, async () => {
    const sendTurn = vi.fn();
    renderIn({ streaming: false, sendTurn, disabled: true });
    fireEvent.click(await screen.findByRole("button", { name: "Tell me more" }, FIND));
    expect(sendTurn).not.toHaveBeenCalled();
  });

  it("draws a widget the model wrote without its fence", { timeout: SLOW }, async () => {
    const bare = [
      "root = Card([greeting, followUps])",
      'greeting = TextCallout("neutral", "Tudo ótimo por aqui", "Em que posso ajudar hoje?")',
      'fu1 = FollowUpItem("Me mostre os modelos disponíveis")',
      "followUps = FollowUpBlock([fu1])",
    ].join("\n");
    render(
      <ChatWidgetContext.Provider value={{ streaming: false, sendTurn: () => {} }}>
        <Markdown>{bare}</Markdown>
      </ChatWidgetContext.Provider>,
    );
    const widget = await screen.findByTestId("chat-widget", {}, FIND);
    await waitFor(() => expect(widget.textContent).toContain("Tudo ótimo por aqui"), FIND);
    expect(widget.textContent).toContain("Me mostre os modelos disponíveis");
    expect(widget.textContent).not.toContain("root = Card");
  });

  it("stays a code block outside the Chat", () => {
    const { container } = renderIn(null);
    expect(screen.queryByTestId("chat-widget")).toBeNull();
    expect(container.textContent).toContain("root = Card");
  });
});
