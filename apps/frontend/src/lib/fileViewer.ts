// The Chat's file viewer (`components/FileViewer.tsx`): a file name in an
// answer (`snake.html`, `docs/report.pdf`) opens the file beside the
// conversation. The node finds it in the workspace and answers a link that
// opens only that file's folder (`POST /api/ui/workspace/view`,
// `crates/node/src/workspace_view.rs`); an HTML page runs sandboxed there.
// An HTML page the answer only wrote as code (```html) is shown from that
// code instead: by the block's Preview button, or when the file it names is
// not in the workspace.
import { createContext, useContext } from "react";
import { api } from "./api";

export interface WorkspaceView {
  url: string;
  name: string;
  path: string;
  mime: string;
}

/** An HTML page written in an answer, not a file of the workspace. */
export interface InlineDocument {
  name: string;
  html: string;
}

/**
 * What the viewer shows: a workspace file, with the answer's HTML to fall
 * back on when the file is not there, or (`inlineOnly`) that HTML alone.
 */
export interface ViewerTarget {
  path: string;
  inline?: InlineDocument;
  inlineOnly?: boolean;
}

/** Opens a workspace file or an answer's page in the viewer; absent outside the Chat. */
export const FileOpenContext = createContext<((target: ViewerTarget) => void) | null>(null);

export function useFileOpener(): ((target: ViewerTarget) => void) | null {
  return useContext(FileOpenContext);
}

/** Whether a fenced block's language is a page the viewer can draw. */
export function isHtmlFence(className: string | undefined): boolean {
  return /(?:^|\s)language-(?:html|htm|xhtml)(?:\s|$)/.test(className ?? "");
}

/** The page's `<title>`, else `fallback`. */
export function htmlTitle(html: string, fallback: string): string {
  const title = /<title[^>]*>([^<]*)<\/title>/i.exec(html)?.[1]?.trim();
  return title || fallback;
}

/**
 * The page an answer wrote as code for the HTML file `path` names: the
 * largest ```html block, a whole document before a snippet that embeds it.
 */
export function inlinePageFor(markdown: string, path: string): InlineDocument | undefined {
  if (!/\.x?html?$/i.test(path)) return undefined;
  let best = "";
  for (const match of markdown.matchAll(/```[ \t]*(?:html|htm|xhtml)[^\n]*\n([\s\S]*?)```/gi)) {
    const code = match[1];
    const whole = /<html|<!doctype/i.test(code);
    const bestWhole = /<html|<!doctype/i.test(best);
    if ((whole && !bestWhole) || (whole === bestWhole && code.length > best.length)) best = code;
  }
  if (!best.trim()) return undefined;
  return { name: path.split(/[\\/]/).pop() || path, html: best.replace(/\n$/, "") };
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
