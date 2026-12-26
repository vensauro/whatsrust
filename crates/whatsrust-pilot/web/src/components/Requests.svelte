<script lang="ts" module>
  const ACTIONS: Record<string, [status: string, label: string][]> = {
    open: [["doing", "Start"], ["delivered", "Delivered"], ["dropped", "Drop"]],
    doing: [["delivered", "Delivered"], ["open", "Not started"], ["dropped", "Drop"]],
    delivered: [["open", "Reopen"]],
    dropped: [["open", "Reopen"]],
  };
</script>

<script lang="ts">
  import { api } from "../lib/api";
  import { chatHref, fmtTime } from "../lib/format";
  import { changed } from "../lib/live.svelte";
  import { ask, attempt } from "../lib/ui.svelte";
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
    <li class={["box", { closed: !r.open }]}>
      <div>
        <span class="muted small">#{r.id}</span>
        {r.text}
        <span class="badge request-{r.status}">{r.label}</span>
        {#if r.due && r.open}<span class="small {r.late ? 'late' : 'muted'}">due {r.due}{r.late ? " · late" : ""}</span>{/if}
      </div>
      <div class="row small">
        {#if showChat}<a class="chat" href={chatHref(r.jid)}>{r.name || r.jid}</a>{/if}
        <span class="muted">{r.closed_at ? `closed ${fmtTime(r.closed_at)}` : `since ${fmtTime(r.created_at)}`}</span>
        {#each ACTIONS[r.status] ?? [] as [status, label]}
          <button class="link small" onclick={() => update({ id: r.id, status })}>{label}</button>
        {/each}
        <button class="link small" onclick={() => edit(r)}>Edit</button>
      </div>
    </li>
  {/each}
</ul>

<style>
  .closed { opacity: .7; }
  .row { display: flex; flex-wrap: wrap; gap: 4px 12px; margin-top: 4px; }
  .chat { font-weight: 600; }
</style>
