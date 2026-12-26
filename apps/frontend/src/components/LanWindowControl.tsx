/**
 * The pairing window of a private network: "Show on this LAN for N minutes"
 * lists the network on the local network like a hidden one until the window
 * closes by itself (`POST /api/ui/network/lan-window`, the principal's).
 * Drawn inside the Private choice of Network settings (`DiscoveryChoices`
 * `extra`), only while the saved listing is private: a hidden or public
 * network is listed anyway. The caller draws the frame.
 */
import { Timer } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { useInvalidate } from "../lib/queries";
import { useToast } from "../lib/toast";
import { LAN_WINDOW_MINUTES } from "../lib/types";

type Translate = (key: string, values?: Record<string, string | number>) => string;

/** The time a pairing window closes, and the whole minutes left, at `now` (ms). */
export function lanWindowLeft(until: number | null | undefined, now: number): { time: string; minutes: number } | null {
  if (!until || until * 1000 <= now) return null;
  const time = new Date(until * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return { time, minutes: Math.max(1, Math.ceil((until * 1000 - now) / 60000)) };
}

export function LanWindowControl({ until, t }: { until: number | null | undefined; t: Translate }) {
  const toast = useToast();
  const invalidate = useInvalidate();
  const [minutes, setMinutes] = useState(10);
  const [busy, setBusy] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const [savedUntil, setSavedUntil] = useState(until ?? null);
  useEffect(() => setSavedUntil(until ?? null), [until]);
  const left = lanWindowLeft(savedUntil, now);
  useEffect(() => {
    if (!left) return;
    const timer = window.setInterval(() => setNow(Date.now()), 15000);
    return () => window.clearInterval(timer);
  }, [left]);

  async function post(next: number) {
    setBusy(true);
    try {
      const answer = await api.post<{ lan_window_until: number | null }>("/api/ui/network/lan-window", { minutes: next });
      setSavedUntil(answer.lan_window_until ?? null);
      setNow(Date.now());
      toast.success(t(next > 0 ? "network.lanWindowOpened" : "network.lanWindowClosed"));
      invalidate();
    } catch (error) {
      toast.fromError(t("network.lanWindowFailed"), error);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-wrap items-center gap-2 py-2.5 pl-11 pr-3 text-xs" data-testid="lan-window">
      <Timer className="h-3.5 w-3.5 shrink-0 text-faint" />
      {left ? (
        <>
          <span className="text-fg" data-testid="lan-window-open">{t("network.lanWindowOpenUntil", { time: left.time, count: left.minutes })}</span>
          <button type="button" className="font-medium text-iris hover:underline disabled:opacity-60" data-testid="lan-window-close" disabled={busy} onClick={() => void post(0)}>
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
            disabled={busy}
            onChange={(event) => setMinutes(Number(event.target.value))}
          >
            {LAN_WINDOW_MINUTES.map((value) => (
              <option key={value} value={value}>{t("network.lanWindowMinutes", { count: value })}</option>
            ))}
          </select>
          <button type="button" className="font-medium text-iris hover:underline disabled:opacity-60" data-testid="lan-window-open-button" disabled={busy} onClick={() => void post(minutes)}>
            {t("network.lanWindowOpen")}
          </button>
        </>
      )}
      <span className="basis-full text-faint">{t("network.lanWindowHint")}</span>
    </div>
  );
}
