// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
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

afterEach(cleanup);

function renderIn(host: ChatWidgetHost | null) {
  return render(
    <ChatWidgetContext.Provider value={host}>
      <Markdown>{ANSWER}</Markdown>
    </ChatWidgetContext.Provider>,
  );
}

describe("a widget in a Chat answer", () => {
  it("is drawn inside the Chat, between the answer's text", async () => {
    renderIn({ streaming: false, sendTurn: () => {} });
    const widget = await screen.findByTestId("chat-widget", {}, { timeout: 5000 });
    await waitFor(() => expect(widget.textContent).toContain("Install the CLI"));
    expect(widget.textContent).toContain("Run the installer.");
    expect(screen.getByText("Here are the steps:")).toBeTruthy();
    expect(screen.getByText("That is all.")).toBeTruthy();
    expect(widget.textContent).not.toContain("root = Card");
  });

  it("sends its button as the next turn", async () => {
    const sendTurn = vi.fn();
    renderIn({ streaming: false, sendTurn });
    const button = await screen.findByRole("button", { name: "Tell me more" }, { timeout: 5000 });
    fireEvent.click(button);
    expect(sendTurn).toHaveBeenCalledWith({
      visibleText: "Tell me more about the installer",
      requestContent: "Tell me more about the installer",
    });
  });

  it("keeps its buttons inert while the Chat cannot take a turn", async () => {
    const sendTurn = vi.fn();
    renderIn({ streaming: false, sendTurn, disabled: true });
    fireEvent.click(await screen.findByRole("button", { name: "Tell me more" }, { timeout: 5000 }));
    expect(sendTurn).not.toHaveBeenCalled();
  });

  it("stays a code block outside the Chat", () => {
    const { container } = renderIn(null);
    expect(screen.queryByTestId("chat-widget")).toBeNull();
    expect(container.textContent).toContain("root = Card");
  });
});
