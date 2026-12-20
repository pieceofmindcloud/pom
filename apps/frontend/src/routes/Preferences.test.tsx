// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ProfileProvider } from "../lib/profile";
import { LocaleProvider } from "../i18n/provider";
import { Preferences, ThermalPanel } from "./Preferences";

const mocks = vi.hoisted(() => ({
  get: vi.fn(),
  post: vi.fn(),
  saveHuggingFaceToken: vi.fn(),
  invalidate: vi.fn(),
  success: vi.fn(),
  fromError: vi.fn(),
  setAdminAccessToken: vi.fn(),
  clearAdminAccessToken: vi.fn(),
  logsPluginActive: true,
  relayPolicy: "all" as "all" | "members" | "none",
  lan: { lan_discovery: "off", lan_window_until: null } as { lan_discovery: string; lan_window_until: number | null },
  refetchNetwork: vi.fn(),
  passwordConfigured: false,
  node: {
    thermal: { limit_c: 85, hysteresis_c: 8, cooldown_secs: 30 },
    quic_enabled: false,
    quic_authority: true,
    cluster_logs_enabled: false,
    cluster_logs_authority: true,
  },
}));

vi.mock("../lib/api", () => ({
  api: { get: mocks.get, post: mocks.post },
  setAdminAccessToken: mocks.setAdminAccessToken,
  clearAdminAccessToken: mocks.clearAdminAccessToken,
  saveHuggingFaceToken: (...args: unknown[]) => mocks.saveHuggingFaceToken(...args),
}));

vi.mock("../lib/queries", () => ({
  useEnterpriseStatus: () => ({ data: { active: mocks.logsPluginActive }, isLoading: false }),
  useAdminAccessInfo: () => ({
    data: { admin_exposure: "localhost", gateway_port: 8080, password_configured: mocks.passwordConfigured },
    refetch: mocks.invalidate,
  }),
  useAdminAccess: () => ({ data: { default_password: false } }),
  useHuggingFaceTokenConfig: () => ({
    data: { configured: true, masked: "••••••••cret", source: "pom.json" },
    isLoading: false,
    isError: false,
  }),
  useInvalidate: () => mocks.invalidate,
  useLocalCa: () => ({ data: undefined, isError: true, refetch: mocks.invalidate }),
  useNode: () => ({ data: mocks.node }),
  useNetworkInfo: () => ({
    data: { network: { relay_policy: mocks.relayPolicy, ...mocks.lan }, can_edit: true },
    refetch: mocks.refetchNetwork,
  }),
}));

vi.mock("../lib/toast", () => ({
  useToast: () => ({ success: mocks.success, fromError: mocks.fromError }),
}));

afterEach(() => {
  cleanup();
  mocks.get.mockReset();
  mocks.post.mockReset();
  mocks.saveHuggingFaceToken.mockReset();
  mocks.invalidate.mockReset();
  mocks.success.mockReset();
  mocks.fromError.mockReset();
  mocks.setAdminAccessToken.mockReset();
  mocks.clearAdminAccessToken.mockReset();
  mocks.get.mockResolvedValue({ enabled: false, active: false, searching: false, found: false, port: 0 });
  mocks.node.quic_enabled = false;
  mocks.node.quic_authority = true;
  mocks.relayPolicy = "all";
});

mocks.get.mockResolvedValue({ enabled: false, active: false, searching: false, found: false, port: 0 });

function mount(child: React.ReactNode) {
  return render(
    <LocaleProvider initialLocale="pt-BR">
      <MemoryRouter future={{ v7_startTransition: true, v7_relativeSplatPath: true }}>{child}</MemoryRouter>
    </LocaleProvider>,
  );
}

describe("Preferences", () => {
  it("shows the two settings that left Network", () => {
    mount(<Preferences />);

    expect(screen.getByText("Preferências")).toBeTruthy();
    expect(screen.getByText("Proteção térmica da GPU")).toBeTruthy();
    // The token moved to the Hugging Face plugin's Settings tab.
    expect(screen.queryByText("Hugging Face")).toBeNull();
  });

  it("in the infer profile, hides the GPU thermal protection and Hugging Face", () => {
    render(
      <LocaleProvider initialLocale="pt-BR">
        <ProfileProvider initialProfile="visitor">
          <MemoryRouter future={{ v7_startTransition: true, v7_relativeSplatPath: true }}><Preferences /></MemoryRouter>
        </ProfileProvider>
      </LocaleProvider>,
    );
    expect(screen.queryByText("Proteção térmica da GPU")).toBeNull();
    expect(screen.queryByText("Hugging Face")).toBeNull();
  });

  it("keeps the policy reading and saves changes to the thermal endpoint", async () => {
    mocks.post.mockResolvedValue({ limit_c: 82, hysteresis_c: 7, cooldown_secs: 45 });
    mount(<Preferences />);

    expect((screen.getByLabelText(/desimplantar acima/i) as HTMLInputElement).value).toBe("85");
    fireEvent.change(screen.getByLabelText(/desimplantar acima/i), { target: { value: "82" } });
    fireEvent.change(screen.getByLabelText(/margem de segurança/i), { target: { value: "7" } });
    fireEvent.change(screen.getByLabelText(/tempo de resfriamento/i), { target: { value: "45" } });
    fireEvent.click(screen.getByRole("button", { name: /salvar política térmica/i }));

    await waitFor(() => {
      expect(mocks.post).toHaveBeenCalledWith("/api/ui/thermal", {
        limit_c: 82,
        hysteresis_c: 7,
        cooldown_secs: 45,
      });
    });
  });

  it("shows QUIC next to TLS and saves the principal preference", async () => {
    mocks.post.mockResolvedValue({ quic_enabled: true });
    mount(<Preferences administrative />);

    expect(screen.getByText("Transporte QUIC")).toBeTruthy();
    fireEvent.click(screen.getByRole("switch", { name: /ligar quic/i }));

    await waitFor(() => {
      expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/quic", {
        quic_enabled: true,
      });
    });
  });

  it("lets the principal pick which relays the network uses, and warns about NAT with none", async () => {
    mocks.post.mockResolvedValue({ relay_policy: "none" });
    mount(<Preferences administrative />);

    expect(screen.getByRole("radio", { name: /todos os relays/i }).getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByText(/sem relay, uma máquina atrás de nat/i)).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: /^nenhum relay/i }));

    await waitFor(() => {
      expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/relay-policy", { relay_policy: "none", worker_relays: false });
    });
    cleanup();
    mocks.relayPolicy = "none";
    mount(<Preferences administrative />);
    expect(screen.getByText(/sem relay, uma máquina atrás de nat/i)).toBeTruthy();
    // With no relay at all there is no one to relay: the workers' switch leaves.
    expect(screen.queryByTestId("relay-policy-worker-relays")).toBeNull();
  });

  it("lets the principal have the workers relay for the members too", async () => {
    mocks.post.mockResolvedValue({ relay_policy: "all", worker_relays: true });
    mount(<Preferences administrative />);

    const workers = screen.getByTestId("relay-policy-worker-relays") as HTMLInputElement;
    expect(workers.checked).toBe(false);
    fireEvent.click(workers);

    await waitFor(() => {
      expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/relay-policy", { relay_policy: "all", worker_relays: true });
    });
  });

  it("lets the principal open a LAN pairing window of the chosen length", async () => {
    mocks.post.mockResolvedValue({ lan_discovery: "window", active: true });
    mount(<Preferences administrative />);
    expect(screen.getByTestId("lan-discovery-off").getAttribute("aria-checked")).toBe("true");
    fireEvent.change(screen.getByTestId("lan-window-minutes"), { target: { value: "30" } });
    fireEvent.click(screen.getByTestId("lan-discovery-window"));
    await waitFor(() => {
      expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/lan-discovery", { mode: "window", minutes: 30 });
    });
  });

  it("shows an open window with its end and closes it on request", async () => {
    mocks.lan = { lan_discovery: "window", lan_window_until: Math.floor(Date.now() / 1000) + 600 };
    mocks.post.mockResolvedValue({ lan_discovery: "off", active: false });
    mount(<Preferences administrative />);
    expect(screen.getByTestId("lan-discovery-window").getAttribute("aria-checked")).toBe("true");
    expect(screen.getByTestId("lan-window-open").textContent).toMatch(/10 min/);
    fireEvent.click(screen.getByTestId("lan-window-close"));
    await waitFor(() => {
      expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/lan-discovery", { mode: "off" });
    });
    mocks.lan = { lan_discovery: "off", lan_window_until: null };
  });

  it("reads a window that already closed as off", () => {
    mocks.lan = { lan_discovery: "window", lan_window_until: Math.floor(Date.now() / 1000) - 60 };
    mount(<Preferences administrative />);
    expect(screen.getByTestId("lan-discovery-off").getAttribute("aria-checked")).toBe("true");
    expect(screen.queryByTestId("lan-window-open")).toBeNull();
    mocks.lan = { lan_discovery: "off", lan_window_until: null };
  });

  it("keeps the relay choice read-only outside the principal", () => {
    mocks.node.quic_authority = false;
    mount(<Preferences administrative />);
    expect((screen.getByRole("radio", { name: /só relays desta rede/i }) as HTMLButtonElement).disabled).toBe(true);
    // The relay panel and the LAN discovery panel each say so.
    expect(screen.getAllByText(/só o administrador principal da rede altera isto/i).length).toBe(2);
    expect((screen.getByTestId("lan-discovery-window") as HTMLButtonElement).disabled).toBe(true);
  });

  it("keeps local discovery off and allows enabling it through the administrative preference", async () => {
    mocks.post.mockResolvedValue({ enabled: true, active: true, searching: false, found: false, port: 42777 });
    mount(<Preferences administrative />);

    await waitFor(() => expect(screen.getByText("Descoberta automática local")).toBeTruthy());
    fireEvent.click(screen.getByRole("switch", { name: "Descoberta automática local" }));

    await waitFor(() => {
      expect(mocks.post).toHaveBeenCalledWith("/api/ui/network/auto-discovery", { enabled: true });
    });
  });

  it("shows the process logs between nodes with or without the Logs plugin", () => {
    // The cluster console lives in the core, so collection is not a plugin setting.
    mocks.logsPluginActive = false;
    mount(<Preferences administrative />);
    expect(screen.getByText("Logs de processo entre nós")).toBeTruthy();
    mocks.logsPluginActive = true;
  });

  it("shows the QUIC policy and no TLS switch: TLS between nodes is always on", () => {
    mocks.node.quic_enabled = false;
    mount(<Preferences administrative />);

    expect(screen.getByText("Transporte QUIC")).toBeTruthy();
    expect(screen.queryByText("Criptografia entre nós")).toBeNull();
  });

  it("moves the exposure alone and sends to the password screen when none is set", async () => {
    mount(<Preferences />);
    expect(screen.getByTestId("preferences-change-password").getAttribute("href")).toBe("/config/password");
    expect(screen.queryByLabelText(/nova senha/i)).toBeNull();

    fireEvent.change(screen.getByLabelText(/quem pode abrir a interface/i), {
      target: { value: "network" },
    });
    expect(screen.getByText(/defina uma senha do painel/i)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /salvar exposição/i }));
    expect(mocks.post).not.toHaveBeenCalledWith("/api/ui/access", expect.anything());
    cleanup();

    mocks.passwordConfigured = true;
    mocks.post.mockResolvedValue({ saved: true, restart: false, admin_exposure: "network", gateway_port: 8080, password_configured: true });
    mount(<Preferences />);
    fireEvent.change(screen.getByLabelText(/quem pode abrir a interface/i), {
      target: { value: "network" },
    });
    fireEvent.click(screen.getByRole("button", { name: /salvar exposição/i }));
    await waitFor(() => {
      expect(mocks.post).toHaveBeenCalledWith("/api/ui/access", { admin_exposure: "network", gateway_port: 8080 });
    });
    mocks.passwordConfigured = false;
  });

});

describe("ThermalPanel", () => {
  it("accepts exactly 70 °C and 60 seconds", () => {
    const onSave = vi.fn();
    mount(
      <ThermalPanel
        policy={{ limit_c: 85, hysteresis_c: 8, cooldown_secs: 30 }}
        onSave={onSave}
      />,
    );

    fireEvent.change(screen.getByLabelText(/desimplantar acima/i), { target: { value: "70" } });
    fireEvent.change(screen.getByLabelText(/tempo de resfriamento/i), { target: { value: "60" } });
    fireEvent.click(screen.getByRole("button", { name: /salvar política térmica/i }));

    expect(onSave).toHaveBeenCalledWith({ limit_c: 70, hysteresis_c: 8, cooldown_secs: 60 });
  });

  it("refuses a cutoff temperature below 70 °C", () => {
    const onSave = vi.fn();
    mount(
      <ThermalPanel
        policy={{ limit_c: 85, hysteresis_c: 8, cooldown_secs: 30 }}
        onSave={onSave}
      />,
    );

    fireEvent.change(screen.getByLabelText(/desimplantar acima/i), { target: { value: "69" } });
    fireEvent.click(screen.getByRole("button", { name: /salvar política térmica/i }));

    expect(onSave).not.toHaveBeenCalled();
    expect(screen.getByText(/temperatura de corte deve ser de pelo menos 70 °C/i)).toBeTruthy();
  });

  it("refuses a cooldown time above 60 seconds", () => {
    const onSave = vi.fn();
    mount(
      <ThermalPanel
        policy={{ limit_c: 85, hysteresis_c: 8, cooldown_secs: 30 }}
        onSave={onSave}
      />,
    );

    fireEvent.change(screen.getByLabelText(/tempo de resfriamento/i), { target: { value: "61" } });
    fireEvent.click(screen.getByRole("button", { name: /salvar política térmica/i }));

    expect(onSave).not.toHaveBeenCalled();
    expect(screen.getByText(/tempo de resfriamento deve ser de no máximo 60 segundos/i)).toBeTruthy();
  });

  it("keeps sending the edited policy when used standalone", () => {
    const onSave = vi.fn();
    mount(
      <ThermalPanel
        policy={{ limit_c: 85, hysteresis_c: 8, cooldown_secs: 30 }}
        onSave={onSave}
      />,
    );

    fireEvent.change(screen.getByLabelText(/desimplantar acima/i), { target: { value: "82" } });
    fireEvent.change(screen.getByLabelText(/margem de segurança/i), { target: { value: "7" } });
    fireEvent.change(screen.getByLabelText(/tempo de resfriamento/i), { target: { value: "45" } });
    fireEvent.click(screen.getByRole("button", { name: /salvar política térmica/i }));

    expect(onSave).toHaveBeenCalledWith({ limit_c: 82, hysteresis_c: 7, cooldown_secs: 45 });
    expect(screen.getByText(/limite de retomada automática: 75 °C/i)).toBeTruthy();
  });
});
