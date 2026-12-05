/**
 * Asks the dock to open the launcher (Pieces' search of the apps,
 * `components/pieces/Launcher.tsx`) from anywhere: the dock's own Pieces icon
 * and the top bar's POM menu both go to the desktop and open it.
 */
const EVENT = "pom:open-launcher";

export function openLauncher(): void {
  if (typeof window !== "undefined") window.dispatchEvent(new Event(EVENT));
}

/** Calls `onOpen` whenever the launcher is asked for; returns the unsubscribe. */
export function onLauncherRequest(onOpen: () => void): () => void {
  if (typeof window === "undefined") return () => undefined;
  window.addEventListener(EVENT, onOpen);
  return () => window.removeEventListener(EVENT, onOpen);
}
