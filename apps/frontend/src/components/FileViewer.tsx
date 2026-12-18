/**
 * The Chat's file viewer: a workspace file shown in a frame beside the
 * conversation, with a top bar to reload it, open it in a new tab, widen
 * the panel or close it. The link comes from the node
 * (`lib/fileViewer.ts`); an HTML page runs in a sandbox without the
 * panel's origin, so it never reaches the node's API with the session.
 * An answer's page (`ViewerTarget.inline`) is drawn from its code in the same
 * sandbox (`srcdoc`), alone or when the file it names is not in the
 * workspace; it has no new-tab button, since a page opened from the panel
 * would carry the panel's origin.
 */
import { ExternalLink, FileText, Maximize2, Minimize2, RefreshCw, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { needsNativeViewer, openWorkspaceFile, type ViewerTarget, type WorkspaceView } from "../lib/fileViewer";
import { useI18n } from "../i18n/provider";

const SANDBOX = "allow-scripts allow-forms allow-modals allow-popups allow-popups-to-escape-sandbox allow-downloads allow-pointer-lock";

function BarButton({ label, onClick, children, testId }: { label: string; onClick: () => void; children: React.ReactNode; testId: string }) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      data-testid={testId}
      onClick={onClick}
      className="flex h-8 w-8 items-center justify-center rounded-md text-muted transition-colors hover:bg-raised hover:text-fg"
    >
      {children}
    </button>
  );
}

export function FileViewer({ target, onClose }: { target: ViewerTarget; onClose: () => void }) {
  const { t } = useI18n();
  const { path, inline } = target;
  const inlineOnly = Boolean(target.inlineOnly && inline);
  const [view, setView] = useState<WorkspaceView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(!inlineOnly);
  const [wide, setWide] = useState(false);
  // Changes on every reload, so the frame is drawn again from the node.
  const [nonce, setNonce] = useState(0);

  const load = useCallback(() => {
    if (inlineOnly) {
      setNonce((n) => n + 1);
      return;
    }
    setLoading(true);
    setError(null);
    openWorkspaceFile(path)
      .then((next) => {
        setView(next);
        setNonce((n) => n + 1);
      })
      .catch((reason: unknown) => setError(reason instanceof Error ? reason.message : String(reason)))
      .finally(() => setLoading(false));
  }, [path, inlineOnly]);

  useEffect(load, [load]);

  const src = view ? `${view.url}${view.url.includes("?") ? "&" : "?"}v=${nonce}` : "";
  const native = view ? needsNativeViewer(view.mime) : false;
  // The answer's code stands in: asked for, or the file is not there.
  const fromAnswer = inline && (inlineOnly || (error !== null && !view)) ? inline : null;
  return (
    <aside
      data-testid="file-viewer"
      className={`fixed inset-0 z-40 flex flex-col border-line bg-surface md:static md:z-auto md:shrink-0 md:border-l ${
        wide ? "md:w-[65%]" : "md:w-[45%]"
      } md:min-w-[22rem]`}
    >
      <div className="flex h-14 shrink-0 items-center gap-2 border-b border-line px-3">
        <FileText className="h-4 w-4 shrink-0 text-faint" />
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-medium text-fg" title={view?.path ?? path}>{view?.name ?? fromAnswer?.name ?? path}</p>
          {view && view.path !== view.name && <p className="truncate font-mono text-[0.68rem] text-faint">{view.path}</p>}
          {fromAnswer && <p data-testid="file-viewer-from-answer" className="truncate text-[0.68rem] text-faint">{t("fileViewer.fromAnswer")}</p>}
        </div>
        <BarButton label={t("fileViewer.reload")} onClick={load} testId="file-viewer-reload">
          <RefreshCw className={`h-4 w-4 ${loading ? "animate-spin" : ""}`} />
        </BarButton>
        {view && (
          <BarButton label={t("fileViewer.newTab")} onClick={() => window.open(view.url, "_blank", "noopener,noreferrer")} testId="file-viewer-tab">
            <ExternalLink className="h-4 w-4" />
          </BarButton>
        )}
        <span className="hidden md:inline-flex">
          <BarButton label={wide ? t("fileViewer.narrow") : t("fileViewer.widen")} onClick={() => setWide((w) => !w)} testId="file-viewer-wide">
            {wide ? <Minimize2 className="h-4 w-4" /> : <Maximize2 className="h-4 w-4" />}
          </BarButton>
        </span>
        <BarButton label={t("fileViewer.close")} onClick={onClose} testId="file-viewer-close">
          <X className="h-4 w-4" />
        </BarButton>
      </div>
      <div className="relative min-h-0 flex-1 bg-white">
        {fromAnswer ? (
          <iframe
            key={nonce}
            data-testid="file-viewer-frame"
            title={fromAnswer.name}
            srcDoc={fromAnswer.html}
            sandbox={SANDBOX}
            className="h-full w-full border-0"
          />
        ) : error ? (
          <div role="alert" className="absolute inset-0 flex items-center justify-center bg-surface p-6 text-center text-sm text-rose">
            {error}
          </div>
        ) : view ? (
          <iframe
            key={src}
            data-testid="file-viewer-frame"
            title={view.name}
            src={src}
            className="h-full w-full border-0"
            // A PDF or a video needs the browser's own viewer, which a sandbox
            // turns off; it runs no page script of the agent's.
            {...(native ? {} : { sandbox: SANDBOX })}
          />
        ) : null}
      </div>
    </aside>
  );
}
