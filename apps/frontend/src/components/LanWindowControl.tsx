/**
 * The pairing window of a private network: "Show on this LAN for N minutes"
 * lists the network on the local network until the window closes by itself (`POST /api/ui/network/lan-window`, the principal's).
 * An option of its own under the three listing choices of Network settings
 * (`DiscoveryChoices` `extra`). Controlled: Show and Close now only put a
 * change in the form's draft (`pending`, minutes, 0 closing it), which the
 * form's Save sends after the network's settings. It follows the draft's
 * listing: a public network is always listed on the LAN (the node answers
 * 409 `lan_window_not_private`), so there it is drawn locked with that
 * reason. A machine with no address on the LAN (`noLanAddress`) is told so:
 * what it advertises carries no address and no machine lists it.
 */
import { Timer } from "lucide-react";
import { useEffect, useState } from "react";
import { LAN_WINDOW_MINUTES } from "../lib/types";

type Translate = (key: string, values?: Record<string, string | number>) => string;

/** The time a pairing window closes, and the whole minutes left, at `now` (ms). */
export function lanWindowLeft(until: number | null | undefined, now: number): { time: string; minutes: number } | null {
  if (!until || until * 1000 <= now) return null;
  const time = new Date(until * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return { time, minutes: Math.max(1, Math.ceil((until * 1000 - now) / 60000)) };
}

export function LanWindowControl({ until, privateListing, pending, onChange, disabled = false, noLanAddress = false, t }: {
  /** The saved window's end (unix seconds). */
  until: number | null | undefined;
  /** Whether the draft's listing is private, the only one with a window. */
  privateListing: boolean;
  /** The unsaved change: minutes to open it for, 0 to close it, null for none. */
  pending: number | null;
  onChange: (minutes: number | null) => void;
  disabled?: boolean;
  /** This machine has no address on the LAN (`lan_address: false` of
   * `GET /api/ui/lan-discovery`): a window would list nothing reachable. */
  noLanAddress?: boolean;
  t: Translate;
}) {
  const [minutes, setMinutes] = useState(10);
  const [now, setNow] = useState(() => Date.now());
  const savedLeft = lanWindowLeft(until, now);
  const left = privateListing ? savedLeft : null;
  useEffect(() => {
    if (!savedLeft) return;
    const timer = window.setInterval(() => setNow(Date.now()), 15000);
    return () => window.clearInterval(timer);
  }, [savedLeft]);
  const locked = disabled || !privateListing;
  const change = privateListing ? pending : null;
  const open = change !== null ? change > 0 : Boolean(left);
  const link = "font-medium text-iris hover:underline disabled:opacity-60";

  return (
    <div className={`flex items-start gap-3 rounded-lg border px-3 py-3 ${open ? "border-iris/50 bg-iris/[0.08]" : "border-line"} ${privateListing ? "" : "opacity-60"}`} data-testid="lan-window">
      <Timer className={`mt-0.5 h-5 w-5 shrink-0 ${open ? "text-iris" : "text-faint"}`} />
      <div className="min-w-0 flex-1">
        <span className="block text-sm font-medium text-fg">{t("network.lanWindowTitle")}</span>
        <div className="mt-1.5 flex flex-wrap items-center gap-2 text-xs">
          {change !== null ? (
            <>
              <span className="text-fg" data-testid="lan-window-pending">
                {change > 0 ? t("network.lanWindowPendingOpen", { count: change }) : t("network.lanWindowPendingClose")}
              </span>
              <button type="button" className={link} data-testid="lan-window-undo" disabled={disabled} onClick={() => onChange(null)}>
                {t("common.cancel")}
              </button>
            </>
          ) : left ? (
            <>
              <span className="text-fg" data-testid="lan-window-open">{t("network.lanWindowOpenUntil", { time: left.time, count: left.minutes })}</span>
              <button type="button" className={link} data-testid="lan-window-close" disabled={locked} onClick={() => onChange(0)}>
                {t("network.lanWindowClose")}
              </button>
            </>
          ) : (
            <>
              <span className="text-muted">{t("network.lanWindowShow")}</span>
              <select
                data-testid="lan-window-minutes"
                className="rounded border border-line bg-transparent px-2 py-1 text-xs text-fg"
                value={minutes}
                disabled={locked}
                onChange={(event) => setMinutes(Number(event.target.value))}
              >
                {LAN_WINDOW_MINUTES.map((value) => (
                  <option key={value} value={value}>{t("network.lanWindowMinutes", { count: value })}</option>
                ))}
              </select>
              <button type="button" className={link} data-testid="lan-window-open-button" disabled={locked} onClick={() => onChange(minutes)}>
                {t("network.lanWindowOpen")}
              </button>
            </>
          )}
        </div>
        <span className="mt-1.5 block text-xs leading-relaxed text-muted" data-testid="lan-window-hint">{t(privateListing ? "network.lanWindowHint" : "network.lanWindowAlreadyListed")}</span>
        {noLanAddress && (
          <span className="mt-1.5 block text-xs leading-relaxed text-amber" data-testid="lan-window-no-address">{t("network.lanNoAddress")}</span>
        )}
      </div>
    </div>
  );
}
