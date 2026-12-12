// @vitest-environment jsdom
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

const resolved = { current: null as unknown };
vi.mock("./PluginSlot", () => ({
  usePluginSlot: (slot: string) => (slot === "shell.overlay" ? resolved.current : null),
  PluginSlot: ({ resolved: target }: { resolved: { code: string } }) => <div>overlay of {target.code}</div>,
}));

import { ShellOverlay } from "./ShellOverlay";

describe("ShellOverlay", () => {
  it("draws nothing without a claimant", () => {
    resolved.current = null;
    const { container } = render(<ShellOverlay />);
    expect(container.innerHTML).toBe("");
  });

  it("mounts the claimant over the screen, letting the pointer through", () => {
    resolved.current = { code: "jarvis", slot: "shell.overlay", screen: { module: "x.js" }, version: "1" };
    render(<ShellOverlay />);
    expect(screen.getByText("overlay of jarvis")).toBeTruthy();
    expect(screen.getByTestId("shell-overlay").className).toContain("pointer-events-none");
  });
});
