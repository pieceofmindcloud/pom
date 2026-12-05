// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { LocaleProvider } from "../i18n/provider";

const CODES = ["openai", "anthropic", "xai", "openrouter", "mistral", "cerebras", "groq", "greenference", "modelgo", "meta", "deepseek", "opencode"];

const mocks = vi.hoisted(() => ({ get: vi.fn(), put: vi.fn(), del: vi.fn() }));
vi.mock("../lib/api", async (original) => ({
  ...(await original<typeof import("../lib/api")>()),
  api: { get: mocks.get, put: mocks.put, del: mocks.del },
}));

import { Providers } from "./Providers";
import { ApiError } from "../lib/api";

function listing(over: Record<string, unknown> = {}, fallback: string | null = null, models: string[] = []) {
  return {
    providers: CODES.map((code) => ({
      code,
      name: code.toUpperCase(),
      keys_url: `https://${code}.example/keys`,
      configured: false,
      last4: null,
      needs_reentry: false,
      updated_at: null,
      ...(code === "openai" ? over : {}),
    })),
    fallback_model: fallback,
    models,
  };
}

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <LocaleProvider initialLocale="pt-BR">
        <Providers />
      </LocaleProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("Providers", () => {
  it("shows one card per provider with a key link", async () => {
    mocks.get.mockResolvedValue(listing());
    mount();
    await waitFor(() => expect(screen.getAllByTestId(/^provider-/)).toHaveLength(12));
    const openai = screen.getByTestId("provider-openai");
    expect(within(openai).getByRole("link").getAttribute("href")).toBe("https://openai.example/keys");
    expect(within(openai).getByText("Modelos da OpenAI, leitura das respostas e chamadas ao vivo")).toBeTruthy();
  });

  it("saves the trimmed key and clears the field", async () => {
    mocks.get.mockResolvedValue(listing());
    mocks.put.mockResolvedValue(listing({ configured: true, last4: "9f2c" }));
    mount();
    const openai = await screen.findByTestId("provider-openai");
    const input = within(openai).getByPlaceholderText("Cole sua chave") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "  sk-9f2c \n" } });
    fireEvent.click(within(openai).getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(mocks.put).toHaveBeenCalledWith("/api/ui/providers/openai", { api_key: "sk-9f2c" }));
    await waitFor(() => expect(within(screen.getByTestId("provider-openai")).getByText("•••• 9f2c")).toBeTruthy());
  });

  it("shows the provider's refusal on its card", async () => {
    mocks.get.mockResolvedValue(listing());
    mocks.put.mockRejectedValue(new ApiError(400, "OpenAI refused the key (HTTP 401)"));
    mount();
    const openai = await screen.findByTestId("provider-openai");
    fireEvent.change(within(openai).getByPlaceholderText("Cole sua chave"), { target: { value: "bad" } });
    fireEvent.click(within(openai).getByRole("button", { name: "Salvar" }));
    expect(await within(openai).findByRole("alert")).toBeTruthy();
  });

  it("asks to paste a key again when it no longer opens", async () => {
    mocks.get.mockResolvedValue(listing({ needs_reentry: true }));
    mount();
    const openai = await screen.findByTestId("provider-openai");
    expect(within(openai).getByText("Cole a chave de novo")).toBeTruthy();
  });

  it("removes a key", async () => {
    mocks.get.mockResolvedValue(listing({ configured: true, last4: "9f2c" }));
    mocks.del.mockResolvedValue(listing());
    mount();
    const openai = await screen.findByTestId("provider-openai");
    fireEvent.click(within(openai).getByRole("button", { name: "Remover" }));
    await waitFor(() => expect(mocks.del).toHaveBeenCalledWith("/api/ui/providers/openai"));
  });

  it("picks the fallback model among the provider models", async () => {
    mocks.get.mockResolvedValue(listing({ configured: true, last4: "9f2c" }, null, ["gpt-5@openai"]));
    mocks.put.mockResolvedValue(listing({ configured: true, last4: "9f2c" }, "gpt-5@openai", ["gpt-5@openai"]));
    mount();
    const select = (await screen.findByLabelText("Modelo de fallback")) as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "gpt-5@openai" } });
    await waitFor(() => expect(mocks.put).toHaveBeenCalledWith("/api/ui/providers-fallback", { model: "gpt-5@openai" }));
    fireEvent.change(select, { target: { value: "" } });
    await waitFor(() => expect(mocks.put).toHaveBeenCalledWith("/api/ui/providers-fallback", { model: null }));
  });
});
