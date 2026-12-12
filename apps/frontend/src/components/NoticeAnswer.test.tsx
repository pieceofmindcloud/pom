// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { LocaleProvider } from "../i18n/provider";
import { NoticeAnswer } from "./NoticeAnswer";

const options = [
  { id: "opt_1", label: "Node", recommended: true },
  { id: "opt_2", label: "Frontend" },
];

afterEach(cleanup);

describe("NoticeAnswer", () => {
  it("answers a single choice with one click", () => {
    const onAnswer = vi.fn();
    render(<LocaleProvider><NoticeAnswer options={options} onAnswer={onAnswer} /></LocaleProvider>);
    fireEvent.click(screen.getByText("Frontend"));
    expect(onAnswer).toHaveBeenCalledWith({ action: "opt_2" }, "Frontend");
  });

  it("sends several options and the person's words", () => {
    const onAnswer = vi.fn();
    render(<LocaleProvider><NoticeAnswer options={options} multiple allowText onAnswer={onAnswer} /></LocaleProvider>);
    fireEvent.click(screen.getByText("Frontend"));
    fireEvent.click(screen.getByText("Node"));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "both" } });
    fireEvent.submit(screen.getByTestId("notice-answer"));
    expect(onAnswer).toHaveBeenCalledWith({ actions: ["opt_1", "opt_2"], text: "both" }, 'Node, Frontend, "both"');
  });
});
