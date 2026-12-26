import { untrack } from "svelte";

/** `tick` goes up whenever the pilot's data may have changed; `now` is the clock in seconds. */
export const live = $state({ connected: false, tick: 0, now: Math.floor(Date.now() / 1000) });

/** Refetch everything on screen, e.g. after an action. */
export function changed() {
  live.tick++;
}

/** Call from a component: runs `load` now, on every change, and when state read by `deps` changes. */
export function onLive(load: () => unknown, deps?: () => unknown) {
  $effect(() => {
    void live.tick;
    deps?.();
    untrack(load);
  });
}

/** Follow the pilot's event stream; returns a function that stops it. */
export function connect(): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let dropped = false;
  const es = new EventSource("/api/events");
  es.addEventListener("open", () => {
    live.connected = true;
    // Changes made while disconnected were not announced.
    if (dropped) changed();
    dropped = false;
  });
  es.addEventListener("error", () => {
    live.connected = false;
    dropped = true;
  });
  es.addEventListener("changed", () => {
    clearTimeout(timer);
    timer = setTimeout(changed, 400);
  });
  const clock = setInterval(() => (live.now = Math.floor(Date.now() / 1000)), 5000);
  return () => {
    es.close();
    clearTimeout(timer);
    clearInterval(clock);
  };
}
