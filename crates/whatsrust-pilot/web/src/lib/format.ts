import type { Chat, Job } from "./types";

// The interface is in English, so dates are too, whatever the browser's language.
const LOCALE = "en-GB";

export function fmtTime(ts: number | null | undefined): string {
  if (!ts) return "";
  const d = new Date(ts * 1000);
  const time = fmtClock(ts);
  if (d.toDateString() === new Date().toDateString()) return time;
  return d.toLocaleDateString(LOCALE, { day: "2-digit", month: "short" }) + " " + time;
}

export function fmtClock(ts: number): string {
  return new Date(ts * 1000).toLocaleTimeString(LOCALE, { hour: "2-digit", minute: "2-digit" });
}

/** The heading above a day's messages. */
export function fmtDay(ts: number): string {
  const d = new Date(ts * 1000);
  const now = new Date();
  if (d.toDateString() === now.toDateString()) return "Today";
  now.setDate(now.getDate() - 1);
  if (d.toDateString() === now.toDateString()) return "Yesterday";
  const year = d.getFullYear() === new Date().getFullYear() ? undefined : "numeric";
  return d.toLocaleDateString(LOCALE, { weekday: "short", day: "numeric", month: "short", year });
}

/** Today as the server writes dates: YYYY-MM-DD, local time. */
export function today(): string {
  const d = new Date();
  return [d.getFullYear(), d.getMonth() + 1, d.getDate()].map((n) => String(n).padStart(2, "0")).join("-");
}

/** A YYYY-MM-DD date for reading. */
export function fmtDate(day: string): string {
  const d = new Date(`${day}T00:00`);
  if (isNaN(d.getTime())) return day;
  const year = day.slice(0, 4) === today().slice(0, 4) ? undefined : "numeric";
  return d.toLocaleDateString(LOCALE, { day: "numeric", month: "short", year });
}

export function chatName(c: { name: string | null; jid: string }): string {
  return c.name || c.jid.split("@")[0];
}

export function chatHref(jid: string): string {
  return "#/chat/" + encodeURIComponent(jid);
}

/** Someone waits for the owner: a reply, a change, an answer. */
export function asksSomething(c: Chat): boolean {
  return !!c.intent && c.intent !== "none";
}

export function needsAttention(c: Chat): boolean {
  return c.unread > 0 || c.has_draft || asksSomething(c);
}

const JOB_KINDS: Record<string, string> = { ask: "Question", pr: "Code change", do: "Folder work", run: "Approved plan" };

export function jobKind(command: string): string {
  return JOB_KINDS[command] ?? `/${command}`;
}

export function clipText(s: string, n: number): string {
  return s.length > n ? s.slice(0, n) + "…" : s;
}

export function duration(j: Job, now: number): string {
  if (!j.started_at) return "";
  const secs = Math.max(0, (j.finished_at || now) - j.started_at);
  return secs < 60 ? `${secs}s` : `${Math.floor(secs / 60)}m ${secs % 60}s`;
}

/** Queued for more than 10 minutes: the worker is busy with another job, or it is not running. */
export function stuck(j: Job, now: number): boolean {
  return j.status === "queued" && now - j.created_at > 600;
}

/** A job on several repositories has one pull request for each, one URL per line. */
export function prUrls(s: string | null | undefined): string[] {
  return (s ?? "").split("\n").filter(Boolean);
}

export const PERIODS: [number, string][] = [
  [1, "Last 24 hours"],
  [3, "Last 3 days"],
  [7, "Last 7 days"],
  [30, "Last 30 days"],
];
