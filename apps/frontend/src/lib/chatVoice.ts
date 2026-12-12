/**
 * The spoken parts of a Chat reply. The voice assistant asks the model to
 * mark what it says aloud between `[voice]` and `[/voice]`; the Chat draws
 * those parts as a "Voice" block beside the thinking and the tool calls, not
 * as text with the tags. While a reply streams, an open part and a tag still
 * being written are hidden too.
 */

const BLOCK = /\[voice\]([\s\S]*?)(?:\[\/voice\]|$)/gi;
/** A tag cut by the stream: `[`, `[vo`, `[/voi`... at the very end. */
const PARTIAL_TAG = /\[\/?(?:v(?:o(?:i(?:c(?:e)?)?)?)?)?$/i;

export interface VoiceSplit {
  /** The reply without its spoken parts. */
  text: string;
  /** The spoken parts, in order. */
  voice: string[];
}

export function splitVoice(reply: string): VoiceSplit {
  if (!/\[\/?v?$|\[\/?v/i.test(reply)) return { text: reply, voice: [] };
  const content = reply.replace(PARTIAL_TAG, "");
  const voice = [...content.matchAll(BLOCK)].map((match) => match[1].trim()).filter(Boolean);
  const text = content
    .replace(BLOCK, "")
    .replace(/\[\/voice\]/gi, "")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  return { text, voice };
}
