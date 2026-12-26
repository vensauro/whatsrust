<script lang="ts" module>
  type Kind = "ask" | "fix" | "do";
  const form = $state<{ open: boolean; kind: Kind; project: string | null; folder: string | null }>({
    open: false, kind: "ask", project: null, folder: null,
  });
</script>

<script lang="ts">
  import AskBox from "../components/AskBox.svelte";
  import Badge from "../components/Badge.svelte";
  import { clipText, duration, fmtTime, jobKind, prUrls, stuck } from "../lib/format";
  import { live, onLive } from "../lib/live.svelte";
  import { Resource } from "../lib/resource.svelte";
  import type { AgentProject, Folder, Job } from "../lib/types";

  const list = new Resource<{ jobs: Job[]; projects: AgentProject[]; folders: Folder[] }>();
  onLive(() => list.load("/api/jobs"));

  // Folders with an agent that can work in them.
  const folders = $derived((list.data?.folders ?? []).filter((f) => f.runs));
  const folder = $derived(folders.find((f) => f.id === form.folder) ?? folders[0]);
  const all = $derived(list.data?.projects ?? []);
  const kinds = $derived(
    ([
      ["ask", "Ask a question", "Read-only answer about a project", all.length],
      ["fix", "Change the code", "You get a pull request to review", all.some((p) => p.fix)],
      ["do", "Work in a folder", "Changes the real files", folders.length],
    ] as [Kind, string, string, unknown][]).filter((k) => k[3]),
  );
  const kind = $derived(kinds.some(([id]) => id === form.kind) ? form.kind : kinds[0]?.[0]);
  const projects = $derived(kind === "fix" ? all.filter((p) => p.fix) : all);
  const project = $derived(projects.find((p) => p.id === form.project) ?? projects[0]);
</script>

<div class="page wide">
  <div class="top">
    <h2>Jobs</h2>
    {#if kinds.length}
      <button class={["btn", { primary: !form.open }]} aria-expanded={form.open} onclick={() => (form.open = !form.open)}>{form.open ? "Close" : "+ New job"}</button>
    {/if}
  </div>
  <p class="muted">What coding agents did, or are doing, on your projects and folders.</p>
  {#if list.error}<p class="error">{list.error}</p>{/if}
  {#if list.data}
    {const jobs = $derived(list.data.jobs)}
    {#if !kinds.length}
      <p class="muted">No project has an agent. Choose one for a project in <a class="link" href="#/settings">Settings</a>.</p>
    {:else if form.open}
      <section class="new box" aria-label="New job">
        <fieldset class="kinds">
          <legend class="field-label">What do you need?</legend>
          {#each kinds as [id, label, hint] (id)}
            <label class={{ on: kind === id }}>
              <input type="radio" name="kind" value={id} checked={kind === id} onchange={() => (form.kind = id)} />
              <span><strong>{label}</strong><br /><span class="muted small">{hint}</span></span>
            </label>
          {/each}
        </fieldset>
        {#if kind === "do" && folder}
          <select aria-label="Folder" value={folder.id} onchange={(e) => (form.folder = e.currentTarget.value)}>
            {#each folders as f (f.id)}<option value={f.id}>{f.id} · {f.runs}</option>{/each}
          </select>
          <AskBox key="new" folder={folder.id} placeholder="What to do there, e.g. put each client's notes in a folder of its own" />
          <p class="muted small">The agent changes files right in {folder.path}: no branch, no pull request, no undo.</p>
        {:else if project}
          <select aria-label="Project" value={project.id} onchange={(e) => (form.project = e.currentTarget.value)}>
            {#each projects as p (p.id)}<option value={p.id}>{p.name} · {p.agent}</option>{/each}
          </select>
          {#if kind === "fix"}
            <AskBox key="new" kind="fix" target={{ project: project.id }} placeholder="The change to make" />
            <p class="muted small">
              The agent edits a fresh branch from {project.base}; the pilot runs the tests, pushes it and opens a pull request. Nothing is merged.
            </p>
          {:else}
            <AskBox key="new" kind="ask" target={{ project: project.id }} placeholder="What do you want to know about the project?" />
          {/if}
        {/if}
      </section>
    {/if}
    {#if jobs.some((j) => stuck(j, live.now))}
      <div class="warn-box">
        Some jobs have been queued for more than 10 minutes. Only a few run at the same time (and one code change per project), so a
        long job holds the others; cancel it if it is stuck. If nothing is running, check that the pilot is up and look at its log.
      </div>
    {/if}
    {#if jobs.length}
      <div class="table">
        <table class="grid">
          <thead>
            <tr><th></th><th>Status</th><th>Kind</th><th>Project</th><th>Agent</th><th>Request</th><th>Created</th><th>Time</th></tr>
          </thead>
          <tbody>
            {#each jobs as j (j.id)}
              <tr>
                <td><a class="link" href="#/job/{j.id}">#{j.id}</a></td>
                <td class="nowrap">
                  <Badge job={j.status} />
                  {#if stuck(j, live.now)}<span class="warn small" title="Queued for more than 10 minutes">⚠ waiting</span>{/if}
                </td>
                <td class="nowrap" title="/{j.command}">{jobKind(j.command)}</td>
                <td>{j.project.name}</td>
                <td>{j.agent}</td>
                <td class="request">
                  <a class="ask" href="#/job/{j.id}">{clipText(j.question, 80)}</a>
                  {#if j.chat_name}<div class="muted small">chat: {j.chat_name}</div>{/if}
                  {#each prUrls(j.pr_url) as url (url)}
                    <div class="small"><a class="link" href={url} target="_blank" rel="noopener noreferrer">pull request</a></div>
                  {/each}
                </td>
                <td class="muted small nowrap">{fmtTime(j.created_at)}</td>
                <td class="num nowrap">{duration(j, live.now)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <p class="muted">No jobs yet.</p>
    {/if}
  {:else if !list.error}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  .top { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
  .kinds { display: grid; grid-template-columns: repeat(auto-fit, minmax(190px, 1fr)); gap: 8px; border: 0; margin: 0; padding: 0; }
  .kinds legend { padding: 0; margin-bottom: 6px; }
  .kinds label { display: flex; gap: 8px; align-items: flex-start; padding: 8px 10px; border: 1px solid var(--line); border-radius: 8px; cursor: pointer; }
  .kinds label.on { border-color: var(--accent); background: var(--accent-soft); }
  .kinds input { width: auto; margin: 4px 0 0; }
  .ask:hover { color: var(--accent); }
  .new { max-width: 720px; margin: 12px 0 20px; padding: 14px; display: flex; flex-direction: column; gap: 8px; }
  .new select { align-self: flex-start; max-width: 100%; }
  .new :global(.controls), .new p { margin: 0; }
  .request { min-width: 220px; }
</style>
