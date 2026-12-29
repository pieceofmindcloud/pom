// @vitest-environment jsdom
/**
 * Who can flip the cluster's TLS, and what someone who cannot sees.
 *
 * The real authority is the server's (`save_tls` answers 403 outside the
 * principal). What is asserted here is that the screen does not lie before the
 * click: on the principal the switch works, and on an ordinary node it shows
 * disabled for use but the **state** stays visible - hiding the panel would leave
 * the operator of an ordinary node nowhere to see whether their machine's traffic is encrypted.
 */
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { NetworkParticipants, NetworkSettings } from "./NetworkSettings";
import { api } from "../lib/api";

const queryMocks = vi.hoisted(() => ({
  lanAddress: null as boolean | null,
  node: {
    data: {
      hostname: "infer-box",
      node_id: "a",
      p2p_port: 42777,
      gateway_port: 8080,
      inference_port: 8181,
      profile: "worker",
      authority_level: "primary" as "primary" | null,
      role: "principal",
      detached: false,
      advertise_addr: null,
      effective_address: "127.0.0.1:42777",
      thermal: { limit_c: 85, hysteresis_c: 8, cooldown_secs: 30 },
    },
  },
  cluster: { data: { peers: [] } },
  nodes: { data: [], isError: false, isLoading: false },
  networkInfo: {
    data: {
      network: {
        public_name: "Rede de teste",
        organization: "POM",
        description: "Uma rede para testar",
        rules: "Respeite os peers",
        channels: "#pom",
        country_code: "BR",
        country_name: "Brasil",
        city: "Curitiba",
        geo_label: "com.br.curitiba.node",
        listing: "private",
        admission: "ask",
        connections: "own_relays",
        accepted_enrollments: ["worker", "visitor"],
        location: { latitude: -25.4, longitude: -49.2 },
      },
      can_edit: false,
    },
  },
  /** Whether the internet reaches this machine, as the relay report says. */
  relayReachable: true,
  firewall: {
    data: null as any,
    refetch: vi.fn(async () => undefined),
  },
}));

vi.mock("../lib/guide", () => ({
  useGuideActions: () => ({ complete: vi.fn(async () => {}), dismiss: vi.fn(async () => {}) }),
}));
vi.mock("../lib/api", () => ({
  api: {
    get: vi.fn(async (path: string) => path.includes("directory-host")
      ? Promise.reject(new Error("no route"))
      : path.endsWith("/network/relay")
        ? { everyone: false, cluster: true, transfers: true, fixed: { everyone: false, no_cluster: false, no_transfers: false }, reachable: queryMocks.relayReachable, serving: queryMocks.relayReachable }
        : queryMocks.networkInfo.data),
    post: vi.fn(async (path: string, body: unknown) => path.endsWith("/settings") ? { network: body, can_edit: true } : undefined),
  },
}));
vi.mock("../lib/toast", () => ({
  useToast: () => ({ success: vi.fn(), fromError: vi.fn() }),
}));
// Tested on its own (`components/AnswerReportsPanel.test.tsx`); it reads its
// own query, which this file's mocked hooks do not provide.
vi.mock("../components/AnswerReportsPanel", () => ({ AnswerReportsPanel: () => null }));
const admissionMocks = vi.hoisted(() => ({
  admissions: { data: [] as unknown[], refetch: vi.fn() },
  decide: vi.fn(),
}));
vi.mock("../lib/admissions", () => ({
  useAdmissions: () => admissionMocks.admissions,
  admissionsApi: { decide: admissionMocks.decide },
}));
vi.mock("../lib/queries", () => ({
  useMemberships: () => ({ data: undefined }),
  useNode: () => queryMocks.node,
  useCluster: () => queryMocks.cluster,
  usePlugins: () => ({ data: [] }),
  useNetworkInfo: () => queryMocks.networkInfo,
  useWindowsFirewall: () => queryMocks.firewall,
  useLanDiscovery: () => ({ data: { networks: [], services: 0, lan_address: queryMocks.lanAddress } }),
  useAdminNodes: (enabled = true) => (enabled ? queryMocks.nodes : { data: undefined }),
  useInvalidate: () => vi.fn(),
}));

describe("NetworkSettings", () => {
  afterEach(cleanup);

  it("does not show the preferences that now live on the Preferences screen", () => {
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    expect(screen.queryByText("Proteção térmica da GPU")).toBeNull();
    expect(screen.queryByText("Hugging Face")).toBeNull();
    expect(screen.queryByText("Criptografia entre nós")).toBeNull();
  });

  it("keeps the network accessible to infer, without listing peers, and sends a request", async () => {
    queryMocks.node.data.profile = "visitor";
    queryMocks.nodes.data = [{
      node_id: "outro",
      short_id: "outro",
      hostname: "salem",
      addr: "127.0.0.1:8081",
      role: "worker",
      is_self: false,
      connected: true,
      blocked: false,
      verified: true,
    }];

    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    expect(screen.getAllByText("visitor").length).toBeGreaterThan(0);
    // The role is decided at admission: there is no upgrade in place.
    expect(screen.queryByRole("button", { name: /pedir para virar node/i })).toBeNull();
    expect(screen.getByText(/pedir admissão de novo como nó da rede/)).toBeTruthy();
    expect(screen.queryByText("Nós conhecidos")).toBeNull();
    expect(screen.queryByText("salem")).toBeNull();
    expect(vi.mocked(api.post)).not.toHaveBeenCalledWith("/api/ui/network/request-node");
  });

  it("shows the network information to an infer without offering editing", () => {
    queryMocks.node.data.profile = "visitor";
    queryMocks.node.data.authority_level = null;
    queryMocks.networkInfo.data.network.description = "# Uma descrição formatada";
    queryMocks.networkInfo.data.network.rules = "- Regra em Markdown";
    queryMocks.networkInfo.data.network.channels = "[Discord](https://discord.example)";
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    expect(screen.getByText("Sobre esta rede")).toBeTruthy();
    expect(screen.getByText("Rede de teste")).toBeTruthy();
    expect(screen.getByText("Somente leitura")).toBeTruthy();
    expect(screen.getByRole("heading", { name: "Uma descrição formatada" })).toBeTruthy();
    expect(screen.getByText("Regra em Markdown")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Discord" })).toBeTruthy();
    expect(screen.queryByText("# Uma descrição formatada")).toBeNull();
    expect(screen.queryByRole("button", { name: "Salvar detalhes da rede" })).toBeNull();
  });

  it("edits description, rules and channels as plain text, with no Markdown preview", () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    queryMocks.networkInfo.data.network.description = "# Descrição da rede\n\nTexto inicial";
    queryMocks.networkInfo.data.network.rules = "- Seja gentil";

    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    expect((screen.getByLabelText(/^Descrição/) as HTMLTextAreaElement).value).toBe("# Descrição da rede\n\nTexto inicial");
    expect(screen.getByLabelText(/^Descrição/).tagName).toBe("TEXTAREA");
    expect(screen.getByLabelText(/^Regras da rede/).tagName).toBe("TEXTAREA");
    expect(screen.queryByTestId("markdown-preview-description")).toBeNull();
    expect(screen.queryByTestId("markdown-preview-rules")).toBeNull();
  });

  it("offers editing to the administrator and no card on this screen", async () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    // Editable fields, and one Save only, in the bar a change brings.
    expect(screen.getByLabelText(/^Regras da rede/).tagName).toBe("TEXTAREA");
    expect(screen.queryByText("Cartão da rede")).toBeNull();
    expect(screen.queryByRole("button", { name: "Salvar detalhes da rede" })).toBeNull();
    fireEvent.change(screen.getByLabelText(/^Regras da rede/), { target: { value: "- Nova regra" } });
    expect(screen.getAllByRole("button", { name: "Salvar detalhes da rede" })).toHaveLength(1);
    fireEvent.click(screen.getByRole("button", { name: "Salvar detalhes da rede" }));
    await waitFor(() => expect(vi.mocked(api.post)).toHaveBeenCalledWith("/api/ui/network/settings", expect.anything()));
  });

  it("keeps the Save of the long form at the screen's bottom while something changed", async () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    queryMocks.networkInfo.data.network.rules = "- Seja gentil";
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    expect(screen.queryByTestId("save-bar")).toBeNull();
    const rules = screen.getByLabelText(/^Regras da rede/) as HTMLTextAreaElement;
    fireEvent.change(rules, { target: { value: "- Seja gentil\n- Sem spam" } });
    const bar = screen.getByTestId("save-bar");
    expect(bar.className).toContain("sticky");
    expect(bar.textContent).toContain("Alterações não salvas");

    // Discard puts the saved value back and the bar leaves.
    fireEvent.click(within(bar).getByRole("button", { name: "Descartar alterações" }));
    expect((screen.getByLabelText(/^Regras da rede/) as HTMLTextAreaElement).value).toBe("- Seja gentil");
    expect(screen.queryByTestId("save-bar")).toBeNull();

    fireEvent.change(screen.getByLabelText(/^Regras da rede/), { target: { value: "- Sem spam" } });
    fireEvent.click(within(screen.getByTestId("save-bar")).getByRole("button", { name: "Salvar detalhes da rede" }));
    await waitFor(() => expect(vi.mocked(api.post)).toHaveBeenCalledWith("/api/ui/network/settings", expect.objectContaining({ rules: "- Sem spam" })));
  });

  it("holds this machine's relay choice for the form's one Save, sending only what changed", async () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    vi.mocked(api.post).mockClear();
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    const transfers = (await screen.findByTestId("relay-transfers")) as HTMLInputElement;
    expect(screen.queryByTestId("save-bar")).toBeNull();
    fireEvent.click(transfers);
    expect(transfers.checked).toBe(false);
    expect(vi.mocked(api.post)).not.toHaveBeenCalled();
    expect(screen.queryByText(/sem o botão Salvar/)).toBeNull();

    fireEvent.click(within(screen.getByTestId("save-bar")).getByRole("button", { name: "Salvar detalhes da rede" }));
    await waitFor(() =>
      expect(vi.mocked(api.post)).toHaveBeenCalledWith("/api/ui/network/relay", expect.objectContaining({ transfers: false })),
    );
    expect(vi.mocked(api.post)).not.toHaveBeenCalledWith("/api/ui/network/settings", expect.anything());
  });

  it("says under the pairing window when this machine has no address on the LAN", async () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    queryMocks.lanAddress = false;
    try {
      render(
        <LocaleProvider initialLocale="pt-BR">
          <NetworkSettings />
        </LocaleProvider>,
      );
      expect((await screen.findByTestId("lan-window-no-address")).textContent).toContain("não tem endereço na rede local");
    } finally {
      queryMocks.lanAddress = null;
    }
  });

  it("asks the quick setup's questions in its order, and only those that apply to the discovery", async () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    const sections = () => screen.getAllByTestId(/^network-section-/).map((section) => section.getAttribute("data-testid"));
    // Private: no place, since only the public directory places a network.
    // This machine's relay closes the form once the node answered.
    await screen.findByTestId("network-section-relay");
    expect(sections()).toEqual(["network-section-discovery", "network-section-info", "network-section-access", "network-section-connections", "network-section-relay"]);
    expect(screen.getByTestId("listing-private").getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByTestId("listing-hidden")).toBeNull();
    expect(screen.getByTestId("admission-ask").getAttribute("aria-checked")).toBe("true");
    expect(screen.getByTestId("connections-own_relays").getAttribute("aria-checked")).toBe("true");
    expect(screen.getByText("Aceitando novos membros")).toBeTruthy();
    // The pairing window is how a private network shows on the LAN.
    expect((screen.getByTestId("lan-window-open-button") as HTMLButtonElement).disabled).toBe(false);
    // A public network is always listed there: the window is locked.
    fireEvent.click(screen.getByTestId("listing-public"));
    expect((screen.getByTestId("lan-window-open-button") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByTestId("lan-window-hint").textContent).toContain("Só para uma rede privada");
    expect(screen.queryByTestId("lan-window-no-address")).toBeNull();
    // Automatic admission carries its warning in the choice itself.
    fireEvent.click(screen.getByTestId("admission-automatic"));
    expect(screen.getByTestId("admission-automatic").textContent).toContain("sem um administrador olhar");
    // Closed: nobody new, so no roles to pick.
    fireEvent.click(screen.getByTestId("admission-closed"));
    expect(screen.queryByText("Aceitando novos membros")).toBeNull();

    fireEvent.click(screen.getByTestId("listing-public"));
    expect(sections()).toEqual(["network-section-discovery", "network-section-info", "network-section-access", "network-section-connections", "network-section-location", "network-section-relay"]);
    expect(screen.getByText("Rótulo de descoberta")).toBeTruthy();
    // Direct only warns that a machine behind NAT cannot join from outside.
    expect(screen.queryByTestId("connections-direct-warning")).toBeNull();
    fireEvent.click(screen.getByTestId("connections-direct"));
    expect(screen.getByTestId("connections-direct-warning").textContent).toContain("o relay anônimo dos visitantes para");
  });

  it("opens and closes the pairing window at once, outside the Save bar", async () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    queryMocks.networkInfo.data.network.listing = "private";
    vi.mocked(api.post).mockReset();
    vi.mocked(api.post).mockResolvedValue({ lan_window_until: 1 } as never);
    const view = render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );
    // An option of its own under the three choices, not one of them.
    const window = screen.getByTestId("lan-window");
    expect(screen.getByRole("radiogroup", { name: "Quem a vê" }).contains(window)).toBe(false);
    expect(screen.getByTestId("listing-public").compareDocumentPosition(window) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect((screen.getByTestId("lan-window-open-button") as HTMLButtonElement).disabled).toBe(false);
    // Show posts the window right away and brings no Save bar.
    fireEvent.click(screen.getByTestId("lan-window-open-button"));
    await waitFor(() => expect(vi.mocked(api.post)).toHaveBeenCalledWith("/api/ui/network/lan-window", { minutes: 10 }));
    expect(vi.mocked(api.post).mock.calls.map(([path]) => path)).toEqual(["/api/ui/network/lan-window"]);
    expect(screen.queryByTestId("save-bar")).toBeNull();
    // The saved network now carries the window's end in the node's key
    // order (it left the key out while closed): still no Save bar.
    const saved = queryMocks.networkInfo.data.network;
    const { location, ...head } = saved;
    queryMocks.networkInfo.data.network = { ...head, lan_window_until: 4102444800, location } as typeof saved;
    try {
      view.rerender(
        <LocaleProvider initialLocale="pt-BR">
          <NetworkSettings />
        </LocaleProvider>,
      );
      expect(screen.getByTestId("lan-window-open").textContent).toContain("Aberta até");
      expect(screen.queryByTestId("save-bar")).toBeNull();
    } finally {
      queryMocks.networkInfo.data.network = saved;
    }
    queryMocks.networkInfo.data.network.listing = "private";
  });

  it("waits for the Save before a network made private here opens its window", () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    queryMocks.networkInfo.data.network.listing = "public";
    try {
      render(
        <LocaleProvider initialLocale="pt-BR">
          <NetworkSettings />
        </LocaleProvider>,
      );
      fireEvent.click(screen.getByTestId("listing-private"));
      expect((screen.getByTestId("lan-window-open-button") as HTMLButtonElement).disabled).toBe(true);
      expect(screen.getByTestId("lan-window-hint").textContent).toContain("Salve a rede como privada primeiro");
    } finally {
      queryMocks.networkInfo.data.network.listing = "private";
    }
  });

  it("asks nothing about relaying behind a NAT", async () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    queryMocks.relayReachable = false;
    try {
      render(
        <LocaleProvider initialLocale="pt-BR">
          <NetworkSettings />
        </LocaleProvider>,
      );
      await waitFor(() => expect(vi.mocked(api.get)).toHaveBeenCalledWith("/api/ui/network/relay"));
      await new Promise((resolve) => setTimeout(resolve, 0));
      expect(screen.queryByTestId("network-section-relay")).toBeNull();
      expect(screen.queryByTestId("relay-everyone")).toBeNull();
    } finally {
      queryMocks.relayReachable = true;
    }
  });

  it("lets the admin revoke an admitted machine, behind a confirmation", async () => {
    admissionMocks.admissions.data = [
      { node_id: "aaaaaaaaaaaa1111", role: "worker", status: "approved", requested_at: "", card: { hostname: "forasteiro", os: "", arch: "", cpu_count: 0, ram_total_mb: 0, gpus: [] } },
      // A request still waiting is decided in the notifications, not here.
      { node_id: "bbbbbbbbbbbb2222", role: "visitor", status: "pending", requested_at: "", card: { hostname: "esperando", os: "", arch: "", cpu_count: 0, ram_total_mb: 0, gpus: [] } },
    ];
    admissionMocks.decide.mockResolvedValue([]);
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    const list = screen.getByTestId("admitted-machines");
    expect(list.textContent).toContain("forasteiro");
    expect(list.textContent).not.toContain("esperando");
    fireEvent.click(screen.getByRole("button", { name: "Revogar" }));
    expect(admissionMocks.decide).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog", { name: "Revogar forasteiro?" });
    expect(dialog.textContent).toMatch(/nova chave de conexão.*pedir admissão de novo/);
    const confirm = screen.getAllByRole("button", { name: "Revogar" });
    fireEvent.click(confirm[confirm.length - 1]);
    await waitFor(() => expect(admissionMocks.decide).toHaveBeenCalledWith("aaaaaaaaaaaa1111", "forget"));
    admissionMocks.admissions.data = [];
  });

  it("offers no role change in place: a node cannot step down to inference here", () => {
    const before = queryMocks.node.data;
    queryMocks.node.data = { ...before, profile: "worker", authority_level: null } as typeof before;
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );
    expect(screen.queryByRole("button", { name: /virar um nó infer/i })).toBeNull();
    expect(screen.queryByRole("button", { name: /pedir para virar node/i })).toBeNull();
    queryMocks.node.data = before;
  });

  it("offers no way out of the machine's own network", () => {
    const before = queryMocks.node.data;
    queryMocks.node.data = { ...before, own_network: true, standby_network: null } as typeof before;
    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );
    expect(screen.queryByRole("button", { name: "Voltar para a minha rede" })).toBeNull();
    queryMocks.node.data = before;
  });

  it("separates forgetting the local configuration (stays here) from leaving the cluster (now in My Machine)", async () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    queryMocks.networkInfo.data.can_edit = true;
    vi.clearAllMocks();

    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    expect(screen.queryByRole("button", { name: "Sair da rede" })).toBeNull();
    const forget = screen.getByRole("button", { name: "Voltar para a minha rede" });
    fireEvent.click(forget);

    const dialog = screen.getByRole("dialog", { name: "Sair desta rede?" });
    expect(dialog.textContent).toMatch(/volta para a rede própria.*nova chave de conexão.*novo pedido de admissão/i);
    expect(vi.mocked(api.post)).not.toHaveBeenCalled();

    const confirm = screen.getAllByRole("button", { name: "Voltar para a minha rede" });
    fireEvent.click(confirm[confirm.length - 1]);

    await waitFor(() => expect(vi.mocked(api.post)).toHaveBeenCalledWith("/api/ui/network/leave"));
    expect(vi.mocked(api.post)).not.toHaveBeenCalledWith("/api/ui/leave");
  });

  it("shows the firewall state on Windows and offers retry", async () => {
    queryMocks.firewall.data = {
      supported: true,
      p2p_port: 42777,
      rules: [
        { kind: "Discovery", protocol: "Udp", port: 42777, allowed: false },
      ],
      all_allowed: false,
      automatic_attempted: true,
      can_retry: true,
      last_error: null,
      in_progress: false,
    };
    vi.clearAllMocks();

    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkSettings />
      </LocaleProvider>,
    );

    expect(screen.getByText("Firewall do Windows")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Tentar novamente" }));
    await waitFor(() =>
      expect(vi.mocked(api.post)).toHaveBeenCalledWith("/api/ui/network/firewall/retry"),
    );
    queryMocks.firewall.data = { supported: false };
  });
});

describe("NetworkParticipants", () => {
  afterEach(cleanup);

  it("lists visitors apart from the network's members", () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    const base = { role: "worker", is_self: false, connected: true, blocked: false, verified: true, addr: "", route: null };
    queryMocks.nodes.data = [
      { ...base, node_id: "w1", short_id: "w1", hostname: "gpu-box", profile: "worker" },
      { ...base, node_id: "v1", short_id: "v1", hostname: "laptop", profile: "visitor" },
    ] as any;
    render(
      <LocaleProvider initialLocale="en">
        <NetworkParticipants />
      </LocaleProvider>,
    );
    const visitors = screen.getByTestId("participants-visitors");
    expect(visitors.textContent).toMatch(/laptop/);
    expect(visitors.textContent).not.toMatch(/gpu-box/);
    expect(screen.getByText("gpu-box").closest("[data-testid=participants-visitors]")).toBeNull();
  });

  it("shows the route in use and whether it is direct or relayed, not the announced address", () => {
    queryMocks.node.data.profile = "admin";
    queryMocks.node.data.authority_level = "primary";
    const base = { role: "worker", is_self: false, connected: true, blocked: false, verified: true };
    queryMocks.nodes.data = [
      {
        ...base,
        node_id: "furado",
        short_id: "furado",
        hostname: "ksia",
        addr: "[2804:d55::1]:42777",
        route: { kind: "p2p_direct", address: "189.75.167.63:28515 (QUIC)", hole_punched: true, links: [] },
      },
      {
        ...base,
        node_id: "relayed",
        short_id: "relayed",
        hostname: "salem",
        addr: "[2804:d55::2]:42777",
        route: { kind: "relayed", address: "82.25.69.187:52777 (TCP)", relay_kind: "dedicated", hole_punched: false, links: [] },
      },
      {
        ...base,
        node_id: "member-relayed",
        short_id: "member-relayed",
        hostname: "mac",
        addr: "[2804:d55::3]:42777",
        route: { kind: "relayed", address: "198.51.100.4:52777 (QUIC)", relay_kind: "member", hole_punched: false, links: [] },
      },
      {
        ...base,
        node_id: "lan",
        short_id: "lan",
        hostname: "gpu",
        addr: "192.168.0.37:42777",
        route: { kind: "http", address: "192.168.0.37:8080", hole_punched: false, links: [] },
      },
    ] as any;

    render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkParticipants />
      </LocaleProvider>,
    );

    expect(screen.getByText("Direto (hole punch)")).toBeTruthy();
    expect(screen.getAllByText("Via relé")).toHaveLength(2);
    expect(screen.getByText("Direto")).toBeTruthy();
    expect(screen.getByText(/relé 82\.25\.69\.187:52777/)).toBeTruthy();
    expect(screen.getByText(/relé membro 198\.51\.100\.4:52777/)).toBeTruthy();
    expect(screen.getByText(/189\.75\.167\.63:28515/)).toBeTruthy();
    // The announced one stays only in the `title`, for comparison.
    expect(screen.queryByText(/2804:d55::1/)).toBeNull();
    expect(screen.getByTitle("anunciado: [2804:d55::1]:42777")).toBeTruthy();
  });

  it("shows each machine's POM version, amber where it is not this node's, and the build only in development mode", () => {
    queryMocks.node.data.profile = "admin";
    const base = { role: "worker", connected: true, blocked: false, verified: true, addr: "", route: null };
    queryMocks.nodes.data = [
      { ...base, node_id: "me", short_id: "me", hostname: "me", is_self: true, pom_version: "v0.5.6", pom_build: "abc1234" },
      { ...base, node_id: "same", short_id: "same", hostname: "same", is_self: false, pom_version: "v0.5.6", pom_build: "abc1234" },
      { ...base, node_id: "old", short_id: "old", hostname: "old", is_self: false, pom_version: "v0.5.4", pom_build: "def5678" },
      { ...base, node_id: "silent", short_id: "silent", hostname: "silent", is_self: false },
    ] as any;
    const view = () => render(
      <LocaleProvider initialLocale="pt-BR">
        <NetworkParticipants />
      </LocaleProvider>,
    );

    queryMocks.node.data.pom_dev_mode = false;
    view();
    const versions = screen.getAllByTestId("participant-version");
    expect(versions.map((badge) => badge.textContent)).toEqual(["v0.5.6", "v0.5.6", "v0.5.4", "versão desconhecida"]);
    expect(versions[2].className).toContain("amber");
    expect(versions[1].className).not.toContain("amber");
    expect(screen.getByTitle("Roda uma versão do POM diferente da deste nó (v0.5.6)")).toBeTruthy();
    cleanup();

    queryMocks.node.data.pom_dev_mode = true;
    view();
    expect(screen.getAllByTestId("participant-version")[2].textContent).toBe("v0.5.4 · def5678");
    queryMocks.node.data.pom_dev_mode = false;
  });
});
