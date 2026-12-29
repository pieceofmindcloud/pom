// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { AnswerReportsPanel, type AnswerReportsView } from "./AnswerReportsPanel";

const mocks = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn() }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  api: { get: mocks.get, post: mocks.post },
}));
vi.mock("../lib/toast", () => ({ useToast: () => ({ success: vi.fn(), fromError: vi.fn() }) }));

const view: AnswerReportsView = {
  principal: true,
  attestations: true,
  reports: [
    {
      rid: "r1", visitor: "visitor-node-id-long", visitor_name: "laptop", entry: "entry-id", entry_name: "hub",
      model: "qwen", created_at: 1_700_000_000, reported_at: 1_700_000_100, outcome: "fail",
      detail: { verdict: { strength: "certain" } }, can_rerun: true, running: false,
      route: [{ node_id: "a", name: "gpu-a", start_layer: 0, end_layer: 12 }, { node_id: "b", name: null, start_layer: 12, end_layer: 24 }],
      rerun: { outcome: "confirmed", detail: { outcome: "fail" }, at: 1_700_000_200 },
    },
    {
      rid: "r2", visitor: "v2", visitor_name: null, entry: "other", entry_name: null,
      model: "qwen", created_at: 1_700_000_000, reported_at: 1_700_000_050, outcome: "missing",
      detail: { reason: "the entry node did not hand the material over within an hour" }, can_rerun: false, running: false,
      route: null, rerun: null,
    },
  ],
};

function mount(shown = true) {
  return render(
    <QueryClientProvider client={new QueryClient()}>
      <LocaleProvider initialLocale="en">
        <AnswerReportsPanel shown={shown} />
      </LocaleProvider>
    </QueryClientProvider>,
  );
}

describe("AnswerReportsPanel", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("lists each report with the machines that ran it and the principal's own run", async () => {
    mocks.get.mockResolvedValue(view);
    mount();
    const rows = await screen.findAllByTestId("answer-report");
    expect(rows.map((row) => row.getAttribute("data-outcome"))).toEqual(["fail", "missing"]);
    expect(screen.getByTestId("answer-report-route").textContent).toBe("Ran on gpu-a (0-11) → b (12-23)");
    expect(screen.getByTestId("answer-report-rerun").textContent).toBe("Confirmed here");
    const buttons = screen.getAllByTestId("answer-report-rerun-button") as HTMLButtonElement[];
    expect(buttons[1].disabled).toBe(true);
  });

  it("runs a report again on this machine", async () => {
    mocks.get.mockResolvedValue(view);
    mocks.post.mockResolvedValue({ started: true });
    mount();
    const buttons = await screen.findAllByTestId("answer-report-rerun-button");
    fireEvent.click(buttons[0]);
    await waitFor(() => expect(mocks.post).toHaveBeenCalledWith("/api/ui/answer-reports/r1/rerun"));
  });

  it("draws nothing off the principal, or with no stamps and no reports", async () => {
    mocks.get.mockResolvedValue({ principal: false, attestations: false, reports: [] });
    const { container } = mount();
    await waitFor(() => expect(mocks.get).toHaveBeenCalled());
    expect(container.querySelector("[data-testid=answer-reports]")).toBeNull();
    cleanup();
    mount(false);
    expect(mocks.get).toHaveBeenCalledTimes(1);
  });
});
