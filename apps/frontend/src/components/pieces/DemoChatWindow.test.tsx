// @vitest-environment jsdom
import { render } from "@testing-library/react";
import { Settings } from "lucide-react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const open = vi.fn();
const setMode = vi.fn();
let mode = "tiled";
vi.mock("./windows", () => ({ useWindows: () => ({ open, setMode, mode }) }));
vi.mock("./systemApps", () => ({
  useMenuSections: () => [],
  systemApps: () => [{ key: "chat", labelKey: "nav.chat", to: "/chat", icon: Settings }],
  SystemAppIcon: () => null,
}));
vi.mock("../../i18n/provider", () => ({ useI18n: () => ({ t: (key: string) => key }) }));

import * as session from "../../lib/session";
import { DemoChatWindow, resetDemoChatOpened } from "./DemoChatWindow";

describe("DemoChatWindow", () => {
  beforeEach(() => {
    open.mockClear();
    setMode.mockClear();
    mode = "tiled";
    resetDemoChatOpened();
  });
  afterEach(() => session.setSessionInfo(null));

  it("opens the Chat in a window once per demo visit", () => {
    session.setSessionInfo({ kind: "user", demo_mode: true, can_mint_keys: false } as never);
    const first = render(<DemoChatWindow />);
    expect(open).toHaveBeenCalledTimes(1);
    expect(open.mock.calls[0][0]).toMatchObject({ key: "system:chat", path: "/chat", title: "nav.chat" });
    first.unmount();
    // The visitor closed it: a later mount in the same visit does not reopen it.
    render(<DemoChatWindow />);
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("switches full screen mode to windows before opening", () => {
    mode = "full";
    session.setSessionInfo({ kind: "user", demo_mode: true, can_mint_keys: false } as never);
    render(<DemoChatWindow />);
    expect(setMode).toHaveBeenCalledWith("tiled");
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("does nothing outside a demo visit", () => {
    render(<DemoChatWindow />);
    expect(open).not.toHaveBeenCalled();
  });
});
