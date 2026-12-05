// @vitest-environment jsdom
import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { setPluginWindowActions } from "./windowActions";
import { WindowActionButtons } from "../components/pieces/windows";

describe("window title bar actions", () => {
  it("draws a plugin's buttons, runs the clicked one and removes them", () => {
    const onAction = vi.fn();
    render(<WindowActionButtons appKey="plugin:demo" />);
    expect(screen.queryByTestId("window-actions-plugin:demo")).toBeNull();
    let clear = () => {};
    act(() => {
      clear = setPluginWindowActions("demo", [{ id: "mcp", label: "MCP servers", icon: "server" }, { id: "phone", label: "Phone access", icon: "phone" }], onAction);
    });
    fireEvent.click(screen.getByRole("button", { name: "Phone access" }));
    expect(onAction).toHaveBeenCalledWith("phone");
    act(() => clear());
    expect(screen.queryByRole("button", { name: "MCP servers" })).toBeNull();
  });

  it("an older registration's cleanup leaves a newer one in place", () => {
    render(<WindowActionButtons appKey="plugin:demo2" />);
    let first = () => {};
    act(() => {
      first = setPluginWindowActions("demo2", [{ id: "a", label: "A" }], () => {});
      setPluginWindowActions("demo2", [{ id: "b", label: "B" }], () => {});
      first();
    });
    expect(screen.getByRole("button", { name: "B" })).toBeTruthy();
  });
});
