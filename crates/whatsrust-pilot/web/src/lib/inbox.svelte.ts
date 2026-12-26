import { needsAttention } from "./format";
import { Resource } from "./resource.svelte";
import type { Chat, Inbox } from "./types";

/** Shared: the chat list, the start page, the failed-send badge and the page title use it. */
export const inbox = new Resource<Inbox>();

/** Every chat of the inbox, once each. */
export function inboxChats(data: Inbox | null): Chat[] {
  return data ? [...data.missed, ...data.groups.flatMap((g) => g.chats), ...data.ai_off] : [];
}

/** Chats that need the owner. Those that came in while the pilot was off always count. */
export function needCount(data: Inbox | null): number {
  return data ? data.missed.length + inboxChats({ ...data, missed: [] }).filter(needsAttention).length : 0;
}
