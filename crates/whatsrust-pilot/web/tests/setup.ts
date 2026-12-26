import { cleanup } from "@testing-library/svelte";
import { afterEach, vi } from "vitest";

// Browser APIs jsdom does not have.
HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
  this.setAttribute("open", "");
};
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

export class FakeEvents extends EventTarget {
  static last: FakeEvents;
  constructor() {
    super();
    FakeEvents.last = this;
  }
  close() {}
}
vi.stubGlobal("EventSource", FakeEvents);

afterEach(cleanup);
