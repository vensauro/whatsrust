<script lang="ts">
  import ChatList from "./components/ChatList.svelte";
  import Menu from "./components/Menu.svelte";
  import Overlays from "./components/Overlays.svelte";
  import { chatName } from "./lib/format";
  import { inbox, inboxChats, needCount } from "./lib/inbox.svelte";
  import { connect, live, onLive } from "./lib/live.svelte";
  import { router } from "./lib/router.svelte";
  import AuditPage from "./pages/AuditPage.svelte";
  import ChatPage from "./pages/ChatPage.svelte";
  import JobPage from "./pages/JobPage.svelte";
  import JobsPage from "./pages/JobsPage.svelte";
  import RequestsPage from "./pages/RequestsPage.svelte";
  import SettingsPage from "./pages/SettingsPage.svelte";
  import TodayPage from "./pages/TodayPage.svelte";
  import UsagePage from "./pages/UsagePage.svelte";

  const NAV = [["inbox", "Inbox"], ["requests", "Requests"], ["jobs", "Jobs"]];
  // Not daily work: behind "More" on wide screens.
  const MORE = [["usage", "AI usage"], ["audit", "Audit log"], ["settings", "Settings"]];

  const route = $derived(router.route);
  const section = $derived(route.view === "chat" || route.view === "today" ? "inbox" : route.view === "job" ? "jobs" : route.view);
  const failed = $derived(inbox.data?.failed_sends_24h ?? 0);
  const need = $derived(needCount(inbox.data));
  const page = $derived.by(() => {
    if (route.view === "chat") {
      const { jid } = route;
      return chatName(inboxChats(inbox.data).find((c) => c.jid === jid) ?? { jid, name: null });
    }
    if (route.view === "job") return `Job #${route.id}`;
    if (route.view === "today") return "Today";
    return [...NAV, ...MORE].find(([id]) => id === route.view)?.[1] ?? "Inbox";
  });
  let menu = $state(false);

  $effect(connect);
  onLive(() => inbox.load("/api/inbox"));
</script>

<svelte:head><title>{need ? `(${need}) ` : ""}{page} · whatsrust pilot</title></svelte:head>

{#snippet failedBadge()}
  {#if failed}
    <span class="nav-badge" title="{failed} WhatsApp message(s) the pilot could not send in the last 24 hours">
      {failed > 99 ? "99+" : failed}
    </span>
  {/if}
{/snippet}

<header class="topbar">
  <a class="brand" href="#/" onclick={() => (menu = false)}>whatsrust <span>pilot</span></a>
  <nav class={{ open: menu }} aria-label="Pages">
    {#each [...NAV, ...MORE] as [id, label], i (id)}
      <a
        href={id === "inbox" ? "#/" : `#/${id}`}
        class={{ active: section === id, extra: i >= NAV.length }}
        aria-current={section === id ? "page" : undefined}
        onclick={() => (menu = false)}
      >
        {label}{#if id === "audit"}{@render failedBadge()}{/if}
      </a>
    {/each}
    <span class="more">
      <Menu label="More pages" title="Usage, audit log and settings" class={["more-btn", { active: MORE.some(([id]) => id === section) }]}>
        {#snippet text()}More ▾{@render failedBadge()}{/snippet}
        {#snippet children(close)}
          {#each MORE as [id, label] (id)}
            <a class={["item", { active: section === id }]} href="#/{id}" aria-current={section === id ? "page" : undefined} onclick={close}>
              {label}{#if id === "audit"}{@render failedBadge()}{/if}
            </a>
          {/each}
        {/snippet}
      </Menu>
    </span>
  </nav>
  <span class={["live", { on: live.connected }]} title={live.connected ? "Live updates on" : "Not connected to the pilot"}>
    ● {live.connected ? "" : "offline"}
  </span>
  <button class="btn menu" aria-expanded={menu} onclick={() => (menu = !menu)}>☰ Menu{@render failedBadge()}</button>
</header>

<div class="layout">
  {#if section === "inbox"}
    <aside class={{ covered: route.view === "chat" || route.view === "today" }}>
      <ChatList current={route.view === "chat" ? route.jid : null} />
    </aside>
  {/if}
  <main class={{ empty: route.view === "inbox" }}>
    {#if route.view === "chat"}
      {#key route.jid}<ChatPage jid={route.jid} />{/key}
    {:else if route.view === "job"}
      {#key route.id}<JobPage id={route.id} />{/key}
    {:else if route.view === "requests"}<RequestsPage />
    {:else if route.view === "jobs"}<JobsPage />
    {:else if route.view === "usage"}<UsagePage />
    {:else if route.view === "audit"}<AuditPage />
    {:else if route.view === "settings"}<SettingsPage />
    {:else}<TodayPage />
    {/if}
  </main>
</div>
<Overlays />

<style>
  .topbar {
    display: flex; align-items: center; gap: 20px; padding: 0 16px; height: 48px; flex: none; position: relative; z-index: 5;
    background: var(--panel); border-bottom: 1px solid var(--line);
  }
  .brand { font-weight: 700; white-space: nowrap; }
  .brand span { color: var(--accent); }
  nav { display: flex; gap: 4px; }
  nav a { padding: 6px 10px; border-radius: 6px; color: var(--muted); white-space: nowrap; }
  nav a.active, nav a:hover { color: var(--text); background: var(--bg); }
  .nav-badge {
    display: inline-block; min-width: 16px; padding: 0 5px; margin-left: 4px; border-radius: 8px;
    background: var(--danger); color: var(--on-color); font-size: 11px; line-height: 16px; text-align: center;
  }
  .live { margin-left: auto; color: var(--danger); font-size: 12px; }
  .live.on { color: var(--accent); }
  .more :global(.more-btn) {
    padding: 6px 10px; border: 0; border-radius: 6px; background: none; color: var(--muted); font: inherit; cursor: pointer; white-space: nowrap;
  }
  .more :global(.more-btn.active), .more :global(.more-btn:hover) { color: var(--text); background: var(--bg); }
  .menu, .extra { display: none; }
  .layout { flex: 1; display: flex; min-height: 0; }
  aside {
    width: 340px; flex: none; display: flex; flex-direction: column; min-height: 0;
    background: var(--panel); border-right: 1px solid var(--line);
  }
  main { flex: 1; min-width: 0; overflow: auto; }
  @media (max-width: 1200px) { aside { width: 280px; } }
  @media (max-width: 900px) {
    .menu { display: block; }
    nav {
      display: none; position: absolute; top: 48px; left: 0; right: 0; flex-direction: column; padding: 8px;
      background: var(--panel); border-bottom: 1px solid var(--line); box-shadow: var(--shadow);
    }
    nav.open { display: flex; }
    nav a { padding: 10px 12px; }
    .extra { display: block; }
    .more { display: none; }
    aside { width: 100%; }
    aside.covered, main.empty { display: none; }
  }
</style>
