// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation, useNavigate } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CloudModels, groupByModel, modelsByMembership, withMembershipModels } from "./CloudModels";
import { remoteModels } from "../lib/chatModels";

// Without dock windows the screen opens the Chat as the page (`useOpenScreen`).
vi.mock("./pieces/systemApps", () => ({ useOpenScreen: () => useNavigate() }));
import type { ListNetwork } from "./CloudList";

const t = (key: string, values?: Record<string, string | number>) => (values ? `${key}:${JSON.stringify(values)}` : key);
const net = (id: string, extra: Partial<ListNetwork>): ListNetwork => ({
  id, name: id, place: "", distanceKm: null, latency: undefined, joinable: true, incompatible: false, cached: false, ...extra,
});

function Where() {
  const location = useLocation();
  return <p data-testid="where">{location.pathname + location.search}</p>;
}

function mount(networks: ListNetwork[], onLobby = vi.fn()) {
  render(
    <MemoryRouter initialEntries={["/public-networks"]} future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
      <Routes>
        <Route path="/public-networks" element={<CloudModels networks={networks} own={{ name: "Studio", models: ["own-model"] }} labelOf={(name) => (name === "Lab" ? "Lab" : null)} onLobby={onLobby} t={t} />} />
        <Route path="/chat" element={<Where />} />
      </Routes>
    </MemoryRouter>,
  );
  return onLobby;
}

describe("groupByModel", () => {
  it("groups networks by model, reachable and fastest first", () => {
    const groups = groupByModel(
      [
        net("Far", { latency: 300, machines: 4, models: ["qwen"] }),
        net("Near", { latency: 40, machines: 6, models: ["qwen", "kimi"] }),
        net("Lab", { latency: 200, machines: 3, models: ["qwen"], role: "visitor" }),
      ],
      null,
    );
    const qwen = groups.find((group) => group.model === "qwen")!;
    expect(qwen.servers.map((server) => server.network.id)).toEqual(["Lab", "Near", "Far"]);
    expect(qwen.machines).toBe(13);
    expect(qwen.best).toBe(40);
    expect(qwen.pick.network.id).toBe("Lab");
    // A model only reachable networks serve sorts first.
    expect(groups[0].model).toBe("qwen");
  });
});

describe("CloudModels", () => {
  afterEach(cleanup);

  it("uses a model of a joined network in the Chat, by its label", () => {
    mount([net("Lab", { models: ["qwen"], role: "visitor", latency: 80 })]);
    fireEvent.click(screen.getByTestId("cloud-model-use-qwen"));
    expect(screen.getByTestId("where").textContent).toBe("/chat?model=qwen%40Lab");
  });

  it("uses the own network's model directly", () => {
    mount([]);
    fireEvent.click(screen.getByTestId("cloud-model-use-own-model"));
    expect(screen.getByTestId("where").textContent).toBe("/chat?model=own-model");
  });

  it("offers no join for a model only a network on another release serves", () => {
    mount([net("Newer", { models: ["ornith"], incompatible: true })]);
    expect(screen.queryByTestId("cloud-model-use-ornith")).toBeNull();
    expect(screen.getByTestId("cloud-model-update-ornith")).toBeTruthy();
  });

  it("opens the best network's lobby for a model no joined network serves", () => {
    const onLobby = mount([net("Far", { models: ["kimi"], latency: 300 }), net("Near", { models: ["kimi"], latency: 40 })]);
    fireEvent.click(screen.getByTestId("cloud-model-use-kimi"));
    expect(onLobby).toHaveBeenCalledWith("Near");
  });
});

describe("a joined network's models", () => {
  const served = modelsByMembership(remoteModels([
    { id: "qwen@Harbor", x_pom: { network: "Harbor", network_id: "fp-harbor", status: "available" } },
    { id: "kimi@Harbor", x_pom: { network: "Harbor", network_id: "fp-harbor", status: "available" } },
    { id: "gemma@Hidden", x_pom: { network: "Hidden", network_id: "fp-hidden", status: "unreachable" } },
    { id: "own-model" },
  ]));
  const memberships = [
    { network_id: "fp-harbor", name: "Harbor", role: "visitor", validator: false },
    { network_id: "fp-hidden", name: "Hidden", role: "worker", validator: false },
    { network_id: "fp-quiet", name: "Quiet", role: "visitor", validator: false },
  ];

  it("come from what /v1/models names of each network, without the network suffix", () => {
    expect(served.get("fp-harbor")).toEqual(["qwen", "kimi"]);
    expect(served.get("fp-hidden")).toEqual(["gemma"]);
    expect(served.has("own-model")).toBe(false);
  });

  it("join a listed network that published none, and a joined network the list lacks gets a row", () => {
    const merged = withMembershipModels([net("fp-harbor", { name: "Harbor", role: "visitor" }), net("Far", { models: ["qwen"] })], memberships, served);
    expect(merged.find((n) => n.id === "fp-harbor")?.models).toEqual(["qwen", "kimi"]);
    expect(merged.find((n) => n.id === "Far")?.models).toEqual(["qwen"]);
    expect(merged.find((n) => n.id === "fp-hidden")).toMatchObject({ name: "Hidden", role: "worker", models: ["gemma"] });
    expect(merged.some((n) => n.id === "fp-quiet")).toBe(false);

    const groups = groupByModel(merged, null);
    const qwen = groups.find((g) => g.model === "qwen");
    expect(qwen?.pick).toMatchObject({ reachable: true, network: { name: "Harbor" } });
    expect(groups.find((g) => g.model === "gemma")?.pick.reachable).toBe(true);
  });

  it("are not repeated when the network also published them", () => {
    const merged = withMembershipModels([net("fp-harbor", { name: "Harbor", models: ["qwen"] })], memberships, served);
    expect(merged[0].models).toEqual(["qwen", "kimi"]);
  });
});
