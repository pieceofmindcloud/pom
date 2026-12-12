// Audio in the Chat: an attached audio file goes to the node's
// `POST /api/ui/chat/transcribe`, which runs it on an audio deployment of the
// network (the Whisper plugin) and answers the transcript. The conversation
// keeps only the text, as an attachment the LLM reads.
import { ApiError } from "./api";
import { withKey } from "./chatImage";

/** The formats the Whisper runtime decodes itself (WAV, MP3, FLAC, Ogg Vorbis). */
const AUDIO_EXTENSIONS = ["wav", "mp3", "flac", "ogg", "oga"];
const AUDIO_TYPES = ["audio/wav", "audio/x-wav", "audio/wave", "audio/mpeg", "audio/mp3", "audio/flac", "audio/x-flac", "audio/ogg"];
/** The node's limit for one audio file. */
export const MAX_AUDIO_BYTES = 25 * 1024 * 1024;

export function isAudioFile(file: { name: string; type: string }): boolean {
  const ext = file.name.split(".").pop()?.toLowerCase() ?? "";
  return AUDIO_TYPES.includes(file.type) || AUDIO_EXTENSIONS.includes(ext);
}

export interface Transcript {
  text: string;
  language: string;
  duration: number;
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

/** The ready audio models of the network. */
export async function audioModels(): Promise<string[]> {
  const response = await withKey("/api/ui/chat/audio-models", { method: "GET" });
  if (!response.ok) return explain(response);
  return ((await response.json()) as { models: string[] }).models;
}

/** Transcribes `file` on `model`; `language` empty lets Whisper detect it. */
export async function transcribe(file: Blob, model: string, language = ""): Promise<Transcript> {
  const query = new URLSearchParams({ model });
  if (language) query.set("language", language);
  const response = await withKey(`/api/ui/chat/transcribe?${query}`, {
    method: "POST",
    headers: { "Content-Type": file.type || "application/octet-stream" },
    body: file,
  });
  if (!response.ok) return explain(response);
  return (await response.json()) as Transcript;
}
