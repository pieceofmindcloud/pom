// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";

const mocks = vi.hoisted(() => ({ post: vi.fn() }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  api: { post: mocks.post },
}));

import { FileViewer } from "./FileViewer";
import { Markdown } from "./Markdown";
import { FileOpenContext, inlinePageFor, isHtmlCode, looksLikeFile, type ViewerTarget } from "../lib/fileViewer";

const PAGE = "<!DOCTYPE html>\n<html><head><title>Pac-Man</title></head><body><canvas></canvas></body></html>";
const ANSWER = [
  "Here is the game:",
  "",
  "```html",
  PAGE,
  "```",
  "",
  "Save it as `pacman.html` and embed it:",
  "",
  "```html",
  '<iframe src="pacman.html"></iframe>',
  "```",
].join("\n");

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("looksLikeFile", () => {
  it("takes file names and paths, not addresses or prose", () => {
    for (const yes of ["snake.html", "games/snake.html", "/home/x/workspace/a.pdf", "report.PDF", "file:///w/a.png"]) {
      expect(looksLikeFile(yes), yes).toBe(true);
    }
    for (const no of ["https://example.com/a.html", "npm run build", "README", "v1.2", "a.exe", ".env"]) {
      expect(looksLikeFile(no), no).toBe(false);
    }
  });
});

describe("Markdown in the Chat", () => {
  it("turns a file name into a button that opens the viewer, and leaves other code alone", () => {
    const open = vi.fn();
    render(
      <FileOpenContext.Provider value={open}>
        <Markdown>{"Done: `snake.html`, run `npm start`, see [the report](out/report.pdf)."}</Markdown>
      </FileOpenContext.Provider>,
    );
    const links = screen.getAllByTestId("file-link");
    expect(links).toHaveLength(2);
    fireEvent.click(links[0]);
    fireEvent.click(links[1]);
    expect(open.mock.calls).toEqual([[{ path: "snake.html", inline: undefined }], [{ path: "out/report.pdf", inline: undefined }]]);
    expect(screen.getByText("npm start").tagName).toBe("CODE");
  });

  it("outside the Chat a file name stays code", () => {
    render(<Markdown>{"`snake.html`\n\n```html\n<p>x</p>\n```"}</Markdown>);
    expect(screen.queryByTestId("file-link")).toBeNull();
    expect(screen.queryByTestId("html-preview")).toBeNull();
  });

  it("an HTML file the answer wrote as code carries that code, and its block has a Preview button", () => {
    const open = vi.fn();
    render(
      <LocaleProvider initialLocale="en">
        <FileOpenContext.Provider value={open}>
          <Markdown>{ANSWER}</Markdown>
        </FileOpenContext.Provider>
      </LocaleProvider>,
    );
    fireEvent.click(screen.getByTestId("file-link"));
    expect(open).toHaveBeenLastCalledWith({ path: "pacman.html", inline: { name: "pacman.html", html: PAGE } });
    const previews = screen.getAllByTestId("html-preview");
    expect(previews).toHaveLength(2);
    fireEvent.click(previews[0]);
    const target = open.mock.calls.at(-1)?.[0] as ViewerTarget;
    expect(target).toEqual({ path: "Pac-Man", inline: { name: "Pac-Man", html: PAGE }, inlineOnly: true });
  });
});

describe("isHtmlCode", () => {
  it("takes markup by what it says, not only by the fence", () => {
    expect(isHtmlCode("language-html", "anything")).toBe(true);
    expect(isHtmlCode(undefined, "<!DOCTYPE html><p>x</p>")).toBe(true);
    expect(isHtmlCode("hljs language-javascript", "<!doctype html>\n<html></html>")).toBe(true);
    expect(isHtmlCode("hljs language-xml", '<div class="card">x</div>')).toBe(true);
    expect(isHtmlCode("language-svg", '<svg viewBox="0 0 10 10"></svg>')).toBe(true);
    expect(isHtmlCode(undefined, "<!-- a card -->\n<section>x</section>")).toBe(true);
    expect(isHtmlCode("language-tsx", "<div>{x}</div>")).toBe(false);
    expect(isHtmlCode("hljs language-xml", '<?xml version="1.0"?><project/>')).toBe(false);
    expect(isHtmlCode(undefined, "npm run build")).toBe(false);
  });

  it("puts Preview on an unmarked page in the Chat, beside copy", () => {
    const open = vi.fn();
    render(
      <LocaleProvider initialLocale="en">
        <FileOpenContext.Provider value={open}>
          <Markdown>{"```\n<!DOCTYPE html>\n<html><body>hi</body></html>\n```\n\n```js\nconsole.log(1)\n```"}</Markdown>
        </FileOpenContext.Provider>
      </LocaleProvider>,
    );
    const previews = screen.getAllByTestId("html-preview");
    expect(previews).toHaveLength(1);
    fireEvent.click(previews[0]);
    expect(open.mock.calls[0][0]).toMatchObject({ inlineOnly: true, inline: { html: "<!DOCTYPE html>\n<html><body>hi</body></html>" } });
  });
});

describe("inlinePageFor", () => {
  it("takes the whole document over a snippet, and only for an HTML file", () => {
    expect(inlinePageFor(ANSWER, "games/pacman.html")?.html).toBe(PAGE);
    expect(inlinePageFor(ANSWER, "pacman.pdf")).toBeUndefined();
    expect(inlinePageFor("no code here", "a.html")).toBeUndefined();
  });
});

describe("FileViewer", () => {
  function mount(path: string, extra: Partial<ViewerTarget> = {}) {
    const close = vi.fn();
    render(
      <LocaleProvider initialLocale="en">
        <FileViewer target={{ path, ...extra }} onClose={close} />
      </LocaleProvider>,
    );
    return close;
  }

  it("shows an HTML page sandboxed and reloads it from the top bar", async () => {
    mocks.post.mockResolvedValue({ url: "/api/workspace-view/t1/snake.html", name: "snake.html", path: "game/snake.html", mime: "text/html" });
    const close = mount("snake.html");
    const frame = await screen.findByTestId("file-viewer-frame");
    expect(mocks.post).toHaveBeenCalledWith("/api/ui/workspace/view", { path: "snake.html" });
    expect(frame.getAttribute("sandbox")).toContain("allow-scripts");
    expect(frame.getAttribute("sandbox")).not.toContain("allow-same-origin");
    const first = frame.getAttribute("src");
    fireEvent.click(screen.getByTestId("file-viewer-reload"));
    await waitFor(() => expect(screen.getByTestId("file-viewer-frame").getAttribute("src")).not.toBe(first));
    expect(mocks.post).toHaveBeenCalledTimes(2);
    fireEvent.click(screen.getByTestId("file-viewer-close"));
    expect(close).toHaveBeenCalled();
  });

  it("a PDF uses the browser's own viewer, and a missing file says so", async () => {
    mocks.post.mockResolvedValueOnce({ url: "/api/workspace-view/t2/a.pdf", name: "a.pdf", path: "a.pdf", mime: "application/pdf" });
    mount("a.pdf");
    const frame = await screen.findByTestId("file-viewer-frame");
    expect(frame.hasAttribute("sandbox")).toBe(false);
    cleanup();
    mocks.post.mockRejectedValueOnce(new Error("no file named x.pdf in the workspace"));
    mount("x.pdf");
    expect((await screen.findByRole("alert")).textContent).toContain("no file named x.pdf");
  });

  it("a page missing from the workspace is drawn from the answer's code, sandboxed", async () => {
    mocks.post.mockRejectedValueOnce(new Error("no file named pacman.html in the workspace"));
    mount("pacman.html", { inline: { name: "pacman.html", html: PAGE } });
    expect(await screen.findByTestId("file-viewer-from-answer")).toBeTruthy();
    const frame = screen.getByTestId("file-viewer-frame");
    expect(frame.getAttribute("srcdoc")).toBe(PAGE);
    expect(frame.getAttribute("sandbox")).not.toContain("allow-same-origin");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("file-viewer-tab")).toBeNull();
  });

  it("a preview asks the node nothing", () => {
    mount("Pac-Man", { inline: { name: "Pac-Man", html: PAGE }, inlineOnly: true });
    expect(screen.getByTestId("file-viewer-frame").getAttribute("srcdoc")).toBe(PAGE);
    expect(mocks.post).not.toHaveBeenCalled();
  });
});
