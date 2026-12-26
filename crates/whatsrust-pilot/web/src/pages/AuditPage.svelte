<script lang="ts" module>
  const LABELS: Record<string, string> = { send_failed: "failed send", send: "sent", command: "command", agent: "agent job", files: "files" };
  const filter = $state({ kind: "all" });
  const PAGE = 100;

  /** Which entries the page shows when it opens. */
  export function showKind(kind: string) {
    filter.kind = kind;
  }
</script>

<script lang="ts">
  import { api } from "../lib/api";
  import { chatHref, clipText, fmtTime, prUrls } from "../lib/format";
  import { inbox } from "../lib/inbox.svelte";
  import { changed, onLive } from "../lib/live.svelte";
  import { Resource } from "../lib/resource.svelte";
  import { attempt } from "../lib/ui.svelte";
  import type { AuditEntry, AuditPage } from "../lib/types";

  const newest = new Resource<AuditPage>();
  const url = $derived(`/api/audit?kind=${encodeURIComponent(filter.kind)}&limit=${PAGE}`);
  onLive(() => newest.load(url), () => url);

  // Pages loaded with "Load older"; entries never change, so they are kept as they came.
  let older = $state.raw<AuditEntry[]>([]);
  let end = $state(false);
  let loading = $state(false);

  const entries = $derived.by(() => {
    const first = newest.data?.entries ?? [];
    const seen = new Set(first.map((e) => e.id));
    return [...first, ...older.filter((e) => !seen.has(e.id))];
  });
  const more = $derived(!end && (newest.data?.entries.length ?? 0) >= PAGE);

  function setKind(kind: string) {
    filter.kind = kind;
    older = [];
    end = false;
  }

  async function dismissFailed() {
    const id = inbox.data?.last_failed_id;
    await attempt(() => api("/api/failed/dismiss", { id }));
    changed();
  }

  async function loadOlder() {
    const from = url;
    loading = true;
    await attempt(async () => {
      // Keep every entry now on screen: the newest page moves on as new ones arrive.
      const shown = entries;
      const page = await api<AuditPage>(`${from}&before=${shown[shown.length - 1].id}`);
      if (from !== url) return;
      older = [...shown, ...page.entries];
      end = page.entries.length < PAGE;
    });
    loading = false;
  }
</script>

{#snippet detail(e: AuditEntry)}
  {const d = $derived(e.detail ?? {})}
  {#if e.kind === "send_failed"}
    <span class="error">{d.error || "failed"}</span> · from {d.origin || "?"}
    {#if d.job}<a class="link" href="#/job/{d.job}">job #{d.job}</a>{/if}
    {d.command ? `/${d.command}` : ""}
    {d.draft_id ? `(draft #${d.draft_id})` : ""}
    {#if d.preview}<div class="muted small">{clipText(d.preview, 160)}</div>{/if}
  {:else if e.kind === "command"}
    /{d.command}{d.args ? " " + clipText(d.args, 80) : ""} · {d.status}{d.sender ? " · " + d.sender.split("@")[0] : ""}
  {:else if e.kind === "agent"}
    <a class="link" href="#/job/{d.job}">job #{d.job}</a>
    /{d.kind === "fix" ? "pr" : d.kind || "ask"} on {d.project} with {d.agent} · {d.status}
    {#each prUrls(d.pr) as url (url)}· <a class="link" href={url} target="_blank" rel="noopener noreferrer">pull request</a>{" "}{/each}
  {:else if e.kind === "files"}
    {d.action} {d.path}{d.to ? ` → ${d.to}` : ""} · {d.status}
  {:else if e.kind === "send"}
    {d.chars} characters{d.draft_id ? ` · draft #${d.draft_id}` : ""}
  {:else}
    <code>{JSON.stringify(d)}</code>
  {/if}
{/snippet}

<div class="page wide">
  <h2>Audit log</h2>
  <p class="muted">What the pilot did on your behalf: commands it ran, agent jobs, messages it sent, and sends that failed.</p>
  {#if inbox.data?.failed_sends_24h}
    <div class="error-box">
      {inbox.data.failed_sends_24h} message(s) could not be sent in the last 24 hours.
      <button class="btn" onclick={dismissFailed}>Dismiss</button>
    </div>
  {/if}
  {#if newest.error}<p class="error">{newest.error}</p>{/if}
  {#if newest.data}
    <div class="controls">
      <select aria-label="Kind" value={filter.kind} onchange={(e) => setKind(e.currentTarget.value)}>
        <option value="all">All kinds</option>
        {#each newest.data.kinds as k (k.kind)}<option value={k.kind}>{LABELS[k.kind] ?? k.kind} ({k.count})</option>{/each}
      </select>
    </div>
    {#if entries.length}
      <div class="table">
        <table class="grid">
          <thead><tr><th>When</th><th>Kind</th><th>Chat</th><th>Detail</th></tr></thead>
          <tbody>
            {#each entries as e (e.id)}
              <tr class={{ failed: e.kind === "send_failed" }}>
                <td class="muted small nowrap">{fmtTime(e.ts)}</td>
                <td class="nowrap"><span class="badge audit-{e.kind}">{LABELS[e.kind] ?? e.kind}</span></td>
                <td>{#if e.chat_jid}<a class="link" href={chatHref(e.chat_jid)}>{e.chat_name || e.chat_jid.split("@")[0]}</a>{/if}</td>
                <td class="detail">{@render detail(e)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if more}<button class="btn" disabled={loading} onclick={loadOlder}>{loading ? "Loading…" : "Load older"}</button>{/if}
    {:else}
      <p class="muted">Nothing recorded yet.</p>
    {/if}
  {:else if !newest.error}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  .failed td { background: var(--danger-soft); }
  .detail { min-width: 240px; overflow-wrap: anywhere; }
</style>
