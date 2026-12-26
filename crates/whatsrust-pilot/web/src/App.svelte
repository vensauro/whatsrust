<script lang="ts">
  import ChatList from "./components/ChatList.svelte";
  import Overlays from "./components/Overlays.svelte";
  import { inbox } from "./lib/inbox.svelte";
  import { connect, live, onLive } from "./lib/live.svelte";
  import { router } from "./lib/router.svelte";
  import AuditPage from "./pages/AuditPage.svelte";
  import ChatPage from "./pages/ChatPage.svelte";
  import DigestPage from "./pages/DigestPage.svelte";
  import JobPage from "./pages/JobPage.svelte";
  import JobsPage from "./pages/JobsPage.svelte";
  import RequestsPage from "./pages/RequestsPage.svelte";
  import SettingsPage from "./pages/SettingsPage.svelte";
  import UsagePage from "./pages/UsagePage.svelte";

  const NAV = [
    ["inbox", "Inbox"],
    ["digest", "Digest"],
    ["requests", "Requests"],
    ["jobs", "Jobs"],
    ["usage", "Usage"],
    ["audit", "Audit"],
    ["settings", "Settings"],
  ];

  const route = $derived(router.route);
  const section = $derived(route.view === "chat" ? "inbox" : route.view === "job" ? "jobs" : route.view);
  const failed = $derived(inbox.data?.failed_sends_24h ?? 0);
  let menu = $state(false);

  $effect(connect);
  onLive(() => inbox.load("/api/inbox"));
</script>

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
    {#each NAV as [id, label] (id)}
      <a
        href={id === "inbox" ? "#/" : `#/${id}`}
        class={{ active: section === id }}
        aria-current={section === id ? "page" : undefined}
        onclick={() => (menu = false)}
      >
        {label}{#if id === "audit"}{@render failedBadge()}{/if}
      </a>
    {/each}
  </nav>
  <span class={["live", { on: live.connected }]} title={live.connected ? "Live updates on" : "Not connected to the pilot"}>
    ● {live.connected ? "" : "offline"}
  </span>
  <button class="btn menu" aria-expanded={menu} onclick={() => (menu = !menu)}>☰ Menu{@render failedBadge()}</button>
</header>

<div class="layout">
  {#if section === "inbox"}
    <aside class={{ covered: route.view === "chat" }}>
      <ChatList current={route.view === "chat" ? route.jid : null} />
    </aside>
  {/if}
  <main class={{ empty: route.view === "inbox" }}>
    {#if route.view === "chat"}
      {#key route.jid}<ChatPage jid={route.jid} />{/key}
    {:else if route.view === "job"}
      {#key route.id}<JobPage id={route.id} />{/key}
    {:else if route.view === "digest"}<DigestPage />
    {:else if route.view === "requests"}<RequestsPage />
    {:else if route.view === "jobs"}<JobsPage />
    {:else if route.view === "usage"}<UsagePage />
    {:else if route.view === "audit"}<AuditPage />
    {:else if route.view === "settings"}<SettingsPage />
    {:else}<p class="muted pad">Pick a chat.</p>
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
  .menu { display: none; }
  .layout { flex: 1; display: flex; min-height: 0; }
  aside {
    width: 340px; flex: none; display: flex; flex-direction: column; min-height: 0;
    background: var(--panel); border-right: 1px solid var(--line);
  }
  main { flex: 1; min-width: 0; overflow: auto; }
  main.empty { display: grid; place-items: center; }
  @media (max-width: 1200px) { aside { width: 280px; } }
  @media (max-width: 900px) {
    .menu { display: block; }
    nav {
      display: none; position: absolute; top: 48px; left: 0; right: 0; flex-direction: column; padding: 8px;
      background: var(--panel); border-bottom: 1px solid var(--line); box-shadow: var(--shadow);
    }
    nav.open { display: flex; }
    nav a { padding: 10px 12px; }
    aside { width: 100%; }
    aside.covered, main.empty { display: none; }
  }
</style>
