<script lang="ts">
  import { onLive } from "../lib/live.svelte";
  import { Resource } from "../lib/resource.svelte";
  import type { Usage } from "../lib/types";

  const usage = new Resource<Usage>();
  onLive(() => usage.load("/api/usage"));
</script>

<div class="page">
  <h2>AI usage</h2>
  {#if usage.error}<p class="error">{usage.error}</p>{/if}
  {#if usage.data}
    {const u = $derived(usage.data)}
    {const used = $derived(u.today.prompt_tokens + u.today.completion_tokens)}
    {const pct = $derived(u.max_daily_tokens ? Math.min(100, (used / u.max_daily_tokens) * 100) : 100)}
    <p>
      Today (UTC): {used.toLocaleString("en")} of {u.max_daily_tokens.toLocaleString("en")} tokens{u.priced
        ? ` · $${u.today.usd.toFixed(4)} of $${u.max_daily_usd}`
        : ""}
    </p>
    <div class="meter" role="progressbar" aria-label="Tokens used today" aria-valuenow={Math.round(pct)} aria-valuemin="0" aria-valuemax="100">
      <div class={{ hot: pct >= 90 }} style:width="{pct}%"></div>
    </div>
    {#if !u.priced}
      <p class="muted small">Set llm.price_in_per_mtok and price_out_per_mtok to track cost in USD.</p>
    {/if}
    <div class="table">
      <table class="grid">
        <thead><tr><th>Day</th><th class="num">Calls</th><th class="num">Tokens read</th><th class="num">Tokens written</th><th class="num">USD</th></tr></thead>
        <tbody>
          {#each u.days as d (d.day)}
            <tr>
              <td class="nowrap">{d.day}</td>
              <td class="num">{d.calls}</td>
              <td class="num">{d.prompt_tokens.toLocaleString("en")}</td>
              <td class="num">{d.completion_tokens.toLocaleString("en")}</td>
              <td class="num">{d.usd.toFixed(4)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else if !usage.error}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  .meter { height: 8px; border-radius: 4px; background: var(--line); overflow: hidden; max-width: 420px; margin: 6px 0 14px; }
  .meter div { height: 100%; background: var(--accent); }
  .meter .hot { background: var(--danger); }
</style>
