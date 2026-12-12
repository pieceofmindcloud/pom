// Text to speech from the panel: `POST /api/ui/chat/speak` runs the text on a
// machine of the network that offers the voice (the TTS plugin) and answers
// WAV; `GET /api/ui/chat/voices` lists the voices. Both with this node's chat
// key, like the audio routes (`chatAudio.ts`). Host SDK 13 hands them to
// plugins as `plugin(code).speech` (the voice assistant).
import { ApiError } from "./api";
import { withKey } from "./chatImage";

export interface Voice {
  /** `<engine>:<name>`, what `speak` takes. */
  id: string;
  engine: string;
  name: string;
  /** BCP 47, `pt-BR`. */
  lang: string;
  gender: string;
  /** The hostnames of the machines that offer it. */
  machines: string[];
}

async function explain(response: Response): Promise<never> {
  let message = response.statusText;
  try {
    const body = (await response.json()) as { error?: string };
    if (body.error) message = body.error;
  } catch {
    // not JSON
  }
  throw new ApiError(response.status, message);
}

/** The voices the network offers now. */
export async function speechVoices(): Promise<Voice[]> {
  const response = await withKey("/api/ui/chat/voices", { method: "GET" });
  if (!response.ok) return explain(response);
  return ((await response.json()) as { voices: Voice[] }).voices;
}

/** Speaks `text` with `voice`: a WAV blob. */
export async function speakText(text: string, options: { voice: string; speed?: number; signal?: AbortSignal }): Promise<Blob> {
  const response = await withKey("/api/ui/chat/speak", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ text, voice: options.voice, speed: options.speed ?? 1 }),
    signal: options.signal,
  });
  if (!response.ok) return explain(response);
  return response.blob();
}
