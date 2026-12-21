// Auto-approve: the person lets the Chat run what would otherwise ask first.
// Kept per browser, like Calm mode. With it on, a tool that would ask (a
// destructive one, or one that acts after outside text, `lib/toolTrust.ts`)
// runs at once, an ACP agent's permission request is allowed, and a plugin
// event's notice with an `approve` action (Hermes Agent's command approvals)
// is answered with it as it arrives. Notices without that action (an agent's
// `ask_user` question) still wait for the person.

import { useState } from "react";
import { storageKey } from "./brand";

const KEY = storageKey("chat.autoApprove");

/** The notice action a plugin marks as "approve": the one auto-approve picks. */
export const APPROVE_ACTION = "approve";

export function readAutoApprove(): boolean {
  try {
    return window.localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

export function useAutoApprove(): [boolean, (next: boolean) => void] {
  const [on, setOn] = useState(readAutoApprove);
  const change = (next: boolean) => {
    setOn(next);
    try {
      window.localStorage.setItem(KEY, next ? "1" : "0");
    } catch {
      /* the choice lasts for this page only */
    }
  };
  return [on, change];
}

/** Notices the Chat answered by itself, so their card says so instead of asking. */
const autoAnswered = new Map<string, string>();

export function markAutoAnswered(noticeId: string, label: string) {
  autoAnswered.set(noticeId, label);
  if (autoAnswered.size > 500) {
    const first = autoAnswered.keys().next().value;
    if (first !== undefined) autoAnswered.delete(first);
  }
}

export function autoAnsweredLabel(noticeId: string): string | undefined {
  return autoAnswered.get(noticeId);
}
