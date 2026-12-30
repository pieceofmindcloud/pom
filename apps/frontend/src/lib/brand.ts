/**
 * The product identity, on the screen side.
 *
 * Same source as the binary: `brand.json` at the repository root, copied in by
 * `scripts/build-brand.mjs` before every dev/build/test run. Nothing here is
 * typed by hand, so the screen and the node can never disagree about what the
 * product is called.
 *
 * `storageKey` is here and not next to each caller because every persisted key
 * carries the product name (`pom.theme`, `pom.locale`, ...). Deriving them from
 * the slug is what makes a rename one edit instead of a hunt - and it is also
 * why a rename logs everyone out of their local preferences, which is the
 * intended, honest consequence: they are a different product's keys now.
 */
import manifest from "../brand/brand.json";

export type Brand = {
  name: string;
  tagline: string;
  description: string;
  slug: string;
  /** Lockup per theme: `logo.light` in the light theme, `logo.dark` in the dark one. */
  logo: Record<"light" | "dark", string>;
  mark: string | null;
  /** The macOS menu bar glyph (a template image), for the top bar's menu. */
  menubar?: string | null;
  icon: string | null;
  favicon: string | null;
  icons: Record<string, string>;
  /** Flag per locale, for the language selector. */
  flags: Record<string, string>;
};

/** The product's own identity, never changed at run time. */
const PRODUCT: Brand = manifest as Brand;

/**
 * The identity the screens draw: the product's, or the operator's branding
 * (`applyBranding`). A mutable copy read at render time, so applying a
 * branding before the first render (`main.tsx`) is all it takes. `slug` never
 * changes: it names the browser's saved preferences.
 */
export const brand: Brand = { ...PRODUCT, logo: { ...PRODUCT.logo }, icons: { ...PRODUCT.icons } };

/** `localStorage` key for this product: `storageKey("theme")` -> `pom.theme`. */
export function storageKey(name: string): string {
  return `${brand.slug}.${name}`;
}

// -- Branding (Business Pack) ------------------------------------------------

/**
 * The panel's branding as the node serves it (`GET /api/public/branding`,
 * `crates/node/src/backend/webui/branding.rs`): an operator's own name,
 * tagline and images, only while the Business Pack (the logs plugin) is
 * licensed on that node. The editor is the logs plugin's Branding screen.
 */
export type BrandingImageSlot = "logo_light" | "logo_dark" | "mark";
export interface BrandingView {
  custom: boolean;
  name?: string | null;
  tagline?: string | null;
  images?: Partial<Record<BrandingImageSlot, string>>;
}

export const BRANDING_PATH = "/api/public/branding";
const BRANDING_CACHE = storageKey("branding");

let current: BrandingView = { custom: false };

/** Whether an operator's branding is on screen. */
export function isBranded(): boolean {
  return current.custom;
}

/** The product's own name, for text that must keep naming it. */
export function productName(): string {
  return PRODUCT.name;
}

/** The tagline as the sign-in screens print it, in capitals. */
export function brandSubtitle(): string {
  return brand.tagline.toUpperCase();
}

/**
 * The branded art for a large spot (the Chat's opening screen, the sign-in
 * screens, the puzzle): the logo for the theme, else the mark. `null` while
 * the product's own art is the one to draw.
 */
export function brandArt(theme: "light" | "dark"): string | null {
  const images = current.custom ? current.images ?? {} : {};
  const logo = theme === "dark" ? images.logo_dark ?? images.logo_light : images.logo_light ?? images.logo_dark;
  return logo ?? images.mark ?? null;
}

/** The branded square mark, or `null` for the product's. */
export function brandMarkImage(): string | null {
  return current.custom ? current.images?.mark ?? null : null;
}

function sameBranding(a: BrandingView | null, b: BrandingView | null): boolean {
  return JSON.stringify(a ?? { custom: false }) === JSON.stringify(b ?? { custom: false });
}

function setLink(rel: string, href: string | null, type?: string) {
  if (typeof document === "undefined" || !href) return;
  for (const link of Array.from(document.querySelectorAll<HTMLLinkElement>(`link[rel="${rel}"]`))) {
    link.href = href;
    if (type) link.type = type;
    else link.removeAttribute("type");
  }
}

/** Puts a branding (or the product, for `null` / `custom: false`) on screen. */
export function applyBranding(view: BrandingView | null) {
  current = view?.custom ? view : { custom: false };
  Object.assign(brand, PRODUCT, { logo: { ...PRODUCT.logo }, icons: { ...PRODUCT.icons } });
  if (current.custom) {
    if (current.name) brand.name = current.name;
    if (current.tagline) brand.tagline = current.tagline;
    const images = current.images ?? {};
    if (images.logo_light || images.logo_dark) {
      brand.logo = {
        light: images.logo_light ?? images.logo_dark ?? PRODUCT.logo.light,
        dark: images.logo_dark ?? images.logo_light ?? PRODUCT.logo.dark,
      };
    }
    if (images.mark) {
      brand.mark = images.mark;
      brand.icon = images.mark;
      brand.favicon = images.mark;
      brand.menubar = null;
      brand.icons = Object.fromEntries(Object.keys(PRODUCT.icons).map((size) => [size, images.mark!]));
    }
  }
  if (typeof document !== "undefined") {
    document.title = `${brand.name} · ${brand.tagline}`;
    const mark = brandMarkImage();
    setLink("icon", mark ?? PRODUCT.favicon, mark ? "image/png" : undefined);
    setLink("apple-touch-icon", mark ?? PRODUCT.icons["180"] ?? PRODUCT.mark);
  }
}

/** The branding this browser last saw, applied before the node answers. */
export function cachedBranding(): BrandingView | null {
  try {
    const raw = window.localStorage.getItem(BRANDING_CACHE);
    return raw ? (JSON.parse(raw) as BrandingView) : null;
  } catch {
    return null;
  }
}

function cacheBranding(view: BrandingView) {
  try {
    window.localStorage.setItem(BRANDING_CACHE, JSON.stringify(view));
  } catch {
    /* the page only */
  }
}

/** Asks the node; `null` when it does not answer in time (an older node too). */
export async function fetchBranding(timeoutMs = 1500): Promise<BrandingView | null> {
  const controller = new AbortController();
  const timer = window.setTimeout(() => controller.abort(), timeoutMs);
  try {
    const response = await fetch(BRANDING_PATH, { credentials: "same-origin", signal: controller.signal });
    if (!response.ok) return response.status === 404 ? { custom: false } : null;
    const view = (await response.json()) as BrandingView;
    return typeof view?.custom === "boolean" ? view : null;
  } catch {
    return null;
  } finally {
    window.clearTimeout(timer);
  }
}

/**
 * Reads the node's branding and applies it when it changed. Returns whether
 * the screen must be drawn again (`main.tsx` remounts the app then).
 */
export async function refreshBranding(): Promise<boolean> {
  const fresh = await fetchBranding();
  if (!fresh) return false;
  const changed = !sameBranding(fresh, cachedBranding()) || !sameBranding(fresh, current);
  cacheBranding(fresh);
  if (changed) applyBranding(fresh);
  return changed;
}

let redraw: (() => void) | null = null;

/** `main.tsx` registers how to draw the whole app again. */
export function onBrandingChange(fn: () => void) {
  redraw = fn;
}

/** For the plugins' editor (host SDK 17): read again and redraw if it changed. */
export async function reloadBranding(): Promise<boolean> {
  const changed = await refreshBranding();
  if (changed) redraw?.();
  return changed;
}
