/**
 * The registry of forms with unsaved changes, read by
 * `components/UnsavedChangesGuard.tsx`. Apart from the guard so `ui.tsx`
 * (`SaveBar`) can count itself without importing the dialog that imports it.
 */
import { createContext, useContext, useEffect } from "react";

export type UnsavedRegistry = { add: () => () => void };

export const UnsavedChangesContext = createContext<UnsavedRegistry | null>(null);

/** Counts the caller as a form with unsaved changes while `dirty` holds. */
export function useUnsavedChanges(dirty: boolean) {
  const registry = useContext(UnsavedChangesContext);
  useEffect(() => {
    if (!dirty || !registry) return;
    return registry.add();
  }, [dirty, registry]);
}

/**
 * A dock window's guard, as the page sees it: how many of its forms hold
 * unsaved changes, and how to forget them before the window closes or moves.
 */
export type WindowUnsaved = { count: () => number; discard: () => void };

/** The handle an iframe window's guard sets on its own `window` (same origin). */
export const FRAME_UNSAVED_GLOBAL = "pomUnsavedChanges";

const inlineWindows = new Map<string, WindowUnsaved>();

/** An inline window's guard registers here under the window's key. */
export function registerWindowUnsaved(key: string, handle: WindowUnsaved): () => void {
  inlineWindows.set(key, handle);
  return () => {
    if (inlineWindows.get(key) === handle) inlineWindows.delete(key);
  };
}

/**
 * The guard of the window `key`: an inline one from the registry, an iframe
 * one from its document (`iframe[data-window-key]`, `windows.tsx`).
 */
export function windowUnsaved(key: string): WindowUnsaved | null {
  const inline = inlineWindows.get(key);
  if (inline) return inline;
  if (typeof document === "undefined") return null;
  const frame = Array.from(document.querySelectorAll<HTMLIFrameElement>("iframe[data-window-key]")).find(
    (el) => el.getAttribute("data-window-key") === key,
  );
  try {
    const handle = (frame?.contentWindow as unknown as Record<string, unknown> | null | undefined)?.[FRAME_UNSAVED_GLOBAL];
    return handle && typeof (handle as WindowUnsaved).count === "function" ? (handle as WindowUnsaved) : null;
  } catch {
    return null;
  }
}
