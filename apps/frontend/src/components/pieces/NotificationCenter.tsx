/**
 * The Notification Center, like macOS's: the date and time at the right end
 * of the top bar open a column of translucent widgets over the right edge of
 * the screen - this node's usage (`GET /api/ui/quota`, only when a budget is
 * set), the activity of the bell and the apps running in the background with
 * no screen of their own (inference engines). Desktop only; a phone keeps the
 * usage popover and the bell.
 */
import clsx from "clsx";
import { AnimatePresence, motion } from "framer-motion";
import { AppWindow, ArrowRight, Moon, Settings2, Sun, X } from "lucide-react";
import { brand } from "../../lib/brand";
import { useTheme } from "../../lib/theme";
import { LANGUAGES } from "../LanguageFlags";
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Link } from "react-router-dom";
import { useI18n } from "../../i18n/provider";
import { useProfile } from "../../lib/profile";
import { useMyQuota } from "../../lib/queries";
import { Notifications } from "../Notifications";
import { USAGE_ROUTE } from "../nav";
import { until, useNow, type QuotaStatus } from "../QuotaParts";
import { usePiecesOptional } from "./PiecesProvider";
import { ALWAYS_ON_PLUGINS, pluginSurface } from "../../lib/pluginUi";
import { AppIcon, formatMemory } from "./shared";

/** A ring that fills with `ratio`, the percentage inside, like the macOS battery widget. */
function Ring({ ratio, label }: { ratio: number; label: string }) {
  const r = 17;
  const c = 2 * Math.PI * r;
  const shown = Math.min(1, Math.max(0, ratio));
  const tone = ratio >= 1 ? "#ff453a" : ratio >= 0.8 ? "#ff9f0a" : "#30d158";
  return (
    <div className="flex flex-col items-center gap-1">
      <svg width="44" height="44" viewBox="0 0 44 44" aria-hidden="true">
        <circle cx="22" cy="22" r={r} fill="none" stroke="currentColor" strokeOpacity="0.15" strokeWidth="4" />
        <circle
          cx="22"
          cy="22"
          r={r}
          fill="none"
          stroke={tone}
          strokeWidth="4"
          strokeLinecap="round"
          strokeDasharray={`${shown * c} ${c}`}
          transform="rotate(-90 22 22)"
        />
        <text x="22" y="26" textAnchor="middle" className="fill-current text-[10px] font-semibold tabular-nums">
          {Math.round(ratio * 100)}%
        </text>
      </svg>
      <span className="text-[0.62rem] text-muted">{label}</span>
    </div>
  );
}

/** This node's budget as a small widget: one row of rings per plan. */
export function QuotaWidget() {
  const { t } = useI18n();
  const { known } = useProfile();
  const quota = useMyQuota<QuotaStatus>(known);
  const now = useNow();
  const data = quota.data;
  if (data?.configured !== true) return null;
  const limits = data.limits ?? [];
  return (
    <section data-testid="center-quota" className="pom-widget px-3.5 py-3">
      <div className="mb-2 flex items-center justify-between">
        <span className="text-[0.72rem] font-semibold uppercase tracking-wide text-muted">{t("budget.title")}</span>
        <Link to={USAGE_ROUTE} className="flex items-center gap-0.5 text-[0.68rem] text-iris hover:underline" aria-label={t("budget.manage")}>
          {data.blocked ? t("budget.blocked") : t("budget.within")}
          <ArrowRight className="h-3 w-3" />
        </Link>
      </div>
      {limits.length === 0 && <p className="text-[0.72rem] text-muted">{t("budget.none")}</p>}
      <div className="grid gap-2.5">
        {limits.map((limit) => (
          <div key={`${limit.assignment_id}:${limit.counter}`} className="flex items-center gap-3">
            <Ring ratio={limit.input_limit > 0 ? limit.used_input / limit.input_limit : 0} label={t("budget.input")} />
            <Ring ratio={limit.output_limit > 0 ? limit.used_output / limit.output_limit : 0} label={t("budget.output")} />
            <div className="min-w-0 flex-1">
              <p className="truncate text-[0.78rem] font-medium text-fg">{limit.plan}</p>
              <p className="truncate text-[0.66rem] text-muted">
                {limit.active ? t("budget.resetsInShort", { time: until(limit.resets_at, now) }) : t("budget.sessionIdle")}
              </p>
            </div>
          </div>
        ))}
      </div>
    </section>
  );
}

/** The language and the light or dark theme, like the tiles of the macOS Control Center. */
export function PreferencesWidget() {
  const { t, locale, setLocale } = useI18n();
  const { theme, toggle } = useTheme();
  const tile = (active: boolean) =>
    clsx("flex flex-1 items-center justify-center gap-1.5 rounded-xl px-2 py-1.5 text-[0.74rem] font-medium transition-colors", active ? "bg-iris text-white" : "text-fg hover:bg-fg/10");
  return (
    <section data-testid="center-preferences" className="pom-widget grid grid-cols-2 gap-2 p-2">
      <div role="group" aria-label={locale === "pt-BR" ? "Idioma" : "Language"} className="flex gap-1 rounded-xl bg-fg/5 p-1">
        {LANGUAGES.map((language) => (
          <button key={language.id} type="button" aria-pressed={locale === language.id} title={language.label} aria-label={language.label} onClick={() => setLocale(language.id)} className={tile(locale === language.id)}>
            {brand.flags?.[language.id] ? <img src={brand.flags[language.id]} alt="" className="h-3.5 w-5 rounded-[2px] object-cover" /> : language.id}
          </button>
        ))}
      </div>
      <div role="group" aria-label={t("topbar.useDarkTheme")} className="flex gap-1 rounded-xl bg-fg/5 p-1">
        <button type="button" data-testid="center-theme-light" aria-pressed={theme === "light"} aria-label={t("topbar.useLightTheme")} title={t("topbar.useLightTheme")} onClick={() => theme !== "light" && toggle()} className={tile(theme === "light")}>
          <Sun className="h-3.5 w-3.5" />
        </button>
        <button type="button" data-testid="center-theme-dark" aria-pressed={theme === "dark"} aria-label={t("topbar.useDarkTheme")} title={t("topbar.useDarkTheme")} onClick={() => theme !== "dark" && toggle()} className={tile(theme === "dark")}>
          <Moon className="h-3.5 w-3.5" />
        </button>
      </div>
    </section>
  );
}

/**
 * The apps running in the background: the ones with no screen of their own
 * (an inference engine) and the `service` plugins, which keep their screen but
 * are not dock apps - the dock shows no tile for them, so this widget is where
 * their screen and their settings gear live. A click on the row of an app with
 * a screen opens it (a window outside full screen mode); `onOpenScreen` lets
 * the Notification Center close itself then. A long name or description is
 * truncated: the row never grows past the widget, so its buttons stay inside.
 */
export function BackgroundServicesWidget({ onOpenScreen }: { onOpenScreen?: () => void } = {}) {
  const { t } = useI18n();
  const pieces = usePiecesOptional();
  if (!pieces) return null;
  const { plugins, isOpen, routeOf, screenOf, launching, busy, nameOf, entryOf, engines, serving, servedModel } = pieces;
  const headless = plugins.filter(
    (plugin) => isOpen(plugin) && launching !== plugin.code && (!routeOf(plugin.code) || pluginSurface(plugin.code) === "service"),
  );
  if (headless.length === 0) return null;
  const action = "flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-muted opacity-0 hover:bg-fg/10 focus-visible:opacity-100 group-hover:opacity-100";
  return (
    <section data-testid="services-notifications" className="pom-widget min-w-0 px-2 py-2">
      <p className="px-1.5 pb-1 text-[0.72rem] font-semibold uppercase tracking-wide text-muted">{t("backgroundServices.centerTitle")}</p>
      {/* One shrinkable column: an `auto` grid track grows to its widest
          nowrap text and pushed the buttons out of the widget. */}
      <ul className="grid min-w-0 grid-cols-1 gap-0.5">
        {headless.map((plugin) => {
          const name = nameOf(plugin);
          // An engine has no menu entry, yet its screen still opens here.
          const hasScreen = screenOf(plugin.code) !== null;
          const servingText = serving === plugin.code && servedModel ? t("backgroundServices.serving", { model: servedModel }) : null;
          const memoryText = plugin.memory_bytes != null ? t("backgroundServices.ramUsed", { memory: formatMemory(plugin.memory_bytes) }) : null;
          const detail = [servingText, memoryText].filter(Boolean).join(" · ") || t("backgroundServices.runningNow");
          const openScreen = () => {
            pieces.openScreen(plugin);
            onOpenScreen?.();
          };
          const body = (
            <>
              <span className="shrink-0 scale-[0.8]">
                <AppIcon plugin={plugin} engine={engines.has(plugin.code)} dim={false} small storeIcon={entryOf(plugin.code)?.icon_url} />
              </span>
              <span className="block min-w-0 flex-1 text-left">
                <span className="block truncate text-[0.8rem] font-medium text-fg">{name}</span>
                <span className="block truncate text-[0.66rem] text-muted">
                  {servingText && <span>{servingText}</span>}
                  {servingText && memoryText && " · "}
                  {memoryText && <span data-testid={`service-memory-${plugin.code}`}>{memoryText}</span>}
                  {!servingText && !memoryText && t("backgroundServices.runningNow")}
                </span>
              </span>
            </>
          );
          return (
            <li
              key={plugin.code}
              data-testid={`background-service-${plugin.code}`}
              onContextMenu={pieces.openMenu(plugin)}
              title={`${name}\n${detail}`}
              className="group flex min-w-0 items-center gap-1 rounded-xl px-1.5 py-1.5 hover:bg-fg/5"
            >
              {hasScreen ? (
                <button
                  type="button"
                  data-testid={`background-service-open-${plugin.code}`}
                  onClick={openScreen}
                  aria-label={t("backgroundServices.openNamed", { name })}
                  className="flex min-w-0 flex-1 items-center gap-2.5 rounded-lg text-left"
                >
                  {body}
                </button>
              ) : (
                <div className="flex min-w-0 flex-1 items-center gap-2.5">{body}</div>
              )}
              {hasScreen && (
                <button type="button" onClick={openScreen} aria-label={t("backgroundServices.openNamed", { name })} title={t("backgroundServices.openNamed", { name })} className={clsx(action, "hover:text-fg")}>
                  <AppWindow size={13} />
                </button>
              )}
              <button
                type="button"
                onClick={() => pieces.openSettings(plugin.code)}
                aria-label={t("backgroundServices.settingsNamed", { name })}
                title={t("backgroundServices.settingsNamed", { name })}
                className={clsx(action, "hover:text-fg")}
              >
                <Settings2 size={13} />
              </button>
              {!ALWAYS_ON_PLUGINS.has(plugin.code) && (
                <button
                  type="button"
                  disabled={busy === plugin.code}
                  onClick={() => pieces.askClose(plugin)}
                  aria-label={t("backgroundServices.closeNamed", { name })}
                  title={t("backgroundServices.closeNamed", { name })}
                  className={clsx(action, "hover:text-rose")}
                >
                  <X size={13} />
                </button>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** The top bar's date and time, which open the Notification Center. */
export function NotificationCenter() {
  const { t, locale } = useI18n();
  const [open, setOpen] = useState(false);
  const [count, setCount] = useState(0);
  const now = useNow();
  const ref = useRef<HTMLDivElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onClick = (event: MouseEvent) => {
      const target = event.target as Node;
      if (!ref.current?.contains(target) && !panelRef.current?.contains(target)) setOpen(false);
    };
    const onKey = (event: KeyboardEvent) => event.key === "Escape" && setOpen(false);
    // A click inside a window's iframe reaches this page only as a blur.
    const onBlur = () => setOpen(false);
    document.addEventListener("mousedown", onClick);
    document.addEventListener("keydown", onKey);
    window.addEventListener("blur", onBlur);
    return () => {
      document.removeEventListener("mousedown", onClick);
      document.removeEventListener("keydown", onKey);
      window.removeEventListener("blur", onBlur);
    };
  }, [open]);

  const date = new Date(now);
  return (
    <div ref={ref}>
      <button
        type="button"
        data-testid="notification-center-button"
        onClick={() => setOpen((was) => !was)}
        aria-expanded={open}
        aria-label={t("notifications.activityAria", { count })}
        className={clsx(
          "relative flex h-6 items-center gap-1.5 rounded-md px-2 text-[0.78rem] font-medium tabular-nums transition-colors",
          open ? "bg-fg/15 text-fg" : "text-fg/90 hover:bg-fg/10",
        )}
      >
        <span className="hidden sm:inline">{date.toLocaleDateString(locale, { weekday: "short", day: "numeric", month: "short" })}</span>
        <span>{date.toLocaleTimeString(locale, { hour: "2-digit", minute: "2-digit" })}</span>
        {count > 0 && (
          <span className="flex h-3.5 min-w-3.5 items-center justify-center rounded-full bg-[#ff3b30] px-[3px] text-[0.55rem] font-semibold leading-none text-white">{count}</span>
        )}
      </button>
      {/* Portalled: the top bar's backdrop blur would make it the containing
          block of a fixed panel and squeeze it into the bar. */}
      {createPortal(
      <AnimatePresence>
        {open && (
          <motion.div
            data-testid="notification-center"
            initial={{ opacity: 0, x: 24 }}
            animate={{ opacity: 1, x: 0 }}
            exit={{ opacity: 0, x: 24 }}
            transition={{ duration: 0.2, ease: [0.22, 1, 0.36, 1] }}
            ref={panelRef}
            className="fixed bottom-24 left-2 right-2 top-9 z-50 flex flex-col sm:left-auto sm:w-[20rem] gap-2.5 [&>*]:shrink-0 overflow-y-auto overflow-x-hidden overscroll-y-contain pb-2"
          >
            <PreferencesWidget />
            <QuotaWidget />
            <Notifications variant="center" open />
            <BackgroundServicesWidget onOpenScreen={() => setOpen(false)} />
          </motion.div>
        )}
      </AnimatePresence>,
        document.body,
      )}
      {/* Always mounted while closed too, so the button's count stays current. */}
      {!open && <Notifications variant="center" open={false} onCount={setCount} />}
    </div>
  );
}
