// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { VerificationPanel, reportState, stampsAnswers, type VerificationView } from "./VerificationPanel";

const mocks = vi.hoisted(() => ({ get: vi.fn(), put: vi.fn() }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  api: { get: mocks.get, put: mocks.put },
}));
vi.mock("../lib/toast", () => ({ useToast: () => ({ success: vi.fn(), fromError: vi.fn() }) }));

const view: VerificationView = {
  network_id: "far",
  attestations: true,
  verify_answers: true,
  asks_per_day: 12,
  status: "suspicious",
  last_check_at: 1_700_000_000,
  counts: { stamped: 9, asked: 4, decoys: 0, pass: 2, fail: 1 },
  checks: [
    {
      rid: "r1", model: "qwen", created_at: 1_700_000_000, asked_at: 1_700_000_010, checked_at: 1_700_000_100,
      outcome: "fail", decoy: false,
      detail: { elapsed_ms: 2500, verdict: { strength: "likely", positions: 40, misses: [{ position: 3, emitted: 11, best: 12, gap: 7.5 }] } },
      reported_at: 1_700_000_200, report_note: null,
    },
    { rid: "r2", model: "qwen", created_at: 1_700_000_000, asked_at: 1_700_000_020, checked_at: null, outcome: "asked", decoy: true, detail: null },
  ],
};

function mount(visitor = true) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <LocaleProvider initialLocale="en">
        <VerificationPanel networkId="far" visitor={visitor} />
      </LocaleProvider>
    </QueryClientProvider>,
  );
}

describe("VerificationPanel", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("shows the network's status, the counts and each check with its misses", async () => {
    mocks.get.mockResolvedValue(view);
    mount();
    expect((await screen.findByTestId("verification-status")).textContent).toBe("Suspicious");
    expect(screen.getByTestId("verification-counts").textContent).toMatch(/9 stamped/);
    const rows = screen.getAllByTestId("verification-check");
    expect(rows.map((row) => row.getAttribute("data-outcome"))).toEqual(["fail", "decoy"]);
    expect(screen.getByTestId("verification-report").textContent).toBe("reported to the principal");
    fireEvent.click(rows[0].querySelector("button")!);
    expect(screen.getByTestId("verification-miss").textContent).toMatch(/Token 3: sent 11, expected 12/);
  });

  it("turns the check off and saves the budget at once, on the membership", async () => {
    mocks.get.mockResolvedValue(view);
    mocks.put.mockResolvedValue({});
    mount();
    fireEvent.click(await screen.findByTestId("verification-verify"));
    await waitFor(() => expect(mocks.put).toHaveBeenCalledWith("/api/ui/memberships/far", { verify_answers: false }));
    fireEvent.change(screen.getByTestId("verification-budget"), { target: { value: "30" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(mocks.put).toHaveBeenLastCalledWith("/api/ui/memberships/far", { asks_per_day: 30 }));
  });

  it("says so when the network does not stamp, and draws nothing off a visitor", async () => {
    mocks.get.mockResolvedValue({ ...view, attestations: false, counts: {}, checks: [] });
    mount();
    expect((await screen.findByTestId("verification-panel")).textContent).toMatch(/does not stamp/);
    cleanup();
    mount(false);
    expect(screen.queryByTestId("verification-panel")).toBeNull();
  });

  it("reads the card's flag", () => {
    expect(stampsAnswers({ attestations: true })).toBe(true);
    expect(stampsAnswers({})).toBe(false);
    expect(stampsAnswers(null)).toBe(false);
  });
});

describe("reportState", () => {
  it("follows a failed check's report and ignores every other check", () => {
    expect(reportState({ outcome: "fail", decoy: false, reported_at: null, report_note: null })).toBe("pending");
    expect(reportState({ outcome: "missing", decoy: true, reported_at: 5, report_note: null })).toBe("reported");
    expect(reportState({ outcome: "tampered", decoy: false, reported_at: 5, report_note: "not_an_admin_stamp" })).toBe("refused");
    expect(reportState({ outcome: "pass", decoy: false, reported_at: null, report_note: null })).toBeNull();
  });
});
