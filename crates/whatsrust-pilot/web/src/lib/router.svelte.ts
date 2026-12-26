export type Route =
  | { view: "inbox" | "digest" | "requests" | "jobs" | "usage" | "audit" | "settings" }
  | { view: "chat"; jid: string }
  | { view: "job"; id: number };

const PAGES = ["digest", "requests", "jobs", "usage", "audit", "settings"] as const;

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
  const page = PAGES.find((p) => p === path);
  return { view: page ?? "inbox" };
}

export const router = $state<{ route: Route }>({ route: parseRoute(location.hash) });

window.addEventListener("hashchange", () => (router.route = parseRoute(location.hash)));
