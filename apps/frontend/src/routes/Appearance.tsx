/**
 * Settings > Appearance (`/config/appearance`, every profile): the Pieces
 * wallpaper. The POM puzzle animation (default), an Unsplash photo picked by
 * category (the Unsplash API, with the operator's own free Access Key; the
 * photo is credited and its use reported, as Unsplash asks) or one or more
 * images of the operator's own. All of it is kept on the node
 * (`/api/ui/appearance`, `lib/wallpaper.ts`), so every browser that opens this
 * machine sees the same desktop.
 */
import clsx from "clsx";
import { Check, ImagePlus, KeyRound, RefreshCw, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { PuzzleIcon } from "../components/icons/PuzzleIcon";
import { Button, Input, PageHeader, Panel, PanelHeader } from "../components/ui";
import { FIXED_ON_DOCK, removeFromDock, showInDock, useDockPrefs } from "../lib/dockPrefs";
import { SystemAppIcon, systemApps, useMenuSections } from "../components/pieces/systemApps";
import markOnDark from "../assets/pom-mark-dark.png";
import { brandArt } from "../lib/brand";
import { useI18n } from "../i18n/provider";
import { useToast } from "../lib/toast";
import { isDemoUser } from "../lib/session";
import {
  UNSPLASH_CATEGORIES,
  UNSPLASH_UTM,
  appearanceApi,
  reportUnsplashUse,
  searchUnsplash,
  unsplashChoice,
  useAppearance,
  useImageUrl,
  type OwnImage,
  type UnsplashPhoto,
  type WallpaperChoice,
} from "../lib/wallpaper";

/** A selectable wallpaper tile. */
function Tile({ selected, label, onClick, children, onDelete, deleteLabel }: { selected: boolean; label: string; onClick: () => void; children: React.ReactNode; onDelete?: () => void; deleteLabel?: string }) {
  return (
    <div className="group relative">
      <button
        type="button"
        onClick={onClick}
        aria-label={label}
        aria-pressed={selected}
        title={label}
        className={clsx(
          "relative block aspect-video w-full overflow-hidden rounded-lg border-2 bg-raised transition-colors",
          selected ? "border-iris" : "border-transparent hover:border-line-strong",
        )}
      >
        {children}
        {selected && (
          <span className="absolute right-1.5 top-1.5 flex h-5 w-5 items-center justify-center rounded-full bg-iris text-white shadow">
            <Check size={12} />
          </span>
        )}
      </button>
      {onDelete && (
        <button
          type="button"
          onClick={onDelete}
          aria-label={deleteLabel}
          title={deleteLabel}
          className="absolute left-1.5 top-1.5 flex h-6 w-6 items-center justify-center rounded-full bg-black/70 text-white/85 opacity-0 transition-opacity hover:text-rose focus-visible:opacity-100 group-hover:opacity-100"
        >
          <Trash2 size={12} />
        </button>
      )}
    </div>
  );
}

function OwnThumb({ image }: { image: OwnImage }) {
  const url = useImageUrl(image.id);
  return url ? <img src={url} alt="" className="h-full w-full object-cover" /> : null;
}

export function Appearance() {
  const { t } = useI18n();
  const toast = useToast();
  const { state, node } = useAppearance();
  const choice: WallpaperChoice = state?.wallpaper ?? { kind: "default" };
  const own = state?.images ?? [];
  const key = state?.unsplash_key ?? "";
  // A demonstration visitor switches among what the node has, for this
  // browser only (`lib/wallpaper.ts` keeps it locally); uploading, deleting
  // and the Unsplash key stay the operator's, and the node refuses them.
  const readOnly = isDemoUser();
  const [uploading, setUploading] = useState(false);
  const fileInput = useRef<HTMLInputElement>(null);
  const [keyDraft, setKeyDraft] = useState("");
  const [category, setCategory] = useState<string>(UNSPLASH_CATEGORIES[0]);
  const [page, setPage] = useState(1);
  const [photos, setPhotos] = useState<UnsplashPhoto[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!key) return;
    let live = true;
    setLoading(true);
    setError(null);
    searchUnsplash(category, key, page)
      .then((found) => live && setPhotos(found))
      .catch((cause: Error) => live && setError(cause.message === "unsplash_key" ? t("appearance.unsplashBadKey") : t("appearance.unsplashFailed")))
      .finally(() => live && setLoading(false));
    return () => {
      live = false;
    };
  }, [key, category, page, t]);

  const choose = (next: WallpaperChoice) => void appearanceApi.save({ wallpaper: next }).catch((error) => toast.fromError(t("appearance.saveFailed"), error));
  const saveKey = (value: string) => {
    void appearanceApi.save({ unsplash_key: value }).then(() => setKeyDraft(""), (error) => toast.fromError(t("appearance.saveFailed"), error));
  };

  const add = async (files: FileList | null) => {
    setUploading(true);
    try {
      const added = await appearanceApi.addImages(Array.from(files ?? []));
      // The first image added becomes the wallpaper, so the choice shows at once.
      if (added[0]) await appearanceApi.save({ wallpaper: { kind: "own", id: added[0].id } });
    } catch (error) {
      toast.fromError(t("appearance.saveFailed"), error);
    } finally {
      setUploading(false);
      if (fileInput.current) fileInput.current.value = "";
    }
  };

  return (
    <div className="mx-auto max-w-5xl px-4 py-6 sm:px-6">
      <PageHeader title={t("appearance.title")} subtitle={readOnly ? t("demo.readOnly") : t("appearance.subtitle")} />

      <Panel className="mb-6">
        <PanelHeader title={t("appearance.wallpaper")} subtitle={t("appearance.wallpaperDetail")} />
        <div className="space-y-6 px-5 py-5">
          <section>
            <h3 className="mb-2 text-sm font-semibold text-fg">{t("appearance.defaultTitle")}</h3>
            <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
              <Tile selected={choice.kind === "default" && !choice.animation} label={t("appearance.default")} onClick={() => choose({ kind: "default" })}>
                <span className="flex h-full w-full items-center justify-center bg-[radial-gradient(120%_90%_at_50%_10%,#1a1035_0%,#0a0718_55%,#05030c_100%)] text-white">
                  <PuzzleIcon size={34} />
                </span>
              </Tile>
              <Tile selected={choice.kind === "default" && choice.animation === "network"} label={t("appearance.network")} onClick={() => choose({ kind: "default", animation: "network" })}>
                <span className="relative flex h-full w-full items-center justify-center overflow-hidden bg-[radial-gradient(circle_at_50%_50%,#140b2e_0%,#090616_60%,#030209_100%)]">
                  <img src={brandArt("dark") ?? markOnDark} alt="" className="relative h-10 w-auto opacity-90" />
                  <span className="absolute inset-3 rounded-full border border-iris/30" />
                  <span className="absolute left-3 top-4 h-1.5 w-1.5 rounded-full bg-aqua shadow-[0_0_8px] shadow-aqua" />
                  <span className="absolute bottom-4 right-5 h-1.5 w-1.5 rounded-full bg-iris shadow-[0_0_8px] shadow-iris" />
                </span>
              </Tile>
            </div>
          </section>

          <section>
            <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
              <h3 className="text-sm font-semibold text-fg">{t("appearance.ownTitle")}</h3>
              <input ref={fileInput} type="file" accept="image/*" multiple className="hidden" data-testid="wallpaper-file" onChange={(event) => void add(event.target.files)} />
              <Button size="sm" disabled={readOnly} title={readOnly ? t("demo.readOnly") : undefined} loading={uploading} icon={<ImagePlus className="h-3.5 w-3.5" />} onClick={() => fileInput.current?.click()}>
                {t("appearance.addImages")}
              </Button>
            </div>
            {own.length === 0 ? (
              <p className="text-xs text-muted">{t("appearance.ownEmpty")}</p>
            ) : (
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                {own.map((image) => (
                  <Tile
                    key={image.id}
                    selected={choice.kind === "own" && choice.id === image.id}
                    label={image.name}
                    onClick={() => choose({ kind: "own", id: image.id })}
                    onDelete={readOnly ? undefined : () => void appearanceApi.deleteImage(image.id).catch((error) => toast.fromError(t("appearance.saveFailed"), error))}
                    deleteLabel={t("appearance.deleteImage", { name: image.name })}
                  >
                    <OwnThumb image={image} />
                  </Tile>
                ))}
              </div>
            )}
            <p className="mt-2 text-[0.7rem] text-faint">{readOnly ? t("demo.readOnly") : t("appearance.ownNote")}</p>
          </section>

          {readOnly && node?.kind === "unsplash" && (
            <section>
              <h3 className="mb-2 text-sm font-semibold text-fg">{t("appearance.unsplashTitle")}</h3>
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                <Tile selected={choice.kind === "unsplash" && choice.thumb === node.thumb} label={node.author} onClick={() => choose(node)}>
                  <img src={node.thumb} alt="" className="h-full w-full object-cover" />
                </Tile>
              </div>
            </section>
          )}
          {!readOnly && <section>
            <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
              <h3 className="text-sm font-semibold text-fg">{t("appearance.unsplashTitle")}</h3>
              {key && (
                <button type="button" onClick={() => saveKey("")} className="text-xs text-muted hover:text-fg">
                  {t("appearance.unsplashChangeKey")}
                </button>
              )}
            </div>
            {!key ? (
              <div className="rounded-lg border border-line bg-raised/50 p-4">
                <p className="mb-3 text-xs leading-relaxed text-muted">
                  {t("appearance.unsplashNeedsKey")}{" "}
                  <a href="https://unsplash.com/developers" target="_blank" rel="noreferrer" className="text-iris hover:underline">
                    unsplash.com/developers
                  </a>
                </p>
                <form
                  className="flex flex-wrap gap-2"
                  onSubmit={(event) => {
                    event.preventDefault();
                    if (keyDraft.trim()) saveKey(keyDraft.trim());
                  }}
                >
                  <Input value={keyDraft} onChange={(event) => setKeyDraft(event.target.value)} placeholder={t("appearance.unsplashKeyPlaceholder")} aria-label={t("appearance.unsplashKeyPlaceholder")} className="min-w-0 flex-1" />
                  <Button type="submit" variant="primary" icon={<KeyRound className="h-3.5 w-3.5" />} disabled={!keyDraft.trim()}>
                    {t("appearance.unsplashSaveKey")}
                  </Button>
                </form>
              </div>
            ) : (
              <>
                <div className="mb-3 flex flex-wrap items-center gap-1.5">
                  {UNSPLASH_CATEGORIES.map((name) => (
                    <button
                      key={name}
                      type="button"
                      aria-pressed={category === name}
                      onClick={() => {
                        setCategory(name);
                        setPage(1);
                        if (choice.kind === "unsplash_random") choose({ ...choice, query: name });
                      }}
                      className={clsx("rounded-full border px-3 py-1 text-xs transition-colors", category === name ? "border-iris bg-iris/15 text-fg" : "border-line text-muted hover:text-fg")}
                    >
                      {t(`appearance.category.${name}`)}
                    </button>
                  ))}
                  <Button size="sm" variant="ghost" loading={loading} icon={<RefreshCw className="h-3.5 w-3.5" />} onClick={() => setPage((value) => value + 1)}>
                    {t("appearance.morePhotos")}
                  </Button>
                </div>
                {/* A random photo of the category instead of one picked here. */}
                <div data-testid="appearance-random" className="mb-3 flex flex-wrap items-center gap-2 rounded-lg border border-line px-3 py-2 text-xs">
                  <label className="flex items-center gap-2 text-fg">
                    <input
                      type="checkbox"
                      checked={choice.kind === "unsplash_random"}
                      onChange={(event) =>
                        choose(event.target.checked ? { kind: "unsplash_random", query: category, every_minutes: 0 } : { kind: "default" })
                      }
                    />
                    {t("appearance.randomLabel", { category: t(`appearance.category.${choice.kind === "unsplash_random" ? choice.query : category}`) })}
                  </label>
                  {choice.kind === "unsplash_random" && (
                    <select
                      aria-label={t("appearance.randomEvery")}
                      value={choice.every_minutes}
                      onChange={(event) => choose({ ...choice, every_minutes: Number(event.target.value) })}
                      className="rounded border border-line bg-surface px-2 py-1 text-fg"
                    >
                      {[0, 5, 15, 30, 60, 240].map((minutes) => (
                        <option key={minutes} value={minutes}>
                          {minutes === 0 ? t("appearance.randomOnLoad") : t("appearance.randomMinutes", { count: minutes })}
                        </option>
                      ))}
                    </select>
                  )}
                </div>
                {error && <p className="mb-2 text-xs text-rose">{error}</p>}
                <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4">
                  {photos.map((photo) => (
                    <div key={photo.id}>
                      <Tile
                        selected={choice.kind === "unsplash" && choice.thumb === photo.urls.small}
                        label={t("appearance.photoBy", { name: photo.user.name })}
                        onClick={() => {
                          reportUnsplashUse(photo, key);
                          choose(unsplashChoice(photo));
                        }}
                      >
                        <img src={photo.urls.small} alt="" loading="lazy" className="h-full w-full object-cover" />
                      </Tile>
                      <a href={`${photo.user.links.html}${UNSPLASH_UTM}`} target="_blank" rel="noreferrer" className="mt-1 block truncate text-[0.68rem] text-faint hover:text-fg">
                        {photo.user.name}
                      </a>
                    </div>
                  ))}
                </div>
                <p className="mt-2 text-[0.7rem] text-faint">
                  {t("appearance.unsplashCredit")}{" "}
                  <a href={`https://unsplash.com/${UNSPLASH_UTM}`} target="_blank" rel="noreferrer" className="hover:text-fg">
                    Unsplash
                  </a>
                </p>
              </>
            )}
          </section>}
        </div>
      </Panel>

      <DockPreferences />
    </div>
  );
}

/** The POM screens on the dock: each one taken off it can be put back here. */
function DockPreferences() {
  const { t } = useI18n();
  const apps = systemApps(useMenuSections());
  const { hidden } = useDockPrefs();
  return (
    <Panel className="mb-6" data-testid="appearance-dock">
      <PanelHeader title={t("appearance.dockTitle")} subtitle={t("appearance.dockDetail")} />
      <ul className="grid gap-1 px-5 py-4 sm:grid-cols-2">
        {apps.map((app) => {
          const key = `system:${app.key}`;
          const shown = !hidden.has(key);
          return (
            <li key={key}>
              <label className="flex cursor-pointer items-center gap-3 rounded-lg px-2 py-1.5 hover:bg-fg/5">
                <input type="checkbox" checked={shown} disabled={key === FIXED_ON_DOCK} onChange={() => (shown ? removeFromDock(key) : showInDock(key))} />
                <span className="scale-75">
                  <SystemAppIcon app={app} />
                </span>
                <span className="text-sm text-fg">{t(app.labelKey)}</span>
              </label>
            </li>
          );
        })}
      </ul>
    </Panel>
  );
}
