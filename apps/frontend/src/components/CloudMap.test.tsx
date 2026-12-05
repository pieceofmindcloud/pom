// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { clampView, CloudMap, clusterPoints, dotRadius, latencyColor, zoomView, type MapNetwork } from "./CloudMap";
import { sortNetworks, type ListNetwork } from "./CloudList";
import { cloudTotals } from "./CloudTotals";
import { project } from "../lib/worldOutline";

const t = (key: string, values?: Record<string, string | number>) => (values ? `${key}:${JSON.stringify(values)}` : key);

const network = (id: string, extra: Partial<MapNetwork> = {}): MapNetwork => ({
  id, name: id, place: "Somewhere", latitude: 10, longitude: 20, latency: undefined,
  joinable: false, incompatible: false, ...extra,
});

describe("CloudMap", () => {
  afterEach(cleanup);

  it("places a dot per network, coloured by its latency", () => {
    render(<CloudMap networks={[network("fast", { latency: 30 }), network("far", { latency: 420, latitude: -30, longitude: 140 })]} viewer={null} onSelect={() => undefined} t={t} />);
    expect(screen.getByTestId("cloud-dot-fast").getAttribute("data-latency")).toBe("30");
    expect(screen.getByTestId("cloud-dot-far").getAttribute("data-latency")).toBe("420");
    expect(latencyColor(30)).toContain("lime");
    expect(latencyColor(420)).toContain("rose");
    expect(latencyColor(undefined)).toContain("faint");
  });

  it("pins this machine and links it to the networks it is in", () => {
    render(
      <CloudMap
        networks={[network("work", { role: "worker" }), network("visit", { role: "visitor", latitude: 50, longitude: 8 }), network("other", { latitude: 35, longitude: 139 })]}
        viewer={{ latitude: -23.5, longitude: -46.6, label: "Studio" }}
        onSelect={() => undefined}
        t={t}
      />,
    );
    expect(screen.getByTestId("cloud-you")).toBeTruthy();
    expect(screen.getByTestId("cloud-link-work")).toBeTruthy();
    expect(screen.getByTestId("cloud-link-visit")).toBeTruthy();
    expect(screen.queryByTestId("cloud-link-other")).toBeNull();
  });

  it("offers to set the location when it is not known, and opens a network on click", () => {
    const onSelect = vi.fn();
    const onSetLocation = vi.fn();
    render(<CloudMap networks={[network("a")]} viewer={null} onSelect={onSelect} onSetLocation={onSetLocation} t={t} />);
    fireEvent.click(screen.getByTestId("cloud-set-location"));
    expect(onSetLocation).toHaveBeenCalled();
    fireEvent.mouseEnter(screen.getByTestId("cloud-dot-a"));
    expect(screen.getByTestId("cloud-hover").textContent).toMatch(/Somewhere/);
    fireEvent.click(screen.getByTestId("cloud-dot-a"));
    expect(onSelect).toHaveBeenCalledWith("a");
  });

  it("projects coordinates and sizes dots by machines", () => {
    expect(project(0, 0)).toEqual({ x: 180, y: 90 });
    expect(project(-80, 10).y).toBe(148);
    expect(dotRadius(undefined)).toBeLessThan(dotRadius(25));
    expect(dotRadius(10_000)).toBe(4.2);
  });
});

describe("map zoom and clusters", () => {
  afterEach(cleanup);

  it("merges close networks into a numbered dot that zooms in when clicked", () => {
    render(
      <CloudMap
        networks={[network("a", { latitude: 40, longitude: -3 }), network("b", { latitude: 40.5, longitude: -3.5 }), network("c", { latitude: -33, longitude: 151 })]}
        viewer={null}
        onSelect={() => undefined}
        t={t}
      />,
    );
    expect(screen.getByTestId("cloud-cluster-2")).toBeTruthy();
    expect(screen.getByTestId("cloud-dot-c")).toBeTruthy();
    const svg = screen.getByRole("img");
    expect(svg.getAttribute("data-zoom")).toBe("1.00");
    fireEvent.click(screen.getByTestId("cloud-cluster-2"));
    expect(Number(svg.getAttribute("data-zoom"))).toBeGreaterThan(1);
    fireEvent.click(screen.getByTestId("cloud-zoom-fit"));
    expect(svg.getAttribute("data-zoom")).toBe("1.00");
    fireEvent.click(screen.getByTestId("cloud-zoom-in"));
    expect(svg.getAttribute("data-zoom")).toBe("1.50");
  });

  it("keeps the view inside the world", () => {
    expect(clampView({ x: -50, y: -50, w: 1000, h: 1000 })).toEqual({ x: 0, y: 0, w: 360, h: 148 });
    const zoomed = zoomView({ x: 0, y: 0, w: 360, h: 148 }, 2, { x: 180, y: 74 });
    expect(zoomed.w).toBe(180);
    expect(zoomed.x).toBe(90);
    expect(clusterPoints([{ id: "a", x: 0, y: 0 }, { id: "b", x: 1, y: 1 }, { id: "c", x: 50, y: 50 }], 6).map((g) => g.ids)).toEqual([["a", "b"], ["c"]]);
  });
});

describe("cloudTotals", () => {
  it("adds what the networks published and finds the nearest measured one", () => {
    const totals = cloudTotals(
      [
        { name: "A", publisherKey: "a", joinable: true, latency: 120 },
        { name: "B", publisherKey: "b", joinable: false, latency: 40 },
        { name: "C", publisherKey: "c", joinable: true, latency: undefined },
      ],
      {
        a: { nodeCount: 3, averageLatencyMs: null, vramTotalMb: 48 * 1024, models: ["qwen", "kimi"] },
        b: { nodeCount: 5, averageLatencyMs: null, vramTotalMb: null, models: ["qwen"] },
      },
    );
    expect(totals).toMatchObject({ networks: 3, publishing: 2, machines: 8, vramMb: 48 * 1024, models: 2, joinable: 2 });
    expect(totals.nearest).toEqual({ name: "B", latency: 40 });
  });
});

describe("sortNetworks", () => {
  const item = (id: string, extra: Partial<ListNetwork>): ListNetwork => ({ id, name: id, place: "", distanceKm: null, latency: undefined, joinable: true, incompatible: false, cached: false, ...extra });
  it("orders by the chosen value and puts what lacks it last", () => {
    const list = [item("b", { latency: 200, machines: 3 }), item("a", { latency: 40 }), item("c", { machines: 30 })];
    expect(sortNetworks(list, "latency").map((n) => n.id)).toEqual(["a", "b", "c"]);
    expect(sortNetworks(list, "machines").map((n) => n.id)).toEqual(["c", "b", "a"]);
    expect(sortNetworks(list, "name").map((n) => n.id)).toEqual(["a", "b", "c"]);
  });
});
