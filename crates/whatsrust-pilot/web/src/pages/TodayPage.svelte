<script lang="ts" module>
  const opts = $state({ project: "all", days: 1 });
  const SHOWN = 5;
</script>

<script lang="ts">
  import Badge from "../components/Badge.svelte";
  import OpenItems from "../components/OpenItems.svelte";
  import { api } from "../lib/api";
  import { chatHref, chatName, clipText, fmtDate, fmtTime, PERIODS, today } from "../lib/format";
  import { inbox, inboxChats } from "../lib/inbox.svelte";
  import { changed, live, onLive } from "../lib/live.svelte";
  import { Resource } from "../lib/resource.svelte";
  import type { ClientRequest, Digest, Job } from "../lib/types";
  import { attempt } from "../lib/ui.svelte";
  import { showKind } from "./AuditPage.svelte";

  const digest = new Resource<Digest>();
  const url = $derived(`/api/digest?project=${encodeURIComponent(opts.project)}&days=${opts.days}`);
  onLive(() => digest.load(url), () => url);
  const requests = new Resource<{ requests: ClientRequest[] }>();
  onLive(() => requests.load("/api/requests"));
  const jobs = new Resource<{ jobs: Job[] }>();
  onLive(() => jobs.load("/api/jobs"));

  const projects = $derived((inbox.data?.groups ?? []).flatMap((g) => (g.project ? [g.project] : [])));
  const drafts = $derived(inboxChats(inbox.data).filter((c) => c.has_draft));
  const failed = $derived(inbox.data?.failed_sends_24h ?? 0);
  const due = $derived.by(() => {
    void live.now; // the day may change while the page is open
    const day = today();
    return (requests.data?.requests ?? []).filter((r) => r.open && (r.late || (r.due !== null && r.due <= day)));
  });
  const running = $derived((jobs.data?.jobs ?? []).filter((j) => j.status === "running" || j.status === "queued"));
  const broken = $derived((jobs.data?.jobs ?? []).filter((j) => j.status === "failed" && live.now - (j.finished_at ?? j.created_at) < 86_400));
  const ready = $derived(inbox.data && requests.data && jobs.data);
  const errors = $derived([...new Set([inbox.error, requests.error, jobs.error].filter(Boolean))]);

  async function dismissFailed() {
    const id = inbox.data?.last_failed_id;
    await attempt(() => api("/api/failed/dismiss", { id }));
    changed();
  }
</script>

{#snippet rest(n: number, href?: string)}
  {#if n > SHOWN}<li class="muted small">{#if href}<a class="link" {href}>and {n - SHOWN} more</a>{:else}and {n - SHOWN} more{/if}</li>{/if}
{/snippet}

<div class="page">
  <a class="link small back" href="#/">← Chats</a>
  <h2>Today</h2>
  {#each errors as e (e)}<p class="error">{e}</p>{/each}
  {#if failed || drafts.length || due.length || running.length || broken.length}
    <div class="cards">
      {#if failed}
        <section class="box danger">
          <h3>Not sent ({failed})</h3>
          <p>WhatsApp messages failed to send in the last 24 hours.</p>
          <div class="controls">
            <a class="btn" href="#/audit" onclick={() => showKind("send_failed")}>See them</a>
            <button class="btn" onclick={dismissFailed}>Dismiss</button>
          </div>
        </section>
      {/if}
      {#if drafts.length}
        <section class="box">
          <h3>Drafts to approve ({drafts.length})</h3>
          <ul class="plain">
            {#each drafts.slice(0, SHOWN) as c (c.jid)}<li><a class="row" href={chatHref(c.jid)}>{chatName(c)} <span class="time">{fmtTime(c.last_message_at)}</span></a></li>{/each}
            {@render rest(drafts.length)}
          </ul>
        </section>
      {/if}
      {#if due.length}
        <section class="box">
          <h3>Requests due ({due.length})</h3>
          <ul class="plain">
            {#each due.slice(0, SHOWN) as r (r.id)}
              <li><a class="row" href={chatHref(r.jid)}>{clipText(r.text, 70)} <span class={["small", "nowrap", r.late ? "late" : "muted"]}>{r.late ? "late" : "today"}{r.late && r.due ? `, ${fmtDate(r.due)}` : ""}</span></a></li>
            {/each}
            {@render rest(due.length, "#/requests")}
          </ul>
        </section>
      {/if}
      {#if running.length || broken.length}
        <section class="box">
          <h3>Agent jobs</h3>
          <ul class="plain">
            {#each [...broken, ...running].slice(0, SHOWN) as j (j.id)}
              <li><a class="row" href="#/job/{j.id}"><span>{clipText(j.question, 60)}</span> <Badge job={j.status} /></a></li>
            {/each}
            {@render rest(running.length + broken.length, "#/jobs")}
          </ul>
        </section>
      {/if}
    </div>
  {:else if ready}
    <p class="muted">No drafts, due requests or agent jobs are waiting.</p>
  {:else if !errors.length}
    <p class="muted">Loading…</p>
  {/if}

  <h3>Conversations</h3>
  <div class="controls">
    <select aria-label="Project" bind:value={opts.project}>
      <option value="all">All projects</option>
      {#each projects as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
      <option value="unassigned">Unassigned</option>
    </select>
    <select aria-label="Period" bind:value={opts.days}>
      {#each PERIODS as [days, label] (days)}<option value={days}>{label}</option>{/each}
    </select>
    {#if digest.data}<span class="muted">{digest.data.chats.length} active, {digest.data.needs} waiting for an answer</span>{/if}
  </div>
  {#if digest.error}<p class="error">{digest.error}</p>{/if}
  {#if digest.data}
    {#each digest.data.chats as c (c.jid)}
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
  <p class="muted small keys">Keyboard: <kbd>/</kbd> search · <kbd>J</kbd> <kbd>K</kbd> next and previous chat · <kbd>Ctrl</kbd>+<kbd>Enter</kbd> send a reply</p>
</div>

<style>
  .back { display: none; }
  .cards { display: grid; grid-template-columns: repeat(auto-fit, minmax(260px, 1fr)); gap: 12px; margin: 12px 0; }
  .cards h3 { margin-top: 2px; }
  .cards p, .cards ul { margin: 0; }
  .cards ul { gap: 0; }
  .cards .btn:hover { border-color: var(--accent); }
  .danger { border-color: var(--danger); }
  .row { display: flex; justify-content: space-between; align-items: baseline; gap: 10px; padding: 5px 0; }
  .row:hover { color: var(--accent); }
  article { margin: 10px 0; }
  .attention { border-left: 3px solid var(--accent); }
  article .controls { margin: 0 0 6px; }
  .name { font-weight: 600; }
  .name:hover { color: var(--accent); }
  kbd { padding: 0 5px; border: 1px solid var(--line); border-radius: 4px; background: var(--panel); font: inherit; }
  @media (max-width: 900px) { .back { display: block; margin-bottom: 8px; } .keys { display: none; } .row { padding: 9px 0; } }
</style>
