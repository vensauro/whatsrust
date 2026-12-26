<script lang="ts">
  import type { OpenItem } from "../lib/types";
  let { items }: { items: OpenItem[] } = $props();
</script>

<ul class="plain">
  {#each items as i}
    <li>
      <span class="badge kind-{i.kind}">{i.kind}</span>
      {#if i.who === "me" || i.who === "them"}<span class="muted small">{i.who} ·</span>{/if}
      {i.text}
    </li>
  {/each}
</ul>
