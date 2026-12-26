import { api, errorText } from "./api";

/** Data from the API. Only the newest request counts, so a slow old answer never replaces it. */
export class Resource<T> {
  data = $state.raw<T | null>(null);
  error = $state<string | null>(null);
  #seq = 0;

  async load(path: string): Promise<void> {
    const seq = ++this.#seq;
    try {
      const data = await api<T>(path);
      if (seq !== this.#seq) return;
      this.data = data;
      this.error = null;
    } catch (e) {
      if (seq === this.#seq) this.error = errorText(e);
    }
  }

  /** Use an answer that came another way; a request still running is ignored. */
  set(data: T) {
    this.#seq++;
    this.data = data;
    this.error = null;
  }
}
