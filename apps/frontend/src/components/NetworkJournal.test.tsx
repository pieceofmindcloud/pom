// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import type { NetworkJournalEntry } from "../lib/queries";
import { NetworkJournalDialog, detailError } from "./NetworkJournal";

const mocks = vi.hoisted(() => ({ get: vi.fn() }));
vi.mock("../lib/api", () => ({ api: { get: mocks.get } }));

const entry = (id: number, level: NetworkJournalEntry["level"], kind: string, summary: string, extra: Partial<NetworkJournalEntry> = {}): NetworkJournalEntry => ({
  id, at_ms: 1_800_000_000_000 + id, last_at_ms: 1_800_000_000_000 + id, repeats: 0, level, kind, summary, detail: null, ...extra,
});

function mount(onClose = vi.fn()) {
  render(
    <QueryClientProvider client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}>
      <LocaleProvider initialLocale="en"><NetworkJournalDialog networkId="abc/def" name="Lab" onClose={onClose} /></LocaleProvider>
    </QueryClientProvider>,
  );
}

describe("NetworkJournal", () => {
  afterEach(() => {
    cleanup();
    mocks.get.mockReset();
  });

  it("reads the network's timeline and shows each entry, repeats and errors", async () => {
    mocks.get.mockResolvedValue({
      network_id: "abc/def",
      entries: [
        entry(3, "error", "membership.ended", "Membership ended: the visitor approval expired", { detail: { reason: "expired" } }),
        entry(2, "warn", "principal.unreachable", "The principal did not answer", { repeats: 4, last_at_ms: 1_800_000_600_000, detail: { error: "timed out" } }),
        entry(1, "info", "join.admitted", "Admitted as visitor: joined the network"),
      ],
    });
    mount();
    expect(screen.getByText("Timeline of Lab")).toBeTruthy();
    await waitFor(() => expect(screen.getAllByTestId("journal-entry")).toHaveLength(3));
    expect(mocks.get).toHaveBeenCalledWith("/api/ui/memberships/journal/abc%2Fdef?limit=500");
    expect(screen.getByTestId("journal-repeats").textContent).toMatch(/repeated 4 times/);
    expect(screen.getByText("timed out")).toBeTruthy();
    fireEvent.click(screen.getByTestId("journal-problems-only"));
    const levels = screen.getAllByTestId("journal-entry").map((row) => row.getAttribute("data-level"));
    expect(levels).toEqual(["error", "warn"]);
  });

  it("says when nothing was recorded", async () => {
    mocks.get.mockResolvedValue({ network_id: "abc/def", entries: [] });
    mount();
    await waitFor(() => expect(screen.getByTestId("journal-empty")).toBeTruthy());
  });

  it("reads an error only from an object detail", () => {
    expect(detailError({ error: "boom" })).toBe("boom");
    expect(detailError("text")).toBeNull();
    expect(detailError(null)).toBeNull();
  });
});
