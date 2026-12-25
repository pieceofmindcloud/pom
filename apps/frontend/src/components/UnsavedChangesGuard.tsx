/**
 * Asks before a navigation drops a form's unsaved changes.
 *
 * Every `SaveBar` with changes counts itself here (`lib/unsavedChanges.ts`). While
 * one does, a move to another page of the same router - a menu item, a link, a
 * `navigate()` - stops on a question: stay (and save), or leave without
 * saving. Closing or reloading the tab gets the browser's own question.
 *
 * The app runs a `BrowserRouter` and each dock window a `MemoryRouter`, and
 * React Router's `useBlocker` works only under a data router, so the guard
 * wraps the router's navigator instead: every `Link` and `navigate()` goes
 * through its `push`/`replace`/`go`. A change of the query or hash on the same
 * page passes (a tab of the screen keeps its form mounted). The browser's Back
 * button moves the history before anyone can ask, so it is not guarded.
 *
 * Mount one inside each router: the page's (`App.tsx`) and an inline window's.
 */
import { useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { UNSAFE_NavigationContext, useLocation } from "react-router-dom";
import { Confirm } from "./Confirm";
import { useI18n } from "../i18n/provider";
import { UnsavedChangesContext, type UnsavedRegistry } from "../lib/unsavedChanges";

/** The path part of what the navigator receives (a string or a `Partial<Path>`). */
function pathnameOf(to: unknown): string | undefined {
  if (typeof to === "string") return new URL(to, "http://x").pathname;
  if (to && typeof to === "object" && "pathname" in to) return (to as { pathname?: string }).pathname;
  return undefined;
}

export function UnsavedChangesGuard({ children }: { children: ReactNode }) {
  const { t } = useI18n();
  const { navigator, basename } = useContext(UNSAFE_NavigationContext);
  const { pathname } = useLocation();
  const [count, setCount] = useState(0);
  const dirty = useRef(0);
  const here = useRef(pathname);
  here.current = pathname;
  const [pending, setPending] = useState<(() => void) | null>(null);

  const registry = useMemo<UnsavedRegistry>(
    () => ({
      add: () => {
        dirty.current += 1;
        setCount(dirty.current);
        let done = false;
        return () => {
          if (done) return;
          done = true;
          dirty.current -= 1;
          setCount(dirty.current);
        };
      },
    }),
    [],
  );

  useEffect(() => {
    const nav = navigator as typeof navigator & { go: (delta: number) => void };
    const { push, replace, go } = nav;
    // The navigator gets the target with the basename joined to it.
    const base = !basename || basename === "/" ? "" : basename.replace(/\/$/, "");
    const trim = (path: string) => path.replace(/\/+$/, "") || "/";
    const leaves = (to: unknown) => {
      const target = pathnameOf(to);
      return target === undefined || trim(target) !== trim(`${base}${here.current}`);
    };
    const ask = (proceed: () => void) => setPending(() => proceed);
    nav.push = (to, ...rest) => {
      if (dirty.current > 0 && leaves(to)) ask(() => push.call(nav, to, ...rest));
      else push.call(nav, to, ...rest);
    };
    nav.replace = (to, ...rest) => {
      if (dirty.current > 0 && leaves(to)) ask(() => replace.call(nav, to, ...rest));
      else replace.call(nav, to, ...rest);
    };
    nav.go = (delta) => {
      if (dirty.current > 0 && delta !== 0) ask(() => go.call(nav, delta));
      else go.call(nav, delta);
    };
    return () => {
      nav.push = push;
      nav.replace = replace;
      nav.go = go;
    };
  }, [navigator, basename]);

  useEffect(() => {
    if (count === 0) return;
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    return () => window.removeEventListener("beforeunload", onBeforeUnload);
  }, [count]);

  const stay = useCallback(() => {
    setPending(null);
    // Bring the Save back in sight: it is what the question asks for.
    const bar = document.querySelector<HTMLElement>("[data-testid='save-bar']");
    bar?.scrollIntoView?.({ block: "nearest" });
  }, []);
  const leave = useCallback(() => {
    const proceed = pending;
    setPending(null);
    // The form is about to unmount; forget it now so the move is not asked again.
    dirty.current = 0;
    setCount(0);
    proceed?.();
  }, [pending]);

  return (
    <UnsavedChangesContext.Provider value={registry}>
      {children}
      <Confirm
        open={pending !== null}
        title={t("unsaved.title")}
        description={<p className="text-sm text-muted">{t("unsaved.description")}</p>}
        confirmLabel={t("unsaved.leave")}
        tone="danger"
        onConfirm={leave}
        onCancel={stay}
      />
    </UnsavedChangesContext.Provider>
  );
}
