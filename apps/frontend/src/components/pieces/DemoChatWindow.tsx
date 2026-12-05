/**
 * A demonstration visit opens on Pieces with the Chat in a window: the desktop
 * the operator sees, with what the visit is for already open over it.
 *
 * It opens the Chat once per visit, the way the dock opens an app
 * (`useWindows().open`, key `system:<app key>`). A visitor who closes the
 * window keeps it closed for the rest of the visit: the visit is remembered in
 * this tab (`sessionStorage`, best effort, else in memory until a reload).
 */
import { useEffect } from "react";
import { useI18n } from "../../i18n/provider";
import { storageKey } from "../../lib/brand";
import { isDemoUser } from "../../lib/session";
import { useWindows } from "./windows";
import { SystemAppIcon, systemApps, useMenuSections } from "./systemApps";

const OPENED = storageKey("demo.chat-opened");
let openedInMemory = false;

export function demoChatOpened(): boolean {
  if (openedInMemory) return true;
  try {
    return sessionStorage.getItem(OPENED) === "1";
  } catch {
    return false;
  }
}

export function markDemoChatOpened() {
  openedInMemory = true;
  try {
    sessionStorage.setItem(OPENED, "1");
  } catch {
    // Blocked storage: remembered until the page reloads.
  }
}

/** Test seam: forgets this visit's mark. */
export function resetDemoChatOpened() {
  openedInMemory = false;
  try {
    sessionStorage.removeItem(OPENED);
  } catch {
    // Nothing to forget.
  }
}

export function DemoChatWindow() {
  const { t } = useI18n();
  const windows = useWindows();
  const chat = systemApps(useMenuSections()).find((app) => app.to === "/chat") ?? null;
  useEffect(() => {
    if (!isDemoUser() || !windows || !chat || demoChatOpened()) return;
    markDemoChatOpened();
    // A window, never the full screen page.
    if (windows.mode === "full") windows.setMode("tiled");
    windows.open({ key: `system:${chat.key}`, title: t(chat.labelKey), path: chat.to, icon: <SystemAppIcon app={chat} /> });
  }, [windows, chat, t]);
  return null;
}
