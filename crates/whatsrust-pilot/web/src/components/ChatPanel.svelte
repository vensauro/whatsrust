<script lang="ts" module>
  type Tab = "summary" | "requests" | "agent";
  // Stays on the same tab from chat to chat.
  const panel = $state<{ tab: Tab }>({ tab: "summary" });
</script>

<script lang="ts">
  import { api } from "../lib/api";
  import type { ChatStore } from "../lib/chat.svelte";
  import { chatName, clipText, fmtTime, PERIODS } from "../lib/format";
  import { changed } from "../lib/live.svelte";
  import { ask, attempt } from "../lib/ui.svelte";
  import type { ChatData } from "../lib/types";
  import AskBox from "./AskBox.svelte";
  import Badge from "./Badge.svelte";
  import OpenItems from "./OpenItems.svelte";
  import Requests from "./Requests.svelte";

  let { store, data, triaging, update }: {
    store: ChatStore;
    data: ChatData;
    /** The summary is being updated. */
    triaging: boolean;
    update: () => unknown;
  } = $props();

  const recap = $derived(store.recap);
  const tabs = $derived<[Tab, string][]>([
    ["summary", "Summary"],
    ["requests", data.requests.length ? `Requests (${data.requests.length})` : "Requests"],
    ["agent", "Agent"],
  ]);

  async function addRequest() {
    const v = await ask({
      title: "Add a request",
      fields: [{ name: "text", label: `What did ${chatName(data.chat)} ask for?`, type: "textarea", required: true }],
      ok: "Add",
    });
    if (!v) return;
    await attempt(() => api("/api/request/add", { jid: store.jid, text: v.text }));
    changed();
  }
</script>

{#if data.chat.ai_off}
  <p class="muted">AI is off for this chat: no summaries, digest, drafts or agents.</p>
{:else}
  <div class="tabs" role="tablist">
    {#each tabs as [id, label] (id)}
      <button role="tab" aria-selected={panel.tab === id} onclick={() => (panel.tab = id)}>{label}</button>
    {/each}
  </div>

  {#if panel.tab === "summary"}
    {#if data.summary}
      {const s = $derived(data.summary)}
      <Badge intent={data.chat.intent} />
      <p class="prose">{s.text}</p>
      <h3>Open items</h3>
      {#if s.open_items.length}<OpenItems items={s.open_items} />{:else}<p class="muted small">No open items.</p>{/if}
      <p class="muted small" title="Version {s.versions}, {s.full ? 'written from scratch' : 'updated from the one before'}, by {s.model}">
        Covers messages up to {fmtTime(s.last_message_ts)}
      </p>
    {:else}
      <p class="muted">Not summarized yet.</p>
      <button class="btn" disabled={triaging} onclick={update}>{triaging ? "Summarizing…" : "Summarize now"}</button>
    {/if}
    <h3>Summarize a period</h3>
    <div class="controls">
      <select aria-label="Period" bind:value={recap.days}>
        {#each PERIODS as [days, label] (days)}<option value={days}>{label}</option>{/each}
      </select>
      <button class="btn" disabled={recap.busy} onclick={() => store.runRecap()}>{recap.busy ? "Summarizing…" : "Summarize"}</button>
    </div>
    {#if recap.error}
      <p class="error small">{recap.error}</p>
    {:else if recap.data}
      {const r = $derived(recap.data)}
      <p class="prose">{r.text}</p>
      {#if r.open_items.length}<OpenItems items={r.open_items} />{/if}
      <p class="muted small">
        {r.total} message(s) since {fmtTime(r.since)}{r.messages < r.total ? ` · newest ${r.messages} used` : ""} · not saved
        <button class="link small" onclick={() => (recap.data = null)}>clear</button>
      </p>
    {/if}
  {:else if panel.tab === "requests"}
    {#if data.requests.length}<Requests items={data.requests} />{:else}<p class="muted">No open requests.</p>{/if}
    <button class="btn" onclick={addRequest}>+ Add request</button>
  {:else}
    {#if data.agent}
      <p class="muted small">
        {data.agent} reads {data.chat.project_id} (read-only) and answers; the answer becomes this chat's draft.
      </p>
      <AskBox
        key="chat:{store.jid}"
        target={{ jid: store.jid, project: data.chat.project_id }}
        placeholder="Question, e.g. does the app support exporting to PDF?"
        fix={data.fix}
      />
    {:else}
      <p class="muted">This chat's project has no agent.</p>
    {/if}
    {#if data.jobs.length}
      <h3>Jobs from this chat</h3>
      <ul class="plain">
        {#each data.jobs as j (j.id)}
          <li><Badge job={j.status} /> <a href="#/job/{j.id}">#{j.id} {clipText(j.question, 50)}</a></li>
        {/each}
      </ul>
    {/if}
  {/if}
{/if}

<style>
  .tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--line); margin: 0 -16px 14px; padding: 0 12px; position: sticky; top: 0; background: var(--panel); }
  .tabs button {
    border: 0; border-bottom: 2px solid transparent; background: none; color: var(--muted);
    font: inherit; padding: 11px 8px; cursor: pointer; white-space: nowrap;
  }
  .tabs button:hover { color: var(--text); }
  .tabs [aria-selected="true"] { color: var(--text); font-weight: 600; border-bottom-color: var(--accent); }
</style>
