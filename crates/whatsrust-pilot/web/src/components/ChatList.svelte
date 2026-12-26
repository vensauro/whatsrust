<script lang="ts" module>
  // Kept while visiting other pages.
  const filters = $state({ search: "", attention: false });
  const collapsed = $state<Record<string, boolean>>(
    Object.fromEntries((JSON.parse(localStorage.getItem("collapsed") || "[]") as string[]).map((k) => [k, true])),
  );
</script>

<script lang="ts">
  import { chatHref, chatName, fmtTime, needsAttention } from "../lib/format";
  import { inbox } from "../lib/inbox.svelte";
  import type { Chat } from "../lib/types";
  import Badge from "./Badge.svelte";

  let { current }: { current: string | null } = $props();

  interface Group { key: string; title: string; hint?: string; warn?: boolean; note?: string; always?: boolean; chats: Chat[] }

  const query = $derived(filters.search.trim().toLowerCase());

  const groups = $derived.by(() => {
    const data = inbox.data;
    if (!data) return [];
    const all: Group[] = [];
    if (data.missed.length)
      all.push({
        key: "__missed", title: "Waiting, not summarized", warn: true, always: true, chats: data.missed,
        hint: "Came in while the pilot was off, too old to be summarized by itself. Open a chat and press Re-triage.",
      });
    for (const g of data.groups)
      all.push(
        g.project
          ? { key: g.project.id, title: g.project.name, note: g.project.configured ? "" : "(not in config)", chats: g.chats }
          : { key: "__unassigned", title: "Unassigned", warn: true, chats: g.chats },
      );
    if (data.ai_off.length)
      all.push({
        key: "__ai_off", title: "AI off", chats: data.ai_off,
        hint: "No summaries, digest, drafts or agents for these chats.",
      });
    return all
      .map((g) => ({ ...g, chats: g.chats.filter((c) => matches(c, g)) }))
      .filter((g) => g.chats.length || (!query && !filters.attention));
  });

  function matches(c: Chat, g: Group): boolean {
    if (filters.attention && !g.always && !needsAttention(c)) return false;
    return !query || [c.name, c.jid, c.summary].some((s) => s?.toLowerCase().includes(query));
  }

  function toggle(key: string) {
    collapsed[key] = !collapsed[key];
    localStorage.setItem("collapsed", JSON.stringify(Object.keys(collapsed).filter((k) => collapsed[k])));
  }
</script>

<div class="filters">
  <input type="search" placeholder="Search chats" aria-label="Search chats" autocomplete="off" bind:value={filters.search} />
  <label class="check small muted"><input type="checkbox" bind:checked={filters.attention} /> Needs attention</label>
</div>
<div class="list">
  {#if inbox.error}<p class="error pad">{inbox.error}</p>{/if}
  {#if inbox.data}
    {#each groups as g (g.key)}
      {const closed = $derived(collapsed[g.key] && !query)}
      {const unread = $derived(g.chats.reduce((n, c) => n + c.unread, 0))}
      <section>
        <button class="head" title={g.hint} aria-expanded={!closed} onclick={() => toggle(g.key)}>
          <span class="caret">{closed ? "▸" : "▾"}</span>
          <span class={{ warn: g.warn }}>{g.title}</span>
          {#if g.note}<span class="muted small">{g.note}</span>{/if}
          <span class="count">{unread ? `${unread} new · ` : ""}{g.chats.length}</span>
        </button>
        {#if !closed}
          <ul>
            {#each g.chats as c (c.jid)}
              <li>
                <a href={chatHref(c.jid)} class={{ active: c.jid === current, unread: c.unread > 0 }}>
                  <div class="row">
                    <span class="name">{#if c.ai === "local" && !c.only_local}<span title="Only the AI on this computer reads this chat">🔒 </span>{/if}{c.is_group ? "👥 " : ""}{chatName(c)}</span>
                    <span class="time">{fmtTime(c.last_message_at)}</span>
                  </div>
                  <div class="row">
                    <span class="line">{c.summary || (c.triaged || c.ai_off ? "" : "not summarized yet")}</span>
                    {#if !c.project_id && c.suggested}
                      <span class="badge suggest" title="AI suggestion below the confidence threshold">{c.suggested.id}?</span>
                    {/if}
                    <Badge intent={c.intent} />
                    {#if c.unread}<span class="badge count-badge">{c.unread}</span>{/if}
                  </div>
                </a>
              </li>
            {:else}
              <li class="muted small pad">No chats</li>
            {/each}
          </ul>
        {/if}
      </section>
    {:else}
      <p class="muted pad">No chats match.</p>
    {/each}
  {:else if !inbox.error}
    <p class="muted pad">Loading…</p>
  {/if}
</div>

<style>
  .filters { padding: 12px; border-bottom: 1px solid var(--line); display: flex; flex-direction: column; gap: 8px; }
  .list { overflow: auto; flex: 1; }
  .head {
    width: 100%; display: flex; align-items: center; gap: 6px; padding: 8px 12px; position: sticky; top: 0; z-index: 1;
    border: 0; border-bottom: 1px solid var(--line); background: var(--bg); color: var(--text);
    font: inherit; font-weight: 600; cursor: pointer; text-align: left;
  }
  .caret { width: 12px; color: var(--muted); }
  .count { margin-left: auto; font-weight: 400; color: var(--muted); font-size: 12px; white-space: nowrap; }
  ul { list-style: none; margin: 0; padding: 0; }
  a { display: block; padding: 10px 12px; border-bottom: 1px solid var(--line); border-left: 3px solid transparent; }
  a:hover { background: var(--bg); }
  a.active { background: var(--accent-soft); border-left-color: var(--accent); }
  .row { display: flex; gap: 6px; align-items: baseline; min-width: 0; }
  .name, .line { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .name { font-weight: 500; }
  .unread .name { font-weight: 700; }
  .line { color: var(--muted); font-size: 12px; }
</style>
