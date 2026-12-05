/**
 * The Pieces wallpaper, chosen on Settings > Appearance and kept on the node
 * (`/api/ui/appearance`, `crates/node/src/backend/webui/appearance.rs`), so
 * every browser that opens this machine sees the same desktop: the POM puzzle
 * animation (the default), an Unsplash photo or one of the images added here.
 * The operator's Unsplash Access Key is kept there too. A change made in one
 * page of the panel (the Appearance window) reaches the others (Pieces in the
 * shell) through a `storage` event on `WALLPAPER_REV`.
 */
import { useCallback, useEffect, useState } from "react";
import { api, postRaw, requestBlob } from "./api";
import { storageKey } from "./brand";
import { isDemoUser } from "./session";

export type WallpaperChoice =
  /** A POM animation: the puzzle (no `animation`) or the network at work (`"network"`). */
  | { kind: "default"; animation?: "network" }
  | { kind: "unsplash"; url: string; thumb: string; author: string; authorUrl: string; photoUrl: string }
  | { kind: "own"; id: string }
  /** A random photo of a category, changed on every load (`every_minutes: 0`) or every so many minutes. */
  | { kind: "unsplash_random"; query: string; every_minutes: number };

export interface OwnImage {
  id: string;
  name: string;
  size: number;
  content_type: string;
  added_at: number;
}

export interface AppearanceState {
  wallpaper: WallpaperChoice;
  unsplash_key: string | null;
  images: OwnImage[];
}

const ROUTE = "/api/ui/appearance";
/** Bumped after every change, so the panel's other pages read the node again. */
const WALLPAPER_REV = storageKey("wallpaper.rev");
const CHANGED = "pom-appearance-changed";
/**
 * A demonstration visitor's own wallpaper, kept in this browser only: the
 * visitor switches among what the node already has (the animations, the
 * node's photo, its uploaded images) without changing it for anyone else.
 * The node refuses every appearance write from a visit.
 */
const DEMO_CHOICE = storageKey("wallpaper.demo-choice");

function demoChoice(): WallpaperChoice | null {
  try {
    const saved = localStorage.getItem(DEMO_CHOICE);
    return saved ? (JSON.parse(saved) as WallpaperChoice) : null;
  } catch {
    return null;
  }
}

/** The visitor's choice over the node's state, when it is still available there. */
export function withDemoChoice(state: AppearanceState, choice: WallpaperChoice | null): AppearanceState {
  if (!choice) return state;
  const available =
    choice.kind === "default" ||
    (choice.kind === "own" && state.images.some((image) => image.id === choice.id)) ||
    JSON.stringify(choice) === JSON.stringify(state.wallpaper);
  return available ? { ...state, wallpaper: choice } : state;
}
/** Unsplash asks every app to say where it is used from (`utm_source`). */
export const UNSPLASH_UTM = "?utm_source=pom&utm_medium=referral";

function announce() {
  try {
    localStorage.setItem(WALLPAPER_REV, String(Date.now()));
  } catch {
    // Blocked storage: the other pages see the change on their next load.
  }
  window.dispatchEvent(new Event(CHANGED));
}

export const appearanceApi = {
  get: () => api.get<AppearanceState>(ROUTE),
  async save(update: { wallpaper?: WallpaperChoice; unsplash_key?: string }) {
    if (isDemoUser()) {
      if (update.unsplash_key !== undefined || !update.wallpaper) throw new Error("read-only");
      try {
        localStorage.setItem(DEMO_CHOICE, JSON.stringify(update.wallpaper));
      } catch {
        // Blocked storage: the choice lasts until the page reloads.
      }
      announce();
      return withDemoChoice(await api.get<AppearanceState>(ROUTE), update.wallpaper);
    }
    const state = await api.post<AppearanceState>(ROUTE, update);
    announce();
    return state;
  },
  async addImages(files: File[]): Promise<OwnImage[]> {
    const added: OwnImage[] = [];
    for (const file of files) {
      if (!file.type.startsWith("image/")) continue;
      added.push(await postRaw<OwnImage>(`${ROUTE}/images?name=${encodeURIComponent(file.name)}`, file));
    }
    if (added.length) announce();
    return added;
  },
  async deleteImage(id: string) {
    await api.del(`${ROUTE}/images/${encodeURIComponent(id)}`);
    announce();
  },
  imageBlob: (id: string) => requestBlob(`${ROUTE}/images/${encodeURIComponent(id)}`),
};

/**
 * The node's appearance state, read again whenever any page of the panel
 * changes it. For a demonstration visitor, `state.wallpaper` is their own
 * choice (`DEMO_CHOICE`) and `node` keeps the node's.
 */
export function useAppearance(): { state: AppearanceState | null; node: WallpaperChoice | null; reload: () => void } {
  const [raw, setRaw] = useState<AppearanceState | null>(null);
  const [own, setOwn] = useState<WallpaperChoice | null>(() => (isDemoUser() ? demoChoice() : null));
  const reload = useCallback(() => {
    if (isDemoUser()) setOwn(demoChoice());
    appearanceApi.get().then(setRaw, () => setRaw((current) => current ?? { wallpaper: { kind: "default" }, unsplash_key: null, images: [] }));
  }, []);
  useEffect(() => {
    reload();
    const onStorage = (event: StorageEvent) => (event.key === WALLPAPER_REV || event.key === DEMO_CHOICE) && reload();
    window.addEventListener("storage", onStorage);
    window.addEventListener(CHANGED, reload);
    return () => {
      window.removeEventListener("storage", onStorage);
      window.removeEventListener(CHANGED, reload);
    };
  }, [reload]);
  const state = raw && isDemoUser() ? withDemoChoice(raw, own) : raw;
  return { state, node: raw?.wallpaper ?? null, reload };
}

/** An object URL for one of the node's images, revoked when no longer drawn. */
export function useImageUrl(id: string | null): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    if (!id) {
      setUrl(null);
      return;
    }
    let live = true;
    let made: string | null = null;
    appearanceApi.imageBlob(id).then(
      (blob) => {
        made = URL.createObjectURL(blob);
        if (live) setUrl(made);
        else URL.revokeObjectURL(made);
      },
      () => live && setUrl(null),
    );
    return () => {
      live = false;
      if (made) URL.revokeObjectURL(made);
    };
  }, [id]);
  return url;
}

export interface Wallpaper {
  choice: WallpaperChoice;
  /** The image to draw, or `null` for the default animation. */
  url: string | null;
  /** False until the choice is known and its image has loaded, so nothing older flashes first. */
  ready: boolean;
  /** The Unsplash photo's author, which Unsplash asks to be named. */
  credit: { author: string; photoUrl: string } | null;
}

/** The photo the random wallpaper shows now, kept in this browser with when it was drawn. */
const RANDOM_PICK = storageKey("wallpaper.random");

interface RandomPick {
  query: string;
  at: number;
  choice: Extract<WallpaperChoice, { kind: "unsplash" }>;
}

function readPick(): RandomPick | null {
  try {
    const raw = localStorage.getItem(RANDOM_PICK);
    return raw ? (JSON.parse(raw) as RandomPick) : null;
  } catch {
    return null;
  }
}

/** The random wallpaper's photo: the kept one while it is fresh, else a new one from Unsplash. */
function useRandomPhoto(choice: WallpaperChoice, key: string | null) {
  const random = choice.kind === "unsplash_random" ? choice : null;
  const [pick, setPick] = useState<RandomPick["choice"] | null>(null);
  const [failed, setFailed] = useState(false);
  const query = random?.query ?? "";
  const every = random?.every_minutes ?? 0;
  useEffect(() => {
    if (!random) return;
    let live = true;
    let timer = 0;
    const draw = () => {
      if (!key) return setFailed(true);
      randomUnsplash(query, key).then(
        (photo) => {
          if (!live) return;
          reportUnsplashUse(photo, key);
          const chosen = unsplashChoice(photo) as RandomPick["choice"];
          try {
            localStorage.setItem(RANDOM_PICK, JSON.stringify({ query, at: Date.now(), choice: chosen }));
          } catch {
            // Blocked storage: a new photo on every load.
          }
          setPick(chosen);
        },
        () => live && setFailed(true),
      );
    };
    const kept = readPick();
    const age = kept ? Date.now() - kept.at : Infinity;
    // On every load (0 minutes) the page draws once; otherwise the kept photo
    // stays until its minutes run out, across reloads.
    if (kept && kept.query === query && every > 0 && age < every * 60_000) {
      setPick(kept.choice);
      timer = window.setTimeout(function next() {
        draw();
        timer = window.setInterval(draw, every * 60_000);
      }, every * 60_000 - age);
    } else {
      draw();
      if (every > 0) timer = window.setInterval(draw, every * 60_000);
    }
    return () => {
      live = false;
      window.clearTimeout(timer);
      window.clearInterval(timer);
    };
  }, [random !== null, query, every, key]);
  return { pick: random ? pick : null, failed: random ? failed : false };
}

/** Whether `url` has been fetched and decoded, so it appears whole. */
function useLoaded(url: string | null): boolean {
  const [loaded, setLoaded] = useState<string | null>(null);
  useEffect(() => {
    if (!url) return;
    const img = new Image();
    img.onload = img.onerror = () => setLoaded(url);
    img.src = url;
  }, [url]);
  return url !== null && loaded === url;
}

/** What Pieces draws, and whether it is ready to be shown. */
export function useWallpaper(): Wallpaper {
  const { state } = useAppearance();
  const choice = state?.wallpaper ?? { kind: "default" };
  const ownUrl = useImageUrl(choice.kind === "own" ? choice.id : null);
  const { pick, failed } = useRandomPhoto(choice, state?.unsplash_key ?? null);
  const photo = choice.kind === "unsplash" ? choice : pick;
  const url = photo ? photo.url : choice.kind === "own" ? ownUrl : null;
  const loaded = useLoaded(url);
  const settled = state !== null && (choice.kind === "default" || loaded || failed);
  return { choice, url: failed ? null : url, ready: settled, credit: photo ? { author: photo.author, photoUrl: photo.photoUrl } : null };
}

// ── Unsplash ────────────────────────────────────────────────────────────────

/** The categories offered, each an Unsplash search. */
export const UNSPLASH_CATEGORIES = ["nature", "space", "mountains", "ocean", "city", "abstract", "forest", "minimal"] as const;

export interface UnsplashPhoto {
  id: string;
  urls: { full: string; regular: string; small: string };
  user: { name: string; links: { html: string } };
  links: { html: string; download_location: string };
}

/** A page of landscape photos for `query`, from the Unsplash API with the operator's key. */
export async function searchUnsplash(query: string, key: string, page = 1): Promise<UnsplashPhoto[]> {
  const url = `https://api.unsplash.com/search/photos?query=${encodeURIComponent(query)}&orientation=landscape&per_page=18&page=${page}`;
  const response = await fetch(url, { headers: { Authorization: `Client-ID ${key}`, "Accept-Version": "v1" } });
  if (!response.ok) throw new Error(response.status === 401 ? "unsplash_key" : `unsplash_${response.status}`);
  const body = (await response.json()) as { results: UnsplashPhoto[] };
  return body.results ?? [];
}

/** One random landscape photo for `query`. */
export async function randomUnsplash(query: string, key: string): Promise<UnsplashPhoto> {
  const url = `https://api.unsplash.com/photos/random?query=${encodeURIComponent(query)}&orientation=landscape`;
  const response = await fetch(url, { headers: { Authorization: `Client-ID ${key}`, "Accept-Version": "v1" } });
  if (!response.ok) throw new Error(`unsplash_${response.status}`);
  return (await response.json()) as UnsplashPhoto;
}

/** Unsplash's guidelines: tell it when a photo is used. Best effort. */
export function reportUnsplashUse(photo: UnsplashPhoto, key: string) {
  void fetch(photo.links.download_location, { headers: { Authorization: `Client-ID ${key}` } }).catch(() => undefined);
}

export function unsplashChoice(photo: UnsplashPhoto): WallpaperChoice {
  return {
    kind: "unsplash",
    url: `${photo.urls.full}&w=2560&q=80&fit=max`,
    thumb: photo.urls.small,
    author: photo.user.name,
    authorUrl: `${photo.user.links.html}${UNSPLASH_UTM}`,
    photoUrl: `${photo.links.html}${UNSPLASH_UTM}`,
  };
}
