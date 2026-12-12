// @vitest-environment jsdom
/**
 * Audio models outside the Deploy screen: the Dashboard's audio map (which
 * machines serve each one, with the machine meters), Undeploy behind a
 * confirmation and the Models screen's Audio tab (the network's whisper files).
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AudioDeployStudio, AudioUndeployButton, AudioModelTable, audioCatalogOf, type AudioDeployment } from "./AudioDeployStudio";
import { AudioPipelineMap } from "./AudioPipelineMap";
import { LocaleProvider } from "../i18n/provider";
import { ToastProvider } from "../lib/toast";

const deployment: AudioDeployment = {
  deploy_id: "aud-1",
  name: "ggml-base",
  file: "ggml-base.bin",
  recorded: true,
  serving: true,
  replicas: [
    { node_id: "a", hostname: "atena", status: "ready", in_flight: 2 },
    { node_id: "b", hostname: "zeus", status: "loading", in_flight: null },
  ],
};

const whisper = { size: "base", multilingual: true };

function reply(body: unknown) {
  return { ok: true, status: 200, headers: new Headers({ "content-type": "application/json" }), json: async () => body, text: async () => JSON.stringify(body) };
}

function stubApi(routes: Record<string, unknown>) {
  const calls: Array<{ url: string; method: string; body?: string }> = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      calls.push({ url, method: init?.method ?? "GET", body: init?.body as string | undefined });
      const key = Object.keys(routes).find((path) => url.includes(path));
      return reply(key ? routes[key] : {});
    }),
  );
  return calls;
}

function mount(node: React.ReactNode) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <LocaleProvider initialLocale="en">
        <ToastProvider>{node}</ToastProvider>
      </LocaleProvider>
    </QueryClientProvider>,
  );
}

describe("AudioPipelineMap", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  const models = [
    { id: "qwen", label: "qwen" },
    { id: "audio:aud-1", label: "ggml-base", kind: "audio" as const },
  ];

  it("draws a machine card per replica with its state, device, calls in flight and meters", () => {
    mount(<AudioPipelineMap deployment={{ ...deployment, replicas: [{ ...deployment.replicas[0], device: "gpu:1" }, deployment.replicas[1]] }} models={models} onModelChange={() => {}} />);
    const card = screen.getByTestId("audio-replica-a");
    expect(card.textContent).toContain("atena");
    expect(card.textContent).toContain("ready");
    expect(card.textContent).toContain("GPU 1");
    expect(card.textContent).toContain("2 in flight");
    expect(card.textContent).toContain("VRAM");
    expect(screen.getByTestId("audio-replica-b").textContent).toContain("loading");
    expect(screen.getByText("1 of 2 machines ready")).toBeTruthy();
  });

  it("lists the model in the same bar as the others and switches from it", () => {
    const picked: string[] = [];
    mount(<AudioPipelineMap deployment={deployment} models={models} onModelChange={(id) => picked.push(id)} />);
    expect(screen.getByRole("button", { name: /ggml-base/ }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: /qwen/ }));
    expect(picked).toEqual(["qwen"]);
  });
});

describe("AudioUndeployButton", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("undeploys only after the confirmation", async () => {
    const calls = stubApi({ "/api/ui/audio-undeploy": {} });
    mount(<AudioUndeployButton deployment={deployment} />);
    fireEvent.click(screen.getByRole("button", { name: "Undeploy" }));
    expect(calls.some((c) => c.url.includes("/api/ui/audio-undeploy"))).toBe(false);
    expect(screen.getByText(/atena, zeus/)).toBeTruthy();
    const buttons = screen.getAllByRole("button", { name: "Undeploy" });
    fireEvent.click(buttons[buttons.length - 1]);
    await waitFor(() => {
      const post = calls.find((c) => c.url.includes("/api/ui/audio-undeploy"));
      expect(post?.method).toBe("POST");
      expect(JSON.parse(post!.body!)).toEqual({ deploy_id: "aud-1" });
    });
  });
});

describe("AudioModelTable", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("joins the same file on several machines into one row", () => {
    const file = { path: "/m/ggml-base.bin", name: "ggml-base.bin", size_bytes: 147_000_000, whisper };
    const rows = audioCatalogOf([
      { node_id: "a", hostname: "atena", audio_files: [file], service_status: "ready" },
      { node_id: "b", hostname: "zeus", audio_files: [{ ...file, path: "/other/ggml-base.bin" }], service_status: null },
    ]);
    expect(rows).toHaveLength(1);
    expect(rows[0].machines).toEqual(["atena", "zeus"]);
  });

  it("lists the network's whisper files for an admin", async () => {
    stubApi({
      "/api/ui/audio-machines": {
        machines: [
          {
            node_id: "a",
            hostname: "atena",
            service_status: "ready",
            audio_files: [{ path: "/m/ggml-base.en.bin", name: "ggml-base.en.bin", size_bytes: 1, whisper: { size: "base", multilingual: false } }],
          },
        ],
      },
    });
    mount(<AudioModelTable isAdmin />);
    const table = await screen.findByTestId("audio-models");
    expect(table.textContent).toContain("ggml-base.en.bin");
    expect(table.textContent).toContain("English only");
    expect(table.textContent).toContain("atena");
  });

  it("reads this machine's files for anyone else, and says when there are none", async () => {
    const calls = stubApi({ "/api/ui/audio/files": { audio_files: [], service_status: null } });
    mount(<AudioModelTable isAdmin={false} />);
    expect(await screen.findByText("No audio models")).toBeTruthy();
    expect(calls.every((c) => !c.url.includes("/api/ui/audio-machines"))).toBe(true);
  });
});

describe("AudioDeployStudio devices", () => {
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("sends the GPU or the CPU chosen for a machine and leaves Automatic out", async () => {
    const file = { path: "/m/ggml-base.bin", name: "ggml-base.bin", size_bytes: 10, whisper };
    const calls = stubApi({
      "/api/ui/audio-machines": {
        machines: [
          {
            node_id: "a",
            hostname: "atena",
            audio_files: [file],
            service_status: "ready",
            gpus: [
              { index: 0, vendor: "nvidia", name: "RTX A", vram_total_mb: 16000 },
              { index: 1, vendor: "nvidia", name: "RTX B", vram_total_mb: 16000 },
            ],
          },
          { node_id: "b", hostname: "zeus", audio_files: [file], service_status: "ready" },
        ],
      },
      "/api/ui/audio-deploy": { deploy_id: "aud-1", failed: [] },
    });
    mount(<AudioDeployStudio modeBar={null} />);
    const fileSelect = await screen.findByRole("combobox", { name: /whisper model file/i });
    fireEvent.change(fileSelect, { target: { value: "ggml-base.bin:10" } });
    const device = await screen.findByRole("combobox", { name: "Device for atena" });
    expect(screen.getByRole("option", { name: /GPU 1 · RTX B/ })).toBeTruthy();
    fireEvent.change(device, { target: { value: "gpu:1" } });
    // A machine of an older node offers Automatic and CPU only.
    fireEvent.change(screen.getByRole("combobox", { name: "Device for zeus" }), { target: { value: "cpu" } });
    fireEvent.click(screen.getByRole("button", { name: "Deploy" }));
    await waitFor(() => expect(calls.some((c) => c.url.includes("/api/ui/audio-deploy"))).toBe(true));
    const body = JSON.parse(calls.find((c) => c.url.includes("/api/ui/audio-deploy"))!.body!);
    expect(body.devices).toEqual({ a: "gpu:1", b: "cpu" });
  });
});
