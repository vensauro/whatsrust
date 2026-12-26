import { fireEvent, render, screen, waitFor, within } from "@testing-library/svelte";
import { readFileSync } from "node:fs";
import { tick } from "svelte";
import { beforeEach, expect, test, vi } from "vitest";
import App from "../src/App.svelte";
import { mergeNewest } from "../src/lib/chat.svelte";
import { formValues, checkbox, checks, number, text } from "../src/lib/forms";
import { changed } from "../src/lib/live.svelte";
import { parseRoute, router } from "../src/lib/router.svelte";
import type { Message } from "../src/lib/types";

const msg = (n: number, ts = n): Message => ({
  id: `m${n}`, from_me: false, sender: "Ana", kind: "text", text: `message ${n}`, transcript: null, ts, edited: false, revoked: false,
});
const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => msg(from + i));

const draft = (id: number, body: string, file: object | null = null) => ({
  id, text: body, instruction: null, created_at: 1, file, request_id: null,
});

let jid = "";
let chats = 0;
let store: Message[];
let pending: ReturnType<typeof draft> | null;
let posts: { path: string; body: any }[];
let ai = "cloud";
let extra: object;
let failed = 0;
let settings: object;
let gate: Record<string, Promise<void>>;

function answer(url: URL): unknown {
  const brief = {
    jid, name: "Ana", is_group: false, last_message_at: 1, intent: null, unread: 0, project_id: null, project_source: null,
    suggested: null, summary: null, triaged: true, ai_off: false, ai, only_local: false, has_draft: pending !== null, ...extra,
  };
  const quiet = { ...brief, jid: "quiet@s.whatsapp.net", name: "Quiet", intent: null, unread: 0, has_draft: false };
  switch (url.pathname) {
    case "/api/inbox":
      return { missed: [], groups: [{ project: null, chats: [quiet, brief] }], ai_off: [], failed_sends_24h: failed, last_failed_id: 41 };
    case "/api/chat": {
      const before = Number(url.searchParams.get("before") ?? Infinity);
      const limit = Number(url.searchParams.get("limit") ?? 100);
      return {
        chat: brief, project_confidence: null, summary: null, draft: pending, requests: [], projects: [], agent: null, fix: false, jobs: [],
        messages: store.filter((m) => m.ts < before).slice(-limit),
      };
    }
    case "/api/requests": return { requests: [], reminders: [] };
    case "/api/jobs": return { jobs: [], projects: [] };
    case "/api/digest": return { needs: 0, chats: [] };
    case "/api/settings": return settings;
    case "/api/draft/generate": pending = draft(9, "fresh AI text"); return { ok: true };
    case "/api/draft/discard": pending = null; return { ok: true };
    case "/api/draft/restore": pending = draft(7, "AI text"); return { ok: true };
    case "/api/chat/done": return { ok: true, was: "needs_reply", draft: false };
    default: return { ok: true };
  }
}

beforeEach(() => {
  jid = `${++chats}@s.whatsapp.net`; // what is typed is remembered per chat
  store = range(1, 300);
  pending = null;
  ai = "cloud";
  extra = {};
  failed = 0;
  posts = [];
  gate = {};
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    const url = new URL(path, "http://pilot");
    if (init?.method === "POST") posts.push({ path, body: JSON.parse(String(init.body)) });
    await gate[url.pathname];
    return new Response(JSON.stringify(answer(url)));
  });
});

const go = (hash: string) => (router.route = parseRoute(hash));
const shown = () => document.querySelectorAll(".msg").length;
const box = () => screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Reply" });
const settle = async () => {
  await new Promise((r) => setTimeout(r, 20));
  await tick();
};

async function openChat() {
  go(`#/chat/${encodeURIComponent(jid)}`);
  render(App);
  await waitFor(() => expect(shown()).toBe(100));
}

test("a slow answer does not replace the page opened after it", async () => {
  let release!: () => void;
  gate["/api/requests"] = new Promise((r) => (release = r));
  go("#/requests");
  render(App);
  await settle();
  go("#/jobs");
  await screen.findByText("No jobs yet.");
  release();
  await settle();
  expect(screen.getByRole("heading", { level: 2 }).textContent).toBe("Jobs");
});

test("older messages stay after a live refresh", async () => {
  await openChat();
  await fireEvent.click(screen.getByText("Load older messages"));
  await waitFor(() => expect(shown()).toBe(199));
  store.push(msg(301));
  changed();
  await waitFor(() => expect(shown()).toBe(200));
  expect(screen.getByText("message 102")).toBeTruthy();
});

test("typed text survives a refresh and is sent only after the confirmation", async () => {
  pending = draft(7, "AI text");
  await openChat();
  expect(box().value).toBe("AI text");
  await fireEvent.input(box(), { target: { value: "my text" } });
  changed();
  await settle();
  expect(box().value).toBe("my text");

  await fireEvent.click(screen.getByText("Approve & Send"));
  let dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByText("my text")).toBeTruthy();
  await fireEvent.click(within(dialog).getByText("Cancel"));
  await settle();
  expect(posts).toEqual([]);

  await fireEvent.click(screen.getByText("Approve & Send"));
  dialog = await screen.findByRole("dialog");
  await fireEvent.click(within(dialog).getByRole("button", { name: "Send" }));
  await waitFor(() => expect(posts).toEqual([{ path: "/api/draft/send", body: { jid, text: "my text", draft_id: 7 } }]));
});

test("a draft that arrives while typing is not approved by accident", async () => {
  await openChat();
  await fireEvent.input(box(), { target: { value: "my text" } });
  pending = draft(8, "other text", { name: "contract.pdf", size: "1 MB" });
  changed();
  await screen.findByText(/There is a new AI draft/);
  await fireEvent.click(screen.getByRole("button", { name: "Send" }));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).queryByText(/contract.pdf/)).toBeNull();
  await fireEvent.click(within(dialog).getByRole("button", { name: "Send" }));
  await waitFor(() => expect(posts[0]?.body).toEqual({ jid, text: "my text", draft_id: null }));
});

test("a private chat goes to the cloud AI only after a confirmation", async () => {
  ai = "local";
  await openChat();
  await fireEvent.click(screen.getByRole("button", { name: "More for this chat" }));
  const select = screen.getByRole<HTMLSelectElement>("combobox", { name: "Which AI reads this chat" });
  expect(select.value).toBe("local");
  await fireEvent.change(select, { target: { value: "cloud" } });
  await fireEvent.click(within(await screen.findByRole("dialog")).getByText("Cancel"));
  await settle();
  expect(posts).toEqual([]);
  expect(select.value).toBe("local");
  await fireEvent.change(select, { target: { value: "cloud" } });
  await fireEvent.click(within(await screen.findByRole("dialog")).getByText("Use the cloud AI"));
  await waitFor(() => expect(posts).toEqual([{ path: "/api/chat/ai", body: { jid, mode: "cloud" } }]));
});

test("merging keeps older messages, unless there may be a gap", () => {
  expect(mergeNewest(range(1, 20), range(11, 25))).toEqual({ messages: range(1, 25), kept: true });
  expect(mergeNewest(range(1, 20), range(30, 40))).toEqual({ messages: range(30, 40), kept: false });
  // Same second as the first fresh one.
  expect(mergeNewest([msg(1, 5), msg(2, 5)], [msg(2, 5), msg(3, 6)]).messages.map((m) => m.id)).toEqual(["m1", "m2", "m3"]);
});

test("settings values are nested and typed", () => {
  expect(
    formValues([
      text("name", "", "Shop"),
      checkbox("pr.enabled", "", true),
      text("pr.base", "", "main"),
      { ...number("max", "", 1), value: null },
      checks("allow", "", [], ["ask"]),
    ]),
  ).toEqual({ name: "Shop", pr: { enabled: true, base: "main" }, max: null, allow: ["ask"] });
});

test("shared styles do not depend on the color scheme", () => {
  const css = readFileSync("src/app.css", "utf8");
  const dark = css.indexOf("@media (prefers-color-scheme: dark)");
  let depth = 0;
  let end = css.indexOf("{", dark);
  do {
    depth += css[end] === "{" ? 1 : css[end] === "}" ? -1 : 0;
    end++;
  } while (depth && end < css.length);
  expect(css.slice(end)).toContain(".btn.primary");
});

test("text replaced by a new draft can be brought back", async () => {
  await openChat();
  await fireEvent.input(box(), { target: { value: "my text" } });
  await fireEvent.click(screen.getByText("Help me answer"));
  await waitFor(() => expect(box().value).toBe("fresh AI text"));
  await fireEvent.click(screen.getByText("Undo"));
  await settle();
  expect(box().value).toBe("my text");
  // It is not the new draft, so sending it must not approve that one.
  await screen.findByText(/There is a new AI draft/);
});

test("a discarded draft comes back with the edits", async () => {
  pending = draft(7, "AI text");
  await openChat();
  await fireEvent.input(box(), { target: { value: "AI text, edited" } });
  await fireEvent.click(screen.getByText("Discard"));
  await waitFor(() => expect(box().value).toBe(""));
  await fireEvent.click(screen.getByText("Undo"));
  await screen.findByText("Approve & Send");
  expect(box().value).toBe("AI text, edited");
  expect(posts.map((p) => p.path)).toEqual(["/api/draft/discard", "/api/draft/restore"]);
});

test("Ctrl+Enter still asks before sending", async () => {
  await openChat();
  await fireEvent.input(box(), { target: { value: "my text" } });
  await fireEvent.keyDown(box(), { key: "Enter", ctrlKey: true });
  await screen.findByRole("dialog");
  expect(posts).toEqual([]);
});

test("a chat marked as done can be undone", async () => {
  extra = { intent: "needs_reply" };
  await openChat();
  await fireEvent.click(screen.getByText("✓ Done"));
  await fireEvent.click(await screen.findByText("Undo"));
  await waitFor(() =>
    expect(posts.map((p) => p.body)).toEqual([{ jid, draft_id: null }, { jid, draft_id: null, undo: "needs_reply" }]),
  );
});

test("the list starts with what needs the owner, and a search looks everywhere", async () => {
  extra = { unread: 2 };
  go("#/");
  render(App);
  await screen.findByText("Needs you (1)");
  expect(screen.queryByText("Quiet")).toBeNull();
  await fireEvent.input(screen.getByRole("searchbox"), { target: { value: "qui" } });
  await screen.findByText("Quiet");
  await fireEvent.input(screen.getByRole("searchbox"), { target: { value: "" } });
  await fireEvent.click(screen.getByRole("button", { name: "All" }));
  await screen.findByText("Quiet");
  expect(document.title).toBe("(1) Inbox · whatsrust pilot");
  await fireEvent.click(screen.getByRole("button", { name: "Needs you (1)" }));
});

test("failed sends are dismissed up to the newest one shown", async () => {
  failed = 2;
  go("#/today");
  render(App);
  await fireEvent.click(await screen.findByText("Dismiss"));
  await waitFor(() => expect(posts).toEqual([{ path: "/api/failed/dismiss", body: { id: 41 } }]));
});

test("leaving Settings with unsaved changes asks first", async () => {
  settings = {
    config_path: "pilot.toml", config_error: null, editable: true, commands: ["ask", "digest"], agent_kinds: ["claude"],
    pilot: { owner_jids: [] }, ingest: {}, triage: {}, llm: {}, local: {}, assistant: {}, morning: { time: "08:00" }, requests: {}, jobs: {},
    projects: [], folders: [], agents: [], senders: [{ jid: "1", name: "Ana", allow: ["ask"] }],
  };
  history.replaceState(null, "", "#/settings");
  go("#/settings");
  render(App);
  const time = await screen.findByDisplayValue("08:00");
  await fireEvent.input(time, { target: { value: "09:00" } });
  location.hash = "#/jobs";
  await fireEvent.click(within(await screen.findByRole("dialog")).getByText("Cancel"));
  await settle();
  expect([location.hash, router.route.view]).toEqual(["#/settings", "settings"]);
  location.hash = "#/jobs";
  await fireEvent.click(within(await screen.findByRole("dialog")).getByText("Leave"));
  await waitFor(() => expect([location.hash, router.route.view]).toEqual(["#/jobs", "jobs"]));
});
