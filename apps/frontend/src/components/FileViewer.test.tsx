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
import { FileOpenContext, looksLikeFile } from "../lib/fileViewer";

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
    expect(open.mock.calls).toEqual([["snake.html"], ["out/report.pdf"]]);
    expect(screen.getByText("npm start").tagName).toBe("CODE");
  });

  it("outside the Chat a file name stays code", () => {
    render(<Markdown>{"`snake.html`"}</Markdown>);
    expect(screen.queryByTestId("file-link")).toBeNull();
  });
});

describe("FileViewer", () => {
  function mount(path: string) {
    const close = vi.fn();
    render(
      <LocaleProvider initialLocale="en">
        <FileViewer path={path} onClose={close} />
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
});
