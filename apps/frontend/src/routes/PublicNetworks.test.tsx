// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { resetPublicLatencyCache } from "../lib/publicLatency";
import { resetPublicLocatorCache } from "../lib/publicLocator";
import { resetPublicStatsCache } from "../lib/publicStats";
import { latencyBand, PublicNetworks } from "./PublicNetworks";

// The Models tab's "Use in Chat" opens a screen through the dock, which needs a
// router this file does not mount.
vi.mock("../components/pieces/systemApps", async (original) => ({
  ...(await original<typeof import("../components/pieces/systemApps")>()),
  useOpenScreen: () => () => undefined,
}));

const mocks = vi.hoisted(() => ({
  lanNetworks: [] as Array<{ key: string; name: string; admins: Record<string, string[]>; member: boolean }>,
  memberships: undefined as unknown,
  servable: [] as unknown[],
  chatOpen: false as boolean,
  chatUnread: 0,
  search: "",
  get: vi.fn(),
  post: vi.fn(),
  del: vi.fn(),
  node: { data: undefined as { authority_level: "primary" | "secondary" | null } | undefined },
  networkInfo: { data: undefined as { network: { location: { latitude: number; longitude: number } | null } } | undefined },
  warning: vi.fn(),
  /** Networks the node's table holds beyond what the live listing returns now. */
  stored: [] as Record<string, unknown>[],
  /** Every page the screen asked the node for. */
  knownRequests: [] as string[],
}));

vi.mock("../lib/api", () => ({
  api: { get: (path: string, options?: unknown) => getThroughFakeNode(path, options), post: mocks.post, del: mocks.del },
}));

type Listed = { fingerprint: string; name: string; cluster_id: string; organization: string; description: string; city: string; country_code: string; country_name: string; location: { latitude: number; longitude: number } | null };

function distance(a: { latitude: number; longitude: number }, b: { latitude: number; longitude: number }) {
  const rad = Math.PI / 180;
  const h = Math.sin((b.latitude - a.latitude) * rad / 2) ** 2 + Math.cos(a.latitude * rad) * Math.cos(b.latitude * rad) * Math.sin((b.longitude - a.longitude) * rad / 2) ** 2;
  return 6371 * 2 * Math.atan2(Math.sqrt(h), Math.sqrt(1 - h));
}

/*
 * The node records what the live listing returns and pages it on
 * `/api/ui/networks/known`. The fake does the same over whatever the test
 * serves on `/api/public/networks`, plus `mocks.stored`.
 */
async function getThroughFakeNode(path: string, options?: unknown) {
  if (!path.startsWith("/api/ui/networks/known?")) return mocks.get(path, options);
  mocks.knownRequests.push(path);
  const params = new URLSearchParams(path.split("?")[1]);
  const live = await Promise.resolve(mocks.get("/api/public/networks", { auth: false })).catch(() => []) as Listed[];
  const all = [...live, ...(mocks.stored as Listed[]).filter((stored) => !live.some((network) => network.fingerprint === stored.fingerprint))];
  const country = params.get("country") ?? "";
  const city = params.get("city") ?? "";
  const words = (params.get("q") ?? "").toLowerCase().split(/\s+/).filter(Boolean);
  const viewer = params.has("latitude") ? { latitude: Number(params.get("latitude")), longitude: Number(params.get("longitude")) } : null;
  const within = Number(params.get("within_km") ?? 0);
  const countryOf = (network: Listed) => network.country_code || network.country_name;
  let rows = all
    .filter((network) => words.every((word) => [network.name, network.organization, network.description, network.city, network.country_name].join(" ").toLowerCase().includes(word)))
    .filter((network) => !country || countryOf(network) === country)
    .filter((network) => !city || network.city === city)
    .filter((network) => !within || (viewer && network.location && distance(viewer, network.location) <= within));
  if (params.get("sort") === "name") rows = [...rows].sort((left, right) => left.name.localeCompare(right.name));
  if (params.get("sort") === "distance" && viewer) {
    const away = (network: Listed) => network.location ? distance(viewer, network.location) : Infinity;
    rows = [...rows].sort((left, right) => away(left) - away(right));
  }
  const pageSize = Number(params.get("page_size") ?? 25);
  const pages = Math.max(1, Math.ceil(rows.length / pageSize));
  const page = Math.min(pages, Math.max(1, Number(params.get("page") ?? 1)));
  const countries = Array.from(new Map(all.filter(countryOf).map((network) => [countryOf(network), network.country_name || network.country_code])))
    .map(([code, name]) => ({ code, name }));
  const cities = Array.from(new Set(all.filter((network) => !country || countryOf(network) === country).map((network) => network.city).filter(Boolean))).sort();
  return {
    networks: rows.slice((page - 1) * pageSize, page * pageSize).map((network) => ({ network, first_seen_at: 1, last_seen_at: Math.floor(Date.now() / 1000) - 3 * 86_400 })),
    total: rows.length,
    page,
    page_size: pageSize,
    countries,
    cities,
  };
}
vi.mock("../lib/queries", () => ({
  useConnection: () => ({ data: { phase: "connected", since: 0, last_error: null } }),
  useCluster: () => ({ data: undefined }),
  useNode: () => mocks.node,
  useNetworkInfo: () => mocks.networkInfo,
  useInvalidate: () => () => undefined,
  useMemberships: () => ({ data: mocks.memberships }),
  useServableModels: (_fast?: boolean, enabled = true) => ({ data: enabled ? mocks.servable : undefined }),
  useLanNetworks: () => ({ data: mocks.lanNetworks }),
}));
// The network Chat tab: its screen, the address and the unread counts.
vi.mock("./NetworkChat", () => ({ NetworkChat: () => <p>network chat screen</p> }));
vi.mock("../lib/networkChatUnread", () => ({
  useNetworkChatOpen: () => mocks.chatOpen ?? false,
  useChatUnread: () => ({ network: 0, lobby: 0, total: mocks.chatUnread ?? 0 }),
}));
vi.mock("react-router-dom", async (importOriginal) => ({
  ...(await importOriginal<typeof import("react-router-dom")>()),
  useSearchParams: () => [new URLSearchParams(mocks.search ?? ""), () => undefined],
}));
vi.mock("../lib/toast", () => ({
  useToast: () => ({ fromError: vi.fn(), success: vi.fn(), warning: mocks.warning }),
}));

const networks = [
  {
    cluster_id: "curitiba",
    name: "Rede Curitiba",
    fingerprint: "fingerprint-curitiba",
    lobby_chat: true,
    publisher_key: "pk:curitiba",
    card: {},
    organization: "Equipe Sul",
    description: "# Rede para colaborar\n\n**Bem-vindos**",
    rules: "- Respeite os peers",
    channels: "[Discord](https://discord.example/pom)",
    country_code: "BR",
    country_name: "Brasil",
    city: "Curitiba",
    geo_label: "br.curitiba",
    admission: "ask" as const,
    location: { latitude: -25.43, longitude: -49.27 },
    discovered_via: "pkarr",
  },
  {
    cluster_id: "sao-paulo",
    name: "Rede São Paulo",
    fingerprint: "fingerprint-sao-paulo",
    lobby_chat: true,
    publisher_key: "pk:sao-paulo",
    card: {},
    organization: "Equipe Sudeste",
    description: "",
    rules: "",
    channels: "",
    country_code: "BR",
    country_name: "Brasil",
    city: "São Paulo",
    geo_label: "br.sao-paulo",
    admission: "ask" as const,
    location: null,
    discovered_via: "pkarr",
  },
  {
    cluster_id: "lisboa",
    name: "Rede Lisboa",
    fingerprint: "fingerprint-lisboa",
    lobby_chat: true,
    publisher_key: "pk:lisboa",
    card: {},
    organization: "Equipe Europa",
    description: "",
    rules: "",
    channels: "",
    country_code: "PT",
    country_name: "Portugal",
    city: "Lisboa",
    geo_label: "pt.lisboa",
    admission: "ask" as const,
    location: null,
    discovered_via: "pkarr",
  },
];

const publicHealth = vi.fn();

/** Serves the catalog and, when given, the network this node already belongs to. */
function serve(local?: (typeof networks)[number]) {
  mocks.get.mockImplementation((path: string) => {
    if (path === "/api/public/networks") return Promise.resolve(networks);
    if (path === "/api/public/network" && local) return Promise.resolve(local);
    if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
    return Promise.reject(new Error("no local network"));
  });
}

beforeEach(() => {
  // The table's tests run with the map hidden, which keeps the table on a
  // wide screen; the map's tests turn it back on.
  localStorage.setItem("pom.networks.map-hidden", "1");
  vi.stubGlobal("fetch", publicHealth);
  mocks.stored = [];
  mocks.knownRequests = [];
  mocks.node.data = undefined;
  mocks.networkInfo.data = undefined;
  mocks.post.mockResolvedValue({});
  mocks.get.mockImplementation((path: string) => {
    if (path === "/api/public/networks") return Promise.resolve(networks);
    if (path.startsWith("/api/public/networks/locate?")) {
      const key = new URLSearchParams(path.split("?")[1]).get("key");
      const reachability = key === "pk:curitiba" ? "direct" : key === "pk:sao-paulo" ? "relayed" : "unresolved";
      return Promise.resolve({ reachability, relays: reachability === "relayed" ? 1 : 0 });
    }
    return Promise.reject(new Error("no local network"));
  });
});

afterEach(() => {
  cleanup();
  resetPublicLocatorCache();
  resetPublicLatencyCache();
  resetPublicStatsCache();
  vi.clearAllMocks();
  vi.unstubAllGlobals();
});

/** The filters sit behind the "+" toggle. */
function openFilters() {
  fireEvent.click(screen.getByRole("button", { name: /^(Filtros|Filters)$/ }));
}

describe("PublicNetworks", () => {
  it("draws the networks on the map beside the list, and the map can be hidden", async () => {
    localStorage.setItem("pom.networks.map-hidden", "0");
    render(
      <LocaleProvider initialLocale="en">
        <PublicNetworks />
      </LocaleProvider>,
    );
    expect(await screen.findByText("Rede Curitiba")).toBeTruthy();
    expect(screen.getByTestId("cloud-totals")).toBeTruthy();
    expect(screen.getByTestId("cloud-map")).toBeTruthy();
    // Every listed network with coordinates is a dot.
    expect(screen.getByTestId("cloud-dot-fingerprint-curitiba")).toBeTruthy();
    // Wide screen: the compact list stands beside the map, and a row and its
    // dot mark each other.
    const row = screen.getByTestId("cloud-row-fingerprint-curitiba");
    fireEvent.mouseEnter(row);
    expect(screen.getByTestId("cloud-dot-fingerprint-curitiba").getAttribute("data-highlighted")).toBe("true");
    fireEvent.mouseLeave(row);
    fireEvent.mouseEnter(screen.getByTestId("cloud-dot-fingerprint-curitiba"));
    expect(screen.getByTestId("cloud-row-fingerprint-curitiba").getAttribute("data-highlighted")).toBe("true");
    fireEvent.click(screen.getByTestId("cloud-map-toggle"));
    expect(screen.queryByTestId("cloud-map")).toBeNull();
    // With the map hidden the full table is back.
    expect(screen.getAllByRole("columnheader").length).toBeGreaterThan(3);
    fireEvent.click(screen.getByTestId("cloud-map-toggle"));
    expect(screen.getByTestId("cloud-map")).toBeTruthy();
  });

  it("filters networks by country and city", async () => {
    render(
      <LocaleProvider initialLocale="pt-BR">
        <PublicNetworks />
      </LocaleProvider>,
    );

    expect(await screen.findByText("Rede Curitiba")).toBeTruthy();
    expect(screen.getByText("Rede São Paulo")).toBeTruthy();
    expect(screen.getByText("Rede Lisboa")).toBeTruthy();

    openFilters();
    const country = screen.getByRole("combobox", { name: "País" });
    fireEvent.change(country, { target: { value: "BR" } });
    await waitFor(() => expect(screen.queryByText("Rede Lisboa")).toBeNull());
    expect(screen.getByText("Rede Curitiba")).toBeTruthy();

    const city = screen.getByRole("combobox", { name: "Cidade" });
    await waitFor(() => expect(within(city).queryByRole("option", { name: "Lisboa" })).toBeNull());
    expect(within(city).getByRole("option", { name: "Curitiba" })).toBeTruthy();
    fireEvent.change(city, { target: { value: "São Paulo" } });
    await waitFor(() => {
      expect(screen.queryByText("Rede Curitiba")).toBeNull();
      expect(screen.getByText("Rede São Paulo")).toBeTruthy();
    });
  });

  /** Names of the listed networks, top to bottom. */
  function order() {
    return screen.getAllByRole("button", { name: /Abrir detalhes|Open details/ }).map((button) => button.textContent ?? "").map((text) => ["Curitiba", "São Paulo", "Lisboa"].find((name) => text.includes(`Rede ${name}`)));
  }

  function mount() {
    return render(
      <LocaleProvider initialLocale="en">
        <PublicNetworks />
      </LocaleProvider>,
    );
  }

  it("measures distances from this network's location and never asks the browser by itself", async () => {
    const geolocation = { getCurrentPosition: vi.fn() };
    Object.defineProperty(navigator, "geolocation", { configurable: true, value: geolocation });
    Object.defineProperty(window, "isSecureContext", { configurable: true, value: true });
    // This node's network is in Lisbon.
    mocks.networkInfo.data = { network: { location: { latitude: 38.72, longitude: -9.14 } } };
    const points = [{ latitude: -25.43, longitude: -49.27 }, { latitude: -23.55, longitude: -46.63 }, { latitude: 38.72, longitude: -9.14 }];
    const base = mocks.get.getMockImplementation()!;
    mocks.get.mockImplementation((path: string) => path === "/api/public/networks"
      ? Promise.resolve(networks.map((network, index) => ({ ...network, location: points[index] })))
      : base(path));
    mount();

    await screen.findByText("Rede Curitiba");
    expect(geolocation.getCurrentPosition).not.toHaveBeenCalled();
    expect(order()).toEqual(["Lisboa", "São Paulo", "Curitiba"]);
    openFilters();
    expect(screen.getByTestId("distance-origin").textContent).toContain("your network's location");

    // Only what is within reach of Lisbon stays.
    fireEvent.change(screen.getByRole("combobox", { name: "Distance" }), { target: { value: "500" } });
    await waitFor(() => expect(order()).toEqual(["Lisboa"]));
    fireEvent.change(screen.getByRole("combobox", { name: "Distance" }), { target: { value: "0" } });

    // The browser is asked on the button, and then it is the origin.
    geolocation.getCurrentPosition.mockImplementation((ok: (position: unknown) => void) => ok({ coords: { latitude: -23.55, longitude: -46.63 } }));
    fireEvent.click(screen.getByRole("button", { name: "Use my browser's location" }));
    expect(geolocation.getCurrentPosition).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(order()).toEqual(["São Paulo", "Curitiba", "Lisboa"]));
    expect(screen.getByTestId("distance-origin").textContent).toContain("your browser's location");
  });

  it("has no distance filter without a point to measure from", async () => {
    mount();
    await screen.findByText("Rede Curitiba");
    openFilters();
    expect((screen.getByRole("combobox", { name: "Distance" }) as HTMLSelectElement).disabled).toBe(true);
    expect(screen.getByTestId("distance-origin").textContent).toContain("set your network's location");
  });

  it("warns when the live listing reached no directory, and says nothing when one answered", async () => {
    const reach = (reached: boolean) => ({ reach: { checked_at: 1, reached, hosting: false, hosts: { asked: 2, answered: reached ? 1 : 0, at: 1 }, relays: { asked: 1, answered: 0, at: 1 } } });
    let answer = reach(false);
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([]);
      if (path === "/api/ui/networks/directory-reach") return Promise.resolve(answer);
      return Promise.reject(new Error("HTTP 404"));
    });
    mount();
    const banner = await screen.findByTestId("directory-unreachable");
    expect(banner.textContent).toContain("No directory could be reached");
    expect(banner.textContent).toContain("firewall");

    answer = reach(true);
    fireEvent.click(screen.getAllByRole("button", { name: "Refresh" })[0]);
    await waitFor(() => expect(screen.queryByTestId("directory-unreachable")).toBeNull());
  });

  it("measures latency only when asked, and sorts by it", async () => {
    const rtt: Record<string, number> = { "pk:curitiba": 180, "pk:sao-paulo": 40 };
    const base = mocks.get.getMockImplementation()!;
    mocks.get.mockImplementation((path: string) => {
      if (path.startsWith("/api/ui/network-chat/lobby/latency?")) {
        const key = new URLSearchParams(path.split("?")[1]).get("key") ?? "";
        return key in rtt ? Promise.resolve({ rtt_ms: rtt[key] }) : Promise.reject(new Error("publisher_timeout"));
      }
      return base(path);
    });
    mount();
    await screen.findByText("Rede Curitiba");
    const asked = () => mocks.get.mock.calls.filter(([path]) => String(path).includes("/lobby/latency")).length;
    expect(asked()).toBe(0);

    openFilters();
    fireEvent.change(screen.getByRole("combobox", { name: "Sort by" }), { target: { value: "latency" } });
    await waitFor(() => expect(screen.getByTestId("public-network-latency-fingerprint-sao-paulo").textContent).toBe("40 ms"));
    await waitFor(() => expect(screen.getByTestId("public-network-latency-fingerprint-lisboa").textContent).toBe("no answer"));
    expect(screen.getByTestId("public-network-latency-fingerprint-curitiba").textContent).toBe("180 ms");
    expect(asked()).toBe(3);
    // The network that did not answer goes last.
    expect(order()).toEqual(["São Paulo", "Curitiba", "Lisboa"]);
  });

  it("orders by the measured latency once measured, marks no answer in red and dashes missing counts", async () => {
    const rtt: Record<string, number> = { "pk:curitiba": 180, "pk:sao-paulo": 40 };
    const base = mocks.get.getMockImplementation()!;
    mocks.get.mockImplementation((path: string) => {
      if (path.startsWith("/api/ui/network-chat/lobby/latency?")) {
        const key = new URLSearchParams(path.split("?")[1]).get("key") ?? "";
        return key in rtt ? Promise.resolve({ rtt_ms: rtt[key] }) : Promise.reject(new Error("publisher_timeout"));
      }
      return base(path);
    });
    mount();
    await screen.findByText("Rede Curitiba");
    // Nodes and VRAM a network does not publish read as a dash.
    const curitiba = screen.getByTestId("network-row-fingerprint-curitiba");
    // Nodes, VRAM and served models.
    expect(within(curitiba).getAllByText("-").length).toBe(3);

    // The toolbar button alone, with no sort chosen, already orders by latency.
    fireEvent.click(screen.getByRole("button", { name: "Measure latency" }));
    await waitFor(() => expect(order()).toEqual(["São Paulo", "Curitiba", "Lisboa"]));
    const failed = await screen.findByText("no answer");
    expect(failed.className).toContain("text-rose");
    // The color follows how much the round trip slows inference: 40 ms is fine, 180 ms is slow.
    expect(screen.getByTestId("public-network-latency-fingerprint-sao-paulo").getAttribute("data-band")).toBe("fast");
    expect(screen.getByTestId("public-network-latency-fingerprint-sao-paulo").className).toContain("text-lime");
    expect(screen.getByTestId("public-network-latency-fingerprint-curitiba").getAttribute("data-band")).toBe("slow");
    expect(screen.getByTestId("public-network-latency-fingerprint-curitiba").className).toContain("text-relay");
  });

  it("does not call a network missing from the DHT when the check itself failed", async () => {
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve(networks);
      return Promise.reject(new Error("HTTP 404"));
    });
    render(
      <LocaleProvider initialLocale="en">
        <PublicNetworks />
      </LocaleProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("public-network-reachability-fingerprint-curitiba").getAttribute("data-reachability")).toBe("unknown");
    });
    expect(screen.getAllByText("Could not check").length).toBeGreaterThan(0);
    expect(screen.queryByText("Not found on the DHT")).toBeNull();
  });

  it("shows reachability by the publisher key, resolved by the node, without an IP", async () => {
    const { container } = render(
      <LocaleProvider initialLocale="pt-BR">
        <PublicNetworks />
      </LocaleProvider>,
    );

    await waitFor(() => {
      expect(screen.getByTestId("public-network-reachability-fingerprint-curitiba").getAttribute("data-reachability")).toBe("direct");
      expect(screen.getByTestId("public-network-reachability-fingerprint-sao-paulo").getAttribute("data-reachability")).toBe("relayed");
      expect(screen.getByTestId("public-network-reachability-fingerprint-lisboa").getAttribute("data-reachability")).toBe("unresolved");
    });

    expect(mocks.get).toHaveBeenCalledWith("/api/public/networks/locate?key=pk%3Acuritiba", { auth: false });
    // The browser probes no address: the node does the resolving.
    expect(publicHealth).not.toHaveBeenCalled();
    expect(container.textContent).not.toMatch(/\d+\.\d+\.\d+\.\d+/);
  });

  it("shows the main facts of the clicked network in a side panel, and everything in a full view", async () => {
    render(
      <LocaleProvider initialLocale="pt-BR">
        <PublicNetworks />
      </LocaleProvider>,
    );

    fireEvent.click(await screen.findByText("Rede Curitiba"));

    const panel = await screen.findByRole("complementary", { name: "Rede Rede Curitiba" });
    expect(within(panel).getByRole("heading", { name: "Rede para colaborar" })).toBeTruthy();
    expect(within(panel).getByText("Aceitando novos membros")).toBeTruthy();
    // Each role keeps its name beside an icon and its own state.
    const roles = within(panel).getByTestId("network-enrollment-roles");
    expect(roles.querySelector('[data-role="worker"]')?.textContent).toContain("Worker");
    expect(roles.querySelector('[data-role="worker"] svg')).toBeTruthy();
    expect(roles.querySelector('[data-role="visitor"]')?.textContent).toContain("Visitante");
    expect(within(panel).getByRole("link", { name: "Discord" })).toBeTruthy();
    expect(within(panel).getByText("Respeite os peers")).toBeTruthy();
    // The organization left the table and lives here; the place stays in the row.
    expect(within(panel).getByText("Equipe Sul")).toBeTruthy();
    expect(within(panel).queryByText("Curitiba, Brasil")).toBeNull();
    const actions = within(panel).getByTestId("network-panel-actions");
    expect(within(actions).getByRole("button", { name: "Pedir para entrar" })).toBeTruthy();
    expect(within(actions).getByRole("button", { name: "Lobby" })).toBeTruthy();
    // Another network's card is not offered for download.
    expect(within(actions).queryByRole("button", { name: "Cartão da rede" })).toBeNull();
    expect(screen.getByTestId("network-row-fingerprint-curitiba").getAttribute("aria-selected")).toBe("true");
    // Keys and fingerprints are for the full view, not for reading at a glance.
    expect(within(panel).queryByText("fingerprint-curitiba")).toBeNull();
    expect(within(panel).queryByText("pk:curitiba")).toBeNull();
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(within(panel).getByRole("button", { name: "Abrir todos os detalhes" }));
    const dialog = await screen.findByRole("dialog", { name: "Detalhes de Rede Curitiba" });
    expect(within(dialog).getByText("fingerprint-curitiba")).toBeTruthy();
    expect(within(dialog).getByText("pk:curitiba")).toBeTruthy();

    fireEvent.click(within(dialog).getByRole("button", { name: "Fechar" }));
    fireEvent.click(within(panel).getByRole("button", { name: "Fechar painel" }));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Rede Rede Curitiba" })).toBeNull());
  });

  it("shows long rules open in the side panel", async () => {
    const rules = `- ${"Respeite os peers e compartilhe a VRAM. ".repeat(12)}`;
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([{ ...networks[0], rules }]);
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    fireEvent.click(await screen.findByText("Rede Curitiba"));
    const panel = await screen.findByRole("complementary", { name: "Rede Rede Curitiba" });
    expect(panel.querySelector("details")).toBeNull();
    expect(within(panel).getByText(/Respeite os peers e compartilhe a VRAM/)).toBeTruthy();
  });

  it("offers the principal a quick setup of its network while discovery is off, and publishes it", async () => {
    const own = { ...networks[2], fingerprint: "fingerprint-own", name: "Minha rede", publisher_key: "pk:own", card: {} };
    mocks.node.data = { authority_level: "primary" };
    mocks.networkInfo.data = {
      can_edit: true,
      network: { public_name: "Minha rede", organization: "", description: "", rules: "", channels: "", country_code: "", country_name: "", city: "", geo_label: "", listing: "private", admission: "closed", connections: "own_relays", accepted_enrollments: [], public_stats: false, location: null },
    } as never;
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([]);
      if (path === "/api/ui/networks/pinned") return Promise.resolve({ own: { network: own, listing: "private" }, custom: [] });
      return Promise.reject(new Error("no local network"));
    });
    mocks.post.mockImplementation((_path: string, body: unknown) => Promise.resolve({ can_edit: true, network: body }));
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    // Alone on the list with discovery off: a card explains the two ways to use POM and leads to the setup.
    const card = await screen.findByTestId("network-discovery-off");
    expect(within(card).getByText("Você ainda não está conectado a outras redes")).toBeTruthy();
    expect(within(card).getByText("Com o seu próprio hardware")).toBeTruthy();
    expect(within(card).getByText("Com hardware compartilhado pela internet")).toBeTruthy();
    fireEvent.click(within(card).getByTestId("network-discovery-off-setup"));
    expect(await screen.findByTestId("network-quick-setup")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancelar" }));
    await waitFor(() => expect(screen.queryByTestId("network-quick-setup")).toBeNull());

    // Dismissed, it stays away (also after a remount); the quick setup is still in the tab row.
    fireEvent.click(screen.getByTestId("network-discovery-off-dismiss"));
    expect(screen.queryByTestId("network-discovery-off")).toBeNull();
    expect(localStorage.getItem("pom.networks.discovery-off-card.dismissed")).toBe("1");
    expect(screen.getAllByRole("button", { name: "Configuração rápida" }).length).toBeGreaterThan(0);
    localStorage.removeItem("pom.networks.discovery-off-card.dismissed");

    fireEvent.click(await screen.findByTestId("network-quick-setup-row"));
    const wizard = await screen.findByTestId("network-quick-setup");
    // Publishing is the suggestion.
    expect(within(wizard).getByTestId("listing-public").getAttribute("aria-checked")).toBe("true");
    // Private needs neither the place nor the stats, and there is no
    // LAN-only choice any more: the LAN is the pairing window's.
    expect(within(wizard).queryByTestId("listing-hidden")).toBeNull();
    fireEvent.click(within(wizard).getByTestId("listing-private"));
    fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    fireEvent.change(within(wizard).getByLabelText(/^Descrição/), { target: { value: "Rede da casa" } });
    fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    // A network that stood alone starts asking an admin.
    expect(within(wizard).getByTestId("admission-ask").getAttribute("aria-checked")).toBe("true");
    expect(within(wizard).queryByText(/Publicar modelos servidos/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    expect(within(wizard).getByTestId("connections-own_relays").getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    expect(within(wizard).getByTestId("quick-setup-review").textContent).toContain("Privada");
    fireEvent.click(screen.getByRole("button", { name: "Salvar" }));

    await waitFor(() => expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/settings", expect.objectContaining({
      listing: "private",
      admission: "ask",
      connections: "own_relays",
      accepted_enrollments: ["worker", "visitor"],
      description: "Rede da casa",
    })));
    await waitFor(() => expect(screen.queryByTestId("network-quick-setup")).toBeNull());
  });

  it("offers relaying for any network only to a public network in the quick setup and saves the relay after the network", async () => {
    const own = { ...networks[2], fingerprint: "fingerprint-own", name: "Minha rede", publisher_key: "pk:own" };
    mocks.node.data = { authority_level: "primary" };
    mocks.networkInfo.data = {
      can_edit: true,
      network: { public_name: "Minha rede", organization: "", description: "", rules: "", channels: "", country_code: "", country_name: "", city: "", geo_label: "", listing: "private", admission: "closed", connections: "own_relays", accepted_enrollments: [], public_stats: false, location: null },
    } as never;
    const relay = { everyone: false, cluster: true, transfers: true, fixed: { everyone: false, no_cluster: false, no_transfers: false }, reachable: true, serving: true };
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([]);
      if (path === "/api/ui/networks/pinned") return Promise.resolve({ own: { network: own, listing: "private" }, custom: [] });
      if (path === "/api/ui/network/relay") return Promise.resolve(relay);
      return Promise.reject(new Error("no local network"));
    });
    mocks.post.mockImplementation((path: string, body: unknown) => Promise.resolve(path === "/api/ui/network/relay" ? { ...relay, ...(body as object) } : { can_edit: true, network: body }));
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    fireEvent.click(await screen.findByTestId("network-quick-setup-row"));
    const wizard = await screen.findByTestId("network-quick-setup");
    fireEvent.click(within(wizard).getByTestId("listing-private"));
    await waitFor(() => expect(within(wizard).getAllByRole("listitem").map((item) => item.textContent)).toEqual(["1Visibilidade", "2Informações", "3Quem pode entrar", "4Conexões", "5Relé", "6Revisão"]));
    for (let step = 0; step < 4; step += 1) fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    // Relaying for any network is a public network's role: a network with
    // discovery off neither gets it suggested nor may pick it.
    const everyone = within(wizard).getByTestId("relay-everyone") as HTMLInputElement;
    expect(everyone.checked).toBe(false);
    expect(everyone.disabled).toBe(true);
    expect(everyone.closest("label")!.textContent).not.toContain("Recomendado");
    fireEvent.click(within(wizard).getByTestId("relay-transfers"));
    fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    fireEvent.click(screen.getByRole("button", { name: "Salvar" }));

    await waitFor(() => expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/relay", { everyone: false, cluster: true, transfers: false, anonymous: false }));
    const order = mocks.post.mock.calls.map(([path]) => path);
    expect(order.indexOf("/api/ui/network/settings")).toBeLessThan(order.indexOf("/api/ui/network/relay"));
  });

  it("leaves the relay step out of the quick setup behind a NAT", async () => {
    const own = { ...networks[2], fingerprint: "fingerprint-own", name: "Minha rede", publisher_key: "pk:own" };
    mocks.node.data = { authority_level: "primary" };
    mocks.networkInfo.data = {
      can_edit: true,
      network: { public_name: "Minha rede", organization: "", description: "", rules: "", channels: "", country_code: "", country_name: "", city: "", geo_label: "", listing: "private", admission: "closed", connections: "own_relays", accepted_enrollments: [], public_stats: false, location: null },
    } as never;
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([]);
      if (path === "/api/ui/networks/pinned") return Promise.resolve({ own: { network: own, listing: "private" }, custom: [] });
      if (path === "/api/ui/network/relay") return Promise.resolve({ everyone: false, cluster: true, transfers: true, fixed: { everyone: false, no_cluster: false, no_transfers: false }, reachable: false, serving: false });
      return Promise.reject(new Error("no local network"));
    });
    mocks.post.mockImplementation((_path: string, body: unknown) => Promise.resolve({ can_edit: true, network: body }));
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    fireEvent.click(await screen.findByTestId("network-quick-setup-row"));
    const wizard = await screen.findByTestId("network-quick-setup");
    fireEvent.click(within(wizard).getByTestId("listing-private"));
    await waitFor(() => expect(mocks.get).toHaveBeenCalledWith("/api/ui/network/relay", undefined));
    expect(within(wizard).getAllByRole("listitem").map((item) => item.textContent)).toEqual(["1Visibilidade", "2Informações", "3Quem pode entrar", "4Conexões", "5Revisão"]);
    for (let step = 0; step < 4; step += 1) fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    expect(within(wizard).getByTestId("quick-setup-review").textContent).not.toContain("Relé");
    fireEvent.click(screen.getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/settings", expect.anything()));
    expect(mocks.post).not.toHaveBeenCalledWith("/api/ui/network/relay", expect.anything());
  });

  it("asks for the name and the place before publishing a public network", async () => {
    const own = { ...networks[2], fingerprint: "fingerprint-own", name: "", publisher_key: "pk:own" };
    mocks.node.data = { authority_level: "primary" };
    mocks.networkInfo.data = {
      can_edit: true,
      network: { public_name: "", organization: "", description: "", rules: "", channels: "", country_code: "", country_name: "", city: "", geo_label: "", listing: "private", admission: "ask", connections: "own_relays", accepted_enrollments: ["worker"], public_stats: false, location: null },
    } as never;
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([]);
      if (path === "/api/ui/networks/pinned") return Promise.resolve({ own: { network: own, listing: "private" }, custom: [] });
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    fireEvent.click(await screen.findByRole("button", { name: "Configuração rápida", hidden: false }));
    const wizard = await screen.findByTestId("network-quick-setup");
    // A private network starts on public, the suggestion.
    expect(within(wizard).getByTestId("listing-public").getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    const next = screen.getByRole("button", { name: "Próxima" }) as HTMLButtonElement;
    expect(next.disabled).toBe(true);
    fireEvent.change(within(wizard).getByLabelText(/^Nome público/), { target: { value: "Rede Sul" } });
    expect(next.disabled).toBe(false);
    fireEvent.click(next);
    // The role kept from before stays the only one.
    expect((within(wizard).getByRole("checkbox", { name: /^Visitante\s*Usam/ }) as HTMLInputElement).checked).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    fireEvent.click(screen.getByRole("button", { name: "Próxima" }));
    expect(within(wizard).getByTestId("location-editor")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Próxima" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("offers no quick setup on a published network or to a member that is not its principal", async () => {
    const own = { ...networks[2], fingerprint: "fingerprint-own", name: "Minha rede", publisher_key: "pk:own" };
    mocks.node.data = { authority_level: "secondary" };
    mocks.networkInfo.data = { can_edit: false, network: { listing: "private", accepted_enrollments: [] } } as never;
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([]);
      if (path === "/api/ui/networks/pinned") return Promise.resolve({ own: { network: own, listing: "private" }, custom: [] });
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);
    await screen.findByText("Minha rede");
    expect(screen.queryByRole("button", { name: "Configuração rápida" })).toBeNull();
  });

  it("says in the side panel when a network is closed to new members", async () => {
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([{ ...networks[1], accepted_enrollments: [] }]);
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    fireEvent.click(await screen.findByText("Rede São Paulo"));
    const panel = await screen.findByRole("complementary", { name: "Rede Rede São Paulo" });
    expect(within(panel).getByTestId("network-enrollment-state").textContent).toContain("Fechada para novos membros");
    // Fields the owner left empty are not drawn at all.
    expect(within(panel).queryByText("Regras")).toBeNull();
    expect(within(panel).queryByText("Indisponível")).toBeNull();
  });

  it("pages the known networks and searches them on the node, and the search also filters this machine's network", async () => {
    const many = Array.from({ length: 30 }, (_, index) => ({ ...networks[2], cluster_id: `rede-${index}`, name: `Rede ${String(index).padStart(2, "0")}`, fingerprint: `fingerprint-${index}`, publisher_key: `pk:${index}` }));
    const own = { ...networks[0], fingerprint: "fingerprint-own", name: "Minha rede", publisher_key: "pk:own" };
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve(many);
      if (path === "/api/ui/networks/pinned") return Promise.resolve({ own: { network: own, listing: "public" }, custom: [] });
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);

    await screen.findByText("Rede 00");
    await screen.findByText("Minha rede");
    expect(screen.getByTestId("public-networks-pagination").textContent).toContain("1-25 of 30 networks");
    expect(screen.queryByText("Rede 29")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Next page" }));
    await screen.findByText("Rede 29");
    expect(screen.queryByText("Rede 00")).toBeNull();
    expect(screen.getByTestId("public-networks-pagination").textContent).toContain("Page 2 of 2");
    expect(screen.getAllByTestId(/^network-row-/)[0].getAttribute("data-network-kind")).toBe("own");

    fireEvent.change(screen.getByRole("searchbox", { name: "Search" }), { target: { value: "rede 07" } });
    await waitFor(() => expect(screen.getAllByTestId(/^network-row-/).map((row) => row.getAttribute("data-testid"))).toEqual(["network-row-fingerprint-7"]));
    // A new search starts again from the first page.
    expect(mocks.knownRequests.some((path) => path.includes("q=rede+07") && path.includes("page=1&"))).toBe(true);
    expect(screen.getByTestId("public-networks-pagination").textContent).toContain("1-1 of 1 networks");

    // A search that matches this machine's network, accents folded, keeps it.
    fireEvent.change(screen.getByRole("searchbox", { name: "Search" }), { target: { value: "MINHA" } });
    await waitFor(() => expect(screen.getAllByTestId(/^network-row-/).map((row) => row.getAttribute("data-testid"))).toEqual(["network-row-fingerprint-own"]));
  });

  it("keeps the filters folded behind the + and searches on the button", async () => {
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    await screen.findByText("Rede Curitiba");
    expect(screen.queryByRole("combobox", { name: "Country" })).toBeNull();
    expect(screen.queryByText(/coordinates it publishes/)).toBeNull();
    const toggle = screen.getByRole("button", { name: "Filters" });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(toggle);
    expect(screen.getByRole("combobox", { name: "Country" })).toBeTruthy();

    mocks.knownRequests.length = 0;
    fireEvent.change(screen.getByRole("searchbox", { name: "Search" }), { target: { value: "lisboa" } });
    fireEvent.click(screen.getByRole("button", { name: "Search" }));
    await waitFor(() => expect(mocks.knownRequests.some((path) => path.includes("q=lisboa"))).toBe(true));
  });

  it("opens the file picker from Add network", async () => {
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    await screen.findByText("Rede Curitiba");
    const input = screen.getByTestId("network-import-file") as HTMLInputElement;
    const pick = vi.spyOn(input, "click").mockImplementation(() => {});
    fireEvent.click(screen.getByRole("button", { name: "Add network" }));
    expect(pick).toHaveBeenCalledTimes(1);
    pick.mockRestore();
  });

  it("measures latency from the toolbar and offers the browser's location only on HTTPS", async () => {
    Object.defineProperty(window, "isSecureContext", { configurable: true, value: false });
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    await screen.findByText("Rede Curitiba");
    // Not a filter: reachable with the filters closed.
    expect(screen.getByRole("button", { name: "Measure latency" })).toBeTruthy();
    openFilters();
    expect(screen.queryByRole("button", { name: "Use my browser's location" })).toBeNull();
    expect(screen.getByTestId("distance-origin").textContent).not.toContain("browser");
  });

  it("draws cards instead of the wide table on a phone", async () => {
    const matchMedia = window.matchMedia;
    window.matchMedia = ((query: string) => ({ matches: true, media: query, addEventListener: () => {}, removeEventListener: () => {} })) as unknown as typeof window.matchMedia;
    try {
      const { container } = render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
      await screen.findByText("Rede Curitiba");
      expect(container.querySelector("table")).toBeNull();
      expect(screen.getAllByTestId(/^network-row-/).every((row) => row.tagName === "LI")).toBe(true);
    } finally {
      window.matchMedia = matchMedia;
    }
  });

  it("lists the networks the node heard of before and marks the ones the live search did not find", async () => {
    mocks.stored = [{ ...networks[2], fingerprint: "fingerprint-old", name: "Rede antiga", publisher_key: "pk:old" }];
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);

    await screen.findByText("Rede antiga");
    await waitFor(() => expect(screen.getByTestId("network-cached-fingerprint-old").textContent).toContain("Not seen now"));
    expect(screen.queryByTestId("network-cached-fingerprint-curitiba")).toBeNull();
  });

  it("offers Leave instead of Join on the network this node already belongs to", async () => {
    mocks.node.data = { authority_level: null };
    serve(networks[0]);
    render(
      <LocaleProvider initialLocale="pt-BR">
        <PublicNetworks />
      </LocaleProvider>,
    );

    const row = (await screen.findByText("Rede Curitiba")).closest("tr")!;
    const leave = await within(row).findByRole("button", { name: "Sair da rede" });
    expect(within(row).queryByRole("button", { name: "Conversar" })).toBeNull();
    const other = screen.getByText("Rede Lisboa").closest("tr")!;
    expect(within(other).getByRole("button", { name: "Conversar" })).toBeTruthy();

    fireEvent.click(leave);
    const dialog = await screen.findByRole("dialog");
    fireEvent.click(within(dialog).getByRole("button", { name: "Sair da rede" }));
    await waitFor(() => expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/leave"));
  });

  it("offers no action to the principal on its own network", async () => {
    mocks.node.data = { authority_level: "primary" };
    serve(networks[0]);
    render(
      <LocaleProvider initialLocale="pt-BR">
        <PublicNetworks />
      </LocaleProvider>,
    );

    const other = (await screen.findByText("Rede Lisboa")).closest("tr")!;
    const row = screen.getByText("Rede Curitiba").closest("tr")!;
    await waitFor(() => expect(within(row).queryByRole("button", { name: "Conversar" })).toBeNull());
    expect(within(row).queryByRole("button", { name: "Sair da rede" })).toBeNull();
    expect(within(other).getByRole("button", { name: "Conversar" })).toBeTruthy();
  });

  it("asks to join a network whose lobby has no conversation in a dialog with the request only", async () => {
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([{ ...networks[0], lobby_chat: false }, { ...networks[1], lobby_chat: false, accepted_enrollments: [] }]);
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      if (path.startsWith("/api/ui/network-chat/lobby?")) {
        return Promise.resolve({ accepted: true, error: null, node_id: "me", card: { hostname: "eu", os: "linux", arch: "x86_64", cpu_count: 4, ram_total_mb: 8192, gpus: [] }, messages: [], messages_closed: true, admission: null });
      }
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    const row = (await screen.findByText("Rede Curitiba")).closest("tr")!;
    expect(within(row).queryByRole("button", { name: "Conversar" })).toBeNull();
    // Closed and with nothing to talk in, there is nothing to do.
    const closed = screen.getByText("Rede São Paulo").closest("tr")!;
    expect((within(closed).getByRole("button", { name: "Pedir para entrar" }) as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(within(row).getByRole("button", { name: "Pedir para entrar" }));
    // Nothing to talk in: a dialog with the request side only, and no lobby tab.
    const dialog = await screen.findByRole("dialog");
    await within(dialog).findByTestId("lobby-admission");
    expect(within(dialog).queryByTestId("lobby-messages")).toBeNull();
    expect(screen.queryByRole("region", { name: "Lobby de Rede Curitiba" })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Rede Curitiba" })).toBeNull();
  });

  it("says in the request dialog that a network's lobby is off, without opening a tab", async () => {
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([{ ...networks[0], lobby_chat: false }]);
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      if (path.startsWith("/api/ui/network-chat/lobby?")) return Promise.resolve({ accepted: false, error: "lobby_disabled" });
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    const row = (await screen.findByText("Rede Curitiba")).closest("tr")!;
    fireEvent.click(within(row).getByRole("button", { name: "Pedir para entrar" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByTestId("lobby-disabled")).toBeTruthy();
    expect(within(dialog).queryByTestId("lobby-request")).toBeNull();
    expect(screen.queryByRole("region", { name: "Lobby de Rede Curitiba" })).toBeNull();
  });

  it("asks for admission through the lobby, which every listed network has", async () => {
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") {
        return Promise.resolve([
          { ...networks[0], accepted_enrollments: ["visitor"] },
          { ...networks[1], accepted_enrollments: [] },
          networks[2],
        ]);
      }
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      if (path.startsWith("/api/ui/network-chat/lobby?")) {
        return Promise.resolve({ accepted: true, error: null, node_id: "me", card: { hostname: "eu", os: "linux", arch: "x86_64", cpu_count: 4, ram_total_mb: 8192, gpus: [] }, messages: [], admission: null });
      }
      return Promise.reject(new Error("no local network"));
    });
    mocks.post.mockResolvedValue({
      accepted: true, error: null, node_id: "me", messages: [],
      card: { hostname: "eu", os: "linux", arch: "x86_64", cpu_count: 4, ram_total_mb: 8192, gpus: [] },
      admission: { key: "pk:curitiba", name: "Rede Curitiba", role: "visitor", status: "pending" },
    });
    render(
      <LocaleProvider initialLocale="pt-BR">
        <PublicNetworks />
      </LocaleProvider>,
    );

    const open = (await screen.findByText("Rede Curitiba")).closest("tr")!;
    // A network that takes no new member can still be talked to.
    const closed = screen.getByText("Rede São Paulo").closest("tr")!;
    expect(within(closed).getByRole("button", { name: "Conversar" })).toBeTruthy();
    // There is no network without a lobby: every listed one can be asked.
    const third = screen.getByText("Rede Lisboa").closest("tr")!;
    expect((within(third).getByRole("button", { name: "Conversar" }) as HTMLButtonElement).disabled).toBe(false);

    fireEvent.click(within(open).getByRole("button", { name: "Conversar" }));
    const dialog = await screen.findByRole("region", { name: "Lobby de Rede Curitiba" });
    await waitFor(() => expect(mocks.get).toHaveBeenCalledWith("/api/ui/network-chat/lobby?key=pk%3Acuritiba", { auth: true }));

    // Only the role the network accepts is offered, and the request goes
    // through this node with the network's name to label it.
    const role = await within(dialog).findByRole("combobox", { name: "Entrar como" });
    expect(within(role).getAllByRole("option").map((option) => option.textContent)).toEqual(["Visitante"]);
    fireEvent.click(within(dialog).getByRole("button", { name: "Pedir admissão" }));
    await waitFor(() => expect(mocks.post).toHaveBeenCalledWith(
      "/api/ui/network-chat/lobby/admission",
      { key: "pk:curitiba", role: "visitor", name: "Rede Curitiba" },
    ));
    expect(await within(dialog).findByText(/Aguardando um administrador/)).toBeTruthy();
  });

  it("shows models, nodes and VRAM of a network that publishes them, and asks no other", async () => {
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([{ ...networks[0], public_stats: true }, networks[1]]);
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      if (path === "/api/ui/network-chat/lobby/info?key=pk%3Acuritiba") {
        return Promise.resolve({ accepted: true, error: null, info: { models: ["gemma", "qwen3"], node_count: 4, vram_total_mb: 49152 } });
      }
      return Promise.reject(new Error("no local network"));
    });
    render(
      <LocaleProvider initialLocale="pt-BR">
        <PublicNetworks />
      </LocaleProvider>,
    );

    const row = (await screen.findByText("Rede Curitiba")).closest("tr")!;
    // One served model per line; nodes and VRAM share a column.
    expect(await within(row).findByText("gemma")).toBeTruthy();
    expect(within(row).getByText("qwen3")).toBeTruthy();
    expect(within(row).getByText("4 nós")).toBeTruthy();
    expect(within(row).getByText("48.0 GB")).toBeTruthy();
    // Latency to a network that was not joined is not measured by anyone: nothing is drawn.
    expect(within(row).queryByText("Indisponível")).toBeNull();
    expect(within(row).getByTestId("public-network-latency-fingerprint-curitiba").textContent).toBe("");

    const silent = screen.getByText("Rede São Paulo").closest("tr")!;
    expect(within(silent).queryByText("gemma")).toBeNull();
    expect(mocks.get.mock.calls.some(([path]) => String(path).includes("lobby/info?key=pk%3Asao-paulo"))).toBe(false);
  });

  it("lists three models and counts the rest, while the panel names them all", async () => {
    const models = ["m1", "m2", "m3", "m4", "m5"];
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([{ ...networks[0], public_stats: true }]);
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      if (path.startsWith("/api/ui/network-chat/lobby/info?")) return Promise.resolve({ accepted: true, error: null, info: { models, node_count: 2, vram_total_mb: 1024 } });
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    const row = (await screen.findByText("Rede Curitiba")).closest("tr")!;
    expect(await within(row).findByText("and 2 more")).toBeTruthy();
    expect(within(row).getByText("m3")).toBeTruthy();
    expect(within(row).queryByText("m4")).toBeNull();
    fireEvent.click(within(row).getByRole("button", { name: /Open details/ }));
    const panel = await screen.findByTestId("network-panel-models");
    expect(within(panel).getAllByRole("listitem").map((item) => item.textContent)).toEqual(models);
  });

  it("explains each accepted role on its icon, in a column of its own, without opening the row", async () => {
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    const row = (await screen.findByText("Rede Curitiba")).closest("tr")!;
    const icons = within(row).getByTestId("network-enrollment-icons");
    // Its own cell, apart from the action buttons.
    expect(icons.closest("td")).not.toBe(within(row).getByRole("button", { name: "Talk" }).closest("td"));
    const infer = within(icons).getByRole("button", { name: "Accepting Visitor" });
    fireEvent.mouseEnter(infer);
    expect(screen.getByRole("tooltip").textContent).toContain("only use its models");
    fireEvent.click(infer);
    expect(screen.queryByTestId("network-side-panel")).toBeNull();
  });

  it("has the network Chat as a tab, with the unread count, opened by ?tab=chat", async () => {
    mocks.chatOpen = true;
    mocks.chatUnread = 3;
    const first = render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    await screen.findByText("Rede Curitiba");
    expect(screen.getByRole("tab", { name: /Network Chat/ })).toBeTruthy();
    expect(screen.getByTestId("networks-chat-unread").textContent).toBe("3");
    first.unmount();
    mocks.search = "tab=chat";
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    expect(await screen.findByText("network chat screen")).toBeTruthy();
    mocks.chatOpen = false;
    mocks.chatUnread = 0;
    mocks.search = "";
  });

  it("lists in the Models tab the models of a joined network that publishes none", async () => {
    mocks.memberships = {
      own: { network_id: "own", name: "Studio", role: "admin", state: "alone", peers: 0 },
      remote: [{ network_id: "fp-harbor", name: "Harbor", label: "Harbor", role: "visitor", state: "connected", peers: null, delegated: false, validator: false, serving: false, quotas: {}, inference_port: null, joined_at: 0, metered: false, loaded: null, credit: { balance_micro: null, spent_micro: 0 }, earnings_micro: null }],
      worker_network_id: null,
    };
    mocks.servable = [{ id: "qwen-joined@Harbor", x_pom: { network: "Harbor", network_id: "fp-harbor", status: "available" } }];
    mocks.search = "tab=models";
    try {
      render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
      expect(await screen.findByTestId("cloud-model-qwen-joined")).toBeTruthy();
      expect(screen.getByTestId("cloud-model-use-qwen-joined").textContent).toBe("Use in Chat");
    } finally {
      mocks.memberships = undefined;
      mocks.servable = [];
      mocks.search = "";
    }
  });

  it("has no page title: the tab row carries the list's actions", async () => {
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    await screen.findByText("Rede Curitiba");
    expect(screen.queryByRole("heading", { level: 1 })).toBeNull();
    expect(screen.getByRole("tab", { name: "Networks" }).getAttribute("aria-selected")).toBe("true");
    expect(screen.getByRole("button", { name: "Add network" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeTruthy();
    expect(screen.queryByRole("columnheader", { name: "Organization" })).toBeNull();
  });

  it("keeps this machine's network and the imported ones on top, apart from the public ones", async () => {
    const own = { ...networks[2], fingerprint: "fingerprint-own", name: "Minha rede", publisher_key: "pk:own", card: { own: true } };
    const custom = { ...networks[1], fingerprint: "fingerprint-custom", name: "Rede privada", publisher_key: "pk:custom", discovered_via: "custom", card: { custom: true } };
    let pinned = { own: { network: own, listing: "private" }, custom: [{ network: custom, listing: "private" }] };
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve(networks);
      if (path === "/api/ui/networks/pinned") return Promise.resolve(pinned);
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      if (path === "/api/ui/network/card") return Promise.resolve({ filename: "minha-rede-card.json", card: { own: true } });
      return Promise.reject(new Error("no local network"));
    });
    mocks.del.mockImplementation(() => {
      pinned = { ...pinned, custom: [] };
      return Promise.resolve({});
    });
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);

    await screen.findByText("Rede privada");
    const kinds = screen.getAllByTestId(/^network-row-/).map((row) => row.getAttribute("data-network-kind"));
    expect(kinds).toEqual(["own", "custom", "public", "public", "public"]);
    // Before each name, the discovery icon of Network settings.
    const visibilities = screen.getAllByTestId("network-visibility-icon").map((icon) => icon.getAttribute("data-visibility"));
    expect(visibilities).toEqual(["private", "private", "public", "public", "public"]);
    const ownRow = screen.getByTestId("network-row-fingerprint-own");
    expect(within(ownRow).getByText("Your network")).toBeTruthy();
    // The machine's own network offers neither joining nor removal.
    expect(within(ownRow).queryByRole("button", { name: /^Talk$/ })).toBeNull();
    const customRow = screen.getByTestId("network-row-fingerprint-custom");
    expect(within(customRow).getByText("Private · added here")).toBeTruthy();
    expect(within(customRow).getByRole("button", { name: "Talk" })).toBeTruthy();

    // Pinned rows follow the same filters as the list.
    openFilters();
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "PT" } });
    await waitFor(() => expect(screen.queryByText("Rede Curitiba")).toBeNull());
    // The own network is in Portugal like the filter; the imported one is not.
    expect(screen.getByText("Minha rede")).toBeTruthy();
    expect(screen.queryByText("Rede privada")).toBeNull();
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "" } });
    await screen.findByText("Rede privada");

    // Only this machine's own network exports its card: that is the one
    // worth handing to another machine.
    expect(within(screen.getByTestId("network-row-fingerprint-custom")).queryByRole("button", { name: "Export the card of Rede privada" })).toBeNull();
    const blobs: Blob[] = [];
    vi.stubGlobal("URL", Object.assign(URL, { createObjectURL: (blob: Blob) => { blobs.push(blob); return "blob:x"; }, revokeObjectURL: () => {} }));
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    // The share action says what it does, not only an icon.
    expect(within(screen.getByTestId("network-row-fingerprint-own")).getByRole("button", { name: "Export the card of Minha rede" }).textContent).toContain("Share");
    fireEvent.click(within(screen.getByTestId("network-row-fingerprint-own")).getByRole("button", { name: "Export the card of Minha rede" }));
    // The node's own card, signed again when a setting it carries changed.
    await waitFor(() => expect(click).toHaveBeenCalledTimes(1));
    expect(mocks.get.mock.calls.some(([path]) => path === "/api/ui/network/card")).toBe(true);
    // jsdom's Blob cannot be read back; its size is the card's.
    expect(blobs[0].size).toBe(JSON.stringify({ own: true }, null, 2).length);
    click.mockRestore();

    // The filter remounted the row.
    fireEvent.click(within(screen.getByTestId("network-row-fingerprint-custom")).getByRole("button", { name: "Remove Rede privada from the list" }));
    fireEvent.click(await screen.findByRole("button", { name: "Remove from the list" }));
    await waitFor(() => expect(screen.queryByText("Rede privada")).toBeNull());
    expect(mocks.del).toHaveBeenCalledWith("/api/ui/networks/custom/fingerprint-custom");
  });

  it("adds a network from its card file", async () => {
    const custom = { ...networks[1], fingerprint: "fingerprint-custom", name: "Rede privada", publisher_key: "pk:custom", discovered_via: "custom" };
    let pinned: { own: null; custom: { network: typeof custom; listing: string }[] } = { own: null, custom: [] };
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve([]);
      if (path === "/api/ui/networks/pinned") return Promise.resolve(pinned);
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      return Promise.reject(new Error("no local network"));
    });
    mocks.post.mockImplementation(() => {
      pinned = { own: null, custom: [{ network: custom, listing: "private" }] };
      return Promise.resolve(pinned.custom[0]);
    });
    render(<LocaleProvider initialLocale="en"><PublicNetworks /></LocaleProvider>);
    await screen.findByText("No networks found");
    expect(screen.getByRole("button", { name: "Add network" })).toBeTruthy();

    const file = new File(["{\"key\":\"pk\"}"], "rede-card.json", { type: "application/json" });
    Object.defineProperty(file, "text", { value: () => Promise.resolve("{\"key\":\"pk\"}") });
    fireEvent.change(screen.getByTestId("network-import-file"), { target: { files: [file] } });
    await screen.findByText("Rede privada");
    expect(mocks.post).toHaveBeenCalledWith("/api/ui/networks/custom", { card: { key: "pk" } });
  });

  it("lists the networks on this LAN apart and opens a lobby with the one picked", async () => {
    mocks.lanNetworks = [
      { key: "pk:lab", name: "Laboratório", admins: { "pk:lab": ["192.168.1.20:42778"] }, member: false },
      { key: "pk:mine", name: "Já sou membro", admins: { "pk:mine": [] }, member: true },
    ];
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve(networks);
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      if (path.startsWith("/api/ui/network-chat/lobby?")) {
        return Promise.resolve({ accepted: true, error: null, node_id: "me", card: { hostname: "eu", os: "linux", arch: "x86_64", cpu_count: 4, ram_total_mb: 8192, gpus: [] }, messages: [], admission: null });
      }
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    const section = await screen.findByTestId("lan-networks");
    // A network this machine already belongs to is not offered.
    expect(within(section).getAllByTestId("lan-network").map((row) => row.textContent)).toEqual([expect.stringContaining("Laboratório")]);
    expect(within(section).getByText(/192\.168\.1\.20/)).toBeTruthy();
    fireEvent.click(within(section).getByTestId("lan-network-talk"));
    await screen.findByRole("region", { name: "Lobby de Laboratório" });
    await waitFor(() => expect(mocks.get).toHaveBeenCalledWith("/api/ui/network-chat/lobby?key=pk%3Alab", { auth: true }));
    mocks.lanNetworks = [];
  });

  it("opens lobbies in place of the list, keeps them open in tabs and goes back to the networks", async () => {
    mocks.get.mockImplementation((path: string) => {
      if (path === "/api/public/networks") return Promise.resolve(networks);
      if (path.startsWith("/api/public/networks/locate?")) return Promise.resolve({ reachability: "direct", relays: 0 });
      if (path.startsWith("/api/ui/network-chat/lobby?")) {
        return Promise.resolve({ accepted: true, error: null, node_id: "me", card: { hostname: "eu", os: "linux", arch: "x86_64", cpu_count: 4, ram_total_mb: 8192, gpus: [] }, messages: [], admission: null });
      }
      return Promise.reject(new Error("no local network"));
    });
    render(<LocaleProvider initialLocale="pt-BR"><PublicNetworks /></LocaleProvider>);

    fireEvent.click(await screen.findByText("Rede Curitiba"));
    const panel = await screen.findByRole("complementary", { name: "Rede Rede Curitiba" });
    fireEvent.click(within(panel).getByRole("button", { name: "Lobby" }));
    const lobby = await screen.findByRole("region", { name: "Lobby de Rede Curitiba" });
    // The list is out of sight while the lobby fills the screen.
    expect(screen.getByText("Rede Lisboa").closest("div.hidden")).toBeTruthy();

    // No back button: the tabs stay on top of the lobby, and the Networks tab goes back.
    expect(within(lobby).queryByRole("button", { name: "Voltar para redes" })).toBeNull();
    fireEvent.click(within(screen.getByRole("tablist", { name: "Lobbies abertos" })).getByRole("tab", { name: "Redes" }));
    await waitFor(() => expect(screen.getByText("Rede Lisboa").closest("div.hidden")).toBeNull());
    // The lobby stays open in its tab.
    const tabs = screen.getByRole("tablist", { name: "Lobbies abertos" });
    expect(within(tabs).getByRole("tab", { name: "Rede Curitiba" })).toBeTruthy();

    // A second lobby opens beside the first, and the tabs switch between them.
    const row = screen.getByTestId("network-row-fingerprint-lisboa");
    fireEvent.click(within(row).getByRole("button", { name: "Conversar" }));
    const second = await screen.findByRole("region", { name: "Lobby de Rede Lisboa" });
    await waitFor(() => expect(mocks.get).toHaveBeenCalledWith("/api/ui/network-chat/lobby?key=pk%3Alisboa", { auth: true }));
    const strip = await screen.findByRole("tablist", { name: "Lobbies abertos" });
    expect(within(strip).getByRole("tab", { name: "Rede Lisboa" }).getAttribute("aria-selected")).toBe("true");
    expect(second).toBeTruthy();
    expect(within(strip).getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Redes", "Modelos", "Rede Curitiba", "Rede Lisboa"]);

    fireEvent.click(within(strip).getByRole("button", { name: "Fechar o lobby de Rede Lisboa" }));
    expect(screen.queryByRole("region", { name: "Lobby de Rede Lisboa" })).toBeNull();
    expect(within(strip).getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Redes", "Modelos", "Rede Curitiba"]);
  });
});

describe("latencyBand", () => {
  it("grades the round trip by how much it slows inference", () => {
    expect([10, 59, 60, 149, 150, 299, 300, 900].map(latencyBand)).toEqual(["fast", "fast", "fair", "fair", "slow", "slow", "poor", "poor"]);
  });
});
