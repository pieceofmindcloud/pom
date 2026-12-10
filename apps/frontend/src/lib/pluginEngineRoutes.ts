/**
 * The `engine_routes` section of a plugin's release manifest as the Plugins
 * screen shows it (`enterprise_protocol::engine_routes` in the node): the
 * public routes an inference engine plugin registers, shown before install.
 */
import type { EngineRouteSpec, EngineRoutes } from "./types";

type Translate = (key: string, values?: Record<string, string | number>) => string;

/** The public path of a route. */
export function engineRoutePath(code: string, route: EngineRouteSpec): string {
  return `POST /v1/engines/${code}/${route.path}`;
}

/** How a route is metered, in words. */
export function engineRouteUnit(route: EngineRouteSpec, t: Translate): string {
  if (route.usage.unit === "tokens") return t("plugins.engineRouteUnitTokens");
  if (route.usage.unit === "work") return t("plugins.engineRouteUnitWork", { name: route.usage.name ?? "" });
  return t("plugins.engineRouteUnitGpu");
}

/** One line per route: what it takes and returns, how it is metered, whether its input is kept. */
export function engineRouteDetail(route: EngineRouteSpec, t: Translate): string {
  return t("plugins.engineRouteDetail", {
    accept: route.accept.join(", "),
    produce: route.produce.join(", "),
    size: route.max_body_kb,
    unit: engineRouteUnit(route, t),
    input: t(route.log_input ? "plugins.engineRouteInputKept" : "plugins.engineRouteInputHashed"),
  });
}

/**
 * Whether the next release's routes ask for more than the installed ones: a
 * new route, a larger body, a changed unit, or an input that stops being kept.
 */
export function engineRoutesWiden(installed: EngineRoutes | null | undefined, next: EngineRoutes | null | undefined): boolean {
  const before = installed?.list ?? [];
  return (next?.list ?? []).some((route) => {
    const old = before.find((known) => known.path === route.path);
    if (!old) return true;
    return route.max_body_kb > old.max_body_kb
      || route.usage.unit !== old.usage.unit
      || (route.usage.name ?? null) !== (old.usage.name ?? null)
      || (!route.log_input && old.log_input)
      || route.accept.some((media) => !old.accept.includes(media));
  });
}
