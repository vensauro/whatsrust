<script lang="ts">
  import Requests from "../components/Requests.svelte";
  import { api } from "../lib/api";
  import { changed, onLive } from "../lib/live.svelte";
  import { Resource } from "../lib/resource.svelte";
  import { attempt, confirmed } from "../lib/ui.svelte";
  import type { ClientRequest } from "../lib/types";

  const list = new Resource<{ requests: ClientRequest[]; reminders: { id: number; line: string }[] }>();
  onLive(() => list.load("/api/requests"));

  const all = $derived(list.data?.requests ?? []);
  const late = $derived(all.filter((r) => r.late).length);
  const sections = $derived<[string, ClientRequest[]][]>([
    ["In progress", all.filter((r) => r.status === "doing")],
    ["To do", all.filter((r) => r.status === "open")],
    ["Closed in the last 30 days", all.filter((r) => !r.open)],
  ]);

  async function cancel(id: number, line: string) {
    if (!(await confirmed({ title: "Cancel this reminder?", quote: line, ok: "Cancel reminder", cancel: "Keep it", danger: true }))) return;
    await attempt(() => api("/api/reminder/cancel", { id }));
    changed();
  }
</script>

<div class="page">
  <h2>Requests</h2>
  <p class="muted">
    What people asked you for, found in the conversations. Correct it here, or tell the pilot on WhatsApp.
    {#if late}<span class="late">{late} late.</span>{/if}
  </p>
  {#if list.error}<p class="error">{list.error}</p>{/if}
  {#if list.data}
    {#if !all.length}<p class="muted">Nothing yet. Requests show up as conversations are summarized.</p>{/if}
    {#each sections as [title, items] (title)}
      {#if items.length}
        <h3>{title} ({items.length})</h3>
        <Requests {items} showChat />
      {/if}
    {/each}
    <h3>Reminders</h3>
    {#if list.data.reminders.length}
      <ul class="plain">
        {#each list.data.reminders as r (r.id)}
          <li class="box reminder"><span>⏰ {r.line}</span> <button class="btn" onclick={() => cancel(r.id, r.line)}>Cancel</button></li>
        {/each}
      </ul>
    {:else}
      <p class="muted small">None. Write in your own chat: “remind me tomorrow at 10 to call Ana”.</p>
    {/if}
  {:else if !list.error}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  .reminder { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
</style>
