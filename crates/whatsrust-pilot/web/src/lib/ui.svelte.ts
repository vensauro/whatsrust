import { errorText } from "./api";

// Dialogs and notices drawn by components/Overlays.svelte, in place of alert/confirm/prompt.

export interface DialogField {
  name: string;
  label: string;
  value?: string;
  type?: "text" | "date" | "textarea";
  required?: boolean;
}

export interface DialogOptions {
  title: string;
  message?: string;
  /** Text shown exactly as given, e.g. the message about to be sent. */
  quote?: string;
  fields?: DialogField[];
  ok: string;
  danger?: boolean;
}

export type DialogValues = Record<string, string>;
export interface OpenDialog extends DialogOptions { resolve: (values: DialogValues | null) => void }
export interface Toast { id: number; kind: "error" | "info"; text: string }

export const ui = $state<{ dialog: OpenDialog | null; toasts: Toast[] }>({ dialog: null, toasts: [] });

/** Resolves with the field values, or null when cancelled. */
export function ask(options: DialogOptions): Promise<DialogValues | null> {
  ui.dialog?.resolve(null);
  return new Promise((resolve) => {
    ui.dialog = {
      ...options,
      resolve: (values) => {
        ui.dialog = null;
        resolve(values);
      },
    };
  });
}

export async function confirmed(options: DialogOptions): Promise<boolean> {
  return (await ask(options)) !== null;
}

let nextId = 1;

export function dismiss(id: number) {
  ui.toasts = ui.toasts.filter((t) => t.id !== id);
}

/** Errors stay until dismissed; other notices go away by themselves. */
export function toast(text: string, kind: Toast["kind"] = "info") {
  const id = nextId++;
  ui.toasts.push({ id, kind, text });
  if (kind === "info") setTimeout(() => dismiss(id), 4000);
}

/** Run an action; a failure is shown as a notice. Returns whether it worked. */
export async function attempt(action: () => Promise<unknown>, prefix = ""): Promise<boolean> {
  try {
    await action();
    return true;
  } catch (e) {
    toast(prefix + errorText(e), "error");
    return false;
  }
}
