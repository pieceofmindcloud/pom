// Which tab of this browser listens to the microphone (plugin host SDK
// version 12, `plugin(code).voice.leader`). Two tabs of the panel listening at
// once would both hear the wake word and answer twice, so one leads: the tab
// the person focused last. A tab claims on focus; the others hear the claim
// on a `BroadcastChannel` and step down. A new tab asks who leads and takes
// over when nobody answers; a leader that closes hands over to a visible tab.
// Without `BroadcastChannel` every tab leads.
type Listener = (leading: boolean) => void;
type Message = { type: "claim" | "who" | "left"; id: string };

const CHANNEL = "pom-voice-leader";
/** How long a new tab waits for a leader to answer before it leads. */
export const ANSWER_WAIT_MS = 300;

const listeners = new Set<Listener>();
const id = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
let leading = false;
let someoneLeads = false;
let channel: BroadcastChannel | null = null;
let started = false;

function set(next: boolean) {
  if (next === leading) return;
  leading = next;
  listeners.forEach((listener) => listener(leading));
}

function post(type: Message["type"]) {
  channel?.postMessage({ type, id } satisfies Message);
}

function claim() {
  set(true);
  post("claim");
}

function onMessage(event: MessageEvent) {
  const data = event.data as Partial<Message> | null;
  if (!data || data.id === id) return;
  if (data.type === "claim") {
    someoneLeads = true;
    set(false);
  } else if (data.type === "who" && leading) {
    post("claim");
  } else if (data.type === "left") {
    someoneLeads = false;
    if (document.visibilityState === "visible") claim();
  }
}

function start() {
  if (started || typeof window === "undefined") return;
  started = true;
  if (typeof BroadcastChannel === "undefined") {
    set(true);
    return;
  }
  channel = new BroadcastChannel(CHANNEL);
  channel.onmessage = onMessage;
  window.addEventListener("focus", claim);
  window.addEventListener("pagehide", () => {
    if (leading) post("left");
  });
  if (document.hasFocus()) {
    claim();
    return;
  }
  post("who");
  setTimeout(() => {
    if (!someoneLeads && !leading) claim();
  }, ANSWER_WAIT_MS);
}

/** Whether this tab listens now; `onChange` hears it change. */
export function voiceLeader(onChange?: Listener): { leading: boolean; unsubscribe: () => void } {
  start();
  if (onChange) listeners.add(onChange);
  return {
    leading,
    unsubscribe: () => {
      if (onChange) listeners.delete(onChange);
    },
  };
}

/** For tests only. */
export function resetVoiceLeaderForTest() {
  channel?.close();
  channel = null;
  started = false;
  leading = false;
  someoneLeads = false;
  listeners.clear();
  window.removeEventListener("focus", claim);
}
