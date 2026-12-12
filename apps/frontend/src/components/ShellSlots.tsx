/**
 * Two small places of the shell a plugin may claim (host SDK version 14):
 *
 * - `shell.toolbar`: one control in the top bar, before the date and time
 *   (the voice assistant's microphone switch). It is drawn inline at the
 *   bar's height (24 px); keep it to an icon button or two.
 * - `shell.dock`: beside the dock, on its right, inside the dock's row (the
 *   assistant's compact listening and thinking badge). It takes no room while
 *   the component renders nothing, and hides with the dock.
 *
 * Like `shell.overlay`, both are mounted only in the shell, never inside a
 * dock window's frame, and a broken plugin draws nothing.
 */
import { PluginSlot, usePluginSlot } from "./PluginSlot";

export const SHELL_TOOLBAR_SLOT = "shell.toolbar";
export const SHELL_DOCK_SLOT = "shell.dock";

export function ShellToolbarSlot() {
  const resolved = usePluginSlot(SHELL_TOOLBAR_SLOT);
  if (!resolved) return null;
  return (
    <span data-testid="shell-toolbar-slot" className="flex h-6 items-center">
      <PluginSlot resolved={resolved} props={{}} />
    </span>
  );
}

export function ShellDockSlot() {
  const resolved = usePluginSlot(SHELL_DOCK_SLOT);
  if (!resolved) return null;
  return (
    <div data-testid="shell-dock-slot" className="pointer-events-auto flex items-end empty:hidden" aria-live="polite">
      <PluginSlot resolved={resolved} props={{}} />
    </div>
  );
}
