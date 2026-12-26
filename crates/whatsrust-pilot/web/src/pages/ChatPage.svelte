<script lang="ts">
  import ChatPanel from "../components/ChatPanel.svelte";
  import Composer from "../components/Composer.svelte";
  import Menu from "../components/Menu.svelte";
  import Messages from "../components/Messages.svelte";
  import { api } from "../lib/api";
  import { ChatStore, composeFor } from "../lib/chat.svelte";
  import { asksSomething, chatName } from "../lib/format";
  import { changed, onLive } from "../lib/live.svelte";
  import type { AiMode, Chat } from "../lib/types";
  import { attempt, confirmed, toast } from "../lib/ui.svelte";

  // App.svelte recreates this page for each chat.
  let { jid }: { jid: string } = $props();

  // svelte-ignore state_referenced_locally
  const store = new ChatStore(jid);
  onLive(() => store.refresh());

  const SOURCES: Record<string, string> = {
    manual: "Chosen by you", config: "Set in Settings", label: "From the WhatsApp label", ai: "Chosen by the AI",
  };
  const percent = (n: number | null | undefined) => (n == null ? "" : ` (${Math.round(n * 100)}% sure)`);

  let triaging = $state(false);
  // Narrow screens show either the conversation or the details.
  let details = $state(false);

  async function setProject(project: string) {
    await attempt(() => api("/api/chat/project", { jid, project: project || null }));
    changed();
  }

  /** Nothing left to do here. Only the draft on screen is discarded: a newer one was not seen. */
  async function done(draft: number | null) {
    const c = composeFor(jid);
    const { dirty, draftId } = c;
    let r = { was: "none", draft: false };
    if (!(await attempt(async () => (r = await api("/api/chat/done", { jid, draft_id: draft }))))) return;
    if (r.draft && dirty) c.draftId = null; // what was typed stays, as a message of its own
    toast(r.draft ? "Marked as done, draft discarded" : "Marked as done", "info", {
      label: "Undo",
      run: async () => {
        await attempt(() => api("/api/chat/done", { jid, draft_id: r.draft ? draft : null, undo: r.was }));
        if (r.draft && c.dirty && c.draftId === null) c.draftId = draftId;
        changed();
      },
    });
    changed();
  }

  async function setAi(c: Chat, select: HTMLSelectElement) {
    const mode = select.value as AiMode;
    // What was kept on this computer would leave it.
    const ok = c.ai !== "local" || mode !== "cloud" || (await confirmed({
      title: "Let the cloud AI read this chat?",
      message: "It will see the recent messages too, also those that only the AI on this computer has read.",
      ok: "Use the cloud AI",
      danger: true,
    }));
    const saved = ok && (await attempt(() => api("/api/chat/ai", { jid, mode })));
    if (!saved) select.value = c.ai;
    changed();
  }

  async function retriage() {
    if (triaging) return;
    triaging = true;
    await attempt(async () => {
      const r = await api<{ skipped?: string }>("/api/chat/triage", { jid });
      if (r.skipped) toast("Summary not updated: " + r.skipped);
    }, "Could not update the summary: ");
    triaging = false;
    changed();
  }
</script>

{#if store.data}
  {const data = $derived(store.data)}
  {const c = $derived(data.chat)}
  <div class="chat">
    <header>
      <a class="back" href="#/" aria-label="Back to chats">←</a>
      <div class="who">
        <h2>{chatName(c)}</h2>
        <div class="muted small">{c.jid}</div>
      </div>
      <button class="btn toggle" onclick={() => (details = !details)}>{details ? "Messages" : "Details"}</button>
      <div class="actions">
        {#if triaging}<span class="muted small" role="status">Updating summary…</span>{/if}
        {#if c.ai_off}
          <span class="badge">AI off</span>
        {:else if c.ai === "local"}
          <span class="badge" title="Nothing of this chat goes to a cloud model">🔒 this computer only</span>
        {/if}
        {#if !c.project_id && c.suggested}
          {const s = $derived(c.suggested)}
          <button class="link small" title="The AI suggests this project{percent(s.confidence)}" onclick={() => setProject(s.id)}>
            Move to {data.projects.find((p) => p.id === s.id)?.name ?? s.id}?
          </button>
        {/if}
        <select
          aria-label="Project"
          title={c.project_id ? (SOURCES[c.project_source ?? ""] ?? "Project") + percent(data.project_confidence) : "No project yet"}
          value={c.project_id ?? ""}
          onchange={(e) => setProject(e.currentTarget.value)}
        >
          <option value="">Unassigned</option>
          {#each data.projects as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          {#if c.project_id && !data.projects.some((p) => p.id === c.project_id)}
            <option value={c.project_id}>{c.project_id} (not in config)</option>
          {/if}
        </select>
        {#if asksSomething(c) || data.draft}
          {const draft = $derived(data.draft?.id ?? null)}
          <button class="btn" title="Nothing left to do here, until something new comes in" onclick={() => done(draft)}>✓ Done</button>
        {/if}
        <Menu label="More for this chat">
          {#snippet children(close)}
            {#if !c.ai_off}
              <button class="item" disabled={triaging} onclick={() => { close(); void retriage(); }}>Update summary</button>
            {/if}
            <label class="field">
              <span class="field-label">Which AI reads this chat</span>
              <select value={c.ai} onchange={(e) => setAi(c, e.currentTarget)}>
                {#if !c.only_local}<option value="cloud">Cloud: the usual model and agents</option>{/if}
                <option value="local">This computer only: nothing goes to the cloud</option>
                <option value="off">Off: no AI at all</option>
              </select>
            </label>
          {/snippet}
        </Menu>
      </div>
    </header>
    {#if store.error}<div class="error-box">Could not refresh: {store.error}</div>{/if}
    <div class={["body", { details }]}>
      <div class="talk">
        <Messages {store} />
        <Composer chat={c} draft={data.draft} />
      </div>
      <aside><ChatPanel {store} {data} {triaging} update={retriage} /></aside>
    </div>
  </div>
{:else if store.error}
  <p class="error pad">{store.error}</p>
{:else}
  <p class="muted pad">Loading…</p>
{/if}

<style>
  .chat { display: flex; flex-direction: column; height: 100%; }
  header {
    display: flex; align-items: center; gap: 8px 16px; flex-wrap: wrap;
    padding: 10px 16px; background: var(--panel); border-bottom: 1px solid var(--line);
  }
  .who { flex: 1; min-width: 0; }
  .who > * { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .actions { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .back, .toggle { display: none; }
  .error-box { margin: 8px 16px; }
  .body { flex: 1; display: flex; min-height: 0; }
  .talk { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  aside { width: 340px; flex: none; overflow: auto; padding: 0 16px 16px; background: var(--panel); border-left: 1px solid var(--line); }
  @media (max-width: 1200px) { aside { width: 290px; } }
  @media (max-width: 900px) {
    .back { display: block; font-size: 20px; padding: 4px 8px 4px 0; }
    .toggle { display: block; }
    .actions { width: 100%; }
    .actions select { flex: 1; min-width: 0; }
    aside { display: none; width: 100%; border: 0; }
    .details aside { display: block; }
    .details .talk { display: none; }
  }
</style>
