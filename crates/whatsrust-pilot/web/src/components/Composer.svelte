<script lang="ts">
  import { api } from "../lib/api";
  import { composeFor } from "../lib/chat.svelte";
  import { chatName, fmtTime } from "../lib/format";
  import { changed } from "../lib/live.svelte";
  import { attempt, confirmed, toast } from "../lib/ui.svelte";
  import type { Chat, Draft } from "../lib/types";

  // The parent recreates this component for each chat, so `chat.jid` never changes here.
  let { chat, draft }: { chat: Chat; draft: Draft | null } = $props();

  // svelte-ignore state_referenced_locally
  const c = composeFor(chat.jid);
  const text = $derived(c.dirty ? c.text : (draft?.text ?? ""));
  // The text was written over another draft than the pending one, so it is sent on its own:
  // approving the new draft (and its file) needs the owner to look at it first.
  const diverged = $derived(c.dirty && c.draftId !== (draft?.id ?? null));
  const approving = $derived(diverged ? null : draft);

  // Nothing the owner wrote, or was reading, goes away for good.
  const before = (label: string) => ({ label, text, dirty: true, draftId: c.dirty ? c.draftId : (draft?.id ?? null) });

  async function undo() {
    const u = c.undo;
    if (!u) return;
    c.undo = null;
    let { text: old, dirty, draftId } = u;
    if (u.restore !== undefined) {
      let back = false;
      const id = u.restore;
      const asked = await attempt(async () => (back = (await api<{ ok: boolean }>("/api/draft/restore", { jid: chat.jid, id })).ok));
      if (!asked) return void (c.undo = u);
      // The chat has another draft by now: bring back only the words.
      if (!back) [dirty, draftId] = [old !== "", null];
    } else if (c.dirty) {
      c.undo = before("Your text was replaced.");
    }
    c.text = dirty ? old : "";
    c.dirty = dirty;
    c.draftId = dirty ? draftId : null;
    changed();
  }

  function useNewDraft() {
    c.undo = before("Your text was replaced.");
    c.reset();
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== "Enter" || !(e.ctrlKey || e.metaKey)) return;
    e.preventDefault();
    void send();
  }

  async function send() {
    const body = text.trim();
    const d = approving;
    if (c.busy || (!body && !d?.file)) return;
    // The click is the approval; the dialog guards against a stray click.
    const ok = await confirmed({
      title: `Send to ${chatName(chat)}?`,
      message: d?.file ? `📎 ${d.file.name} (${d.file.size})` : undefined,
      quote: body,
      ok: "Send",
    });
    if (!ok || c.busy) return;
    c.busy = "Sending…";
    const sent = await attempt(
      () => api("/api/draft/send", { jid: chat.jid, text: body, draft_id: d?.id ?? null }),
      "Not sent: ",
    );
    if (sent) {
      c.reset();
      c.undo = null;
      toast("Sent");
    }
    c.busy = "";
    changed();
  }

  async function generate() {
    const old = text.trim() ? before("Your previous text was replaced.") : null;
    c.busy = "Drafting…";
    const ok = await attempt(
      () => api("/api/draft/generate", { jid: chat.jid, instruction: c.instruction || null }),
      "Draft failed: ",
    );
    if (ok) {
      c.reset();
      c.undo = old;
    }
    c.busy = "";
    changed();
  }

  async function discard(id: number) {
    const old = { label: "Draft discarded.", text, dirty: c.dirty, draftId: c.draftId, restore: id };
    // Text written apart from this draft stays.
    const own = diverged;
    if (await attempt(() => api("/api/draft/discard", { id }))) {
      if (own) c.draftId = null;
      else c.reset();
      c.undo = own ? { ...old, draftId: null } : old;
    }
    changed();
  }
</script>

<section class="composer" aria-label="Reply">
  {#if draft}
    <div class="muted small origin">
      <span class="badge intent-request_change">AI draft</span>
      {fmtTime(draft.created_at)}
      {#if draft.instruction}· “{draft.instruction}”{/if}
      {#if c.dirty && !diverged}· edited{/if}
      {#if draft.request_id}· delivers request #{draft.request_id}{/if}
      {#if draft.file}<span class="file">📎 {draft.file.name} ({draft.file.size})</span>{/if}
    </div>
  {/if}
  {#if diverged}
    <div class="warn-box small">
      {#if draft}
        There is a new AI draft. What you typed is sent as a separate message.
        <button class="link" onclick={useNewDraft}>Use the new draft</button>
      {:else}
        The draft you were editing is no longer waiting: it may have been sent. Check the conversation before sending this.
      {/if}
    </div>
  {/if}
  {#if c.undo}
    <div class="muted small" role="status">{c.undo.label} <button class="link" onclick={undo}>Undo</button></div>
  {/if}
  <textarea
    rows="3"
    aria-label="Reply"
    placeholder={chat.ai_off ? "Write a reply" : "Write a reply, or let the AI draft one"}
    disabled={c.busy !== ""}
    value={text}
    {onkeydown}
    oninput={(e) => c.type(e.currentTarget.value, draft?.id ?? null)}
  ></textarea>
  <div class="actions">
    {#if !chat.ai_off}
      <input
        type="text"
        aria-label="Instruction for the AI"
        placeholder="Instruction for the AI (optional)"
        bind:value={c.instruction}
      />
      <button class="btn" disabled={c.busy !== ""} onclick={generate}>
        {c.busy === "Drafting…" ? c.busy : draft ? "Regenerate" : "Help me answer"}
      </button>
    {/if}
    {#if draft}<button class="btn" disabled={c.busy !== ""} onclick={() => discard(draft.id)}>Discard</button>{/if}
    <button class="btn primary" title="Ctrl+Enter" disabled={c.busy !== "" || (!text.trim() && !approving?.file)} onclick={send}>
      {c.busy === "Sending…" ? c.busy : approving ? "Approve & Send" : "Send"}
    </button>
  </div>
</section>

<style>
  .composer {
    flex: none; display: flex; flex-direction: column; gap: 8px; padding: 12px 16px;
    background: var(--panel); border-top: 1px solid var(--line);
  }
  .origin { display: flex; gap: 6px; flex-wrap: wrap; align-items: center; }
  .file { color: var(--text); }
  textarea { max-height: 40vh; }
  .actions { display: flex; gap: 8px; flex-wrap: wrap; }
  .actions input { flex: 1; min-width: 160px; font-size: 12px; }
  .actions .primary { margin-left: auto; }
  .warn-box { margin: 0; }
</style>
