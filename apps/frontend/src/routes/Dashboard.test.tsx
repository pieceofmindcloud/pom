// @vitest-environment jsdom
/**
 * The empty network in the extended view shows a single message.
 *
 * Before the fix, with `c.peers.length === 0` the extended view drew two
 * stacked messages: the `dashboard.noMachines` panel inside the scroll
 * area and the `dashboard.emptyNetwork` overlay anchored to the bottom. The
 * overlay is gone, and this test confirms that only one shows.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Dashboard } from "./Dashboard";
import { MemoryRouter } from "react-router-dom";
import { LocaleProvider } from "../i18n/provider";
import { fakeCluster, fakeNode, fakePeer, fakeSlicePeer } from "../test/fixtures";
import { keys } from "../lib/queries";
import type { DeploymentRow } from "../lib/api";
import type { ImageDeployment } from "../lib/types";
import { ProfileProvider } from "../lib/profile";
import type { NodeInfo, RuntimeParams } from "../lib/types";
import type { PipelineRouteCost } from "../components/PipelineGatewayNode";

const deploymentParams: RuntimeParams = {
  n_gpu_layers: 99,
  n_ctx: 8192,
  offload_kqv: true,
  fit_memory: true,
  fit_memory_margin_mb: 256,
  n_batch: 512,
  max_new_tokens: 256,
  max_sessions: 1,
  prefill_chunk_tokens: 512,
  prefill_max_inflight_chunks: 2,
  temperature: 0.7,
  top_p: 0.95,
  top_k: 40,
  repeat_penalty: 1.1,
  repeat_last_n: 64,
  no_thinking: true,
  no_embeddings: false,
  speculative_decoding_enabled: false,
  speculative_k: 4,
  speculative_lookup_window: 3,
  mtp_enabled: false,
  mtp_draft_tokens: 3,
  mtp_min_probability: 0.1,
  unload_if_idle: false,
  idle_minutes: 60,
};

function deploymentRow(
  deployId: string,
  options: { isDefault: boolean; activeVersion: number; versions?: number[] },
): DeploymentRow {
  const nodes = [{
    node_id: "a",
    hostname: "a",
    start_layer: 0,
    end_layer: 31,
    peer_index: 0,
    peer_count: 1,
    primary: true,
    config: { ...deploymentParams },
  }];
  const versions = (options.versions ?? [1]).map((version) => ({
    version,
    created_at: "2026-09-11T15:00:00Z",
    created_by: "a",
    params: { ...deploymentParams },
    nodes,
  }));
  return {
    deployment: {
      deployment_version: 2,
      deploy_id: deployId,
      kind: "whole",
      model: { label: "qwen35", total_layers: 32 },
      created_at: "2026-09-11T15:00:00Z",
      created_by: "a",
      activated_at: "2026-09-11T15:00:00Z",
      nodes,
      versions,
      active_version: options.activeVersion,
    },
    serving: true,
    is_default: options.isDefault,
    holders: ["a"],
  };
}

function mount(
  cluster = fakeCluster([], "qwen35"),
  profile: "admin" | "worker" | "visitor" = "admin",
  rttMeasurements?: { from_node_id: string; to_node_id: string; rtt_ms: number; transport: string }[],
  nodeOverride?: Partial<NodeInfo> | null,
  deployments?: { node_id: string; deployments: DeploymentRow[] },
  pipelineRoutes?: PipelineRouteCost[],
  images?: ImageDeployment[],
  memberships?: unknown,
) {
  // active_model is set, but there are no peers: the estendida view shows
  // "Nenhuma maquina na rede" in its panel.
  if (cluster.peers.length === 0) {
    cluster.total_layers = 0;
    cluster.covered_layers = 0;
    cluster.complete = false;
  }
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity, refetchInterval: false } },
  });
  // useQuery will read from the cache immediately.
  client.setQueryData(keys.cluster, cluster);
  if (memberships) client.setQueryData(keys.memberships, memberships);
  if (rttMeasurements || pipelineRoutes) {
    client.setQueryData(keys.networkRtt(rttMeasurements ? ["a", "b"] : []), {
      measurements: rttMeasurements ?? [],
      pipeline_routes: pipelineRoutes?.map((route) => ({
        node_ids: route.nodeIds,
        legs_ms: route.legsMs,
        rtt_ms: route.rttMs ?? null,
        network_ms: route.networkMs ?? null,
        total_ms: route.totalMs ?? null,
        return_mode: route.returnMode ?? null,
      })),
    });
  }
  if (deployments) client.setQueryData(keys.deployments, deployments);
  if (images) client.setQueryData(keys.imageDeployments, { deployments: images });
  const defaultNode = {
    node_id: "no-0", short_id: "no-0", hostname: "no-0",
    role: "peer" as const, profile, connection_key: "",
    p2p_port: 42777, gateway_port: 8080, inference_port: 8181,
    config: null,
    status: { state: "disabled" as const, detail: "", pid: 0, restarts: 0,
      log_path: null, reported_total_layers: 0, changed_at: "" },
    system: { hostname: "no-0", os: "linux", arch: "x86_64", cpu_count: 4, load_avg: [], ram: { total_mb: 16384, used_mb: 4096, available_mb: 12288, used_pct: 25 }, gpu_kind: "none", gpu_note: null, gpus: [], gpu_processes: [], wired_mb: 0, disk: { total_mb: 100000, free_mb: 50000, mount_point: "/" }, sampled_at: "2026-08-15T00:00:00Z" }, peer_count: 0, load: 0,
    active_model: "", build_commit: "abc1234", dev_update: false,
  } satisfies Partial<NodeInfo>;
  if (nodeOverride !== null) {
    client.setQueryData(keys.node, { ...defaultNode, ...nodeOverride });
  }
  return render(
    <QueryClientProvider client={client}>
      <LocaleProvider initialLocale="pt-BR">
        <ProfileProvider initialProfile={profile}>
          <MemoryRouter future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>
            <Dashboard />
          </MemoryRouter>
        </ProfileProvider>
      </LocaleProvider>
    </QueryClientProvider>,
  );
}

describe("Dashboard", () => {
  afterEach(cleanup);

  it("offers the networks this machine joined, and shows another one read-only", () => {
    const remote = { network_id: "net-b", name: "POM-NETWORK", label: "POM-NETWORK", role: "worker", state: "connected", peers: 4 };
    mount(fakeCluster([], "qwen35"), "admin", undefined, undefined, undefined, undefined, undefined, {
      own: { network_id: "net-a", name: "salem-gpus", role: "admin", state: "alone", peers: 1 },
      remote: [remote],
      worker_network_id: "net-b",
    });
    // Below the stats bar, out of the band the window's title bar slides over.
    const toolbar = screen.getByTestId("dashboard-toolbar");
    const picker = screen.getByTestId("dashboard-network-picker");
    expect(toolbar.compareDocumentPosition(picker) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    const buttons = Array.from(picker.querySelectorAll("button"));
    expect(buttons.map((button) => button.textContent)).toEqual(["salem-gpus", "POM-NETWORKWorker"]);
    expect(buttons[0].getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(buttons[1]);
    const after = screen.getByTestId("dashboard-network-picker");
    expect(after.querySelectorAll("button")[1].getAttribute("aria-pressed")).toBe("true");
    expect(after.textContent).toContain("Somente leitura");
  });

  it("asks another network for no route that takes the connection key", async () => {
    const asked: string[] = [];
    const served = fakeCluster([fakeSlicePeer("me", 0, 23)], "qwen35");
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
      const url = String(input);
      asked.push(url);
      const body = url.includes("/api/ui/cluster") ? served : url.includes("network-deployments") ? { full: false, deployments: [] } : null;
      return body === null
        ? new Response(JSON.stringify({ error: "not here" }), { status: 404, headers: { "Content-Type": "application/json" } })
        : new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });
    });
    try {
      const remote = { network_id: "net-b", name: "POM-NETWORK", label: "POM-NETWORK", role: "worker", state: "connected", peers: 4 };
      mount(fakeCluster([], "qwen35"), "admin", undefined, undefined, undefined, undefined, undefined, {
        own: { network_id: "net-a", name: "salem-gpus", role: "admin", state: "alone", peers: 1 },
        remote: [remote],
        worker_network_id: "net-b",
      });
      asked.length = 0;
      fireEvent.click(Array.from(screen.getByTestId("dashboard-network-picker").querySelectorAll("button"))[1]);
      await waitFor(() => expect(asked.some((url) => url.includes("/api/ui/cluster"))).toBe(true));
      await waitFor(() => expect(screen.getByTestId("dashboard-toolbar")).toBeTruthy());
      for (const path of ["/api/ui/deployments", "/api/ui/image-deployments", "/api/ui/audio-deployments", "/api/ui/chat/telemetry"]) {
        expect(asked.filter((url) => url.endsWith(path) || url.includes(`${path}?`))).toEqual([]);
      }
    } finally {
      fetchSpy.mockRestore();
    }
  });

  it("renders a single message with the empty network in the extended view", async () => {
    mount();

    await waitFor(() => {
      expect(screen.queryByText("Fluxo")).toBeTruthy();
    });

    act(() => {
      fireEvent.click(screen.getByText("Detalhes"));
    });

    // The estendida view panel shows the empty-state message. The
    // hidden PipelineRail also renders this text by coincidence
    // (pipeline.empty shares the same string in pt-BR), so getAllByText
    // finds more than one: we only care that the overlay that used to
    // stack on top is gone.
    await waitFor(() => {
      const visible = screen.getAllByText(/Nenhuma m.quina na rede/i)
        .filter((el) => el.closest(".hidden") == null);
      expect(visible.length).toBe(1);
    });

    // The absolute overlay that used to render alongside the panel is gone.
    expect(screen.queryByText("A rede esta vazia")).toBeNull();
  });

  it("shows an image deployment with no LLM served, in the Flow, with its undeploy", async () => {
    const replica = (node_id: string) => ({ node_id, hostname: node_id, status: "ready", in_flight: 0 });
    const image: ImageDeployment = {
      deploy_id: "img-1", name: "Z-Image", recorded: true, active_version: 1, serving: true, components: [],
      stages: [
        { component: "text_encoder", file: { name: "q", size_bytes: 1 }, replicas: [replica("a")] },
        { component: "diffusion", file: { name: "z", size_bytes: 1 }, replicas: [replica("b"), replica("c")] },
        { component: "vae", file: { name: "ae", size_bytes: 1 }, replicas: [replica("a")] },
      ],
    };
    mount(fakeCluster([], ""), "admin", undefined, undefined, undefined, undefined, [image]);
    expect(await screen.findByTestId("image-pipeline-map")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Fluxo/ }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByTestId("map-replica-diffusion-c")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Desimplantar" })).toBeTruthy();
    expect(screen.getByRole("button", { name: /Adicionar réplica/ })).toBeTruthy();
  });

  it("without an active model hides Add and opens Details by default", async () => {
    mount(fakeCluster([], ""));

    const details = await screen.findByRole("button", { name: /Detalhes/ });
    const flow = screen.getByRole("button", { name: /Fluxo/ });
    expect(details.getAttribute("aria-pressed")).toBe("true");
    expect(flow.getAttribute("aria-pressed")).toBe("false");
    expect(screen.queryByRole("button", { name: "Adicionar" })).toBeNull();
    expect(screen.getAllByText(/Nenhuma m.quina na rede/i).some((el) => el.closest(".hidden") == null)).toBe(true);
  });

  it("shows the RTT of the deployment edges in the Dashboard flow", async () => {
    const cluster = fakeCluster([
      fakeSlicePeer("a", 0, 15),
      fakeSlicePeer("b", 16, 31),
    ], "qwen35");
    cluster.routing_edges = [{
      from_node_id: "a",
      to_node_id: "b",
      model_id: "qwen35",
      from_end_layer: 15,
      to_start_layer: 16,
    }];

    mount(cluster, "admin", [{
      from_node_id: "a",
      to_node_id: "b",
      rtt_ms: 7.4,
      transport: "p2p",
    }]);

    await waitFor(() => expect(screen.getByText("RTT 7.4 ms")).toBeTruthy());
  });

  it("shows the route cost of a whole model with a single head", async () => {
    const cluster = fakeCluster([fakeSlicePeer("head", 0, 31)], "qwen35");

    mount(cluster, "admin", undefined, undefined, undefined, [
      // Direct response: half the outbound RTT (5) and half the return one (3).
      { nodeIds: ["head", "gateway"], legsMs: [5, 3], computeMs: null, networkMs: 4, returnMode: "direct" },
    ]);

    await waitFor(() => {
      const gateway = screen.getByRole("heading", { name: "Gateway" }).closest("article") as HTMLElement;
      expect(gateway.textContent).not.toContain("não medido");
      expect(screen.getByTestId("pipeline-total").textContent).toBe("4.0 ms");
    });
    fireEvent.click(screen.getByTestId("pipeline-gateway-open"));
    expect(screen.getByTestId("pipeline-route").textContent).toMatch(/head.*4\.0 ms/);
  });

  /**
   * The coverage comes from what the peers announce in the gossip, not from
   * reading each one: a machine whose announced address died keeps contributing
   * layers. Showing "complete" in green in that state is the worst the screen can
   * do - the operator believes in a closed pipeline that nobody can
   * query.
   */
  it("does not treat coverage as confirmed when one of its machines could not be read", async () => {
    const cluster = fakeCluster([
      fakeSlicePeer("a", 0, 15),
      { ...fakeSlicePeer("b", 16, 31), rediscovering: true },
    ], "qwen35");
    cluster.model_inventory = [{
      model_id: "qwen35",
      total_layers: 32,
      covered_layers: 32,
      coverage: [],
      complete: true,
      unreadable_nodes: ["b"],
    }];

    mount(cluster);

    await waitFor(() =>
      expect(screen.getByText("1 máquina desta cobertura não pôde ser lida")).toBeTruthy(),
    );
  });

  it("hides add and undeploy for a regular node", async () => {
    const cluster = fakeCluster([
      fakeSlicePeer("a", 0, 15),
      fakeSlicePeer("b", 16, 31),
    ], "qwen35");

    mount(cluster, "worker");

    // The view selector does not exist on this profile: Flow is the only view.
    await waitFor(() => expect(screen.getByLabelText("Modelo")).toBeTruthy());
    expect(screen.queryByRole("button", { name: "Adicionar" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Desimplantar" })).toBeNull();
  });

  /**
   * The Dashboard has two views of the same cluster, and Details are cluster
   * operation: the cards carry each machine's internal state and the buttons to
   * release a slice, remove from the pipeline and take off the network. Outside
   * `admin` Flow is left, and where there is a single view there is nothing to choose.
   */
  it("denies Details to the node profile and removes the view selector from the screen", async () => {
    const cluster = fakeCluster([
      fakeSlicePeer("a", 0, 15),
      fakeSlicePeer("b", 16, 31),
    ], "qwen35");

    mount(cluster, "worker");

    await waitFor(() => expect(screen.getByLabelText("Modelo")).toBeTruthy());
    expect(screen.queryByRole("button", { name: /Detalhes/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Fluxo/ })).toBeNull();
  });

  it("keeps both views and the selector for the administrator", async () => {
    const cluster = fakeCluster([
      fakeSlicePeer("a", 0, 15),
      fakeSlicePeer("b", 16, 31),
    ], "qwen35");

    mount(cluster, "admin");

    await waitFor(() => expect(screen.getByRole("button", { name: /Fluxo/ })).toBeTruthy());
    expect(screen.getByRole("button", { name: /Fluxo/ }).getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByRole("button", { name: /Detalhes/ })).toBeTruthy();
  });

  it("shows add and undeploy for the administrator", async () => {
    const cluster = fakeCluster([
      fakeSlicePeer("a", 0, 15),
      fakeSlicePeer("b", 16, 31),
    ], "qwen35");

    mount(cluster, "admin");

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Adicionar" })).toBeTruthy();
      expect(screen.getByRole("button", { name: "Desimplantar" })).toBeTruthy();
    });
  });

  it("undeploys the model selected on the map, not the first one", async () => {
    const other = { model_id: "glm", start_layer: 0, end_layer: 15, total_layers: 16, supports_inference: true };
    const cluster = fakeCluster([
      fakeSlicePeer("ksia", 0, 31),
      fakeSlicePeer("salem", 0, 15, { model: "glm", total_layers: 16, capabilities: [other] }),
    ], "qwen35");

    mount(cluster, "admin");

    fireEvent.click(await screen.findByRole("button", { name: /glm$/ }));
    expect(screen.getByRole("button", { name: /glm$/ }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Desimplantar" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog.textContent).toContain("salem");
    expect(dialog.textContent).not.toContain("ksia");
  });

  it("uses the default deployment to keep the properties on the map", async () => {
    const stale = deploymentRow("d-stale", {
      isDefault: false,
      activeVersion: 2,
      versions: [1],
    });
    const current = deploymentRow("d-current", {
      isDefault: true,
      activeVersion: 1,
    });

    mount(
      fakeCluster([fakeSlicePeer("a", 0, 31)], "qwen35"),
      "admin",
      undefined,
      undefined,
      { node_id: "a", deployments: [stale, current] },
    );

    await waitFor(() => {
      expect(screen.getAllByRole("button", { name: "Ocultar propriedades da implantação" })
        .some((button) => button.className.includes("w-8"))).toBe(true);
    });
    expect(screen.getByText(/d-curren/)).toBeTruthy();
  });

  it("shows the plugin engine section in the properties when the version runs on it", async () => {
    const strata = deploymentRow("d-strata", { isDefault: true, activeVersion: 1 });
    Object.assign(strata.deployment.versions[0].params, { inference_service: "strata" });

    mount(
      fakeCluster([fakeSlicePeer("a", 0, 31)], "qwen35"),
      "admin",
      undefined,
      undefined,
      { node_id: "a", deployments: [strata] },
    );

    // Without the service announced in the cluster, the engine shows by the plugin's code.
    expect(await screen.findByText("Configurações do strata")).toBeTruthy();
  });

  it.each(["worker", "visitor"] as const)(
    "shows the local slice and does not turn the cluster coverage into an alarm in the %s profile",
    async (profile) => {
      const cluster = fakeCluster([
        fakeSlicePeer("self", 4, 11, {
          is_self: true,
          node: fakeNode({ node_id: "self", short_id: "self", profile }),
        }),
      ]);
      cluster.active_model = "";
      cluster.total_layers = 0;
      cluster.covered_layers = 0;
      cluster.complete = false;
      cluster.model_inventory = [];

      mount(cluster, profile, undefined, {
        ...fakeNode({ node_id: "self", short_id: "self", profile, load: 0 }),
        config: {
          ...fakeNode().config,
          model_path: "/models/qwen.gguf",
          model_label: "qwen35",
          deploy_id: "deploy-qwen",
          deployment_name: "qwen35",
          start_layer: 4,
          end_layer: 11,
          total_layers: 32,
        } as NodeInfo["config"],
      });

      await waitFor(() => expect(screen.getByText("Fatia deste nó")).toBeTruthy());
      expect(screen.getAllByText("L4–11").length).toBeGreaterThan(0);
      expect(screen.getAllByText("qwen35").length).toBeGreaterThan(0);
      expect(screen.queryByText("pipeline incompleto")).toBeNull();
      expect(screen.queryByText("nenhum modelo atribuído")).toBeNull();
    },
  );

  it("says the local data is unknown when the profile cannot read it", async () => {
    const cluster = fakeCluster([
      fakePeer({ node_id: "self", is_self: true, load: null }),
    ], "");
    cluster.total_layers = 0;
    cluster.covered_layers = 0;
    cluster.complete = false;

    mount(cluster, "visitor", undefined, null);

    await waitFor(() => expect(screen.getAllByText("Os dados ao vivo deste nó estão indisponíveis").length).toBeGreaterThan(0));
    expect(screen.queryByText("pipeline incompleto")).toBeNull();
    expect(screen.queryByText("nenhum modelo atribuído")).toBeNull();
  });
});
