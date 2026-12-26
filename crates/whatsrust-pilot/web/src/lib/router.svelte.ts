import { mayLeave, unsaved } from "./unsaved.svelte";

export type Route =
  | { view: "inbox" | "today" | "requests" | "jobs" | "usage" | "audit" | "settings" }
  | { view: "chat"; jid: string }
  | { view: "job"; id: number };

const PAGES = ["today", "requests", "jobs", "usage", "audit", "settings"] as const;

export function parseRoute(hash: string): Route {
  const path = hash.replace(/^#\/?/, "");
  if (path.startsWith("chat/")) {
    try {
      return { view: "chat", jid: decodeURIComponent(path.slice(5)) };
    } catch {
      return { view: "inbox" };
    }
  }
  if (path.startsWith("job/")) return { view: "job", id: Number(path.slice(4)) };
  if (path === "digest") return { view: "today" }; // its old name
  const page = PAGES.find((p) => p === path);
  return { view: page ?? "inbox" };
}

export const router = $state<{ route: Route }>({ route: parseRoute(location.hash) });

window.addEventListener("hashchange", async (e) => {
  const next = location.hash;
  if (unsaved.size) {
    // Stay on the form until the owner decides.
    history.replaceState(null, "", e.oldURL);
    if (!(await mayLeave())) return;
    unsaved.clear();
    history.pushState(null, "", next || "#/");
  }
  router.route = parseRoute(next);
});
