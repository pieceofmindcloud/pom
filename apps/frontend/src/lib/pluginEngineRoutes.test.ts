import { describe, expect, it } from "vitest";
import { engineRouteDetail, engineRoutePath, engineRoutesWiden } from "./pluginEngineRoutes";
import type { EngineRouteSpec } from "./types";

const route = (over: Partial<EngineRouteSpec> = {}): EngineRouteSpec => ({
  path: "decide", max_body_kb: 256, accept: ["application/json"], produce: ["application/json"],
  timeout_s: 60, usage: { unit: "gpu_ms" }, log_input: true, ...over,
});
const t = (key: string, values?: Record<string, string | number>) => `${key}${values ? JSON.stringify(values) : ""}`;

describe("engine routes", () => {
  it("names the public path", () => {
    expect(engineRoutePath("s1s2", route())).toBe("POST /v1/engines/s1s2/decide");
  });

  it("describes what a route takes, returns and keeps", () => {
    const line = engineRouteDetail(route({ usage: { unit: "work", name: "decisions" } }), t);
    expect(line).toContain("decisions");
    expect(line).toContain("plugins.engineRouteInputKept");
  });

  it("widens on a new route, a larger body, another unit or an input no longer kept", () => {
    const installed = { list: [route()] };
    expect(engineRoutesWiden(installed, { list: [route()] })).toBe(false);
    expect(engineRoutesWiden(installed, { list: [route(), route({ path: "readout" })] })).toBe(true);
    expect(engineRoutesWiden(installed, { list: [route({ max_body_kb: 512 })] })).toBe(true);
    expect(engineRoutesWiden(installed, { list: [route({ usage: { unit: "tokens" } })] })).toBe(true);
    expect(engineRoutesWiden({ list: [route({ accept: ["audio/wav"] })] }, { list: [route({ accept: ["audio/wav"], log_input: false })] })).toBe(true);
    expect(engineRoutesWiden(installed, { list: [] })).toBe(false);
  });
});
