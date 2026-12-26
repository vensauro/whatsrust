<script lang="ts" module>
  // Kept while visiting other pages.
  const filters = $state<{ search: string; tab: "needs" | "all" }>({ search: "", tab: "needs" });
  const collapsed = $state<Record<string, boolean>>(
    Object.fromEntries((JSON.parse(localStorage.getItem("collapsed") || "[]") as string[]).map((k) => [k, true])),
  );
</script>

<script lang="ts">
  import { asksSomething, chatHref, chatName, fmtTime, needsAttention } from "../lib/format";
  import { inbox, inboxChats, needCount } from "../lib/inbox.svelte";
  import type { Chat } from "../lib/types";
  import { ui } from "../lib/ui.svelte";
  import Badge from "./Badge.svelte";

  let { current }: { current: string | null } = $props();

  interface Group { key: string; title: string; hint?: string; warn?: boolean; note?: string; flat?: boolean; chats: Chat[] }

  const query = $derived(filters.search.trim().toLowerCase());

  // A search looks everywhere, whatever the tab.
  const needsOnly = $derived(filters.tab === "needs" && !query);

  const groups = $derived.by(() => {
    const data = inbox.data;
    if (!data) return [];
    const all: Group[] = [];
    if (data.missed.length)
      all.push({
        key: "__missed", title: "Waiting, not summarized", warn: true, chats: data.missed,
        hint: "Came in while the pilot was off, too old to be summarized by itself. Open a chat and choose Update summary.",
      });
    if (needsOnly) {
      const missed = new Set(data.missed.map((c) => c.jid));
      // The open chat stays in its place while the owner is in it, though it counts as seen now.
      const chats = inboxChats(data).filter((c) => !missed.has(c.jid) && (needsAttention(c) || c.jid === current));
      const rank = (c: Chat) => (asksSomething(c) || c.has_draft || c.jid === current ? 0 : 1);
      chats.sort((a, b) => rank(a) - rank(b) || (b.last_message_at ?? 0) - (a.last_message_at ?? 0));
      if (chats.length) all.push({ key: "__needs", title: "Needs you", flat: !all.length, chats });
      return all;
    }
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
      .map((g) => ({ ...g, chats: g.chats.filter(matches) }))
      .filter((g) => g.chats.length || !query);
  });

  const count = $derived(needCount(inbox.data));
  const projects = $derived(new Map((inbox.data?.groups ?? []).flatMap((g) => (g.project ? [[g.project.id, g.project.name]] : []))));
  let search: HTMLInputElement;

  function isClosed(g: Group): boolean {
    return !g.flat && collapsed[g.key] && !query;
  }

  /** "/" searches, J and K go to the next and the previous chat. */
  function onkeydown(e: KeyboardEvent) {
    const at = e.target as HTMLElement;
    if (e.ctrlKey || e.metaKey || e.altKey || ui.dialog || at.closest?.("input, textarea, select, [popover]")) return;
    if (e.key === "/") {
      e.preventDefault();
      search.focus();
      return;
    }
    const step = { j: 1, k: -1 }[e.key.toLowerCase()];
    if (!step) return;
    const jids = groups.flatMap((g) => (isClosed(g) ? [] : g.chats.map((c) => c.jid)));
    const now = current === null ? -1 : jids.indexOf(current);
    const next = jids[now < 0 ? 0 : now + step];
    if (next) location.hash = chatHref(next);
  }

  // Keep the open chat in view when the keyboard moves to it.
  function follow(active: boolean) {
    return (el: HTMLElement) => {
      if (active) el.scrollIntoView?.({ block: "nearest" });
    };
  }

  function matches(c: Chat): boolean {
    return !query || [c.name, c.jid, c.summary].some((s) => s?.toLowerCase().includes(query));
  }

  function toggle(key: string) {
    collapsed[key] = !collapsed[key];
    localStorage.setItem("collapsed", JSON.stringify(Object.keys(collapsed).filter((k) => collapsed[k])));
  }
</script>

<svelte:window {onkeydown} />

<div class="filters">
  <a class="today" href="#/today">Today's overview →</a>
  <input type="search" placeholder="Search chats  ( / )" aria-label="Search chats" autocomplete="off" bind:this={search} bind:value={filters.search} />
  <div class="tabs" role="group" aria-label="Which chats">
    <button aria-pressed={filters.tab === "needs"} onclick={() => (filters.tab = "needs")}>Needs you{count ? ` (${count})` : ""}</button>
    <button aria-pressed={filters.tab === "all"} onclick={() => (filters.tab = "all")}>All</button>
  </div>
</div>
<div class="list">
  {#if inbox.error}<p class="error pad">{inbox.error}</p>{/if}
  {#if inbox.data}
    {#each groups as g (g.key)}
      {const closed = $derived(isClosed(g))}
      {const unread = $derived(g.chats.reduce((n, c) => n + c.unread, 0))}
      <section>
        {#if !g.flat}<button class="head" title={g.hint} aria-expanded={!closed} onclick={() => toggle(g.key)}>
          <span class="caret">{closed ? "▸" : "▾"}</span>
          <span class={{ warn: g.warn }}>{g.title}</span>
          {#if g.note}<span class="muted small">{g.note}</span>{/if}
          <span class="count">{unread ? `${unread} new · ` : ""}{g.chats.length}</span>
        </button>{/if}
        {#if !closed}
          <ul>
            {#each g.chats as c (c.jid)}
              <li>
                <a href={chatHref(c.jid)} class={{ active: c.jid === current, unread: c.unread > 0 }} {@attach follow(c.jid === current)}>
                  <div class="row">
                    <span class="name">{#if c.ai === "local" && !c.only_local}<span title="Only the AI on this computer reads this chat">🔒 </span>{/if}{c.is_group ? "👥 " : ""}{chatName(c)}</span>
                    {#if needsOnly && c.project_id}<span class="time project">{projects.get(c.project_id) ?? c.project_id} ·</span>{/if}
                    <span class="time">{fmtTime(c.last_message_at)}</span>
                  </div>
                  <div class="row">
                    <span class="line">{c.summary || (c.triaged || c.ai_off ? "" : "not summarized yet")}</span>
                    {#if c.has_draft}<span class="badge draft" title="A reply waits for your approval">draft ready</span>{/if}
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
      {#if query}
        <p class="muted pad">No chats match.</p>
      {:else}
        <p class="muted pad">Nothing needs you. <button class="link" onclick={() => (filters.tab = "all")}>Show all chats</button></p>
      {/if}
    {/each}
  {:else if !inbox.error}
    <p class="muted pad">Loading…</p>
  {/if}
</div>

<style>
  .filters { padding: 12px; border-bottom: 1px solid var(--line); display: flex; flex-direction: column; gap: 8px; }
  .today { display: block; padding: 0; border: 0; color: var(--accent); font-weight: 600; font-size: 13px; }
  .today:hover { background: none; text-decoration: underline; }
  .tabs { display: flex; padding: 3px; gap: 3px; border-radius: 8px; background: var(--bg); }
  .tabs button {
    flex: 1; padding: 6px 8px; border: 0; border-radius: 6px; background: none; color: var(--muted); font: inherit; cursor: pointer;
  }
  .tabs [aria-pressed="true"] { background: var(--panel); color: var(--text); font-weight: 600; box-shadow: 0 1px 2px rgb(0 0 0 / .15); }
  .draft { background: var(--accent-soft); color: var(--accent); border-color: var(--accent); }
  .project { max-width: 110px; overflow: hidden; text-overflow: ellipsis; }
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
