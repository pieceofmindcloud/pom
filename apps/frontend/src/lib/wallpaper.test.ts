// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";

const get = vi.fn();
const post = vi.fn();
vi.mock("./api", () => ({ api: { get: (...a: unknown[]) => get(...a), post: (...a: unknown[]) => post(...a), del: vi.fn() }, postRaw: vi.fn(), requestBlob: vi.fn() }));

import * as session from "./session";
import { appearanceApi, withDemoChoice, type AppearanceState } from "./wallpaper";

const node: AppearanceState = { wallpaper: { kind: "default" }, unsplash_key: null, images: [{ id: "img1", name: "sky.png" } as never] };

afterEach(() => {
  session.setSessionInfo(null);
  localStorage.clear();
  vi.clearAllMocks();
});

describe("a demonstration visitor's wallpaper", () => {
  it("applies the visitor's choice only when the node still has it", () => {
    expect(withDemoChoice(node, { kind: "own", id: "img1" }).wallpaper).toEqual({ kind: "own", id: "img1" });
    expect(withDemoChoice(node, { kind: "own", id: "gone" }).wallpaper).toEqual({ kind: "default" });
    expect(withDemoChoice(node, { kind: "default", animation: "network" }).wallpaper).toEqual({ kind: "default", animation: "network" });
  });

  it("keeps the choice in this browser and never posts it to the node", async () => {
    session.setSessionInfo({ kind: "user", demo_mode: true, can_mint_keys: false } as never);
    get.mockResolvedValue(node);
    const state = await appearanceApi.save({ wallpaper: { kind: "own", id: "img1" } });
    expect(post).not.toHaveBeenCalled();
    expect(state.wallpaper).toEqual({ kind: "own", id: "img1" });
    await expect(appearanceApi.save({ unsplash_key: "k" })).rejects.toThrow();
  });

  it("posts the operator's choice to the node", async () => {
    post.mockResolvedValue(node);
    await appearanceApi.save({ wallpaper: { kind: "default" } });
    expect(post).toHaveBeenCalledWith("/api/ui/appearance", { wallpaper: { kind: "default" } });
  });
});
