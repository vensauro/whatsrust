import { Resource } from "./resource.svelte";
import type { Inbox } from "./types";

/** Shared: the chat list, the audit badge and the digest's project filter use it. */
export const inbox = new Resource<Inbox>();
