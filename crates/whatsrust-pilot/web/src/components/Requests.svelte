<script lang="ts" module>
  // The first one is the usual next step, the others are in the menu.
  const ACTIONS: Record<string, [status: string, label: string][]> = {
    open: [["doing", "Start"], ["delivered", "Delivered"], ["dropped", "Not doing it"]],
    doing: [["delivered", "Delivered"], ["open", "Not started yet"], ["dropped", "Not doing it"]],
    delivered: [["open", "Reopen"]],
    dropped: [["open", "Reopen"]],
  };
</script>

<script lang="ts">
  import { api } from "../lib/api";
  import { chatHref, fmtDate, fmtTime } from "../lib/format";
  import { changed } from "../lib/live.svelte";
  import { ask, attempt } from "../lib/ui.svelte";
  import Menu from "./Menu.svelte";
  import type { ClientRequest } from "../lib/types";

  let { items, showChat = false }: { items: ClientRequest[]; showChat?: boolean } = $props();

  async function update(body: { id: number; status?: string; text?: string; due?: string }) {
    await attempt(() => api("/api/request/update", body));
    changed();
  }

  async function edit(r: ClientRequest) {
    const v = await ask({
      title: `Edit request #${r.id}`,
      fields: [
        { name: "text", label: "Request", value: r.text, type: "textarea", required: true },
        { name: "due", label: "Due date (empty for none)", value: r.due ?? "", type: "date" },
      ],
      ok: "Save",
    });
    if (v) await update({ id: r.id, text: v.text, due: v.due });
  }
</script>

<ul class="plain">
  {#each items as r (r.id)}
    {const [main, ...others] = $derived(ACTIONS[r.status] ?? [])}
    <li class={["box", { closed: !r.open }]}>
      <div class="what">
      <div>
        <span class="muted small">#{r.id}</span>
        {r.text}
        {#if !showChat || !r.open}<span class="badge request-{r.status}">{r.label}</span>{/if}
        {#if r.due && r.open}<span class="small {r.late ? 'late' : 'muted'}">due {fmtDate(r.due)}{r.late ? " · late" : ""}</span>{/if}
      </div>
      <div class="row small">
        {#if showChat}<a class="chat" href={chatHref(r.jid)}>{r.name || r.jid}</a>{/if}
        <span class="muted">{r.closed_at ? `closed ${fmtTime(r.closed_at)}` : `since ${fmtTime(r.created_at)}`}</span>
      </div>
      </div>
      <div class="acts">
        {#if main}<button class="btn" onclick={() => update({ id: r.id, status: main[0] })}>{main[1]}</button>{/if}
        <Menu label="More for request #{r.id}">
          {#snippet children(close)}
            {#each others as [status, label]}
              <button class="item" onclick={() => { close(); void update({ id: r.id, status }); }}>{label}</button>
            {/each}
            <button class="item" onclick={() => { close(); void edit(r); }}>Edit…</button>
          {/snippet}
        </Menu>
      </div>
    </li>
  {/each}
</ul>

<style>
  li { display: flex; align-items: center; gap: 12px; }
  .what { flex: 1; min-width: 0; }
  .acts { display: flex; gap: 6px; flex: none; }
  .acts :global(.btn) { min-height: 36px; min-width: 36px; }
  .closed .what { opacity: .7; }
  .row { display: flex; flex-wrap: wrap; gap: 4px 12px; margin-top: 4px; }
  .chat { font-weight: 600; }
</style>
