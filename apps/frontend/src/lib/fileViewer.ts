// The Chat's file viewer (`components/FileViewer.tsx`): a file name in an
// answer (`snake.html`, `docs/report.pdf`) opens the file beside the
// conversation. The node finds it in the workspace and answers a link that
// opens only that file's folder (`POST /api/ui/workspace/view`,
// `crates/node/src/workspace_view.rs`); an HTML page runs sandboxed there.
import { createContext, useContext } from "react";
import { api } from "./api";

export interface WorkspaceView {
  url: string;
  name: string;
  path: string;
  mime: string;
}

/** Opens a workspace file in the viewer; absent outside the Chat. */
export const FileOpenContext = createContext<((path: string) => void) | null>(null);

export function useFileOpener(): ((path: string) => void) | null {
  return useContext(FileOpenContext);
}

const EXTENSIONS = new Set([
  "html", "htm", "xhtml", "svg", "pdf",
  "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif",
  "mp4", "webm", "mov", "mp3", "wav", "ogg", "flac", "m4a",
  "txt", "md", "markdown", "json", "csv", "tsv", "xml", "yaml", "yml", "toml", "ini", "log",
  "js", "mjs", "ts", "tsx", "jsx", "css", "py", "rs", "go", "java", "c", "h", "cpp", "sh", "sql", "rb", "php",
]);

/**
 * Whether a piece of an answer names a file the viewer could open: a path or
 * a name with a known extension, not a web address.
 */
export function looksLikeFile(text: string): boolean {
  const value = text.trim();
  if (!value || value.length > 300 || /\s/.test(value)) return false;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(value) && !value.startsWith("file://")) return false;
  if (value.startsWith("mailto:") || value.startsWith("#")) return false;
  const name = value.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  if (dot <= 0 || dot === name.length - 1) return false;
  return EXTENSIONS.has(name.slice(dot + 1).toLowerCase());
}

/** Asks the node for a link to the file. */
export function openWorkspaceFile(path: string): Promise<WorkspaceView> {
  return api.post<WorkspaceView>("/api/ui/workspace/view", { path: path.replace(/^file:\/\//, "") });
}

/** Whether the viewer must not sandbox the frame: a PDF or media the browser shows itself. */
export function needsNativeViewer(mime: string): boolean {
  return mime === "application/pdf" || mime.startsWith("video/") || mime.startsWith("audio/");
}
