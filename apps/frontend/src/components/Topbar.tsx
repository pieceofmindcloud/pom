import { splitVisitors } from "../lib/visitors";
import clsx from "clsx";
import { AnimatePresence, motion } from "framer-motion";
import {
  Globe2,
  Info,
  Menu,
  Server,
  ShieldCheck,
  X,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Link } from "react-router-dom";
import { isServing } from "../lib/format";
import { useCluster, useNode } from "../lib/queries";
import { useProfile } from "../lib/profile";
import { useI18n } from "../i18n/provider";
import { ConnectionBadge } from "./ConnectionStatus";
import { NatBadge } from "./NatBadge";
import { useWindows } from "./pieces/windows";
import { SystemAppIcon, systemApps, useMenuSections } from "./pieces/systemApps";
import { NotificationCenter } from "./pieces/NotificationCenter";
import { NetworksMenu } from "./pieces/NetworksMenu";
import { DemoClock } from "./DemoMode";
import { ShellToolbarSlot } from "./ShellSlots";
import { SidebarContent } from "./Sidebar";
import { Badge, Dot, Skeleton } from "./ui";
import { PomMenu } from "./pieces/PomMenu";
import { TopbarWindowControls } from "./pieces/TopbarWindowControls";
import { DesktopModeButton } from "./pieces/DesktopModeButton";
import { OpenNativeChatWindowButton, QuitNativeAppButton } from "./OpenNativeChatWindowButton";
export { TlsChip } from "./TlsIndicator";

/** What this node is and whether the pipeline is closed: a line of badges. */
function NodeChipItems() {
  const windows = useWindows();
  // The network name opens POM Cloud, the networks this machine is in and can join.
  const cloudApp = systemApps(useMenuSections()).find((app) => app.key === "public-networks") ?? null;
  const { t } = useI18n();
  const node = useNode();
  const cluster = useCluster();
  const { profile } = useProfile();

  if (node.isLoading) return <Skeleton className="h-5 w-56" />;
  if (node.isError)
    return (
      <Badge tone="rose">
        <Dot tone="rose" /> {t("topbar.nodeUnreachable")}
      </Badge>
    );

  const n = node.data!;
  // The network's machines are its members; visitors are counted apart.
  const c = cluster.data ? splitVisitors(cluster.data).members : undefined;
  const visitors = cluster.data ? splitVisitors(cluster.data).visitors.length : 0;
  const serving = isServing(n.status.state);
  const complete = c?.complete ?? false;
  // A machine alone in the network named after it: the network badge already
  // says it all, so neither its name again nor "1 node" is drawn.
  const alone =
    Boolean(n.network_name) &&
    n.network_name.trim() === (n.hostname ?? "").trim() &&
    (c?.peers.length ?? 0) <= 1;

  return (
    <>
      {/* Which network this machine is in, on every screen: a node starts in
          a network of its own and may later join someone else's, and nothing
          else on the page says which one it is looking at. */}
      {n.network_name && (
        <Link
          to="/public-networks"
          onClick={(event) => {
            // POM Cloud, in a window outside full screen mode.
            if (!windows || windows.mode === "full" || !cloudApp) return;
            event.preventDefault();
            windows.open({ key: `system:${cloudApp.key}`, title: t(cloudApp.labelKey), path: cloudApp.to, icon: <SystemAppIcon app={cloudApp} /> });
          }}
          data-testid="topbar-network"
          title={t("topbar.network", { name: n.network_name })}
          aria-label={t("topbar.network", { name: n.network_name })}
          className="min-w-0 shrink rounded-full focus-visible:outline-offset-2"
        >
          <Badge tone="iris" className="max-w-[14rem]">
            <Globe2 className="h-3 w-3 shrink-0" aria-hidden="true" />
            <span className="truncate">{n.network_name}</span>
          </Badge>
        </Link>
      )}
      {/* Still on its way into that network: why there is nothing to show yet. */}
      <ConnectionBadge className="min-w-0 shrink" />
      {!alone && (
        <Badge tone={serving ? "aqua" : "neutral"} data-testid="topbar-machine">
          <Dot tone={serving ? "aqua" : "neutral"} pulse={serving} />
          <span className="truncate">{n.hostname}</span>
        </Badge>
      )}
      <NatBadge />
      {/* The machine count is the network's operator
          summary. A visitor is not shown a network: admin-hub routing keeps it
          on the admin entry nodes and itself, so this count says something the
          visitor neither sees nor acts on - "1 node" reads as a network of one.
          What a member of any profile needs is the `ConnectionBadge` above. */}
      {profile !== "visitor" && !alone && c && c.peers.length > 0 && (
        <Badge tone={complete ? "aqua" : "amber"}>
          {t("topbar.nodeCount", { count: c.peers.length })}
        </Badge>
      )}
      {profile !== "visitor" && visitors > 0 && (
        <Badge tone="neutral" data-testid="topbar-visitors">
          {t("topbar.visitorCount", { count: visitors })}
        </Badge>
      )}
    </>
  );
}

/** The badges in a line, from `md` up. */
function NodeChip() {
  return (
    <div className="hidden min-w-0 items-center gap-2 md:flex">
      <NodeChipItems />
    </div>
  );
}

/**
 * Below `md` (a phone, the macOS menu-bar panel) the same badges fold into one
 * icon that opens them in a popover like the bell's, so the bar keeps room
 * for its actions.
 */
function NodeChipButton() {
  const { t } = useI18n();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onClick = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", onClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onClick);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  return (
    <div className="relative md:hidden" ref={ref}>
      <button
        onClick={() => setOpen((o) => !o)}
        data-testid="topbar-details"
        title={t("topbar.details")}
        aria-label={t("topbar.details")}
        aria-expanded={open}
        className={clsx(
          "flex h-6 w-7 items-center justify-center rounded-md transition-colors duration-150",
          open ? "bg-fg/15 text-fg" : "text-fg/85 hover:bg-fg/10 hover:text-fg",
        )}
      >
        <Info className="h-[15px] w-[15px]" />
      </button>
      <AnimatePresence>
        {open && (
          <motion.div
            initial={{ opacity: 0, y: -6, scale: 0.98 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: -6, scale: 0.98 }}
            transition={{ duration: 0.16, ease: [0.22, 1, 0.36, 1] }}
            data-testid="topbar-details-popover"
            className="absolute left-0 top-8 z-50 w-[min(18rem,calc(100vw-2rem))] origin-top-left overflow-hidden rounded-xl border border-line bg-surface shadow-lift"
          >
            <div className="border-b border-line px-4 py-3 font-display text-sm font-semibold text-fg">{t("topbar.details")}</div>
            <div className="flex flex-col items-start gap-2 px-4 py-3 [&>*]:max-w-full">
              <NodeChipItems />
              <ProfileBadge />
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

/** The persisted profile, for an admin or a worker; a visitor's needs no label. */
/** This machine's role as a glyph; its name shows on hover, like a menu bar icon's tooltip. */
const PROFILE_ICONS = { admin: ShieldCheck, worker: Server } as const;

function ProfileBadge() {
  const { profile } = useProfile();
  const { t } = useI18n();
  if (profile === "visitor") return null;
  const Icon = PROFILE_ICONS[profile as keyof typeof PROFILE_ICONS] ?? ShieldCheck;
  const label = t(`profile.${profile}`);

  return (
    <span
      data-testid="node-profile"
      tabIndex={0}
      aria-label={label}
      className="group relative flex h-6 w-7 items-center justify-center rounded-md text-fg/85 outline-none hover:bg-fg/10 hover:text-fg focus-visible:bg-fg/10"
    >
      <Icon className="h-[15px] w-[15px]" aria-hidden="true" />
      <span
        role="tooltip"
        className="pointer-events-none absolute right-0 top-full z-50 mt-1.5 whitespace-nowrap rounded-md border border-white/10 bg-black/75 px-2 py-0.5 text-xs font-medium text-white opacity-0 shadow-lg backdrop-blur-md transition-opacity duration-150 group-hover:opacity-100 group-focus-visible:opacity-100"
      >
        {label}
      </span>
    </span>
  );
}

export function Topbar() {
  const { t } = useI18n();
  const [drawer, setDrawer] = useState(false);

  return (
    <>
      {/* Like the macOS menu bar: a thin translucent strip over the top of the
          content column (absolute; the content scrolls under it), its badges
          drawn as plain text and its buttons as bare glyphs. */}
      <header
        data-menubar
        className={clsx(
          "absolute inset-x-0 top-0 z-40 flex h-8 shrink-0 items-center gap-2 border-b border-fg/5 bg-surface/40 px-3 text-[0.8rem] shadow-[0_1px_12px_rgb(0_0_0/0.12)] backdrop-blur-2xl backdrop-saturate-150 sm:px-4",
          "[&_[data-badge]]:gap-1 [&_[data-badge]]:rounded [&_[data-badge]]:border-transparent [&_[data-badge]]:bg-transparent [&_[data-badge]]:px-1.5 [&_[data-badge]]:py-0 [&_[data-badge]]:text-[0.78rem] [&_[data-badge]]:!text-fg/90",
        )}
      >
        <button
          onClick={() => setDrawer(true)}
          aria-label={t("topbar.openMenu")}
          className="flex h-6 w-7 items-center justify-center rounded-md text-fg/85 transition-colors hover:bg-fg/10 hover:text-fg lg:hidden"
        >
          <Menu className="h-[15px] w-[15px]" />
        </button>

        {/* The POM menu, like the Apple menu: a desktop's way to Pieces, Plugins,
            Settings, Documentation and About now that it has no Sidebar. */}
        <span className="hidden lg:contents">
          <PomMenu />
          {/* Full screen chosen from a window: its pieces, to go back to windows. */}
          <TopbarWindowControls />
        </span>
        <NodeChipButton />
        <div className="min-w-0 flex-1 overflow-hidden">
          <NodeChip />
        </div>

        <div className="flex shrink-0 items-center gap-0.5">
          <OpenNativeChatWindowButton />
          <span className="hidden md:contents">
            <ProfileBadge />
          </span>
          <DemoClock />
          {/* On a phone they stay at the foot of the Sidebar's drawer. */}
          <span className="hidden lg:contents">
            <DesktopModeButton />
          </span>
          <NetworksMenu />
          {/* A plugin's control beside the date and time (`shell.toolbar`). */}
          <ShellToolbarSlot />
          {/* The Notification Center, opened by the date and time (only the
              time on a phone), on every screen size: it holds the usage and
              the bell's activity that a phone used to show as two icons. */}
          <NotificationCenter />
          <QuitNativeAppButton />
        </div>
      </header>

      {/* Menu on narrow screens. The sidebar is the same component. */}
      {drawer && (
        <div className="fixed inset-0 z-50 lg:hidden">
            <div
              className="absolute inset-0 bg-black/55 backdrop-blur-[2px]"
              onClick={() => setDrawer(false)}
            />
            <motion.div
              initial={{ x: -280 }}
              animate={{ x: 0 }}
              exit={{ x: -280 }}
              transition={{ duration: 0.24, ease: [0.22, 1, 0.36, 1] }}
              className="relative flex h-full w-[268px] flex-col border-r border-line bg-surface"
            >
              <button
                onClick={() => setDrawer(false)}
                aria-label={t("topbar.closeMenu")}
                className="absolute right-3 top-5 flex h-8 w-8 items-center justify-center rounded-lg text-faint transition-colors hover:text-fg"
              >
                <X className="h-4 w-4" />
              </button>
              <SidebarContent onNavigate={() => setDrawer(false)} />
            </motion.div>
        </div>
      )}
    </>
  );
}
