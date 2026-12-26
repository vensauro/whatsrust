<script lang="ts">
  import { dismiss, ui, type OpenDialog } from "../lib/ui.svelte";

  function modal(el: HTMLDialogElement) {
    el.showModal();
  }

  function submit(e: SubmitEvent, d: OpenDialog) {
    e.preventDefault();
    const form = new FormData(e.currentTarget as HTMLFormElement);
    d.resolve(Object.fromEntries((d.fields ?? []).map((f) => [f.name, String(form.get(f.name) ?? "")])));
  }
</script>

{#if ui.dialog}
  {const d = $derived(ui.dialog)}
  {#key d}
    <dialog {@attach modal} aria-labelledby="dialog-title" oncancel={(e) => { e.preventDefault(); d.resolve(null); }}>
      <form onsubmit={(e) => submit(e, d)}>
        <h2 id="dialog-title">{d.title}</h2>
        {#if d.message}<p>{d.message}</p>{/if}
        {#if d.quote}<div class="quote">{d.quote}</div>{/if}
        {#each d.fields ?? [] as f (f.name)}
          <label class="field">
            <span class="field-label">{f.label}</span>
            {#if f.type === "textarea"}
              <textarea name={f.name} rows="3" required={f.required} value={f.value ?? ""}></textarea>
            {:else}
              <input name={f.name} type={f.type ?? "text"} required={f.required} value={f.value ?? ""} />
            {/if}
          </label>
        {/each}
        <div class="controls end">
          <button type="button" class="btn" onclick={() => d.resolve(null)}>{d.cancel ?? "Cancel"}</button>
          <button type="submit" class="btn {d.danger ? 'danger' : 'primary'}">{d.ok}</button>
        </div>
      </form>
    </dialog>
  {/key}
{/if}

<div class="toasts" aria-live="polite">
  {#each ui.toasts as t (t.id)}
    <div class="toast {t.kind}" role={t.kind === "error" ? "alert" : "status"}>
      <span>{t.text}</span>
      {#if t.action}
        {const action = $derived(t.action)}
        <button class="link act" onclick={() => { dismiss(t.id); action.run(); }}>{action.label}</button>
      {/if}
      <button class="link" aria-label="Dismiss" onclick={() => dismiss(t.id)}>✕</button>
    </div>
  {/each}
</div>

<style>
  dialog {
    width: min(480px, calc(100vw - 32px)); padding: 20px; color: var(--text); background: var(--panel);
    border: 1px solid var(--line); border-radius: 12px; box-shadow: var(--shadow);
  }
  dialog::backdrop { background: rgb(0 0 0 / .45); }
  form { display: flex; flex-direction: column; gap: 12px; }
  p { margin: 0; }
  .quote {
    white-space: pre-wrap; overflow-wrap: anywhere; max-height: 40vh; overflow: auto;
    padding: 10px 12px; border-radius: 8px; background: var(--me);
  }
  .end { justify-content: flex-end; margin: 4px 0 0; }
  .toasts { position: fixed; right: 16px; bottom: 16px; z-index: 10; display: flex; flex-direction: column; gap: 8px; }
  .toast {
    display: flex; gap: 12px; align-items: flex-start; max-width: min(420px, calc(100vw - 32px));
    padding: 10px 14px; border-radius: 8px; border: 1px solid var(--line); background: var(--panel);
    box-shadow: var(--shadow); overflow-wrap: anywhere;
  }
  .toast.error { background: var(--danger-soft); color: var(--danger); border-color: transparent; }
  .toast span { flex: 1; }
  .toast button { color: inherit; }
  .toast .act { font-weight: 600; text-decoration: underline; }
  /* At the top on narrow screens, where the bottom has the send button. */
  @media (max-width: 900px) { .toasts { bottom: auto; top: 56px; } }
</style>
