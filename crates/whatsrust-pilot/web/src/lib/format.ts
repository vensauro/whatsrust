import type { Chat, Job } from "./types";

export function fmtTime(ts: number | null | undefined): string {
  if (!ts) return "";
  const d = new Date(ts * 1000);
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === new Date().toDateString()) return time;
  return d.toLocaleDateString([], { day: "2-digit", month: "short" }) + " " + time;
}

export function chatName(c: { name: string | null; jid: string }): string {
  return c.name || c.jid.split("@")[0];
}

export function chatHref(jid: string): string {
  return "#/chat/" + encodeURIComponent(jid);
}

export function needsAttention(c: Chat): boolean {
  return c.unread > 0 || (!!c.intent && c.intent !== "none");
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
