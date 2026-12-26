<script lang="ts">
  import { api, errorText } from "../lib/api";
  import { formValues, type FormField } from "../lib/forms";
  import { changed } from "../lib/live.svelte";
  import { confirmed } from "../lib/ui.svelte";
  import type { Settings } from "../lib/types";

  let { title, subtitle = "", fields: initial, note, target, readonly, open = false, onsaved }: {
    title: string;
    subtitle?: string;
    fields: FormField[];
    /** Shown under the fields, for what can only be changed in the file. */
    note?: string;
    /** A section of pilot.toml, or one entry of a list (`original`: its key, null for a new one). */
    target: { section: string } | { entry: string; original: string | null };
    readonly: boolean;
    open?: boolean;
    onsaved: (s: Settings) => void;
  } = $props();

  // A copy to edit: saving another card must not wipe what is typed in this one.
  // svelte-ignore state_referenced_locally
  const fields = $state(initial.map((f) => ({ ...f })));
  let busy = $state(false);
  let status = $state<{ text: string; error?: boolean }>({ text: "" });

  const original = $derived("entry" in target ? target.original : null);

  async function post(path: string, body: unknown) {
    busy = true;
    status = { text: "Saving…" };
    try {
      const settings = await api<Settings>(path, body);
      status = { text: "Saved ✓" };
      onsaved(settings);
      changed();
    } catch (e) {
      status = { text: errorText(e), error: true };
    }
    busy = false;
  }

  function save(e: SubmitEvent) {
    e.preventDefault();
    const values = formValues($state.snapshot(fields) as FormField[]);
    void ("entry" in target
      ? post("/api/settings/entry", { ...target, values })
      : post("/api/settings/section", { ...target, values }));
  }

  async function remove() {
    if (!("entry" in target)) return;
    const { entry, original } = target;
    if (await confirmed({ title: `Delete ${entry} ${original}?`, message: "It is removed from pilot.toml.", ok: "Delete", danger: true }))
      await post("/api/settings/delete", { entry, key: original });
  }
</script>

<details {open}>
  <summary><strong>{title}</strong> <span class="muted small">{subtitle}</span></summary>
  <form onsubmit={save} oninput={() => (status = { text: "" })}>
    <fieldset disabled={readonly || busy}>
      {#each fields as f (f.name)}
        {#if f.type === "checkbox"}
          <label class="check"><input type="checkbox" bind:checked={f.value as boolean} /> {f.label}</label>
        {:else if f.type === "checks"}
          <div class="field" role="group" aria-label={f.label}>
            <span class="field-label">{f.label}</span>
            <div class="checks">
              {#each f.options ?? [] as [value, label] (value)}
                <label class="check"><input type="checkbox" {value} bind:group={f.value as string[]} /> {label}</label>
              {/each}
            </div>
          </div>
        {:else}
          <label class="field">
            <span class="field-label">{f.label}</span>
            {#if f.type === "select"}
              <select bind:value={f.value}>
                {#each f.options ?? [] as [value, label] (value)}<option {value}>{label}</option>{/each}
              </select>
            {:else if f.type === "number"}
              <input type="number" bind:value={f.value} min={f.min} max={f.max} step={f.step} />
            {:else}
              <input type="text" bind:value={f.value} placeholder={f.placeholder} />
            {/if}
            {#if f.hint}<span class="muted small">{f.hint}</span>{/if}
          </label>
        {/if}
      {/each}
      {#if note}<div class="muted small note">{note}</div>{/if}
      <div class="controls">
        <button class="btn primary" type="submit">Save</button>
        {#if original !== null}<button class="btn" type="button" onclick={remove}>Delete</button>{/if}
        <span class="small {status.error ? 'error' : 'muted'}" role="status">{status.text}</span>
      </div>
    </fieldset>
  </form>
</details>

<style>
  details { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; margin: 0 0 8px; }
  summary { cursor: pointer; padding: 10px 14px; list-style-position: inside; overflow-wrap: anywhere; }
  details[open] > summary { border-bottom: 1px solid var(--line); }
  fieldset { border: 0; margin: 0; padding: 12px 14px; display: flex; flex-direction: column; gap: 12px; max-width: 640px; min-width: 0; }
  .checks { display: flex; flex-wrap: wrap; gap: 6px 16px; }
  .note { overflow-wrap: anywhere; }
</style>
