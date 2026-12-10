// Plugin inference-engine routes from the panel. Calls use the same node-owned
// chat API key as audio and speech (`chatImage.ts` `withKey`), while the node
// keeps routing, route limits, quota and audit enforcement authoritative.
import { ApiError } from "./api";
import { pickModel } from "./chatAsk";
import { withKey } from "./chatImage";

interface ModelListing {
  data?: Array<{
    id?: unknown;
    x_pom?: { engine?: unknown; engines?: unknown } | null;
  }>;
}

async function explain(response: Response): Promise<never> {
  let message = response.statusText || `HTTP ${response.status}`;
  let body: unknown;
  try {
    body = await response.json();
    const value = body as { error?: { message?: unknown } | string; message?: unknown };
    const detail = typeof value.error === "object" && value.error !== null
      ? value.error.message
      : value.error ?? value.message;
    if (typeof detail === "string" && detail) message = detail;
  } catch {
    // The response was not JSON; keep its status text.
  }
  throw new ApiError(response.status, message, body);
}

/** Model ids currently listed by the network and served by `engineCode`. */
export async function engineModels(engineCode: string): Promise<string[]> {
  const response = await withKey("/v1/models", { method: "GET" });
  if (!response.ok) return explain(response);
  const listing = (await response.json()) as ModelListing;
  return (listing.data ?? [])
    .filter((model) => {
      const engines = model.x_pom?.engines;
      const servesEngine = model.x_pom?.engine === engineCode
        || (Array.isArray(engines) && engines.includes(engineCode));
      return servesEngine && typeof model.id === "string";
    })
    .map((model) => model.id as string);
}

/** Calls one declared route of a plugin inference engine. */
export async function callEngine<T = unknown>(
  engineCode: string,
  path: string,
  body: unknown,
  options: { signal?: AbortSignal } = {},
): Promise<T> {
  const route = path.split("/").map(encodeURIComponent).join("/");
  const url = `/v1/engines/${encodeURIComponent(engineCode)}/${route}`;
  const response = await withKey(url, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
    signal: options.signal,
  });
  if (!response.ok) return explain(response);
  try {
    return (await response.json()) as T;
  } catch {
    throw new ApiError(response.status, "the engine returned an invalid JSON answer");
  }
}

/**
 * One micro-turn of a full-duplex voice call on the model the Chat would use
 * (`plugin(code).llm.turn`, host version 16). The node finds the engine that
 * serves it: a plugin engine's `turn` route, or the llama.cpp pipeline.
 */
export async function llmTurn<T = unknown>(
  body: Record<string, unknown>,
  options: { signal?: AbortSignal } = {},
): Promise<T> {
  const asked = typeof body.model === "string" && body.model ? body.model : undefined;
  const model = await pickModel(asked);
  const response = await withKey("/v1/turn", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ ...body, model }),
    signal: options.signal,
  });
  if (!response.ok) return explain(response);
  try {
    return (await response.json()) as T;
  } catch {
    throw new ApiError(response.status, "the node returned an invalid JSON answer");
  }
}
