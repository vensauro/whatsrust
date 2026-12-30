# whatsrust-pilot

A companion service for the [whatsrust](../../README.md) WhatsApp bridge. It reads your chats
through the daemon's REST API and adds:

- **Triage**: each chat gets a project, a rolling summary, open items and an intent
  (needs reply, question, change request), using a cheap LLM (Gemini by default).
- **Assistant**: write to it in your own chat ("Message yourself"), in plain words. It looks
  things up in your chats and writes messages for you.
- **Drafts**: suggested replies you approve with an *ok* on WhatsApp or in the web UI. Nothing
  goes to a contact without your approval.
- **WhatsApp commands**: `/resume`, `/digest`, `/ask`, `/pr`... sent from your own WhatsApp,
  answered in your own chat ("Message yourself").
- **Agent jobs**: `/ask` runs a coding agent read-only on a project and returns its answer;
  `/pr` lets it change the code on a new branch and opens a pull request; `/do` lets it work
  right in a folder.
- **Private chats and videos**: chosen chats, or all of them, are read only by a model on this
  computer, which also describes the videos you receive.
- **Web UI** on `http://127.0.0.1:7280`: inbox by project, chat view, digest, jobs, LLM usage,
  audit log and settings.

The pilot is a separate binary with its own database (`pilot.db`). It talks to the daemon
only over HTTP and never links the bridge or wa-rs.

## Setup

1. Run the whatsrust daemon and link your phone (see the main README). The pilot expects
   its API on `http://127.0.0.1:7270`.
2. Copy the config and edit it:

   ```sh
   cp crates/whatsrust-pilot/pilot.example.toml pilot.toml
   ```

   At least set `pilot.owner_jids` to your own number (`<digits>@s.whatsapp.net`), and add a
   `[[projects]]` entry per project you want chats sorted into.
3. Put the LLM key in the environment or in a `.env` next to `pilot.toml`, under the name
   given by `llm.api_key_env` (default `GEMINI_API_KEY`). Any OpenAI-compatible endpoint
   works: set `llm.base_url` and `llm.model`.
4. Run it:

   ```sh
   cargo run -p whatsrust-pilot -- --config pilot.toml run
   ```

   It backfills `ingest.backfill_days` of history, follows the daemon's event stream,
   triages chats in the background and serves the UI on `pilot.bind`. After a stop longer than
   `backfill_days` it reads history back to the last message it had, as far as the daemon has it;
   chats idle for more than `triage.max_age_hours` are stored but not triaged by themselves. Those
   still waiting for an answer are listed first in the inbox, under "Waiting, not summarized", and at
   the end of `/digest`; "Update summary" in the chat's ⋯ menu summarizes one.

`pilot.toml` is reloaded when it changes; no restart needed. A config with errors is
ignored (the previous one stays in use) and the error shows in the UI.

### Start by itself (Windows)

```powershell
.\scripts\autostart.ps1 on -Instance comercial   # build, start now and at every sign-in
.\scripts\autostart.ps1 status
.\scripts\autostart.ps1 off                      # stop everything and never start by itself
```

It runs the daemon and the pilot in the background and checks them every 5 minutes: what
stopped is started again. A Windows notification tells you when that happens, when they cannot
start, and when WhatsApp has been disconnected for about 10 minutes. When a program stopped because
of a bug, the error is in `logs\crash.log`. It works only while you are
signed in to Windows.

`off` is also in the Start menu, as "Turn off whatsrust (comercial)". It keeps your messages,
settings and WhatsApp login. Run `on` again after updating the code. Turn it off before using
`run.ps1` by hand: otherwise it starts again within 5 minutes after you press Ctrl+C.

### Private chats and videos

A model on this computer can read chosen chats instead of the cloud one, and describe the videos
you receive. Any OpenAI-compatible server on this computer works; with LM Studio:

1. Download a model that sees images, for example `google/gemma-4-e4b`, and load it. `--gpu off`
   leaves the graphics card to other programs. The default context of 4096 is too small for a chat:

   ```powershell
   lms load google/gemma-4-e4b --gpu off --context-length 16384
   lms server start
   ```

2. In Settings, "AI on this computer", turn it on (or set `enabled = true` in `[local]`).
3. In the chat's ⋯ menu choose "This computer only", or send `/ai local <chat>`.

For a local-only chat:

- Summaries, requests, drafts and recaps use only the local model. When it is closed, the chat
  waits and is tried again every 2 minutes; it never goes to the cloud. `local.base_url` must be
  on this computer, and proxies and redirects are not followed.
- Agents (`/ask`, `/pr`, "do #3", trusted chats, automation 3) are refused: they run in the cloud.
- The assistant in your own chat uses the cloud model, so it does not see the chat, nor what the
  pilot wrote to you about it. `/resume` and `/draft` work. To change a draft, *reply to its message*.
  What you type to the assistant yourself does go to its model. Make your own chat local-only too,
  and the assistant runs on the local model and sees everything.
- What the cloud model read before the change cannot be taken back. Changing a chat back to the
  cloud lets that model read its recent messages.
- Voice messages are transcribed by the daemon, whatever the chat. For private ones set
  `WHISPER_MODEL_PATH`, so Whisper runs on this computer.

A small model makes more mistakes: it can say nothing is pending when someone waits for you, or
get a date wrong. `thinking = true` in `[local]` lets it think first, which is more reliable
and several times slower on the CPU.

`only = true` in `[local]` ("Use only this AI" in Settings) does the same for a whole number: every
chat, new ones too, and the assistant in your own chat use the local model, and agents
(`/ask`, `/pr`, `/do`, plans) are refused. No cloud client is created. Turning it off gives each chat back its own choice, so the cloud
model can then read the recent messages of the others.

With its server on, LM Studio also loads the model by itself when the pilot needs it, on the graphics
card if there is room, and unloads it when idle. Its settings for the model decide the context size.

Videos (`local.video`, needs ffmpeg) are described one at a time in the background, from up to
`video_frames` pictures plus what is said, when Whisper runs on this computer. The video itself
never leaves it. The description is text in the conversation: in a cloud chat, the cloud model
reads it like any other message. Only videos newer than `triage.max_age_hours` are described, and a
new one can take up to `ingest.resync_secs` to be noticed. Something that happens quickly between
two pictures is missed.

### Agents (for `/ask`, `/pr` and `/do`)

Agents are the vendors' own command-line tools, installed and logged in by you:

| kind     | tool                | notes                                                     |
|----------|---------------------|-----------------------------------------------------------|
| `claude` | Claude Code (`claude`) | recommended                                           |
| `codex`  | OpenAI Codex (`codex`) | recommended                                           |
| `agy`    | Antigravity (`agy`) | headless it cannot run commands; answers are often partial |
| `generic`| any command         | gets the prompt on stdin, answer read from stdout          |

Run each tool once in a terminal to log in. The pilot only starts the CLI; it never reads
or reuses its login. Then declare the agent and point a project at it:

```toml
[[agents]]
id = "claude"
kind = "claude"

[[projects]]
id = "shop"
name = "Shop"
workdir = "C:/code/shop"   # a git repository
agent = "claude"
pr = { enabled = true, base = "main", test_command = "npm test" }   # only for /pr
```

**When an agent runs out of credits.** `fallback = "claude"` on an agent gives its `/ask` and `/pr` jobs to another one
when its credits or plan limit end. The other agent gets no more permissions than the first had. Jobs that work in the
real system or in your folders (approved plans, `/do`) are never handed over, since the first agent may have changed
something. For a WSL project the other CLI must be installed and logged in there too. Only in `pilot.toml`.

**Pictures.** claude, codex and agy also get the last pictures (4 at most) of the chat a question is about: always in trusted
chats, and in any other chat or group with AI on when you are the one asking.

`/pr` also needs `git` with push access to `origin` and the GitHub CLI (`gh auth login`).

## Talking to it

Write in your own chat, or send a voice message there (if the daemon transcribes audio):

- "what did Lise ask this week?", "who is waiting for me?", "who talked about the invoice?"
- "tell Ana I'll send it tomorrow": it writes the message and shows it to you as a draft.
- "ask the shop agent if we support PDF export", or any question about a plan it showed you: the agent
  answers later. It gets your exact words, goes on with the last talk about that project (up to a day
  old) and has the agent's `permissions`, like an `/ask` you type.

It remembers the last two days of that chat. Notes you keep for yourself get no answer. It
does not see chats with AI off. Each message costs a few LLM calls (six at most) and counts
towards `llm.max_daily_tokens`; at the cap it stops answering, but commands and *ok* still work.

**Approving drafts.** A draft comes as "Draft #12 for *Ana*" with its whole text. Answer *ok* (or
*sim*, *envia*, 👍) to send it, *no* (or *não*) to drop it, or say what to change to get a new one.
The model never reads this answer: only a message that is nothing but the *ok* sends, and
only the text you were shown. When it is not clear which draft you mean, the pilot asks;
*ok 12*, or replying to the draft's message, always is. If someone wrote in that chat after the draft,
it tells you first.

**Requests.** The pilot keeps a list of what people asked you to make, do or send. It finds them
while it summarizes the chats and closes the ones you delivered; when it gets one wrong, correct
it on the *Requests* page or in plain words: "what am I behind on?", "the banner for Ana is in
progress", "Bia asked for a new logo by Friday". `/requests` shows the list. A request you reopen
is only closed again by you or by a delivery you approved. Chats with AI off are not in the list.

**Files.** Put what is ready to send in the `entregas` folder next to `pilot.toml`
(`requests.files_dir`), then "send the banner to Ana". The draft shows the file's name and size and
the request it delivers; your *ok* sends it and marks the request as delivered. Only files in that
folder can go out (up to 50 MB, folders inside it included), and if the file changed after the
draft was shown, nothing is sent. JPG, PNG and MP4 go as pictures and videos, the rest as documents.

**Reminders.** "remind me tomorrow at 10 to call Ana", "every Friday at 5pm: send the report". They come
to your own chat; ask to change or cancel one, or use `/reminders`. They never write to anyone else.
If the computer was off at that time, the reminder comes late and says so.

**Morning summary.** At `morning.time` (08:00) your own chat gets today's reminders, requests that are
late or due within two days, who waits for your answer and drafts waiting for your *ok*. It is built
from what is already summarized, without an LLM call. Nothing waiting means no message. A computer
turned on later gets it about five minutes after the pilot starts, up to four hours late.
`/morning` shows it at any time.

If WhatsApp does not confirm a message, the pilot says so and never sends that draft again by
itself: check the chat first.

Turn it off, or keep only the drafts you ask for, under `[assistant]` in `pilot.toml` or in Settings.

## Doing a request

*do #3* (or "faz o #3") in your own chat puts the project's agent on request 3 of the list. The
project is the one of the chat; name another if you need to. The agent first only reads, and comes
back with one of these:

- **a question for you:** answer it in the chat and the agent goes on where it stopped;
- **a plan:** what it will create or change in the product itself (content, data, settings), with the
  final texts and how to undo it. Your *ok* makes it happen, *no* drops it, or say what to change
  and it plans again;
- **a code change:** the pilot shows the task and opens a pull request after your *ok* (when
  "Allow /pr" is on for the project);
- **a message for the person who asked:** a draft, sent only after your *ok*.

After a plan is carried out you get what changed, how to undo it, and a draft telling the person it is
ready; sending that draft closes the request.

**A plan changes the real system at once**, with the credentials the agent has (for example a linked
`.env`). It needs `permissions = "auto"` (or `"full"`) on the project's agent. The agent is told to do only what the
plan says, to note the old values first and to stop when something does not match, but nothing
enforces that: read the plan before you answer *ok*, and keep backups. If a job stops halfway, the
pilot says so and never repeats it by itself.

You can also ask for something that is not on the list ("in Trilhai, rename course 142 to ..."): the
pilot shows you the task and starts the agent after your *ok*.

The request becomes "in progress". An agent uses its `permissions` here only when the chat is in
`[[trusted]]`, because the request comes from the contact's words.

## Writing to someone new

"Send the price list to João, +55 77 99999-9999" works even if you never talked to that number: the
pilot checks that it has WhatsApp and shows you the draft, marked as a first message. Few of these
are fine; many messages to strangers get numbers banned.

## Files and folders

In your own chat you can also ask for files: "create the folder ana in entregas with a note about the
banner", "what does notes/prices.txt say?", "delete the old draft". It works only in open folders:
`requests.files_dir` (`entregas`) and those you add in Settings or as `[[folders]]`:

```toml
[[folders]]
id = "notes"
path = "C:/Users/me/Documents/notes"
# agent = "codex"      # for /do; default: the first project's agent
```

- Listing, reading, and creating folders and new text files happen at once. Replacing, adding to,
  moving or deleting something, and creating a program or script, are shown to you first: *ok* does
  it, *no* drops it. A file that changed in the meantime is left alone.
- What is replaced or deleted is kept in `trash` next to `pilot.toml`. Empty it when you like.
- Only text can be read, up to 2 MB; what is read goes to the LLM. Hidden files (`.env`), keys and
  links out of the folder are refused, and so is a folder that holds the pilot's own files.
- For larger tasks, `/do <folder> <task>` lets an agent work right in the folder. You can also ask in
  plain words; then it waits for your *ok*. The result lists the files that changed, checked by the
  pilot itself. There is no copy and no undo. The agent never gets `auto` or `full` permissions here: claude and agy
  can only edit files, codex runs in its sandbox and may read files elsewhere on this computer.
  Hidden files are off limits by instruction only.

## Commands

Send them from your own WhatsApp, in any chat. Replies come to your own chat.

| command | what it does |
|---------|--------------|
| `/resume <chat>` | summary and open items of a chat (name or number); in a chat: `/resume` |
| `/digest [project\|unassigned] [24h\|3d]` | what happened, chats that need you first |
| `/ai off <chat>`, `/ai on <chat>`, `/ai` | keep AI out of a chat, let it back in, list them (owner only). Off means no summaries, digest, drafts or agents, even on demand; messages are still stored. Same choice in the chat's page. A local-only chat comes back as local-only |
| `/ai local <chat>`, `/ai cloud <chat>` | let only the AI on this computer read a chat; undo it (owner only). See [Private chats and videos](#private-chats-and-videos) |
| `/draft <chat>: <instruction>` | draft a reply to approve; in a chat: `/draft <instruction>` |
| `/requests`, `/requests all`, `/requests <doing\|done\|drop\|open> <number>` | what people asked you for; with the closed ones; change one (owner only, also `/pedidos`) |
| `/reminders`, `/reminders cancel <number>` | reminders you set; drop one (owner only, also `/lembretes`) |
| `/morning` | the morning summary, now (owner only) |
| `/tag <chat> <project\|none>` | set a chat's project; in a chat: `/tag <project>` |
| `/ask <project> <question>` | read-only agent answer; in a chat the answer is also saved as a draft |
| `/ask #<job> <question>` | follow up on an answer |
| `/pr <project> <change>` | agent changes the code on a new branch and opens a PR (was `/fix`, which still works) |
| `/do <folder> <task>`, `/do` | agent works right in an open folder, no branch or PR; list the folders (owner only) |
| `/jobs`, `/cancel <job>` | recent jobs; stop one |
| `/help` | the list |

Other people can run commands only if they are listed in `[[senders]]` with the commands
they may use in `allow`. Messages from anyone else are never treated as commands.

The same actions (ask, pr, do, drafts, project tags, recap) are available in the web UI.

## Automation levels

Per project, `automation` sets how much happens without you asking:

| level | what runs automatically |
|-------|-------------------------|
| 0 | store messages only |
| 1 | summary, open items and project tag (default) |
| 2 | + a suggested reply draft when a chat needs one |
| 3 | + a read-only agent answer for project questions, saved as a draft |

Drafts are never sent automatically. Those of levels 2 and 3 are also shown in your own chat, for
your *ok* (`assistant.offer_drafts`).

## Trusted contacts and groups

A `[[trusted]]` entry makes the pilot act on a chat by itself, whatever the projects'
automation level. When the contact asks for something, triage restates the request and
picks which of the entry's `projects` it is about. The project is chosen per request, so
a contact who works with you on two projects gets each question answered from the right
code. The pilot then queues an `/ask` job on that project. The agent answers or, if the
request is unclear, writes a short question back. Either way the text is saved as a draft
for you to approve, and a note goes to your own chat (`notify = false` turns the note off).

```toml
[[trusted]]
jid = "5571...@s.whatsapp.net"   # a contact, or a group (...@g.us)
name = "Ana"
projects = ["trilhai", "iflowlab"]
# auto_answer = false            # only route and summarize, no agent jobs
```

A project can span several repositories: set `workdir` to their parent folder and list them
in `repos = ["backend", "frontend"]`. Each job then gets a folder with one worktree per repo.
`/pr` opens one pull request for each repo that changed. `pr.base` is for all of them;
`bases = { backend = "production" }` inside `pr` sets another one for a single repo (only in `pilot.toml`).
`pr.test_command` runs in the parent folder (`cd backend && npm test`).

### Projects in WSL

For a project that lives in WSL, set `wsl = true` and give `workdir` as its
`\\wsl.localhost\<distro>\...` path. Each `/ask` and `/pr` job then runs inside the distro:

- the distro's own git makes the throwaway worktree under `jobs.wsl_worktree_dir`
  (default `/tmp/whatsrust-pilot-jobs`);
- the agent CLI starts through `wsl.exe` and your login shell, so it is the Linux install of
  the CLI, logged in inside WSL, with your Linux tools on `PATH`. It runs under `timeout`, and
  cancel stops the Linux process too;
- `/pr` also uses the distro's git and `gh`, with the logins you have there, and runs
  `test_command` in the same login shell;
- `link = ["node_modules", ".env"]` symlinks those paths from your working copy into the
  worktree, so the agent can run the project's own scripts. With `repos`, link per repo
  (`"backend/.env"`). Cleanup removes the links, never what they point to.

```toml
[[projects]]
id = "app"
name = "App"
workdir = '\\wsl.localhost\Ubuntu\home\me\app'
wsl = true
link = ["node_modules", ".env"]
agent = "claude"
```

A linked `.env` gives the agent your real credentials: with `auto` or `full` permissions it will use them
(databases, APIs). Use a `.env` with a read-only database user if agents should never change data. In `/pr` jobs a linked file is a
copy, so an edit does not reach yours, but the credentials in it are the real ones, also for
`test_command`. The pilot refuses to push a change that includes a linked path; it cannot notice a
secret copied into another file, so read the pull request.

### Permissions

`permissions` on an agent says what it may do in the jobs you start (UI or your own WhatsApp) and in
automatic jobs for trusted chats. Everything else, such as a contact's own `/ask`, only reads.

| Value | The agent | Flags |
|---|---|---|
| `"read"` (default) | only reads files | |
| `"auto"` | runs commands; the CLI's own auto mode decides which are safe and refuses the rest | claude `--permission-mode auto`, agy `--mode auto`, codex `--approvals-reviewer auto-review` |
| `"full"` | runs anything, no checks | claude and agy `--dangerously-skip-permissions`, codex `--dangerously-bypass-approvals-and-sandbox` |

`auto` and `full` let the agent look things up (git history, scripts, data queries) and carry out a
plan you approved ([Doing a request](#doing-a-request)). Prefer `auto`; when it refuses a step, the
pilot's message names it (🔒). `full_access = true` is the older way to write `permissions = "full"`.
The setting is only in `pilot.toml`, not on the Settings page.

- agy's auto mode works in WSL projects; on Windows itself it needs Windows 11 24H2 or later.
- codex needs a version with `--approvals-reviewer` (0.180 has it), also inside WSL.

In both the agent runs as your user, with your git, gh and SSH logins and network access. The prompt
tells it what not to change and treats the contact's messages as data, but auto mode is a safety
check, not a guarantee, and `full` has none. Only trust chats of people who will not try to steer the
agent.

## How jobs run

- `/ask` and `/pr` jobs run in a throwaway `git worktree` under `jobs.worktree_dir`, never in your
  checkout; `/do` works right in the folder. The agent of an `/ask` has read-only access.
- `/ask` reads the newest code: the pilot fetches, then takes the project's base branch, the default branch or the
  upstream of your current branch, the first that has every commit of your checkout. If none has, it uses your last
  commit and tells the agent how many newer commits are missing. Your checkout never changes.
- `/pr` creates `pilot/<job>-<slug>` from `origin/<base>`, lets the agent edit it with
  access to the files and to `test_command` only, runs `test_command`, commits, pushes the
  branch and runs `gh pr create`. If the tests fail the PR is a draft. The pilot never
  pushes to the base branch and never merges.
- At most `jobs.max_concurrent` jobs run at once, one `/pr` per project and one `/do` per folder. A job waiting
  more than 10 minutes is flagged in the UI.
- A failed or cancelled job can be retried from its page; the copy uses the project's
  current agent.

## Web UI

The sources are in `web/` (Svelte 5, TypeScript, Vite). `web/dist` is the committed build that
goes into the binary, so building the pilot needs no Node.js; the run scripts rebuild it when
Node.js is installed. To change the UI, in `crates/whatsrust-pilot/web`:

```
npm ci
npm run dev      # live reload, against the pilot on 127.0.0.1:7280 (PILOT_URL): sends are real
npm run check    # types
npm test
npm run build    # updates dist/, commit it with the sources
```

**Inbox** opens on *Today* (drafts to approve, due requests, failed sends, agent jobs and the digest)
next to the chats that need you; *All* lists every chat by project. *Done* in a chat clears what it
asks of you, and discards its draft, until the next summary; it can be undone. Keys: `/` searches,
`J` and `K` go to the next and previous chat, `Ctrl+Enter` sends a reply (it still asks first).

`pilot.bind` defaults to `127.0.0.1:7280`. Without `pilot.ui_token_env` there is no login,
so the UI must stay on loopback. To listen on another address, set `pilot.ui_token_env` to
a variable holding a token and open the UI once with `/?token=<token>`; it then sets a
cookie. The UI rejects requests with a foreign
`Host` header (DNS rebinding) and POSTs without its own header (CSRF).

**Settings** edits projects, folders, senders, agents and the `[llm]`, `[triage]`, `[assistant]`, `[morning]`, `[requests]` and `[jobs]`
sections, saving to `pilot.toml` with comments kept. A change is validated before it is
written. `[pilot]` and agent `command` lines can only be changed in the file.

**Audit** lists what the pilot did on your behalf: commands it ran, agent jobs, messages
it sent, and sends that failed. A red count on *More* means WhatsApp messages
failed to send in the last 24 hours; *Dismiss* clears it.

## Security notes

- Contact messages are untrusted text. Prompts mark them as such, and agents only run for
  you or allowlisted senders.
- `/ask` agents have read-only tools, unless the agent has `auto` or `full` permissions (see above); `/pr`
  agents can edit files and run only the test command, inside the job's worktree. Web access
  is disabled for Claude.
- API keys come from the environment or `.env`, never from `pilot.toml`. The UI never shows
  them.
- `pilot.toml` and `pilot.db` hold your contacts and chat history: both are gitignored.

## CLI

```
whatsrust-pilot [--config <path>] <command>
  run | ui | backfill | chats [N] | messages <jid> [N] | inbox [N]
  summary <jid> | triage <jid> | tag <jid> <project|none> | usage [days] | check-config
```

`RUST_LOG=debug` gives verbose logs. Design notes: `docs/plans/2026-12-07-whatsrust-pilot-design.md`.
