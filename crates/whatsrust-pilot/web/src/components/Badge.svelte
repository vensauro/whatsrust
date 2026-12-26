<script lang="ts" module>
  const INTENTS: Record<string, string> = {
    needs_reply: "needs reply",
    question_about_project: "question",
    request_change: "change request",
  };
  const JOB_ICONS: Record<string, string> = { queued: "⏳", running: "▶", done: "✓", failed: "!", cancelled: "■" };
</script>

<script lang="ts">
  let { intent, job }: { intent?: string | null; job?: string } = $props();
</script>

{#if job}
  <span class="badge job-{job}">{JOB_ICONS[job] ?? ""} {job}</span>
{:else if intent && intent !== "none"}
  <span class="badge intent-{intent}">{INTENTS[intent] ?? intent}</span>
{/if}
