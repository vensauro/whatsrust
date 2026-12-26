<script lang="ts">
  import type { Snippet } from "svelte";
  import type { ClassValue } from "svelte/elements";

  let { label, title, class: cls = "btn", text, children }: {
    /** What it holds, for screen readers and the tooltip. */
    label: string;
    title?: string;
    class?: ClassValue;
    /** On the button; "⋯" when absent. */
    text?: Snippet;
    /** Gets a function that closes the menu. */
    children: Snippet<[() => void]>;
  } = $props();

  let open = $state(false);
  let button: HTMLButtonElement;
  let panel = $state<HTMLDivElement>();

  const close = () => (open = false);

  // In the top layer, so a scrolling panel or a faded card never cuts it.
  function place(el: HTMLDivElement) {
    el.showPopover?.();
    const at = button.getBoundingClientRect();
    const below = at.bottom + 4;
    el.style.left = `${Math.max(8, Math.min(at.right - el.offsetWidth, innerWidth - el.offsetWidth - 8))}px`;
    el.style.top = `${below + el.offsetHeight > innerHeight ? Math.max(8, at.top - el.offsetHeight - 4) : below}px`;
    el.querySelector<HTMLElement>("a, button, select")?.focus({ preventScroll: true });
  }

  const outside = (e: Event) => !(e.target instanceof Node && (panel?.contains(e.target) || button.contains(e.target)));

  $effect(() => {
    if (!open) return;
    const press = (e: Event) => outside(e) && close();
    const scroll = (e: Event) => outside(e) && close();
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      close();
      button.focus();
    };
    addEventListener("pointerdown", press, true);
    addEventListener("focusin", press);
    addEventListener("scroll", scroll, true);
    addEventListener("resize", close);
    addEventListener("keydown", key);
    return () => {
      removeEventListener("pointerdown", press, true);
      removeEventListener("focusin", press);
      removeEventListener("scroll", scroll, true);
      removeEventListener("resize", close);
      removeEventListener("keydown", key);
    };
  });
</script>

<button bind:this={button} type="button" class={cls} aria-label={text ? undefined : label} title={title ?? (text ? undefined : label)} aria-expanded={open} onclick={() => (open = !open)}>
  {#if text}{@render text()}{:else}⋯{/if}
</button>
{#if open}
  <div class="menu" popover="manual" role="group" aria-label={label} bind:this={panel} {@attach place}>
    {@render children(close)}
  </div>
{/if}

<style>
  .menu {
    position: fixed; inset: auto; margin: 0; min-width: 190px; max-width: calc(100vw - 16px); padding: 6px;
    flex-direction: column; gap: 2px; color: var(--text); background: var(--panel);
    border: 1px solid var(--line); border-radius: 8px; box-shadow: var(--shadow); font-size: 14px; font-weight: 400;
  }
  .menu:popover-open { display: flex; }
  .menu :global(.item) {
    display: block; width: 100%; padding: 9px 10px; border: 0; border-radius: 6px; background: none; color: inherit;
    font: inherit; text-align: left; cursor: pointer;
  }
  .menu :global(.item:hover:enabled), .menu :global(a.item:hover), .menu :global(.item.active) { background: var(--bg); }
  .menu :global(.item:disabled) { opacity: .55; cursor: default; }
  .menu :global(.field) { padding: 8px 10px; }
</style>
