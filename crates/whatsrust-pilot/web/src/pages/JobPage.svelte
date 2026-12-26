<script lang="ts" module>
  const TESTS: Record<string, string> = {
    passed: "passed",
    failed: "failed (the PR is a draft)",
    none: "no test command",
  };
</script>

<script lang="ts">
  import AskBox from "../components/AskBox.svelte";
  import Badge from "../components/Badge.svelte";
  import KeyValues from "../components/KeyValues.svelte";
  import { api } from "../lib/api";
  import { chatHref, duration, jobKind, fmtTime, prUrls, stuck } from "../lib/format";
  import { changed, live, onLive } from "../lib/live.svelte";
  import { Resource } from "../lib/resource.svelte";
  import { attempt, confirmed } from "../lib/ui.svelte";
  import type { Job, JobEvent } from "../lib/types";

  // App.svelte recreates this page for each job.
  let { id }: { id: number } = $props();

  const res = new Resource<{ job: Job; events: JobEvent[] }>();
  onLive(() => res.load(`/api/job?id=${id}`));

  let busy = $state(false);

  async function cancel() {
    const ok = await confirmed({
      title: `Cancel job #${id}?`,
      message: "The agent stops where it is. What it did in a folder or a real system stays done.",
      ok: "Cancel job",
      cancel: "Keep it",
      danger: true,
    });
    if (!ok) return;
    busy = true;
    await attempt(() => api("/api/job/cancel", { id }));
    busy = false;
    changed();
  }

  async function retry() {
    busy = true;
    await attempt(async () => {
      const r = await api<{ id: number }>("/api/job/retry", { id });
      location.hash = `#/job/${r.id}`;
    });
    busy = false;
  }
</script>

<div class="page">
  <a class="link small" href="#/jobs">← Jobs</a>
  {#if res.error}<p class="error">{res.error}</p>{/if}
  {#if res.data}
    {const j = $derived(res.data.job)}
    {const fix = $derived(j.kind === "fix")}
    {const run = $derived(j.kind === "run")}
    {const work = $derived(fix || run || j.kind === "do")}
    {const active = $derived(j.status === "queued" || j.status === "running")}
    <div class="controls">
      <h2 title="/{j.command}">Job #{j.id} · {jobKind(j.command)}</h2>
      <Badge job={j.status} />
      {#if active}<button class="btn" disabled={busy} onclick={cancel}>Cancel</button>{/if}
      <!-- A /run may be half done: the agent has to look first, so it is asked again in the chat. -->
      {#if !run && (j.status === "failed" || j.status === "cancelled")}
        <button class="btn" disabled={busy} title="Queue the same request again, with the project's current agent" onclick={retry}>Retry</button>
      {/if}
    </div>
    {#if stuck(j, live.now)}
      <div class="warn-box">
        Queued for more than 10 minutes. Another job is probably running (one code change per project, one job per folder); see the Jobs page.
      </div>
    {/if}
    <KeyValues
      rows={[
        [j.kind === "do" ? "Folder" : "Project", j.project.name],
        ["Agent", j.agent],
        j.branch ? ["Branch", j.branch] : null,
        j.test_status ? ["Tests", TESTS[j.test_status] ?? j.test_status] : null,
        ["Asked by", j.requested_by.replace(/^whatsapp:/, "WhatsApp ")],
        j.chat_jid ? ["Chat", j.chat_name || j.chat_jid] : null,
        j.parent_id ? ["Follows", `#${j.parent_id}`] : null,
        j.request_id ? ["Request", `#${j.request_id}`] : null,
        ["Created", fmtTime(j.created_at)],
        ["Time", duration(j, live.now) || "—"],
      ]}
    />
    <h3>{run ? "Plan you approved" : work ? "Task" : "Question"}</h3>
    <p class="prose">{j.question}</p>
    {#if j.pr_url}
      <p>
        <strong>Pull request: {#each prUrls(j.pr_url) as url (url)}<a class="link" href={url} target="_blank" rel="noopener noreferrer">{url}</a>{" "}{/each}</strong>
        <span class="muted small">· review it on GitHub; the pilot never merges.</span>
      </p>
    {/if}
    {#if j.reply}
      <h3>{work ? "What the agent did" : "Answer"}</h3>
      <p class="prose box">{j.reply}</p>
      {#if j.draft_id && j.chat_jid}
        <p class="small">Saved as a draft for <a class="link" href={chatHref(j.chat_jid)}>{j.chat_name || j.chat_jid}</a> (not sent).</p>
      {/if}
    {/if}
    {#if j.notes}
      <h3>{run && j.status === "done" ? "To undo it" : "Notes for you"}</h3>
      <p class="prose muted">{j.notes}</p>
    {/if}
    {#if fix && j.status === "done" && !j.pr_url}
      <p class="muted">The agent changed no files, so there is no pull request.</p>
    {/if}
    {#if j.error}<div class="error-box prose">{j.error}</div>{/if}
    {#if !active && !work}
      <h3>Follow up</h3>
      <p class="muted small">
        {j.has_session
          ? "Continues the same agent conversation."
          : "Starts a new agent conversation with this question and answer as context."}
      </p>
      <AskBox key="follow:{j.id}" target={{ parent: j.id }} placeholder="Another question about the same topic" />
    {/if}
    <h3>Progress</h3>
    {#if res.data.events.length}
      <ol class="plain events">
        {#each res.data.events as e (e.id)}
          <li class={{ error: ["stderr", "error", "blocked"].includes(e.kind) }}>
            <span class="muted small">{fmtTime(e.ts)}</span> <span class="badge">{e.kind}</span> {e.text}
          </li>
        {/each}
      </ol>
    {:else}
      <p class="muted">{active ? "Waiting for the agent…" : "No events."}</p>
    {/if}
  {:else if !res.error}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  .events { gap: 3px; font-size: 13px; }
</style>
