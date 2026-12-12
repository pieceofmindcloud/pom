/**
 * The `shell.overlay` plugin slot (host SDK version 12): one component an
 * active plugin draws over every screen of the shell, mounted once in
 * `App.tsx` (never inside a dock window's frame, so a tab mounts it once).
 * The voice assistant's listening overlay is the reason it exists. The
 * component owns its own positioning (`fixed`) and must leave the screen
 * usable: the wrapper takes no room and lets the pointer through, and the
 * plugin's own elements take it back with `pointer-events: auto`.
 */
import { PluginSlot, usePluginSlot } from "./PluginSlot";

export const SHELL_OVERLAY_SLOT = "shell.overlay";

export function ShellOverlay() {
  const resolved = usePluginSlot(SHELL_OVERLAY_SLOT);
  if (!resolved) return null;
  return (
    <div data-testid="shell-overlay" className="pointer-events-none fixed inset-0 z-[60]" aria-live="polite">
      <PluginSlot resolved={resolved} props={{}} />
    </div>
  );
}
