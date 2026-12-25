# whatsrust

Pure Rust WhatsApp bridge. Single binary, no Node.js.

## wa-rs Dependency (upstream whatsapp-rust)
- **Upstream:** `oxidezap/whatsapp-rust` (formerly `jlucaso1/whatsapp-rust`), used directly, no fork and no local patches.
- **Cargo.toml** pins `whatsapp-rust`, `wacore`, `wacore-binary` and `waproto` to the same git `rev`, default features (SQLite storage, Tokio WebSocket transport, ureq, Tokio). A fresh clone builds as is; there is no `.cargo/config.toml` or `vendor/` copy.
- To update: bump the `rev` in all four lines, `cargo update -p whatsapp-rust`, fix the API changes, run the tests and validate live. Bump it every few weeks so breaking changes do not pile up.
- **DO NOT** patch wa-rs from this project. If a feature needs a library change, send it upstream; meanwhile work with the public API (event handlers, admission policies such as `RecentHistoryOnly`, `send`/`status()`/`groups()` facades).
- Protobuf types (`waproto`) are `#[non_exhaustive]`: build them with `Default` + field assignment, nested messages are `MessageField<T>` (`MessageField::some(x)`, `.as_option()`, `.is_set()`), encode/decode via `waproto::prelude::ProtoMessage` (`encode_to_vec`, `decode_from_slice`).
- Signal Protocol and device state (keys, sessions, app state, LID/PN mappings) live in upstream's `SqliteStore`, in `<db>.signal.db` next to `whatsapp.db` (`storage::signal_db_path`). `whatsapp.db` holds only whatsrust's own tables. A logout resets the device in the Signal store; the next session shows a QR code.

## Key Files
- `src/bridge.rs` — core bridge: events, all message types, typing, groups, polls, presence, delivery receipts, group cache, media download
- `src/download.rs` — file download manager: auto-saving inbound media, downloading from message IDs or HTTP URLs
- `src/transcribe.rs` — Whisper audio transcription: single-worker FIFO queue (strictly 1 at a time); backends in order: local whisper.cpp in-process (`WHISPER_MODEL_PATH` ggml model, cargo feature `local-whisper` / `local-whisper-cuda`, model loaded once), OpenAI API, any OpenAI-compatible chat-completions model with audio input (`WHISPER_API_URL` ending in `/chat/completions`, e.g. Gemini) and local CLI backends, ffmpeg conversion; auto-transcriber follows the event bus and transcribes every received audio (off with `WHISPER_AUTO=0`, language via `WHISPER_LANGUAGE`), saves `inbound_messages.transcript` and emits a `transcription` SSE event
- `src/outbound.rs` — typed outbound ops (17 OpKinds), payload structs, execute_job() builds wa::Message + uploads media
- `src/bridge_events.rs` — broadcast event bus: BridgeEvent, OutboundStatusEvent, OutboundJobState, DeliveryStatus
- `src/api.rs` — REST API server (59 endpoints) + SSE streaming + CLI HTTP client
- `src/mcp.rs` — MCP server (33 tools, JSON-RPC over stdio, proxies to HTTP daemon)
- `src/storage.rs` — rusqlite: typed outbound queue + inbound history (media_path) + search + WhatsApp/local labels
- `src/polls.rs` — poll crypto (HKDF-SHA256 + AES-256-GCM)
- `src/dedup.rs` — generation-tracked DashMap dedup
- `src/read_receipts.rs` — batched receipt scheduler
- `src/qr.rs` — QR rendering (terminal/PNG/HTML/SVG)
- `src/instance_lock.rs` — single-instance file lock
- `src/lib.rs` — library crate entry: all modules pub (consumed by habb)
- `src/main.rs` — binary: daemon mode (REPL + API) + CLI client (57 commands) + MCP mode
- `crates/whatsrust-pilot/` — companion service (separate binary, own `pilot.db`): history mirror via REST/SSE (`ingest.rs`), LLM triage worker (`triage.rs`, `llm.rs`): project, rolling summary, intent, auto drafts; drafts/digest/chat lookup (`assist.rs`); WhatsApp /commands (`commands.rs`); `/ask` agent jobs: CLI adapters (`agents.rs`), queue + runner in throwaway git worktrees (`jobs.rs`); `/pr` jobs (kind `fix`, their old name): branch worktree, tests, commit, push, `gh pr create` (`fix.rs`); files in open folders and `/do` jobs (`folders.rs`); web UI (`web.rs` + embedded `web/` assets, served on `pilot.bind`); settings editing from the UI saved to `pilot.toml` with `toml_edit`, comments kept (`settings.rs`); audit log page and failed-send records. Setup and usage: `crates/whatsrust-pilot/README.md`. Design: `docs/plans/2026-12-07-whatsrust-pilot-design.md`. Talks to the daemon only over HTTP, never links the bridge or wa-rs

## Running
- `scripts/run.ps1` builds and runs the daemon and the pilot together in one console (Ctrl+C stops both); logs also go to `logs/` (`WHATSRUST_LOG_DIR`). Shared helpers in `scripts/common.ps1`.
- `scripts/run-pilot.ps1` builds and runs the pilot (`-Restart`, `-NoBuild`, `-Config`); always rebuild after UI changes, the web assets are embedded in the binary.
- `scripts/run-daemon.ps1` builds and runs the daemon with `.env` loaded (`-Restart`, `-NoBuild`, `-Release`). Builds with `local-whisper` when `WHISPER_MODEL_PATH` is set (`-Cuda` for GPU). The daemon itself does not read `.env`.
- Any panic ends the daemon or the pilot (exit code 70, details in `crash.log` in `WHATSRUST_LOG_DIR`), so a dead task never leaves it half working. Read receipts on arrival are off unless `WHATSRUST_AUTO_MARK_READ=1`.
- Several WhatsApp numbers: all three scripts take `-Instance <name>`. They run in `Documents\whatsrust-instances\<name>` (`WHATSRUST_INSTANCES_DIR` overrides), which holds that number's `whatsapp.db`, downloads, logs, `pilot.toml` and a `.env` with its own `WHATSRUST_PORT`. That `.env` loads before the repo's. The binaries are copied to `<name>\bin` and run from there. `-Restart` stops only that instance. Without `-Instance`, the scripts use the repo root as before.
- `scripts/autostart.ps1 on -Instance <name>` / `off` / `status`: scheduled task `whatsrust-<name>` that runs `scripts/watch.ps1` at sign-in and every 5 minutes. It starts what is not running (the copies in `<name>\bin`, never builds) and shows a Windows notification when something stopped, cannot start or lost WhatsApp. State in `<name>\autostart.json`, log in `<name>\logs\autostart.log`. `watch.ps1` runs under Windows PowerShell 5.1: keep it and `common.ps1` ASCII and 5.1-compatible. The run scripts pause it while they build (`autostart.hold`).

## Patterns
- SQLite-first sends: all 17 ops enqueue to SQLite via `enqueue_job()`, worker executes via `execute_job()`
- `enqueue_and_wait()` subscribes to broadcast BEFORE enqueue for sync send methods
- Whisper transcription queue: single background worker (`concurrency: 1`) ensures strictly serialized processing
- Inbound media auto-save: received media is saved to `downloads/` and tracked in `inbound_messages.media_path`
- `parse_jid()` for JID normalization (phone → @s.whatsapp.net, group → @g.us)
- `parking_lot::Mutex<Connection>` + `spawn_blocking` for SQLite
- `extract_content_inner` recursive descent for inbound message parsing
- Schema migrations via version check in `Store::new()` (currently v12; v11 added `inbound_messages.transcript`; v12 moved the Signal/device state to the upstream store, the old Signal tables in existing databases are left unused)
- Token-bucket rate limiter (burst + sustained rate) for anti-ban pacing
- Chat management ops (pin, mute, archive, mark-read, delete, star) use direct client calls, not the outbound queue
- Status/story sending (text, image, video, revoke) goes through the outbound queue like regular messages

## whatsrust-pilot
- AI features (summaries, project tagging, drafts, coding-agent jobs) live in `crates/whatsrust-pilot`, NOT in the bridge. Keep the bridge a plain WhatsApp bridge so it stays easy to sync with upstream.
- Config: `pilot.toml` (gitignored; template `crates/whatsrust-pilot/pilot.example.toml`). Data: `pilot.db` (gitignored). Schema migrations in `db.rs` (`PRAGMA user_version`, currently v13; v7 added `messages.transcript`: a late transcript makes triage re-summarize the chat from scratch; v8 added `chats.ai_off`: call `Db::ensure_ai_on` before showing a chat to a model or agent; v9 added `drafts.offered_at`/`offer_message_id`; v10 added `requests` and `drafts.file_path`/`request_id`; v11 added `reminders`; v12 added `file_changes`; v13 added `jobs.request_id`). The LLM key is read from `llm.api_key_env` in the environment or a `.env`; `pilot.toml` hot-reloads. The Settings page edits projects, folders, senders, agents, `[llm]`, `[triage]`, `[assistant]`, `[morning]`, `[requests]` and `[jobs]`; `[pilot]` and agent `command` stay file-only.
- Assistant (`assistant.rs`): plain messages in the owner's own chat go to a tool loop over the triage LLM; its tools only read, queue an `/ask` made of the owner's own words by plain code (`jobs::enqueue_owner_question`: owner's rights, goes on with the last talk about the project; the model's wording is only a hint), add files to open folders, or write drafts. Approvals (`approvals.rs`): a draft is shown in that chat and an "ok" sends it. Never let a model decide a send: `parse_verdict`/`decide` are plain code, and `approvals::send_message` is the only path to a contact. Every pilot message starts with 🤖 (`BOT_MARK`) so it never answers itself.
- Requests (`requests.rs`): triage finds what people asked for and closes delivered ones in its normal LLM call; the owner edits the list by chat, `/requests` or the web page. Files for drafts come only from `requests.files_dir` and are checked again before sending (`draft_file`). A send without a clear answer (`http::maybe_sent`) leaves the draft `unconfirmed`, never pending.
- Plans (`run` jobs, `jobs::enqueue_run`): the agent of a "do #N" may answer with a `plan` for the real system (content, data, settings). `folders::propose` stores it, the owner sees it whole and only their "ok" (plain code) starts the job, with `Access::Run` in the same agent conversation. Needs `permissions` `auto` or `full` on the agent (`check_run`). A plan older than the request's newest job is refused, a `run` is never retried by itself, and an interrupted one becomes a reminder. When done, the message for the person who asked is a draft.
- New contacts: the assistant's `new_contact` tool asks the daemon (`POST /api/check-number`) for the JID and creates the chat; at most 3 numbers per message.
- "Do #N" (`requests::work`): a read-only `/ask` job with `request_id`, requested by `request` (full access only in trusted chats). Plain code builds its question from the stored request and the owner's own message. A code change it finds is offered as a `/pr` and starts only after the owner's "ok". Asked again, it continues the last finished job's agent session; after a failed job it starts afresh.
- `/pr` (`fix.rs`) also works in WSL and with `repos`: one worktree and one PR per changed repo, URLs one per line in `pr_url`. `link` entries reach the agent (files as copies) but are unstaged before the commit, and a change that includes one is never pushed.
- Folders (`folders.rs`): only `[[folders]]` and `requests.files_dir`, never one holding `pilot.toml`/`pilot.db`; every path goes through `resolve`. The model may only add files by itself; the rest waits in `file_changes` for an "ok" read by plain code, and old versions go to `trash/`. `/do` works in the owner's real folder: never store it as a job's `worktree` (worktrees get deleted) and never give it `full_access`.
- Clock (`agenda.rs`): sends reminders and the morning summary to the owner's own chat only, when the daemon says WhatsApp is connected. The summary is plain code over stored data, no LLM call. Times are local text (`YYYY-MM-DD HH:MM`). What is due is marked before the send and unmarked only on a clear failure, so nothing goes out twice.
- `[[trusted]]` chats (file-only): triage restates each request and routes it to one of the entry's projects, then queues an `/ask` (draft + note to the owner). Agent `permissions` (file-only; `Agent::permissions()`): `read` (default), `auto` (the CLI's own auto mode; refused steps reach the owner through `Run::blocked`) or `full` (no checks; old name `full_access = true`), beyond `read` only for owner jobs and trusted chats. Projects can span several git repos (`repos`), one worktree each. `wsl = true` projects (`workdir` = `\\wsl.localhost\<distro>\...`) run `/ask` and `/pr` inside WSL (`wsl.rs`): distro git worktrees under `jobs.wsl_worktree_dir`, agent via `wsl.exe` + login shell + `timeout`, `link` symlinks (e.g. `node_modules`, `.env`) from the owner's copy. Live test: `cargo test -p whatsrust-pilot -- --ignored wsl`.
- Run: `cargo run -p whatsrust-pilot -- --config pilot.toml run` with the daemon running.
- Agents are the vendors' own CLIs (claude, codex, agy) logged in by the owner; never reuse their OAuth tokens in other tools.
- Format the pilot with `rustfmt` using its `crates/whatsrust-pilot/rustfmt.toml` (120 columns); `cargo fmt` at the workspace root would also reformat the bridge.
