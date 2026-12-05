// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { Appearance } from "./Appearance";

const mocks = vi.hoisted(() => ({
  state: { wallpaper: { kind: "default" }, unsplash_key: null as string | null, images: [] as { id: string; name: string }[] },
  save: vi.fn(),
  addImages: vi.fn(),
  deleteImage: vi.fn(),
}));

vi.mock("../components/pieces/systemApps", () => ({ systemApps: () => [], useMenuSections: () => [], SystemAppIcon: () => null }));
vi.mock("../lib/toast", () => ({ useToast: () => ({ fromError: vi.fn() }) }));
vi.mock("../lib/wallpaper", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/wallpaper")>()),
  useAppearance: () => ({ state: mocks.state, reload: () => undefined }),
  useImageUrl: () => null,
  appearanceApi: { save: mocks.save, addImages: mocks.addImages, deleteImage: mocks.deleteImage },
}));

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const mount = () => render(<LocaleProvider initialLocale="en"><Appearance /></LocaleProvider>);

describe("Appearance", () => {
  it("saves the chosen wallpaper and the images added on the node", async () => {
    mocks.save.mockResolvedValue(mocks.state);
    mocks.addImages.mockResolvedValue([{ id: "a".repeat(24), name: "sky.png" }]);
    mount();
    expect(screen.getByRole("button", { name: "The POM puzzle animation" }).getAttribute("aria-pressed")).toBe("true");
    const file = new File([new Uint8Array([1])], "sky.png", { type: "image/png" });
    fireEvent.change(screen.getByTestId("wallpaper-file"), { target: { files: [file] } });
    await waitFor(() => expect(mocks.save).toHaveBeenCalledWith({ wallpaper: { kind: "own", id: "a".repeat(24) } }));
    expect(mocks.addImages).toHaveBeenCalledWith([file]);
  });

  it("asks for an Unsplash key before it can search, and keeps it on the node", async () => {
    mocks.save.mockResolvedValue(mocks.state);
    mount();
    fireEvent.change(screen.getByLabelText("Unsplash Access Key"), { target: { value: " abc " } });
    fireEvent.click(screen.getByRole("button", { name: /Use this key/ }));
    await waitFor(() => expect(mocks.save).toHaveBeenCalledWith({ unsplash_key: "abc" }));
  });

  it("lets a demonstration visitor switch wallpapers but never upload or set a key", async () => {
    const session = await import("../lib/session");
    session.setSessionInfo({ kind: "user", demo_mode: true, can_mint_keys: false } as never);
    mocks.save.mockResolvedValue(mocks.state);
    try {
      mount();
      fireEvent.click(screen.getByRole("button", { name: "The POM network at work" }));
      expect(mocks.save).toHaveBeenCalledWith({ wallpaper: { kind: "default", animation: "network" } });
      expect((screen.getByRole("button", { name: /Add images/i }) as HTMLButtonElement).disabled).toBe(true);
      expect(screen.queryByLabelText("Unsplash Access Key")).toBeNull();
      expect(screen.getByTestId("appearance-dock")).toBeTruthy();
    } finally {
      session.setSessionInfo(null);
    }
  });
});
