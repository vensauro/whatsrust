import { SvelteMap } from "svelte/reactivity";
import { confirmed } from "./ui.svelte";

/** Forms with changes that were not saved: a key for each, and the settings page it is on. */
export const unsaved = new SvelteMap<symbol, string>();

/** Whether the owner accepts losing them. */
export async function mayLeave(): Promise<boolean> {
  return (
    !unsaved.size ||
    (await confirmed({
      title: "Leave without saving?",
      message: "Your changes on the Settings page will be lost.",
      ok: "Leave",
      danger: true,
    }))
  );
}

window.addEventListener("beforeunload", (e) => {
  if (unsaved.size) e.preventDefault();
});
