/**
 * A dock window that draws its screen inline, in this same page, instead of in
 * an iframe (`components/pieces/windows.tsx`, `INLINE_ROUTES`).
 *
 * The screen's Tailwind breakpoints follow the window because the build turns
 * them into container queries (`postcss-container-screens.js`) and the window's
 * body is a size container. What a screen decides in JavaScript reads the
 * window here: `useWindowFrame` says whether it is inside a window and whose,
 * `useWidthBelow` measures the window instead of the browser.
 */
import { createContext, useContext, useEffect, useState, type ReactNode, type RefObject } from "react";
import { isWindowFrame, windowApp } from "./windowFrame";

type InlineWindow = {
  /** The dock app the window belongs to (`system:<key>`, `plugin:<code>`). */
  appKey: string;
  /** The window's content box: the container its screen measures. */
  root: RefObject<HTMLElement>;
};

const InlineWindowContext = createContext<InlineWindow | null>(null);

export function InlineWindowProvider({ appKey, root, children }: InlineWindow & { children: ReactNode }) {
  return <InlineWindowContext.Provider value={{ appKey, root }}>{children}</InlineWindowContext.Provider>;
}

/** The inline window this screen is drawn in, or `null`. */
export function useInlineWindow(): InlineWindow | null {
  return useContext(InlineWindowContext);
}

/**
 * Whether this screen is a dock window's content - in an iframe (`?pom-window=1`)
 * or inline - and which dock app it belongs to.
 */
export function useWindowFrame(): { framed: boolean; app: string | null } {
  const inline = useInlineWindow();
  if (inline) return { framed: true, app: inline.appKey };
  return { framed: isWindowFrame(), app: windowApp() };
}

/**
 * Whether the screen's width is below `px`: the inline window's content box
 * when drawn in one, the browser's viewport (`matchMedia`) otherwise, which in
 * an iframe window is already the window.
 */
export function useWidthBelow(px: number): boolean {
  const inline = useInlineWindow();
  const element = inline?.root.current ?? null;
  const query = `(max-width: ${px - 0.02}px)`;
  const [below, setBelow] = useState(() => {
    if (element) return element.clientWidth < px;
    return typeof window !== "undefined" && window.matchMedia?.(query).matches === true;
  });
  useEffect(() => {
    if (inline) {
      const target = inline.root.current;
      if (!target || typeof ResizeObserver === "undefined") return;
      const update = () => setBelow(target.clientWidth < px);
      update();
      const observer = new ResizeObserver(update);
      observer.observe(target);
      return () => observer.disconnect();
    }
    const media = typeof window !== "undefined" ? window.matchMedia?.(query) : undefined;
    if (!media) return;
    const update = () => setBelow(media.matches);
    update();
    media.addEventListener?.("change", update);
    return () => media.removeEventListener?.("change", update);
  }, [inline, px, query]);
  return below;
}
