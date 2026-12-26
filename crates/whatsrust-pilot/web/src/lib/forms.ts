// Settings forms are lists of fields. A field's name is the key sent to the server; "pr.enabled" nests.

export type FieldValue = string | number | boolean | string[] | null;

export interface FormField {
  name: string;
  value: FieldValue;
  type: "text" | "number" | "checkbox" | "select" | "checks";
  label: string;
  hint?: string;
  placeholder?: string;
  options?: [value: string, label: string][];
  min?: number;
  max?: number;
  step?: string;
  /** Rarely changed: shown under "Advanced". */
  advanced?: boolean;
}

type Extra = Partial<Pick<FormField, "hint" | "placeholder" | "min" | "max" | "step" | "advanced">>;

export const text = (name: string, label: string, value: string | null | undefined, extra: Extra = {}): FormField => ({
  type: "text", name, label, value: value ?? "", ...extra,
});
export const list = (name: string, label: string, value: string[] | undefined, extra: Extra = {}): FormField =>
  text(name, label, (value ?? []).join(", "), extra);
export const number = (name: string, label: string, value: number, extra: Extra = {}): FormField => ({
  type: "number", name, label, value, ...extra,
});
export const checkbox = (name: string, label: string, value: boolean | undefined, extra: Extra = {}): FormField => ({
  type: "checkbox", name, label, value: !!value, ...extra,
});
export const select = (name: string, label: string, options: [string, string][], value: string, extra: Extra = {}): FormField => ({
  type: "select", name, label, options, value, ...extra,
});
export const checks = (name: string, label: string, options: [string, string][], value: string[]): FormField => ({
  type: "checks", name, label, options, value: [...value],
});

/** The JSON object for the server: an emptied number is null, dotted names nest. */
export function formValues(fields: FormField[]): Record<string, unknown> {
  const out: Record<string, any> = {};
  for (const f of fields) {
    const parts = f.name.split(".");
    const last = parts.pop()!;
    let o = out;
    for (const p of parts) o = o[p] ??= {};
    o[last] = f.value ?? null;
  }
  return out;
}
