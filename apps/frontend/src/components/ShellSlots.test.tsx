// @vitest-environment jsdom
import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

const claimed = new Map<string, unknown>();
vi.mock("./PluginSlot", () => ({
  usePluginSlot: (slot: string) => claimed.get(slot) ?? null,
  PluginSlot: ({ resolved }: { resolved: { code: string; slot: string } }) => <div>{`${resolved.slot} of ${resolved.code}`}</div>,
}));

import { ShellDockSlot, ShellToolbarSlot } from "./ShellSlots";

describe("ShellSlots", () => {
  it("draw nothing without a claimant", () => {
    claimed.clear();
    const { container } = render(
      <>
        <ShellToolbarSlot />
        <ShellDockSlot />
      </>,
    );
    expect(container.innerHTML).toBe("");
  });

  it("mount the claimant in the top bar and beside the dock", () => {
    claimed.set("shell.toolbar", { code: "jarvis", slot: "shell.toolbar", screen: { module: "x.js" }, version: "1" });
    claimed.set("shell.dock", { code: "jarvis", slot: "shell.dock", screen: { module: "x.js" }, version: "1" });
    render(
      <>
        <ShellToolbarSlot />
        <ShellDockSlot />
      </>,
    );
    expect(screen.getByText("shell.toolbar of jarvis")).toBeTruthy();
    expect(screen.getByTestId("shell-dock-slot").className).toContain("pointer-events-auto");
  });
});
