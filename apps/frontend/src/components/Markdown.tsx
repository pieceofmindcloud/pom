/**
 * Assistant answers, rendered.
 *
 * The model writes markdown, so the chat reads it: fenced code is highlighted,
 * tables scroll inside themselves rather than widening the thread, and every
 * code block has a copy button — the answers here are mostly commands the
 * operator is about to run. Inside the Chat (`FileOpenContext`), a file name
 * in inline code or a link to a relative path opens the file viewer (an HTML
 * file the answer only wrote as code is shown from that code), a ```html
 * block has a Preview button that draws it there, and a
 * ```openui-lang block is drawn as a widget (`ChatWidgetContext`,
 * `lib/chatWidgets.ts`), loaded on demand.
 */
import { Check, Copy, Eye } from "lucide-react";
import { lazy, memo, Suspense, useMemo, useState } from "react";
import ReactMarkdown from "react-markdown";
import rehypeHighlight from "rehype-highlight";
import remarkGfm from "remark-gfm";
import { copyText } from "../lib/clipboard";
import { fenceBareWidgets, isWidgetFence, useChatWidgetHost } from "../lib/chatWidgets";
import { htmlTitle, inlinePageFor, isHtmlCode, looksLikeFile, useFileOpener, type ViewerTarget } from "../lib/fileViewer";
import { useI18n } from "../i18n/provider";

const ChatWidget = lazy(() => import("./ChatWidget"));

/** The text under a hast node, whatever spans the highlighter put around it. */
function textOf(node: { type: string; value?: string; children?: unknown[] }): string {
  if (node.type === "text") return node.value ?? "";
  return (node.children ?? []).map((child) => textOf(child as Parameters<typeof textOf>[0])).join("");
}

function CopyButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      onClick={() => {
        void copyText(text).then((ok) => {
          if (!ok) return;
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1600);
        });
      }}
      type="button"
      className="flex h-7 items-center gap-1.5 rounded-md border border-line bg-surface px-2 text-[0.7rem] text-muted opacity-0 transition-opacity duration-150 hover:text-fg focus-visible:opacity-100 group-hover:opacity-100"
    >
      {copied ? <Check className="h-3 w-3 text-aqua" /> : <Copy className="h-3 w-3" />}
      {copied ? "copiado" : "copiar"}
    </button>
  );
}

/** Draws an answer's HTML block in the Chat's viewer; always shown, unlike copy. */
function PreviewButton({ html, open }: { html: string; open: (target: ViewerTarget) => void }) {
  const { t } = useI18n();
  return (
    <button
      type="button"
      data-testid="html-preview"
      onClick={() => {
        const name = htmlTitle(html, t("fileViewer.page"));
        open({ path: name, inline: { name, html }, inlineOnly: true });
      }}
      className="flex h-7 items-center gap-1.5 rounded-md border border-iris/40 bg-surface px-2 text-[0.7rem] text-iris hover:bg-iris/10"
    >
      <Eye className="h-3 w-3" />
      {t("fileViewer.preview")}
    </button>
  );
}

/**
 * `compact` is the small print of a side panel: text, headings and the gaps
 * between blocks shrink together, so a network's description written with a
 * `#` title does not shout over the panel it sits in.
 */
const COMPACT =
  "min-w-0 text-[0.72rem] leading-[1.55] text-fg [&_h1]:mb-1 [&_h1]:mt-2.5 [&_h1]:text-[0.8rem] [&_h2]:mb-1 [&_h2]:mt-2.5 [&_h2]:text-[0.76rem] [&_h3]:mb-1 [&_h3]:mt-2 [&_h3]:text-[0.74rem] [&_p]:my-1.5 [&_ul]:my-1.5 [&_ol]:my-1.5 [&_ul]:pl-4 [&_ol]:pl-4";

/** A file name that opens the Chat's file viewer. */
function FileLink({ path, open, children, code, source }: { path: string; open: (target: ViewerTarget) => void; children: React.ReactNode; code?: boolean; source: string }) {
  return (
    <button
      type="button"
      data-testid="file-link"
      title={path}
      onClick={() => open({ path, inline: inlinePageFor(source, path) })}
      className={
        code
          ? "rounded border border-iris/40 bg-iris/10 px-1 py-0.5 font-mono text-[0.82em] text-iris hover:bg-iris/20"
          : "text-iris underline decoration-iris/40 underline-offset-2 hover:decoration-iris"
      }
    >
      {children}
    </button>
  );
}

export const Markdown = memo(function Markdown({ children, compact = false }: { children: string; compact?: boolean }) {
  const openFile = useFileOpener();
  const widgetHost = useChatWidgetHost();
  // The answer's text, so a file link finds the page it wrote as code.
  const source = useMemo(() => (openFile ? children : ""), [openFile, children]);
  // Inside the Chat, a widget the model wrote without its fence is still drawn.
  const text = useMemo(() => (widgetHost ? fenceBareWidgets(children) : children), [widgetHost, children]);
  return (
    <div className={compact ? COMPACT : "min-w-0 text-[0.9rem] leading-[1.7] text-fg"}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        rehypePlugins={[[rehypeHighlight, { detect: true, ignoreMissing: true }]]}
        components={{
          p: ({ children }) => <p className="my-3 first:mt-0 last:mb-0">{children}</p>,
          h1: ({ children }) => (
            <h1 className="mb-2 mt-5 font-display text-lg font-semibold first:mt-0">
              {children}
            </h1>
          ),
          h2: ({ children }) => (
            <h2 className="mb-2 mt-5 font-display text-base font-semibold first:mt-0">
              {children}
            </h2>
          ),
          h3: ({ children }) => (
            <h3 className="mb-1.5 mt-4 font-display text-[0.95rem] font-semibold first:mt-0">
              {children}
            </h3>
          ),
          ul: ({ children }) => (
            <ul className="my-3 list-disc space-y-1 pl-5 marker:text-faint">{children}</ul>
          ),
          ol: ({ children }) => (
            <ol className="my-3 list-decimal space-y-1 pl-5 marker:text-faint">
              {children}
            </ol>
          ),
          a: ({ children, href }) =>
            openFile && href && looksLikeFile(href) ? (
              <FileLink path={decodeURI(href)} open={openFile} source={source}>{children}</FileLink>
            ) : (
            <a
              href={href}
              target="_blank"
              rel="noreferrer"
              className="text-iris underline decoration-iris/40 underline-offset-2 hover:decoration-iris"
            >
              {children}
            </a>
            ),
          blockquote: ({ children }) => (
            <blockquote className="my-3 border-l-2 border-iris/40 pl-3 text-muted">
              {children}
            </blockquote>
          ),
          hr: () => <hr className="my-5 border-line" />,
          table: ({ children }) => (
            <div className="my-4 max-w-full overflow-x-auto rounded-lg border border-line">
              <table className="w-full border-collapse text-[0.82rem]">{children}</table>
            </div>
          ),
          th: ({ children }) => (
            <th className="border-b border-line bg-raised px-3 py-2 text-left font-medium text-muted">
              {children}
            </th>
          ),
          td: ({ children }) => (
            <td className="border-b border-line px-3 py-2 align-top last:border-0">
              {children}
            </td>
          ),
          code: ({ className, children, node, ...rest }) => {
            // The text of the tree, not of `children`: once highlighted, a
            // block's children are spans and `String` gives "[object Object]".
            const text = (node ? textOf(node) : String(children)).replace(/\n$/, "");
            // Fenced blocks arrive with a language class; anything else is
            // inline and stays in the run of text.
            const fenced = /language-/.test(className ?? "") || text.includes("\n");
            if (!fenced && openFile && looksLikeFile(text)) {
              return <FileLink path={text} open={openFile} code source={source}>{children}</FileLink>;
            }
            if (fenced && widgetHost && isWidgetFence(className)) {
              return (
                <Suspense fallback={<span className="my-3 block h-24 animate-pulse rounded-xl border border-line bg-raised" />}>
                  <ChatWidget code={text} host={widgetHost} />
                </Suspense>
              );
            }
            if (!fenced) {
              return (
                <code
                  className="rounded border border-line bg-raised px-1 py-0.5 font-mono text-[0.82em] text-fg"
                  {...rest}
                >
                  {children}
                </code>
              );
            }
            const page = Boolean(openFile) && isHtmlCode(className, text);
            return (
              <span className="group relative my-3 block">
                <span className="absolute right-2 top-2 z-10 flex items-center gap-1.5">
                  {page && openFile ? <PreviewButton html={text} open={openFile} /> : null}
                  <CopyButton text={text} />
                </span>
                {/* Preview never hides, so the code starts below it. */}
                <span className={`block max-w-full overflow-x-auto rounded-lg border border-line bg-ink p-3.5 ${page ? "pt-11" : ""}`}>
                  <code
                    className={`${className ?? ""} block whitespace-pre font-mono text-[0.8rem] leading-relaxed`}
                    {...rest}
                  >
                    {children}
                  </code>
                </span>
              </span>
            );
          },
          pre: ({ children }) => <>{children}</>,
        }}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
});
