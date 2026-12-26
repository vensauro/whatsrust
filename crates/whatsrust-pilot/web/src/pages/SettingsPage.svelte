<script lang="ts">
  import KeyValues from "../components/KeyValues.svelte";
  import SettingsCard from "../components/SettingsCard.svelte";
  import { checkbox, checks, list, number, select, text, type FormField } from "../lib/forms";
  import { Resource } from "../lib/resource.svelte";
  import type { AgentSettings, Folder, ProjectSettings, SenderSettings, Settings } from "../lib/types";

  // Loaded once: a live refresh has nothing to add while the owner edits.
  const settings = new Resource<Settings>();
  void settings.load("/api/settings");

  const LEVELS: [string, string][] = [
    ["0", "0 · store only"],
    ["1", "1 · summaries and tags"],
    ["2", "2 · + reply drafts"],
    ["3", "3 · + agent answers"],
  ];

  function projectFields(s: Settings, p?: ProjectSettings): FormField[] {
    const agents: [string, string][] = [["", "none"], ...s.agents.map((a): [string, string] => [a.id, `${a.id} (${a.kind})`])];
    return [
      ...(p ? [] : [text("id", "Id", "", { placeholder: "short id, e.g. shop", hint: "Used by /ask <id>; cannot change later." })]),
      text("name", "Name", p?.name),
      text("description", "Description", p?.description, { hint: "Helps the classifier and the agents." }),
      text("workdir", "Folder", p?.workdir, { placeholder: "C:/path/to/project", hint: "A git checkout if it has an agent." }),
      text("brief", "Brief file", p?.brief, { placeholder: "PROJECT.md", hint: "Optional context file inside the folder." }),
      select("automation", "Automation", LEVELS, String(p?.automation ?? 1)),
      list("chats", "Chats", p?.chats, { hint: "JIDs that always belong here, comma separated." }),
      list("labels", "WhatsApp labels", p?.labels),
      list("keywords", "Keywords", p?.keywords, { hint: "Hints for the classifier." }),
      select("agent", "Agent", agents, p?.agent ?? ""),
      checkbox("pr.enabled", "Allow /pr: the agent works on a new branch and opens a pull request", p?.pr),
      text("pr.base", "Base branch for pull requests", p?.pr_base || "main"),
      text("pr.test_command", "Test command for pull requests", p?.test_command, {
        placeholder: "cargo test",
        hint: "Run before the PR; failing tests make it a draft.",
      }),
    ];
  }

  function folderFields(s: Settings, f?: Folder): FormField[] {
    const agents: [string, string][] = [["", "default"], ...s.agents.map((a): [string, string] => [a.id, `${a.id} (${a.kind})`])];
    return [
      ...(f ? [] : [text("id", "Id", "", { placeholder: "short name, e.g. notes", hint: "What you call it on WhatsApp; cannot change later." })]),
      text("path", "Folder", f?.path, { placeholder: "C:/path/to/folder", hint: "Must exist. Not one that holds the pilot's own files." }),
      select("agent", "Agent for /do", agents, f?.agent ?? ""),
    ];
  }

  function senderFields(s: Settings, x?: SenderSettings): FormField[] {
    return [
      ...(x ? [] : [text("jid", "Number or JID", "", { placeholder: "5511999999999" })]),
      text("name", "Name", x?.name),
      checks("allow", "Commands", s.commands.map((c): [string, string] => [c, "/" + c]), x?.allow ?? []),
    ];
  }

  function agentFields(s: Settings, a?: AgentSettings): FormField[] {
    return [
      ...(a ? [] : [text("id", "Id", "", { placeholder: "claude" })]),
      select("kind", "Kind", s.agent_kinds.map((k): [string, string] => [k, k]), a?.kind ?? "claude"),
      text("model", "Model", a?.model, { placeholder: "CLI default" }),
      number("timeout_secs", "Timeout (s)", a?.timeout_secs ?? 1800, { min: 30 }),
      text("api_key_env", "API key variable", a?.api_key_env, { placeholder: "empty: use the CLI's own login" }),
    ];
  }

  interface Section { heading: string; section: string; title: string; subtitle: string; fields: FormField[]; note?: string }

  function sections(s: Settings): Section[] {
    const { llm, local, triage, assistant, morning, requests, jobs } = s;
    return [
      {
        heading: "LLM (summaries, tags, drafts)", section: "llm", title: llm.model,
        subtitle: `key ${llm.api_key_env}: ${llm.key_found ? "found" : "NOT FOUND"}`,
        fields: [
          text("model", "Model", llm.model),
          text("base_url", "Endpoint", llm.base_url, { hint: "OpenAI-compatible base URL." }),
          text("api_key_env", "API key variable", llm.api_key_env, {
            hint: "Read from the environment or .env; the key itself never goes in pilot.toml.",
          }),
          select("reasoning_effort", "Reasoning effort", [["", "default"], ["low", "low"], ["medium", "medium"], ["high", "high"]], llm.reasoning_effort ?? ""),
          number("max_daily_tokens", "Daily token cap", llm.max_daily_tokens, { min: 0 }),
          number("max_daily_usd", "Daily USD cap", llm.max_daily_usd, {
            min: 0, step: "any", hint: llm.priced ? undefined : "Only applies when prices are set in the file.",
          }),
          number("timeout_secs", "Timeout (s)", llm.timeout_secs, { min: 5 }),
        ],
      },
      {
        heading: "AI on this computer", section: "local", title: local.enabled ? local.model : "Off",
        subtitle: local.only ? "the only AI in use, no cloud" : local.enabled ? local.base_url : "for private chats and videos",
        fields: [
          checkbox("enabled", "Use a model on this computer (LM Studio, Unsloth, llama.cpp)", local.enabled),
          checkbox("only", "Use only this AI: no chat goes to a cloud model, and agents are off", local.only),
          checkbox("thinking", "Let it think first: more reliable, slower", local.thinking),
          text("base_url", "Endpoint", local.base_url, { hint: "Must be on this computer. LM Studio: http://127.0.0.1:1234/v1" }),
          text("model", "Model", local.model),
          text("api_key_env", "API key variable", local.api_key_env, {
            placeholder: "empty: no key", hint: "Name of the variable in .env, only if the server wants a key.",
          }),
          checkbox("video", "Describe received videos with it, in every chat with AI on", local.video),
          number("video_frames", "Pictures per video", local.video_frames, { min: 1, max: 32, hint: "More pictures see more, and take longer." }),
          text("video_language", "Language of the descriptions", local.video_language, { placeholder: "same as the video" }),
          number("timeout_secs", "Timeout (s)", local.timeout_secs, { min: 5 }),
        ],
      },
      {
        heading: "Triage", section: "triage", title: triage.enabled ? "On" : "Off", subtitle: `debounce ${triage.debounce_secs}s`,
        fields: [
          checkbox("enabled", "Summarize and tag chats automatically", triage.enabled),
          checkbox("include_groups", "Include groups", triage.include_groups),
          checkbox("classify_unassigned", "Ask the LLM which project an untagged chat belongs to", triage.classify_unassigned),
          number("debounce_secs", "Debounce (s)", triage.debounce_secs, { min: 0, hint: "Wait for a pause in the conversation." }),
          number("confidence_threshold", "Confidence threshold", triage.confidence_threshold, {
            min: 0, max: 1, step: "any", hint: "Below it, a project is only a suggestion.",
          }),
          number("max_age_hours", "Max age (h)", triage.max_age_hours, { min: 1 }),
          number("context_messages", "Context messages", triage.context_messages, { min: 1 }),
        ],
      },
      {
        heading: "WhatsApp assistant", section: "assistant", title: assistant.enabled ? "On" : "Off",
        subtitle: "talk to the pilot in your own chat",
        fields: [
          checkbox("enabled", "Answer what I write in my own chat, and send a draft when I reply ok", assistant.enabled),
          checkbox("offer_drafts", "Also show there the drafts the pilot writes by itself", assistant.offer_drafts),
        ],
      },
      {
        heading: "Morning summary", section: "morning", title: morning.enabled ? `On, at ${morning.time}` : "Off",
        subtitle: morning.weekends ? "every day" : "Monday to Friday",
        fields: [
          checkbox("enabled", "Send me what needs me today, in my own chat", morning.enabled),
          text("time", "Time", morning.time, { placeholder: "08:00", hint: "This computer's time, HH:MM." }),
          checkbox("weekends", "Also on Saturday and Sunday", morning.weekends),
        ],
      },
      {
        heading: "Requests", section: "requests", title: requests.enabled ? "On" : "Off", subtitle: `files from ${requests.files_dir}`,
        fields: [
          checkbox("enabled", "Find what people ask me for in the conversations, and notice when it was delivered", requests.enabled),
        ],
      },
      {
        heading: "Agent jobs", section: "jobs", title: `${jobs.max_concurrent} at a time`,
        subtitle: `ask ${jobs.ask_timeout_secs}s · pr, do ${jobs.fix_timeout_secs}s`, note: `Worktrees: ${jobs.worktree_dir}`,
        fields: [
          number("max_concurrent", "Jobs at the same time", jobs.max_concurrent, { min: 1, max: 8 }),
          number("ask_timeout_secs", "/ask time limit (s)", jobs.ask_timeout_secs, { min: 30 }),
          number("fix_timeout_secs", "/pr and /do time limit (s)", jobs.fix_timeout_secs, { min: 60 }),
        ],
      },
    ];
  }
</script>

<div class="page">
  <h2>Settings</h2>
  {#if settings.error}<p class="error">{settings.error}</p>{/if}
  {#if settings.data}
    {const s = $derived(settings.data)}
    {const common = $derived({ readonly: !s.editable, onsaved: (fresh: Settings) => settings.set(fresh) })}
    <p class="muted">
      {#if s.editable}
        Changes are saved to <code>{s.config_path || "pilot.toml"}</code> (your comments are kept), checked first, and apply at once.
      {:else}
        Read-only: this pilot was not started from a config file.
      {/if}
    </p>
    {#if s.config_error}
      <div class="error-box prose"><strong>The file on disk is invalid; the previous config is still in use:</strong> {s.config_error}</div>
    {/if}

    <h3>Projects</h3>
    {#each s.projects as p (p.id)}
      <SettingsCard
        title={p.name}
        subtitle="{p.id} · automation {p.automation}{p.agent ? ` · ${p.agent}` : ''}{p.pr ? ' · PRs' : ''}"
        fields={projectFields(s, p)}
        target={{ entry: "project", original: p.id }}
        {...common}
      />
    {/each}
    <!-- Keyed by the count, so the form is empty again after adding one. -->
    {#if s.editable}
      {#key s.projects.length}
        <SettingsCard title="+ Add project" open={!s.projects.length} fields={projectFields(s)} target={{ entry: "project", original: null }} {...common} />
      {/key}
    {/if}

    <h3>Folders</h3>
    <p class="muted small">
      Where you can ask on WhatsApp to create, read and change files. New files are created at once; replacing, moving or
      deleting asks you first, and old versions go to <code>{s.trash_dir}</code>. What it reads goes to the LLM.
    </p>
    {#each s.folders as f (f.id)}
      {#if f.own}
        <SettingsCard title={f.id} subtitle={f.path} fields={folderFields(s, f)} target={{ entry: "folder", original: f.id }} {...common} />
      {:else}
        <div class="box fixed">
          <strong>{f.id}</strong> <span class="muted small">{f.path}</span>
          <div class="muted small">The folder with files to send. Always open; set by requests.files_dir in the file.</div>
        </div>
      {/if}
    {/each}
    {#if s.editable}
      {#key s.folders.length}
        <SettingsCard title="+ Add folder" fields={folderFields(s)} target={{ entry: "folder", original: null }} {...common} />
      {/key}
    {/if}

    <h3>Who may send commands</h3>
    <p class="muted small">You (the owner) can always run every command. Everyone else is context only unless listed here.</p>
    {#each s.senders as x (x.jid)}
      <SettingsCard
        title={x.name || x.jid}
        subtitle={x.allow.map((c) => "/" + c).join(" ")}
        fields={senderFields(s, x)}
        note={x.jid}
        target={{ entry: "sender", original: x.jid }}
        {...common}
      />
    {/each}
    {#if s.editable}
      {#key s.senders.length}
        <SettingsCard title="+ Add contact" fields={senderFields(s)} target={{ entry: "sender", original: null }} {...common} />
      {/key}
    {/if}

    <h3>Agents</h3>
    <p class="muted small">The vendors' own CLIs, logged in by you. The pilot never reads their logins.</p>
    {#each s.agents as a (a.id)}
      <SettingsCard
        title={a.id}
        subtitle="{a.kind}{a.model ? ` · ${a.model}` : ''} · {a.permissions}"
        fields={agentFields(s, a)}
        note={`Permissions: ${a.permissions} (edit in the file: read, auto or full)${a.command ? ` · Command: ${a.command} (edit in the file)` : ""}`}
        target={{ entry: "agent", original: a.id }}
        {...common}
      />
    {/each}
    {#if s.editable}
      {#key s.agents.length}
        <SettingsCard title="+ Add agent" fields={agentFields(s)} target={{ entry: "agent", original: null }} {...common} />
      {/key}
    {/if}

    {#each sections(s) as x (x.section)}
      <h3>{x.heading}</h3>
      <SettingsCard title={x.title} subtitle={x.subtitle} fields={x.fields} note={x.note} target={{ section: x.section }} {...common} />
    {/each}

    <h3>Service</h3>
    <p class="muted small">These need a restart, so they are only edited in the file.</p>
    <KeyValues
      rows={[
        ["Daemon", s.pilot.whatsrust_url],
        ["UI bind", s.pilot.bind],
        ["UI token", s.pilot.ui_token ? "required" : "off (loopback only)"],
        ["Database", s.pilot.db],
        ["Owner JIDs", s.pilot.owner_jids.join(", ")],
        ["History window", `${s.ingest.backfill_days} days`],
      ]}
    />
  {:else if !settings.error}
    <p class="muted">Loading…</p>
  {/if}
</div>

<style>
  .fixed { margin: 0 0 8px; overflow-wrap: anywhere; }
</style>
