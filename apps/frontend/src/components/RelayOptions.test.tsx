// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { LocaleProvider } from "../i18n/provider";
import { api } from "../lib/api";
import { ProfileProvider } from "../lib/profile";
import type { Profile } from "../lib/profile";
import { RelayOptions, relayStateKey, type DirectoryHostStatus, type RelayStatus } from "./RelayOptions";

const base: RelayStatus = {
  everyone: false,
  cluster: true,
  transfers: true,
  fixed: { everyone: false, no_cluster: false, no_transfers: false },
  reachable: true,
  serving: true,
  anonymous: false,
  anonymous_serving: false,
  anonymous_relays: 0,
  direct_only: false,
};

vi.mock("../lib/api", () => ({ api: { get: vi.fn(), post: vi.fn() } }));
vi.mock("../lib/toast", () => ({
  useToast: () => ({ success: vi.fn(), fromError: vi.fn() }),
}));

const directory: DirectoryHostStatus = {
  mode: "off",
  effective: "off",
  fixed: false,
  services: { records: true, hosts: true, pkarr_relay: true },
  state: "not_hosting",
  announces: false,
  hosts_known: 0,
};

/** The relay report, and the directory one (an earlier node: no answer). */
function answer(relay: unknown, host?: DirectoryHostStatus) {
  vi.mocked(api.get).mockImplementation((url: string) =>
    url.includes("directory-host")
      ? host
        ? Promise.resolve(host)
        : Promise.reject(new Error("no route"))
      : Promise.resolve(relay),
  );
}

function mount(profile: Profile = "worker") {
  return render(
    <LocaleProvider initialLocale="en">
      <ProfileProvider initialProfile={profile}>
        <RelayOptions />
      </ProfileProvider>
    </LocaleProvider>,
  );
}

describe("RelayOptions", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("says in one line what the machine does with the options", () => {
    expect(relayStateKey(base)).toBe("network.relayStateCluster");
    expect(relayStateKey({ ...base, reachable: false })).toBe("network.relayStateUnreachable");
    expect(relayStateKey({ ...base, cluster: false })).toBe("network.relayStateOff");
    expect(relayStateKey({ ...base, everyone: true, reachable: false })).toBe("network.relayStateEveryone");
    expect(relayStateKey({ ...base, direct_only: true })).toBe("network.relayStateDirectOnly");
  });

  it("holds every relay option when iroh is off on this machine", async () => {
    answer({ ...base, direct_only: true, serving: false });
    mount();

    for (const option of ["everyone", "cluster", "transfers"] as const) {
      const box = (await screen.findByTestId(`relay-${option}`)) as HTMLInputElement;
      expect(box.disabled).toBe(true);
    }
    expect(screen.getByTestId("relay-state").textContent).toBe("iroh off: this machine serves no relay");
    // Every row says why it is held, not just the first one.
    expect(screen.getAllByText("iroh is off on this machine: it serves no relay of any kind")).toHaveLength(3);
  });

  it("holds a change until Save, then shows what the node answered", async () => {
    answer(base);
    vi.mocked(api.post).mockResolvedValue({ ...base, transfers: false });
    mount();

    const transfers = (await screen.findByTestId("relay-transfers")) as HTMLInputElement;
    expect(transfers.checked).toBe(true);
    expect(screen.queryByTestId("save-bar")).toBeNull();
    fireEvent.click(transfers);
    expect(transfers.checked).toBe(false);
    expect(api.post).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Save relay options" }));

    await waitFor(() =>
      expect(api.post).toHaveBeenCalledWith("/api/ui/network/relay", {
        everyone: false,
        cluster: true,
        transfers: false,
        anonymous: false,
      }),
    );
    await waitFor(() => expect((screen.getByTestId("relay-transfers") as HTMLInputElement).checked).toBe(false));
  });

  it("locks an option the command line fixed", async () => {
    answer({
      ...base,
      everyone: true,
      fixed: { ...base.fixed, everyone: true },
    });
    mount();

    const everyone = (await screen.findByTestId("relay-everyone")) as HTMLInputElement;
    expect(everyone.checked).toBe(true);
    expect(everyone.disabled).toBe(true);
    expect(screen.getByText("Set on the command line for this run")).toBeTruthy();
    expect(screen.getByTestId("relay-state").textContent).toBe("Relaying for any network");
  });

  it("stays out when the node does not answer", async () => {
    vi.mocked(api.get).mockRejectedValue(new Error("offline"));
    const { container } = mount();
    await waitFor(() => expect(api.get).toHaveBeenCalled());
    expect(container.textContent).toBe("");
  });

  it("stays out behind a NAT, where the machine cannot relay for anyone", async () => {
    answer({ ...base, reachable: false, serving: false });
    const { container } = mount();
    await waitFor(() => expect(api.get).toHaveBeenCalled());
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(container.textContent).toBe("");
    expect(screen.queryByTestId("relay-everyone")).toBeNull();
  });

  it("offers the anonymous relay to a visitor only", async () => {
    answer(base);
    vi.mocked(api.post).mockResolvedValue({ ...base, anonymous: true });
    mount("visitor");

    const anonymous = (await screen.findByTestId("relay-anonymous")) as HTMLInputElement;
    fireEvent.click(anonymous);
    fireEvent.click(screen.getByRole("button", { name: "Save relay options" }));
    await waitFor(() =>
      expect(api.post).toHaveBeenCalledWith("/api/ui/network/relay", {
        everyone: false,
        cluster: true,
        transfers: true,
        anonymous: true,
      }),
    );

    cleanup();
    mount("worker");
    await screen.findByTestId("relay-transfers");
    expect(screen.queryByTestId("relay-anonymous")).toBeNull();
  });

  it("tells an admin behind a NAT how many visitors relay anonymously", async () => {
    answer({ ...base, reachable: false, anonymous_relays: 2 });
    mount("admin");
    expect((await screen.findByTestId("relay-visitors")).textContent).toContain("2 visitors");
    expect(screen.queryByTestId("relay-choices")).toBeNull();
  });

  it("offers hosting the public directory and saves the choice", async () => {
    answer(base, directory);
    vi.mocked(api.post).mockResolvedValue({ ...directory, mode: "on", effective: "on", state: "hosting" });
    mount();
    expect((await screen.findByTestId("directory-host-state")).textContent).toBe("Not hosting the public directory");
    const toggle = screen.getByTestId("directory-host-switch") as HTMLInputElement;
    expect(toggle.checked).toBe(false);
    fireEvent.click(toggle);
    expect(toggle.checked).toBe(true);
    expect(api.post).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Save relay options" }));
    await waitFor(() => expect(api.post).toHaveBeenCalledWith("/api/ui/network/directory-host", { mode: "on" }));
    expect(api.post).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.getByTestId("directory-host-state").textContent).toBe("Hosting the public directory"));
  });

  it("puts every choice back on Discard and sends nothing", async () => {
    answer(base, { ...directory, mode: "on", effective: "on", state: "hosting" });
    mount();
    fireEvent.click(await screen.findByTestId("relay-cluster"));
    fireEvent.click(screen.getByTestId("directory-service-records"));
    fireEvent.click(screen.getByTestId("directory-host-switch"));
    expect((screen.getByTestId("directory-service-records") as HTMLInputElement).disabled).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
    expect((screen.getByTestId("relay-cluster") as HTMLInputElement).checked).toBe(true);
    expect((screen.getByTestId("directory-service-records") as HTMLInputElement).checked).toBe(true);
    expect((screen.getByTestId("directory-host-switch") as HTMLInputElement).checked).toBe(true);
    expect(screen.queryByTestId("save-bar")).toBeNull();
    expect(api.post).not.toHaveBeenCalled();
  });

  it("keeps a refused part in the draft and saves the other", async () => {
    answer(base, directory);
    vi.mocked(api.post).mockImplementation((url: string) =>
      url.includes("directory-host") ? Promise.reject(new Error("refused")) : Promise.resolve({ ...base, transfers: false }),
    );
    mount();
    fireEvent.click(await screen.findByTestId("relay-transfers"));
    fireEvent.click(screen.getByTestId("directory-host-switch"));
    fireEvent.click(screen.getByRole("button", { name: "Save relay options" }));
    await waitFor(() => expect(api.post).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.getByRole("button", { name: "Save relay options" })).toBeTruthy());
    expect((screen.getByTestId("directory-host-switch") as HTMLInputElement).checked).toBe(true);
    expect((screen.getByTestId("relay-transfers") as HTMLInputElement).checked).toBe(false);
  });

  it("locks the parts with the reason while the machine cannot host, the switch still free", async () => {
    answer(base, { ...directory, mode: "on", effective: "on", state: "needs_public_admin", public_role: false });
    mount();
    expect((await screen.findByTestId("directory-host-cannot")).textContent).toContain("only an admin of a public network");
    expect((screen.getByTestId("directory-service-records") as HTMLInputElement).disabled).toBe(true);
    expect((screen.getByTestId("directory-host-switch") as HTMLInputElement).disabled).toBe(false);

    cleanup();
    answer(base, { ...directory, mode: "on", effective: "on", state: "unreachable", public_role: true });
    mount();
    expect((await screen.findByTestId("directory-host-cannot")).textContent).toContain("internet does not reach");

    // Off says nothing about why: there is nothing waiting.
    cleanup();
    answer(base, { ...directory, state: "not_hosting", public_role: false });
    mount();
    await screen.findByTestId("directory-host-switch");
    expect(screen.queryByTestId("directory-host-cannot")).toBeNull();
  });

  it("reads an older node's Automatic as on, with nothing to save", async () => {
    answer(base, { ...directory, mode: "auto", effective: "auto", state: "unreachable" });
    mount();
    expect(((await screen.findByTestId("directory-host-switch")) as HTMLInputElement).checked).toBe(true);
    expect(screen.queryByTestId("save-bar")).toBeNull();
  });

  it("keeps each hidden checkbox inside its card, so focusing it scrolls nothing", async () => {
    // Placed higher up the page, a click's focus scrolled a dock window's
    // document off its content and left the window blank.
    answer(base, directory);
    mount();
    await screen.findByTestId("directory-service-records");
    const hidden = [...document.querySelectorAll("input.sr-only")];
    expect(hidden.length).toBeGreaterThan(3);
    for (const input of hidden) expect(input.closest("label")?.className).toMatch(/(^|\s)relative(\s|$)/);
  });

  it("switches one part of hosting off and keeps the others", async () => {
    answer(base, { ...directory, mode: "on", effective: "on", state: "hosting" });
    vi.mocked(api.post).mockResolvedValue({ ...directory, mode: "on", effective: "on", state: "hosting", services: { records: true, hosts: true, pkarr_relay: false } });
    mount();
    const relay = (await screen.findByTestId("directory-service-pkarr_relay")) as HTMLInputElement;
    expect(relay.checked).toBe(true);
    fireEvent.click(relay);
    fireEvent.click(screen.getByRole("button", { name: "Save relay options" }));
    await waitFor(() =>
      expect(api.post).toHaveBeenCalledWith("/api/ui/network/directory-host", { services: { records: true, hosts: true, pkarr_relay: false } }),
    );
    await waitFor(() => expect((screen.getByTestId("directory-service-pkarr_relay") as HTMLInputElement).checked).toBe(false));
  });

  it("shows the directory choice behind a NAT, locked when the command line fixed it", async () => {
    answer({ ...base, reachable: false, serving: false }, { ...directory, mode: "on", effective: "off", fixed: true });
    mount();
    const off = (await screen.findByTestId("directory-host-switch")) as HTMLInputElement;
    expect(off.checked).toBe(false);
    expect(off.disabled).toBe(true);
    expect(screen.queryByTestId("relay-choices")).toBeNull();
  });
});
