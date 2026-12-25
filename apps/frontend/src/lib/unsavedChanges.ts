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
