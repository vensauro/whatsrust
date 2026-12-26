<script lang="ts">
  import { api } from "../lib/api";
  import { asks } from "../lib/chat.svelte";
  import { attempt, confirmed } from "../lib/ui.svelte";

  let { key, target = {}, placeholder, fix = false, folder, kind: only }: {
    /** Names the box: typed text is kept under it until submitted. */
    key: string;
    target?: { jid?: string; project?: string | null; parent?: number };
    placeholder: string;
    /** Also offer the kind of job that changes the code and opens a pull request. */
    fix?: boolean;
    /** Have the agent work right in this folder, in place of a question. */
    folder?: string;
    /** Only this kind, as the main button. */
    kind?: "ask" | "fix";
  } = $props();

  let busy = $state(false);
  const text = $derived(asks.get(key) ?? "");

  async function submit(kind: "ask" | "fix" | "do") {
    const value = text.trim();
    if (!value) return;
    if (
      kind === "fix" &&
      !(await confirmed({
        title: "Open a pull request?",
        message:
          "The agent will change the code on a new branch, push it and open a pull request for you to review. Nothing is merged.",
        ok: "Start",
      }))
    )
      return;
    if (
      kind === "do" &&
      !(await confirmed({
        title: `Work in ${folder}?`,
        message: "The agent will change files right in this folder, with no branch or pull request. There is no undo.",
        ok: "Start",
        danger: true,
      }))
    )
      return;
    busy = true;
    await attempt(async () => {
      const body = kind === "ask" ? { ...target, question: value } : kind === "fix" ? { ...target, task: value } : { folder, task: value };
      const r = await api<{ id: number }>(`/api/job/${kind}`, body);
      asks.delete(key);
      location.hash = `#/job/${r.id}`;
    }, "Could not start the job: ");
    busy = false;
  }
</script>

<textarea rows="3" aria-label={placeholder} {placeholder} value={text} oninput={(e) => asks.set(key, e.currentTarget.value)}
></textarea>
<div class="controls">
  {#if folder}
    <button class="btn primary" disabled={busy || !text.trim()} onclick={() => submit("do")}>Do it</button>
  {:else if only !== "fix"}
    <button class={["btn", { primary: only }]} disabled={busy || !text.trim()} onclick={() => submit("ask")}>Ask</button>
  {/if}
  {#if fix || only === "fix"}
    <button
      class={["btn", { primary: only }]}
      title="Change the code on a new branch and open a pull request"
      disabled={busy || !text.trim()}
      onclick={() => submit("fix")}>Open a PR</button
    >
  {/if}
</div>
