/**
 * Buttons a screen puts on the right side of its window's title bar (host
 * version 10, `plugin(code).window.setActions`). The shell owns the title bar
 * (`components/pieces/windows.tsx`) and, in full screen mode, the top bar
 * (`TopbarWindowControls.tsx`); the screen may live in a dock window's iframe,
 * so a frame registers through the top window's store (same origin), the way
 * plugin commands reach the shell's runner (`lib/pluginEvents.ts`).
 */
import { useSyncExternalStore } from "react";
import { windowApp } from "./windowFrame";

/** Icons a screen may name; anything else draws the generic one. */
export const WINDOW_ACTION_ICONS = ["settings", "sliders", "pencil", "server", "plug", "phone", "smartphone", "key", "info"] as const;
export type WindowActionIcon = (typeof WINDOW_ACTION_ICONS)[number];

export type WindowAction = { id: string; label: string; icon?: string; active?: boolean };
export type WindowActionEntry = { actions: WindowAction[]; run: (id: string) => void };

const entries = new Map<string, WindowActionEntry>();
const listeners = new Set<() => void>();

function notify() {
  for (const listener of listeners) listener();
}

/** Sets (or, with `null`, removes) the buttons of the app `appKey` (`plugin:<code>`, `system:<key>`). */
export function setWindowActionEntry(appKey: string, entry: WindowActionEntry | null, only?: WindowActionEntry): void {
  if (entry) entries.set(appKey, entry);
  else if (!only || entries.get(appKey) === only) entries.delete(appKey);
  else return;
  notify();
}

export function useWindowActions(appKey: string | null): WindowActionEntry | null {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => (appKey ? (entries.get(appKey) ?? null) : null),
    () => null,
  );
}

type Setter = typeof setWindowActionEntry;
const SETTER = "__pomSetWindowActions";

function topSetter(): Setter {
  try {
    if (typeof window !== "undefined" && window.parent !== window) {
      const shell = (window.parent as unknown as Record<string, unknown>)[SETTER] as Setter | undefined;
      if (shell) return shell;
    }
  } catch {
    // A foreign parent: keep the buttons in this document's store.
  }
  return setWindowActionEntry;
}

// The top window offers its store to the frames of its dock windows.
if (typeof window !== "undefined" && window.parent === window) {
  (window as unknown as Record<string, unknown>)[SETTER] = setWindowActionEntry;
}

function clean(actions: unknown): WindowAction[] {
  if (!Array.isArray(actions)) return [];
  return actions
    .filter((a): a is WindowAction => !!a && typeof a.id === "string" && !!a.id && typeof a.label === "string" && !!a.label)
    .slice(0, 4)
    .map((a) => ({ id: a.id, label: a.label.slice(0, 60), icon: typeof a.icon === "string" ? a.icon : undefined, active: a.active === true }));
}

/**
 * A plugin's title bar buttons: replaces the previous ones and returns the
 * function that removes them (call it when the screen unmounts). `onAction`
 * receives the clicked button's `id`.
 */
export function setPluginWindowActions(code: string, actions: WindowAction[], onAction: (id: string) => void): () => void {
  const key = windowApp() ?? `plugin:${code}`;
  const set = topSetter();
  const list = clean(actions);
  const entry: WindowActionEntry = {
    actions: list,
    run: (id) => {
      try {
        onAction(id);
      } catch (error) {
        console.error(error);
      }
    },
  };
  set(key, list.length ? entry : null);
  // Only when still ours: a newer call may have replaced it.
  return () => set(key, null, entry);
}
