<script lang="ts" module>
  const opts = $state({ project: "all", days: 1 });
</script>

<script lang="ts">
  import Badge from "../components/Badge.svelte";
  import OpenItems from "../components/OpenItems.svelte";
  import { chatHref, chatName, fmtTime, PERIODS } from "../lib/format";
  import { inbox } from "../lib/inbox.svelte";
  import { onLive } from "../lib/live.svelte";
  import { Resource } from "../lib/resource.svelte";
  import type { Digest } from "../lib/types";

  const digest = new Resource<Digest>();
  const url = $derived(`/api/digest?project=${encodeURIComponent(opts.project)}&days=${opts.days}`);
  onLive(() => digest.load(url), () => url);

  const projects = $derived((inbox.data?.groups ?? []).flatMap((g) => (g.project ? [g.project] : [])));
</script>

<div class="page">
  <h2>Digest</h2>
  <div class="controls">
    <select aria-label="Project" bind:value={opts.project}>
      <option value="all">All projects</option>
      {#each projects as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
      <option value="unassigned">Unassigned</option>
    </select>
    <select aria-label="Period" bind:value={opts.days}>
      {#each PERIODS as [days, label] (days)}<option value={days}>{label}</option>{/each}
    </select>
  </div>
  {#if digest.error}<p class="error">{digest.error}</p>{/if}
  {#if digest.data}
    {const d = $derived(digest.data)}
    <p class="muted">
      {d.chats.length} chat(s) active · {d.needs} need you. Built from the saved summaries; use Re-triage in a chat to refresh one.
    </p>
    {#each d.chats as c (c.jid)}
      <article class={["box", { attention: c.attention }]}>
        <div class="controls">
          <a class="name" href={chatHref(c.jid)}>{c.is_group ? "👥 " : ""}{chatName(c)}</a>
          {#if c.project}<span class="badge">{c.project.name}</span>{/if}
          <Badge intent={c.intent} />
          <span class="muted small">{fmtTime(c.last_message_at)}</span>
        </div>
        {#if c.summary}<p class="prose">{c.summary}</p>{:else}<p class="muted small">Not summarized yet.</p>{/if}
        {#if c.open_items.length}<OpenItems items={c.open_items} />{/if}
      </article>
    {:else}
      <p class="muted">Nothing in that period.</p>
    {/each}
  {:else if !digest.error}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  article { margin: 10px 0; }
  .attention { border-left: 3px solid var(--accent); }
  article .controls { margin: 0 0 6px; }
  .name { font-weight: 600; }
  .name:hover { color: var(--accent); }
</style>
