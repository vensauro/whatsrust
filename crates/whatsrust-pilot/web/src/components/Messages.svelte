<script lang="ts">
  import { tick } from "svelte";
  import { isTranscribing, transcribe, type ChatStore } from "../lib/chat.svelte";
  import { fmtClock, fmtDay } from "../lib/format";
  import { toast } from "../lib/ui.svelte";

  let { store }: { store: ChatStore } = $props();

  let box: HTMLDivElement;
  // Follow new messages only while the owner is at the bottom.
  let atBottom = true;

  function onscroll() {
    atBottom = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
  }

  function follow() {
    if (atBottom) box.scrollTop = box.scrollHeight;
  }

  $effect(() => {
    void store.messages;
    follow();
  });

  // The box shrinks when the reply area below it grows.
  $effect(() => {
    const observer = new ResizeObserver(follow);
    observer.observe(box);
    return () => observer.disconnect();
  });

  async function older() {
    const height = box.scrollHeight;
    const top = box.scrollTop;
    atBottom = false;
    await store.loadOlder();
    await tick();
    box.scrollTop = top + box.scrollHeight - height;
  }

  async function copyId(id: string) {
    try {
      await navigator.clipboard.writeText(id);
      toast("Message ID copied");
    } catch {
      toast(`Message ID: ${id}`);
    }
  }
</script>

<div class="messages" bind:this={box} {onscroll}>
  {#if store.hasOlder}
    <button class="link small older" disabled={store.loadingOlder} onclick={older}>
      {store.loadingOlder ? "Loading…" : "Load older messages"}
    </button>
  {/if}
  {#each store.messages as m, i (m.id)}
    {const day = $derived(fmtDay(m.ts))}
    {#if i === 0 || day !== fmtDay(store.messages[i - 1].ts)}<div class="day">{day}</div>{/if}
    <div class={["msg", { me: m.from_me, revoked: m.revoked }]}>
      <div class="meta">
        <span class="sender">{m.sender}</span>
        <button class="time" title="Message ID: {m.id} (click to copy)" onclick={() => copyId(m.id)}>{fmtClock(m.ts)}</button>
      </div>
      <div class="text">{m.revoked ? "deleted" : m.text || `[${m.kind}]`}</div>
      {#if m.transcript && !m.revoked}<div class="transcript" title={m.kind === "video" ? "What the video shows" : "Transcript"}>{m.transcript}</div>{/if}
      {#if m.kind === "audio" && !m.revoked}
        <button class={["btn small", { quiet: m.transcript }]} disabled={isTranscribing(m)} onclick={() => transcribe(m)}>
          {isTranscribing(m) ? "Transcribing…" : m.transcript ? "Re-transcribe" : "Transcribe"}
        </button>
      {/if}
      {#if m.edited && !m.revoked}<div class="muted small">edited</div>{/if}
    </div>
  {/each}
</div>

<style>
  .messages { flex: 1; min-height: 0; overflow: auto; padding: 16px; display: flex; flex-direction: column; gap: 6px; }
  .day { align-self: center; margin: 8px 0 2px; padding: 1px 10px; border-radius: 8px; background: var(--line); color: var(--muted); font-size: 11px; }
  .older { align-self: center; margin-bottom: 8px; }
  .msg {
    max-width: min(72%, 640px); padding: 6px 10px; border-radius: 10px; background: var(--panel);
    border: 1px solid var(--line); align-self: flex-start;
  }
  .me { background: var(--me); align-self: flex-end; border-color: transparent; }
  .meta { display: flex; gap: 8px; font-size: 11px; }
  .sender { font-weight: 600; color: var(--accent); }
  .me .sender { color: var(--muted); }
  .time { border: 0; padding: 0; background: none; font: inherit; cursor: copy; }
  .text, .transcript { white-space: pre-wrap; overflow-wrap: anywhere; }
  .revoked .text { font-style: italic; color: var(--muted); }
  .transcript { margin-top: 4px; padding-left: 8px; border-left: 2px solid var(--accent); font-style: italic; }
  .msg .btn { margin-top: 4px; padding: 2px 8px; }
  .quiet:not(:hover) { opacity: .6; }
  @media (max-width: 900px) { .msg { max-width: 90%; } }
</style>
