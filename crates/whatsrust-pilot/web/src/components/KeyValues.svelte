<script lang="ts">
  let { rows }: { rows: ([string, string] | null)[] } = $props();
</script>

<table>
  <tbody>
    {#each rows as row}
      {#if row}<tr><th>{row[0]}</th><td>{row[1]}</td></tr>{/if}
    {/each}
  </tbody>
</table>

<style>
  table { border-collapse: collapse; }
  th { text-align: left; font-weight: 500; color: var(--muted); padding: 3px 16px 3px 0; vertical-align: top; white-space: nowrap; }
  td { padding: 3px 0; overflow-wrap: anywhere; }
</style>
