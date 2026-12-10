/**
 * Which route each profile sees.
 *
 * A single table, and the menu and the router read the same one. Enterprise product routes
 * are the discovery exception: they stay open so that the menu can
 * present the feature even before activation. The data blocking happens
 * in the backend and the App shows the purchase state when the entitlement is missing.
 *
 * **Scope:** this is presentation, not authorization - see the header of
 * `profile.tsx`. Blocking here prevents the interface from offering work that
 * does not belong to that profile. Authorization of the administrative surface is done
 * on the server with the access token; the connection key is a separate credential
 * for the nodes and the pipeline.
 *
 * A route that does not appear in `RESTRICTED` is free for every profile, except
 * `infer`, which has an explicit reduced view below. The default is
 * permissive on purpose: the restriction is the exception that someone wrote
 * deliberately, and a new screen does not stop opening because it was forgotten
 * in a list.
 */
import type { Profile } from "./profile";
import { pluginRouteProfiles } from "./pluginUi";
import { DEMO_USER_ROUTES, isDemoUser, isUserSession, sessionInfo, USER_ROUTES } from "./session";

/**
 * Route prefix -> profiles that get in.
 *
 * The key matches by segment prefix, so a future child of `/logs`
 * remains protected, and `/deploy` **does not** cover `/deployx`.
 */
const RESTRICTED: Readonly<Record<string, readonly Profile[]>> = {
  "/deploy": ["admin"],
  // The network's process log is the admins'; engine and service logs are
  // every machine's that holds models (`lib/logsHub.ts`).
  "/logs/console": ["admin"],
  "/logs/source": ["admin", "worker"],
  "/deployments": ["admin"],
  "/config/administration": ["admin", "worker"],
  "/config/network/participants": ["admin", "worker"],
  // The cluster's connection key is the operator's credential: only the
  // admin sees it.
  "/config/keys/connection": ["admin"],
  // Charging visitors is the principal's; the server enforces it.
  "/config/payments": ["admin"],
  // A visitor's own credit on the network it visits.
  "/config/credit": ["visitor"],
  // A signed-in person's own keys: no node profile opens it, only that
  // person's session (`canAccessRoute`).
  "/config/my-keys": [],
};

/**
 * Local view of infer. The network route stays visible so that the node can
 * ask to join the processing, but the backend returns only data from this
 * machine.
 */
const INFER_ROUTES = [
  "/public-networks",
  "/chat",
  // Shown only when the network opens its Chat to visitors (`nav.ts`).
  "/network-chat",
  "/documentation",
  "/config/keys/api",
  // Plugins are local to each machine: an inference node browses the
  // catalog and installs plugins on itself, and their menus join the list
  // below its conversations.
  "/plugins",
  // Plugins are local to every machine, and so is their desktop.
  "/pieces",
  "/config/network",
  "/config/my-machine",
  // Its own provider keys: every machine's operator has them.
  "/config/providers",
  // Its own remote MCP servers: every machine's operator has them.
  "/config/mcp-servers",
  // Its own token usage and budget: every profile that runs inference has one.
  "/config/usage",
  "/config/budget",
  // A visitor's credit on the network it visits.
  "/config/credit",
  "/config/sharing",
  "/config/preferences",
  // The Pieces wallpaper is this browser's.
  "/config/appearance",
  // The panel password belongs to every profile's own machine.
  "/config/password",
  // Anchoring trust precedes authority and is not the privilege of any
  // profile: an `infer` also receives the admin's anchor. The lock on this screen belongs
  // to the server (loopback, node yet to be anchored, fingerprint checked).
  "/config/trust",
] as const;

const INFER_DENIED_ROUTES = [
  "/config/network/participants",
  "/config/preferences/admin",
  // Deployment logs are the network's operation, not an inference node's:
  // hidden even where a plugin claims the route.
  "/deployments",
] as const;

/** `/deployx` is not under `/deploy`. */
function isUnder(path: string, prefix: string): boolean {
  const pathname = path.split(/[?#]/, 1)[0];
  return pathname === prefix || pathname.startsWith(prefix + "/");
}

export function isEnterprisePath(path: string): boolean {
  // The Logs screen's own tabs (cluster console, engine and service logs)
  // are the POM's, not a plugin surface (`lib/logsHub.ts`).
  if (isUnder(path, "/logs/console") || isUnder(path, "/logs/source")) return false;
  return isUnder(path, "/logs") || isUnder(path, "/statistics");
}

/** The profiles that get into this route, or `null` when it is free. */
export function routeProfiles(path: string): readonly Profile[] | null {
  // The most specific key wins for any future route exception.
  let best: { prefix: string; profiles: readonly Profile[] } | null = null;
  for (const [prefix, profiles] of Object.entries(RESTRICTED)) {
    if (!isUnder(path, prefix)) continue;
    if (!best || prefix.length > best.prefix.length) best = { prefix, profiles };
  }
  return best?.profiles ?? null;
}

/** Whether this profile can open this route, including Enterprise surfaces. */
export function canAccessRoute(path: string, profile: Profile): boolean {
  // A person signed in through a provider sees the user surface only. The
  // node lists to them only the plugins that offer sign-in.
  if (isUserSession()) {
    if (isUnder(path, "/config/my-keys")) return sessionInfo()?.can_mint_keys === true;
    // Their own provider keys; never on a demonstration node.
    if (isUnder(path, "/config/providers")) return sessionInfo()?.demo_mode !== true;
    if (pluginRouteProfiles(path)) return true;
    if (isDemoUser()) {
      const pathname = path.split(/[?#]/, 1)[0];
      if (DEMO_USER_ROUTES.includes(pathname as (typeof DEMO_USER_ROUTES)[number])) return true;
    }
    return USER_ROUTES.some((prefix) => (prefix === "/" ? path.split(/[?#]/, 1)[0] === "/" : isUnder(path, prefix)));
  }
  // Plugin UIs are local to this node and open to every profile.
  // The explicit blocks on native `infer` surfaces still apply.
  if (profile === "visitor" && INFER_DENIED_ROUTES.some((prefix) => isUnder(path, prefix))) return false;
  // The Logs screen's own tabs are native even under a plugin's `/logs`
  // claim, which matches them by prefix (`lib/logsHub.ts`).
  const logsHub = isUnder(path, "/logs/console") || isUnder(path, "/logs/source");
  // `/logs` itself opens for every admin and worker: the plugin's Request
  // logs for the profiles it serves, the POM's tabs for the rest.
  const logsEntry = path.split(/[?#]/, 1)[0] === "/logs" && (profile === "admin" || profile === "worker");
  if (logsEntry) return true;
  const pluginProfiles = logsHub ? null : pluginRouteProfiles(path);
  if (pluginProfiles) return pluginProfiles.includes(profile);
  // Request logs and statistics: a visitor sees the requests that entered
  // through its own node once a plugin serves them, but gets no advertising
  // fallback before that.
  if (isEnterprisePath(path)) return profile !== "visitor";
  if (profile === "visitor") {
    // The Dashboard, exact: the deployments the admin opens to visitors, and
    // their machines by name (need-to-know workers, `network_view`).
    if (path.split(/[?#]/, 1)[0] === "/") return true;
    return INFER_ROUTES.some((prefix) => isUnder(path, prefix));
  }
  const allowed = routeProfiles(path);
  return allowed === null || allowed.includes(profile);
}

/** Enterprise surfaces are intentionally discoverable before activation. */
export function canAccessEnterprise(path: string, _active: boolean): boolean {
  return isEnterprisePath(path);
}

/**
 * The home screen of each profile.
 *
 * The `/` is the Dashboard, which `infer` does not open. Without this, an inference node
 * opens the interface straight on the refusal screen - a dead end, on top of
 * telling you to switch profile, something that no longer exists. It stays here, beside
 * the route table, so as not to become a second list.
 */
export function homeRoute(profile: Profile): string {
  // A demonstration visit opens on Pieces, the desktop, with the Chat in a
  // window over it (`components/pieces/DemoChatWindow.tsx`).
  if (isDemoUser()) return "/pieces";
  // A visitor opens the Dashboard from the menu, but comes to use the models.
  if (profile === "visitor") return "/chat";
  return canAccessRoute("/", profile) ? "/" : "/chat";
}

/**
 * Whether this profile sees the machine-by-machine detail of the Dashboard.
 *
 * The Dashboard has two views of the same cluster: the **Flow**, which is the drawing of the
 * network, and the **Details**, which are the cards with each machine's internal
 * state - runtime, memory, layer range, and the buttons to release a slice,
 * remove from the pipeline and leave the network. The same card opens through the Flow, by clicking
 * on a machine. That is cluster operation, not the node's own: outside `admin`
 * only one view remains, and where there is only one view there is nothing to choose - the selector
 * does not appear either.
 *
 * It stays beside the route table because it is the same question ("what does this profile
 * see"), and because the Dashboard and the canvas must answer the same: hiding the
 * selector and still opening the card by click would be the same screen in two
 * different states.
 */
export function canSeePeerDetails(profile: Profile): boolean {
  return profile === "admin";
}
