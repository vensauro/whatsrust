import { SvelteMap } from "svelte/reactivity";
import { api, errorText } from "./api";
import { attempt } from "./ui.svelte";
import type { ChatData, Message, Recap } from "./types";

const PAGE = 100;
const MAX_PAGE = 500; // the server's limit

/**
 * Join a fresh newest page with the messages already loaded. `kept`: older ones stayed. With nothing
 * in common there may be a gap between the two, so only the fresh page is kept.
 */
export function mergeNewest(old: Message[], fresh: Message[]): { messages: Message[]; kept: boolean } {
  const ids = new Set(fresh.map((m) => m.id));
  if (!old.some((m) => ids.has(m.id))) return { messages: fresh, kept: false };
  const older = old.filter((m) => !ids.has(m.id) && m.ts <= fresh[0].ts);
  return { messages: [...older, ...fresh], kept: older.length > 0 };
}

/** One open chat. */
export class ChatStore {
  data = $state.raw<ChatData | null>(null);
  messages = $state.raw<Message[]>([]);
  hasOlder = $state(false);
  loadingOlder = $state(false);
  error = $state<string | null>(null);
  recap = $state<{ days: number; busy: boolean; data: Recap | null; error: string | null }>({
    days: 3,
    busy: false,
    data: null,
    error: null,
  });
  readonly jid: string;
  #seq = 0;

  constructor(jid: string) {
    this.jid = jid;
  }

  #url(limit: number, before?: number): string {
    const page = before === undefined ? "" : `&before=${before}`;
    return `/api/chat?jid=${encodeURIComponent(this.jid)}&limit=${limit}${page}`;
  }

  async refresh(): Promise<void> {
    const seq = ++this.#seq;
    // Ask for as many as are on screen, so edits and transcripts of older ones show up too.
    const limit = Math.min(MAX_PAGE, Math.max(PAGE, this.messages.length));
    try {
      const data = await api<ChatData>(this.#url(limit));
      if (seq !== this.#seq) return;
      const { messages, kept } = mergeNewest(this.messages, data.messages);
      if (!kept) this.hasOlder = data.messages.length === limit;
      this.messages = messages;
      this.data = data;
      this.error = null;
    } catch (e) {
      if (seq === this.#seq) this.error = errorText(e);
    }
  }

  async loadOlder(): Promise<void> {
    const first = this.messages[0];
    if (!first || this.loadingOlder) return;
    this.loadingOlder = true;
    await attempt(async () => {
      // `before` is exclusive: +1 so others from the same second are not skipped.
      const data = await api<ChatData>(this.#url(PAGE, first.ts + 1));
      if (this.messages[0]?.id !== first.id) return;
      const ids = new Set(this.messages.map((m) => m.id));
      const older = data.messages.filter((m) => !ids.has(m.id));
      this.messages = [...older, ...this.messages];
      this.hasOlder = older.length > 0 && data.messages.length === PAGE;
    }, "Could not load older messages: ");
    this.loadingOlder = false;
  }

  async runRecap(): Promise<void> {
    this.recap.busy = true;
    this.recap.error = null;
    try {
      this.recap.data = await api<Recap>("/api/chat/recap", { jid: this.jid, days: this.recap.days });
    } catch (e) {
      this.recap.error = errorText(e);
    } finally {
      this.recap.busy = false;
    }
  }
}

/** What the reply box had before it was replaced; `restore`: the draft that was discarded. */
export interface Replaced { label: string; text: string; dirty: boolean; draftId: number | null; restore?: number }

/** What is being written to one chat. It survives refreshes and visits to other pages. */
export class Compose {
  text = $state("");
  /** The owner typed something; until then the box shows the pending draft. */
  dirty = $state(false);
  /** The draft the typed text started from. */
  draftId = $state<number | null>(null);
  instruction = $state("");
  /** To bring back what an action took away. Kept until used or until something is sent. */
  undo = $state.raw<Replaced | null>(null);
  busy = $state<"" | "Sending…" | "Drafting…">("");

  type(text: string, draftId: number | null) {
    if (!this.dirty) this.draftId = draftId;
    this.text = text;
    // An emptied box with no draft behind it is a fresh start.
    this.dirty = text !== "" || this.draftId !== null;
  }

  reset() {
    this.text = "";
    this.dirty = false;
    this.draftId = null;
  }
}

const composes = new Map<string, Compose>();

export function composeFor(jid: string): Compose {
  let c = composes.get(jid);
  if (!c) composes.set(jid, (c = new Compose()));
  return c;
}

/** Questions being typed for the agents, by box. */
export const asks = new SvelteMap<string, string>();

// Audios sent for transcription: message id -> the transcript shown at that time.
const transcribing = new SvelteMap<string, string | null>();

export function isTranscribing(m: Message): boolean {
  return transcribing.has(m.id) && transcribing.get(m.id) === m.transcript;
}

export async function transcribe(m: Message) {
  transcribing.set(m.id, m.transcript);
  // Busy until the transcript changes; give up after a minute (e.g. the same text came back).
  setTimeout(() => transcribing.delete(m.id), 60_000);
  const ok = await attempt(() => api("/api/message/transcribe", { id: m.id }), "Transcription failed: ");
  if (!ok) transcribing.delete(m.id);
}
