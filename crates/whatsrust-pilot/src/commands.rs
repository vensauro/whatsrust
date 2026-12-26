//! WhatsApp commands: `/resume`, `/digest`, `/draft`, `/tag`, `/ai`, `/ask`, `/jobs`, `/cancel`,
//! `/help`.
//!
//! - Accepted from the owner (always) and from `[[senders]]` for the commands they allow;
//!   anyone else is ignored silently.
//! - Only from live messages less than 10 minutes old, and each message runs once
//!   (`commands` table), so reconnects and history replays never re-run anything.
//! - Replies always go to the owner's self-chat, never to the contact's chat, and are
//!   recorded as `bot_messages` so they are neither commands nor conversation.
//! - Plain messages the owner writes in their own chat go to the assistant
//!   ([`crate::assistant`]), except "ok"/"no", which answer a draft shown there
//!   ([`crate::approvals`]).
//! - Only that "ok" sends to a contact from here: commands and the assistant just write drafts.

use std::sync::mpsc::{self, Sender};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tracing::{info, warn};

use crate::agenda;
use crate::approvals;
use crate::assist::{self, display_name, ChatMatch};
use crate::assistant::Answer;
use crate::config::{same_user, Config, ConfigHandle};
use crate::db::{now_secs, AiMode, ChatRow, Db, Message, ProjectSource, Source};
use crate::http::DaemonClient;
use crate::jobs::Request;
use crate::requests;
use crate::triage::Triage;

/// Commands the router runs. Those not in `config::COMMANDS` (`/ai`, `/do`...) are the owner's only.
const RUNNABLE: &[&str] = &[
    "help",
    "resume",
    "digest",
    "draft",
    "requests",
    "pedidos",
    "reminders",
    "lembretes",
    "morning",
    "tag",
    "ai",
    "ask",
    "pr",
    "do",
    "jobs",
    "cancel",
];
const MAX_AGE_SECS: i64 = 600;

/// Starts every message the pilot sends to the owner. A message with it is never answered, or the
/// pilot could end up talking to itself.
pub const BOT_MARK: &str = "🤖";

/// A stored live message for the pilot: a `/command`, or the owner writing in their own chat.
#[derive(Debug, Clone)]
pub struct CommandMsg {
    pub message_id: String,
    pub chat_jid: String,
    pub sender_jid: String,
    pub from_me: bool,
    pub text: String,
    pub timestamp: i64,
    /// The message this one replies to, if any.
    pub reply_to: Option<String>,
}

impl CommandMsg {
    pub fn from_message(m: &Message) -> Option<Self> {
        let text = m.text.as_deref()?.trim();
        parse(text)?;
        Some(Self {
            message_id: m.message_id.clone(),
            chat_jid: m.chat_jid.clone(),
            sender_jid: m.sender_jid.clone(),
            from_me: m.from_me,
            text: text.to_string(),
            timestamp: m.timestamp,
            reply_to: None,
        })
    }

    /// A text or transcribed voice message the owner wrote in their own chat.
    pub fn to_assistant(m: &Message, cfg: &Config) -> Option<Self> {
        let text = match m.kind.as_str() {
            "text" => m.text.as_deref(),
            "audio" => m.transcript.as_deref(),
            _ => None,
        }?
        .trim();
        // With several own numbers in `owner_jids`, only the first one's chat with itself counts.
        let own_chat =
            same_user(&m.chat_jid, &cfg.self_chat()) || (m.chat_jid.ends_with("@lid") && cfg.is_owner(&m.chat_jid));
        if !cfg.assistant.enabled || !m.from_me || !own_chat || text.is_empty() || text.starts_with(BOT_MARK) {
            return None;
        }
        Some(Self {
            message_id: m.message_id.clone(),
            chat_jid: m.chat_jid.clone(),
            sender_jid: m.sender_jid.clone(),
            from_me: true,
            text: text.to_string(),
            timestamp: m.timestamp,
            reply_to: None,
        })
    }
}

/// `/name args` → `("name", "args")`. Names are ASCII letters only, so URLs and paths
/// (`/home/...`) are not commands.
pub fn parse(text: &str) -> Option<(String, String)> {
    let rest = text.trim().strip_prefix('/')?;
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    if name.is_empty() || name.len() > 16 || !name.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some((name.to_ascii_lowercase(), args.trim().to_string()))
}

/// Where command replies are sent.
pub trait Outbox: Send {
    fn send_text(&self, jid: &str, text: &str) -> Result<String>;
    fn send_file(&self, _jid: &str, _path: &std::path::Path, _caption: &str) -> Result<String> {
        bail!("files cannot be sent here")
    }
    /// Whether WhatsApp is connected, so a message would go out now and not from a queue later.
    fn ready(&self) -> bool {
        true
    }
}

impl Outbox for DaemonClient {
    fn send_text(&self, jid: &str, text: &str) -> Result<String> {
        DaemonClient::send_text(self, jid, text)
    }
    fn send_file(&self, jid: &str, path: &std::path::Path, caption: &str) -> Result<String> {
        DaemonClient::send_file(self, jid, path, caption)
    }
    fn ready(&self) -> bool {
        self.get_json("/api/status").is_ok_and(|v| v["connected"] == true)
    }
}

/// Choose which AI may read a chat. Refuses `Local` while there is no local model to do it.
pub fn set_ai_mode(db: &mut Db, cfg: &Config, chat_jid: &str, mode: AiMode) -> Result<()> {
    if mode == AiMode::Local && !cfg.local.enabled {
        bail!("there is no AI on this computer yet: turn it on in Settings, \"AI on this computer\"");
    }
    if mode == AiMode::Cloud && cfg.local.only {
        bail!("only the AI on this computer is allowed; change it in Settings, \"AI on this computer\"");
    }
    db.set_ai_mode(chat_jid, mode)
}

/// Send a pilot message (command reply, job result, draft) to `jid`, the owner's self-chat, and
/// record it as a bot message so it is neither a command nor conversation. It always starts
/// with [`BOT_MARK`]. A failed send is written to the audit log (kind `send_failed`) with
/// `origin` and `extra`, then returned. Returns the message id.
pub fn send_bot_message(
    db: &mut Db,
    outbox: &dyn Outbox,
    jid: &str,
    text: &str,
    origin: &str,
    extra: serde_json::Value,
) -> Result<String> {
    let marked;
    let text = if text.starts_with(BOT_MARK) {
        text
    } else {
        marked = format!("{BOT_MARK} {text}");
        &marked
    };
    let id = match outbox.send_text(jid, text) {
        Ok(id) => id,
        Err(e) => {
            if let Err(a) = db.audit_send_failure(jid, origin, &format!("{e:#}"), text, extra) {
                warn!(error = %format!("{a:#}"), "could not audit a failed send");
            }
            return Err(e);
        }
    };
    db.add_bot_message(&id, jid)?;
    // It can quote a local-only chat, unless the owner, the cloud assistant or an agent wrote it.
    if db.chat(jid)?.is_some_and(|c| c.ai_local)
        || (!matches!(origin, "assistant" | "reminder" | "job" | "files") && db.has_local_chats()?)
    {
        db.mark_private(&id)?;
    }
    db.insert_message(
        &Message {
            message_id: id.clone(),
            chat_jid: jid.to_string(),
            sender_jid: jid.to_string(),
            sender_name: None,
            from_me: true,
            kind: "text".into(),
            text: Some(text.to_string()),
            media_path: None,
            transcript: None,
            timestamp: now_secs(),
        },
        Source::Pilot,
    )?;
    Ok(id)
}

pub struct Commands {
    cfg: ConfigHandle,
    triage: Triage,
    outbox: Box<dyn Outbox>,
}

impl Commands {
    pub fn new(cfg: ConfigHandle, triage: Triage, outbox: Box<dyn Outbox>) -> Self {
        Self { cfg, triage, outbox }
    }

    /// Run a command message if allowed. Returns the reply sent to the self-chat, if any.
    pub fn handle(&mut self, m: &CommandMsg) -> Result<Option<String>> {
        let Some((mut cmd, args)) = parse(&m.text) else {
            return self.converse(m);
        };
        // The old name still works.
        if cmd == "fix" {
            cmd = "pr".into();
        }
        if now_secs() - m.timestamp > MAX_AGE_SECS {
            return Ok(None);
        }
        let cfg = self.cfg.current();
        let sender = if m.from_me { cfg.self_chat() } else { m.sender_jid.clone() };
        let db = self.triage.db_mut();
        if db.is_bot_message(&m.message_id)? || !db.claim_command(&m.message_id, &m.chat_jid, &sender, &cmd, &args)? {
            return Ok(None);
        }

        // What the owner types can be about a local-only chat ("/draft Ana: ...").
        if db.has_local_chats()? {
            db.mark_private(&m.message_id)?;
        }

        let owner = m.from_me || cfg.is_owner(&sender);
        let known = RUNNABLE.contains(&cmd.as_str());
        // The owner may run anything (and is told about unknown commands). Others need the
        // command in their `[[senders]]` entry; `/help` is open to every listed sender.
        let listed = cfg.senders.iter().any(|s| same_user(&s.jid, &sender));
        let allowed = owner || (known && (cfg.sender_allows(&sender, &cmd) || (cmd == "help" && listed)));
        if !allowed {
            info!(command = %cmd, sender = %sender, "command ignored: sender not allowed");
            db.finish_command(&m.message_id, "denied", None)?;
            db.audit("command", Some(&m.chat_jid), &json!({ "command": cmd, "sender": sender, "status": "denied" }))?;
            return Ok(None);
        }

        let result = if known { self.run(&cmd, &args, m) } else { Err(anyhow::anyhow!("unknown command. Send /help")) };
        let (status, body) = match result {
            Ok(text) => ("done", text),
            Err(e) => ("error", format!("⚠️ {e:#}")),
        };
        let from = if owner { String::new() } else { format!(" (from {})", self.sender_label(&sender)) };
        let text = format!("🤖 /{cmd}{from}\n\n{body}");

        let self_chat = cfg.self_chat();
        let db = self.triage.db_mut();
        // Empty: the command already answered with a message of its own.
        if !body.is_empty() {
            if let Err(e) =
                send_bot_message(db, self.outbox.as_ref(), &self_chat, &text, "command", json!({ "command": cmd }))
            {
                warn!(error = %format!("{e:#}"), "could not send the command reply");
            }
        }
        db.finish_command(&m.message_id, status, Some(&body))?;
        db.audit(
            "command",
            Some(&m.chat_jid),
            &json!({ "command": cmd, "args": args, "sender": sender, "status": status }),
        )?;
        info!(command = %cmd, status, "command handled");
        Ok(Some(text))
    }

    /// A plain message from the owner in their own chat: an answer to a draft, or a conversation
    /// with the assistant. Returns the reply, if any.
    fn converse(&mut self, m: &CommandMsg) -> Result<Option<String>> {
        let cfg = self.cfg.current();
        if !cfg.assistant.enabled || !m.from_me || !cfg.is_owner(&m.chat_jid) || m.text.starts_with(BOT_MARK) {
            return Ok(None);
        }
        if now_secs() - m.timestamp > MAX_AGE_SECS {
            return Ok(None);
        }
        let me = cfg.self_chat();
        let db = self.triage.db_mut();
        if db.is_bot_message(&m.message_id)? || !db.claim_command(&m.message_id, &m.chat_jid, &me, "chat", &m.text)? {
            return Ok(None);
        }

        let result = match approvals::parse_verdict(&m.text) {
            Some(v) => match crate::folders::decide(db, &cfg, m, v) {
                Ok(None) => approvals::decide(db, &cfg, self.outbox.as_ref(), m, v),
                answered => answered,
            },
            None => Ok(None),
        };
        // The answer to a draft can quote its chat; the assistant's own words cannot.
        let origin = if matches!(result, Ok(None)) { "assistant" } else { "approval" };
        let result = match result {
            Ok(Some(text)) => Ok(Answer { reply: text, ..Default::default() }),
            Ok(None) => {
                let quoted = match m.reply_to.as_deref() {
                    Some(id) => db.draft_by_offer(id)?.map(|d| d.id),
                    None => None,
                };
                match crate::folders::ask_again(self.triage.db_mut(), m)? {
                    Some(id) => Ok(Answer { file_changes: Some(id), ..Default::default() }),
                    None => self.triage.converse(&m.message_id, &m.text, quoted),
                }
            }
            Err(e) => Err(e),
        };
        let (status, answer) = match result {
            Ok(a) => ("done", a),
            Err(e) => ("error", Answer { reply: format!("⚠️ {e:#}"), ..Default::default() }),
        };
        let Answer { reply: body, drafts, file_changes } = answer;

        let outbox = self.outbox.as_ref();
        let db = self.triage.db_mut();
        if body.is_empty() && drafts.is_empty() && file_changes.is_none() {
            // A note to self: leave it to triage, like any other.
            db.unclaim_command(&m.message_id)?;
            return Ok(None);
        }
        if !body.is_empty() {
            if let Err(e) = send_bot_message(db, outbox, &me, &body, origin, json!({})) {
                warn!(error = %format!("{e:#}"), "could not send the assistant's reply");
            }
        }
        for id in &drafts {
            if let Err(e) = approvals::offer(db, &cfg, outbox, *id) {
                warn!(draft = id, error = %format!("{e:#}"), "could not show the draft to the owner");
            }
        }
        if let Some(id) = file_changes {
            if let Err(e) = crate::folders::offer(db, &cfg, outbox, id) {
                warn!(changes = id, error = %format!("{e:#}"), "could not show the file changes to the owner");
            }
        }
        db.finish_command(&m.message_id, status, Some(&body))?;
        db.audit("assistant", Some(&m.chat_jid), &json!({ "status": status, "drafts": drafts }))?;
        info!(status, drafts = drafts.len(), "assistant message handled");
        Ok(Some(body))
    }

    fn sender_label(&self, jid: &str) -> String {
        let cfg = self.cfg.current();
        cfg.senders
            .iter()
            .find(|s| same_user(&s.jid, jid))
            .and_then(|s| s.name.clone())
            .unwrap_or_else(|| jid.split('@').next().unwrap_or(jid).to_string())
    }

    fn run(&mut self, cmd: &str, args: &str, m: &CommandMsg) -> Result<String> {
        let cfg = self.cfg.current();
        let in_self_chat = cfg.is_owner(&m.chat_jid);
        match cmd {
            "help" => Ok(HELP.to_string()),
            "resume" => {
                let chat = self.target_chat(args, m)?;
                self.resume(&chat)
            }
            "digest" => {
                let (project, hours) = parse_digest_args(args)?;
                if let Some(p) = project.as_deref().filter(|p| *p != "unassigned") {
                    if cfg.project(p).is_none() {
                        let ids: Vec<&str> = cfg.projects.iter().map(|p| p.id.as_str()).collect();
                        bail!("unknown project {p:?} (projects: {}, or unassigned)", ids.join(", "));
                    }
                }
                let body = assist::digest(self.triage.db(), &cfg, project.as_deref(), now_secs() - hours * 3600)?;
                Ok(format!("Last {hours}h{}:\n{body}", project.map(|p| format!(", {p}")).unwrap_or_default()))
            }
            "draft" => {
                let (chat, instruction) = if in_self_chat {
                    let (target, instruction) = args.split_once(':').unwrap_or((args, ""));
                    (self.target_chat(target, m)?, instruction.trim())
                } else {
                    (self.target_chat("", m)?, args)
                };
                let instruction = Some(instruction).filter(|i| !i.is_empty());
                let draft = self.triage.draft(&chat.chat_jid, instruction, "llm:command")?;
                if cfg.assistant.enabled {
                    approvals::offer(self.triage.db_mut(), &cfg, self.outbox.as_ref(), draft.id)?;
                    return Ok(String::new());
                }
                Ok(format!(
                    "Draft for *{}* (not sent):\n\n{}\n\nReview and send: http://{}/#/chat/{}",
                    display_name(&chat),
                    draft.text,
                    cfg.pilot.bind,
                    chat.chat_jid.replace('@', "%40")
                ))
            }
            "tag" => {
                let (target, project) = if in_self_chat {
                    match args.rsplit_once(char::is_whitespace) {
                        Some((t, p)) => (t.trim(), p.trim()),
                        None => bail!("usage: /tag <chat> <project|none>"),
                    }
                } else {
                    ("", args.trim())
                };
                if project.is_empty() {
                    bail!("usage: /tag <project|none>");
                }
                let chat = self.target_chat(target, m)?;
                let db = self.triage.db_mut();
                if project == "none" {
                    db.set_project(&chat.chat_jid, None, ProjectSource::Manual, None)?;
                    Ok(format!("*{}*: project cleared.", display_name(&chat)))
                } else {
                    let Some(p) = cfg.project(project) else {
                        let ids: Vec<&str> = cfg.projects.iter().map(|p| p.id.as_str()).collect();
                        bail!("unknown project {project:?} (projects: {})", ids.join(", "));
                    };
                    db.set_project(&chat.chat_jid, Some(&p.id), ProjectSource::Manual, None)?;
                    Ok(format!("*{}* → {} (manual).", display_name(&chat), p.name))
                }
            }
            "ai" => {
                let (switch, target) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
                let switch = switch.to_ascii_lowercase();
                if switch.is_empty() {
                    let list = |title: &str, chats: Vec<ChatRow>| {
                        let names: Vec<String> = chats.iter().map(display_name).collect();
                        (!names.is_empty()).then(|| format!("{title} {} chat(s): {}", names.len(), names.join(", ")))
                    };
                    let db = self.triage.db();
                    let lines: Vec<String> = [
                        list("Only the AI on this computer reads", db.ai_local_chats()?),
                        list("AI is off for", db.ai_off_chats()?),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    if cfg.local.only {
                        let off = list("AI is off for", db.ai_off_chats()?).map(|l| format!("\n{l}"));
                        return Ok(format!(
                            "Only the AI on this computer ({}) reads your chats. No cloud AI, no agents.{}",
                            cfg.local.model,
                            off.unwrap_or_default()
                        ));
                    }
                    return Ok(if lines.is_empty() {
                        "AI is on for every chat. Change one with /ai local <chat> or /ai off <chat>.".into()
                    } else {
                        lines.join("\n")
                    });
                }
                if switch != "on" && AiMode::parse(&switch).is_none() {
                    bail!("usage: /ai local|off|on|cloud <chat>, or /ai for the list");
                }
                let chat = self.target_chat(target, m)?;
                let db = self.triage.db_mut();
                match AiMode::parse(&switch) {
                    Some(mode) => set_ai_mode(db, &cfg, &chat.chat_jid, mode)?,
                    None => db.set_ai_off(&chat.chat_jid, false)?,
                }
                let name = display_name(&chat);
                Ok(match db.chat(&chat.chat_jid)?.context("chat vanished")?.ai_mode() {
                    AiMode::Cloud if cfg.local.only => {
                        format!("*{name}*: AI on, with the AI on this computer ({}).", cfg.local.model)
                    }
                    AiMode::Off => format!("*{name}*: AI off. No summaries, digest, drafts or agents."),
                    AiMode::Local => format!(
                        "*{name}*: only the AI on this computer ({}) reads this chat now. No agents, and I cannot see \
                         it when we talk here: use /resume and /draft.",
                        cfg.local.model
                    ),
                    AiMode::Cloud => format!(
                        "*{name}*: AI on, from the next message. It reads the recent messages of this chat with {}.",
                        cfg.llm.model
                    ),
                })
            }
            "ask" => self.ask(args, m),
            "pr" => self.pr(args, m),
            "do" => {
                let (folder, task) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
                if task.trim().is_empty() {
                    let open: Vec<String> = cfg.open_folders().iter().map(crate::folders::describe).collect();
                    bail!("usage: /do <folder> <task>\n\nOpen folders:\n{}", open.join("\n"));
                }
                let me = cfg.self_chat();
                let req = Request {
                    project: Some(folder),
                    question: task,
                    chat_jid: None,
                    requested_by: &format!("whatsapp:{me}"),
                    notify_jid: Some(&me),
                    parent: None,
                };
                let id = crate::folders::enqueue(self.triage.db_mut(), &cfg, &req)?;
                Ok(format!(
                    "Job #{id} queued: an agent will work right in {folder}, with no branch or pull request. The \
                     result and the list of changed files come here. /cancel {id} to stop."
                ))
            }
            "morning" => {
                let text = agenda::morning(self.triage.db(), &cfg)?;
                Ok(text.unwrap_or_else(|| "Nothing is waiting for you.".into()))
            }
            "reminders" | "lembretes" => {
                let words: Vec<&str> = args.split_whitespace().collect();
                match words.as_slice() {
                    [] => agenda::whatsapp_list(self.triage.db()),
                    ["cancel", id] => {
                        let id = id.trim_start_matches('#').parse().context("which number?")?;
                        let r = agenda::cancel(self.triage.db_mut(), id)?;
                        Ok(format!("Cancelled: {}", agenda::line(&r)))
                    }
                    _ => bail!("usage: /reminders, or /reminders cancel <number>"),
                }
            }
            "requests" | "pedidos" => {
                let words: Vec<&str> = args.split_whitespace().collect();
                let (status, id) = match words.as_slice() {
                    [] => return requests::whatsapp_list(self.triage.db(), i64::MAX),
                    ["all"] => return requests::whatsapp_list(self.triage.db(), now_secs() - 30 * 86_400),
                    [status, id] => (*status, id.trim_start_matches('#').parse::<i64>().ok()),
                    _ => ("", None),
                };
                let status = match status {
                    "done" | "delivered" => "delivered",
                    "drop" | "dropped" => "dropped",
                    "open" | "doing" => status,
                    _ => "",
                };
                let (Some(id), false) = (id, status.is_empty()) else {
                    bail!("usage: /requests, /requests all, or /requests <doing|done|drop|open> <number>");
                };
                let db = self.triage.db_mut();
                let r = requests::update(db, id, Some(status), None, None, "command")?;
                Ok(requests::line(&r, &requests::today(db)?))
            }
            "jobs" => {
                let jobs = self.triage.db().jobs(None, 8)?;
                if jobs.is_empty() {
                    return Ok("No jobs yet. Start one with /ask <project> <question>.".into());
                }
                let lines: Vec<String> = jobs
                    .iter()
                    .map(|j| {
                        let icon = match j.status.as_str() {
                            "queued" => "⏳",
                            "running" => "▶️",
                            "done" => "✅",
                            "cancelled" => "⏹",
                            _ => "⚠️",
                        };
                        let q: String = j.question.chars().take(60).collect();
                        let name = crate::jobs::command_name(&j.kind);
                        format!("{icon} #{} /{name} {} · {}: {q}", j.id, j.status, j.project_id)
                    })
                    .collect();
                Ok(format!("{}\n\nDetails: http://{}/#/jobs", lines.join("\n"), cfg.pilot.bind))
            }
            "cancel" => {
                let id: i64 = args
                    .trim()
                    .trim_start_matches('#')
                    .parse()
                    .map_err(|_| anyhow::anyhow!("usage: /cancel <job number>"))?;
                if self.triage.db_mut().request_cancel(id)? {
                    Ok(format!("Stopping job #{id}."))
                } else {
                    bail!("job #{id} is not queued or running")
                }
            }
            other => bail!("/{other} is not available"),
        }
    }

    /// `/ask <project> <question>`, `/ask <question>` in a chat tagged with a project, or
    /// `/ask #<job> <follow-up>`. Queues a read-only agent job; the answer comes to the
    /// self-chat and, for a contact chat, is also saved as that chat's draft.
    fn ask(&mut self, args: &str, m: &CommandMsg) -> Result<String> {
        const USAGE: &str = "usage: /ask <project> <question>, or /ask #<job> <follow-up>";
        let cfg = self.cfg.current();
        let sender = if m.from_me { cfg.self_chat() } else { m.sender_jid.clone() };
        let requested_by = format!("whatsapp:{sender}");
        let notify = cfg.self_chat();
        let args = args.trim();
        if args.is_empty() {
            bail!(USAGE);
        }
        if let Some(rest) = args.strip_prefix('#') {
            let (num, question) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            let parent: i64 = num.parse().map_err(|_| anyhow::anyhow!(USAGE))?;
            if question.trim().is_empty() {
                bail!(USAGE);
            }
            let db = self.triage.db_mut();
            let id = crate::jobs::enqueue_ask(
                db,
                &cfg,
                &Request {
                    project: None,
                    question,
                    chat_jid: None,
                    requested_by: &requested_by,
                    notify_jid: Some(&notify),
                    parent: Some(parent),
                },
            )?;
            return Ok(format!(
                "Job #{id} queued, following up #{parent}. The answer comes here. /cancel {id} to stop."
            ));
        }

        let chat = if cfg.is_owner(&m.chat_jid) { None } else { self.triage.db().chat(&m.chat_jid)? };
        let (first, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        let (project, question) = match cfg.projects.iter().find(|p| p.id.eq_ignore_ascii_case(first)) {
            Some(p) => (p.id.clone(), rest.trim()),
            None => match chat.as_ref().and_then(|c| c.project_id.clone()) {
                Some(p) => (p, args),
                None => {
                    let ids: Vec<&str> =
                        cfg.projects.iter().filter(|p| p.agent.is_some()).map(|p| p.id.as_str()).collect();
                    bail!(
                        "which project? {USAGE} (projects with an agent: {})",
                        if ids.is_empty() { "none".into() } else { ids.join(", ") }
                    )
                }
            },
        };
        if question.is_empty() {
            bail!(USAGE);
        }
        let chat_jid = chat.as_ref().map(|c| c.chat_jid.clone());
        let db = self.triage.db_mut();
        let id = crate::jobs::enqueue_ask(
            db,
            &cfg,
            &Request {
                project: Some(&project),
                question,
                chat_jid: chat_jid.as_deref(),
                requested_by: &requested_by,
                notify_jid: Some(&notify),
                parent: None,
            },
        )?;
        let agent = cfg.project(&project).and_then(|p| p.agent.clone()).unwrap_or_default();
        let about = chat.as_ref().map(|c| format!(", about the chat with *{}*", display_name(c))).unwrap_or_default();
        let draft = if chat.is_some() { " and is saved as a draft there" } else { "" };
        Ok(format!("Job #{id} queued: {agent} will look at {project}{about}. The answer comes here{draft}. /cancel {id} to stop."))
    }

    /// `/pr <project> <task>`, or `/pr <task>` in a chat tagged with a project (the chat is
    /// context). Queues a write job; the result is a pull request, reported to the self-chat.
    fn pr(&mut self, args: &str, m: &CommandMsg) -> Result<String> {
        const USAGE: &str = "usage: /pr <project> <what to change>";
        let cfg = self.cfg.current();
        let sender = if m.from_me { cfg.self_chat() } else { m.sender_jid.clone() };
        let requested_by = format!("whatsapp:{sender}");
        let notify = cfg.self_chat();
        let args = args.trim();
        let chat = if cfg.is_owner(&m.chat_jid) { None } else { self.triage.db().chat(&m.chat_jid)? };
        let (first, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
        let (project, task) = match cfg.projects.iter().find(|p| p.id.eq_ignore_ascii_case(first)) {
            Some(p) => (p.id.clone(), rest.trim()),
            None => match chat.as_ref().and_then(|c| c.project_id.clone()) {
                Some(p) if !args.is_empty() => (p, args),
                _ => {
                    let ids: Vec<&str> = cfg.projects.iter().filter(|p| p.pr.enabled).map(|p| p.id.as_str()).collect();
                    bail!(
                        "which project? {USAGE} (projects with pull requests enabled: {})",
                        if ids.is_empty() { "none".into() } else { ids.join(", ") }
                    )
                }
            },
        };
        if task.is_empty() {
            bail!(USAGE);
        }
        let chat_jid = chat.as_ref().map(|c| c.chat_jid.clone());
        let id = crate::jobs::enqueue_fix(
            self.triage.db_mut(),
            &cfg,
            &Request {
                project: Some(&project),
                question: task,
                chat_jid: chat_jid.as_deref(),
                requested_by: &requested_by,
                notify_jid: Some(&notify),
                parent: None,
            },
        )?;
        let p = cfg.project(&project);
        let agent = p.and_then(|p| p.agent.clone()).unwrap_or_default();
        let base = p.map(|p| p.pr.base.clone()).unwrap_or_default();
        Ok(format!(
            "Job #{id} queued: {agent} will change {project} on a new branch from {base} and open a pull request \
             for you to review. Nothing is merged. The result comes here. /cancel {id} to stop."
        ))
    }

    /// The chat named in `args`, else the chat the command was sent in (not the self-chat).
    fn target_chat(&self, args: &str, m: &CommandMsg) -> Result<ChatRow> {
        let cfg = self.cfg.current();
        let db = self.triage.db();
        if !args.trim().is_empty() {
            return match assist::resolve_chat(db, args)? {
                ChatMatch::One(c) => Ok(*c),
                ChatMatch::None => bail!("no chat matches {:?}", args.trim()),
                ChatMatch::Many(v) => {
                    let names: Vec<String> =
                        v.iter().take(6).map(|c| format!("{} ({})", display_name(c), c.chat_jid)).collect();
                    bail!(
                        "several chats match {:?}: {}. Be more specific or use the number.",
                        args.trim(),
                        names.join(", ")
                    )
                }
            };
        }
        if cfg.is_owner(&m.chat_jid) {
            bail!("which chat? For example: /resume Ana");
        }
        db.chat(&m.chat_jid)?.context("this chat is not stored yet")
    }

    /// The chat's summary, refreshed first when messages arrived after it.
    fn resume(&mut self, chat: &ChatRow) -> Result<String> {
        self.triage.db().ensure_ai_on(&chat.chat_jid)?;
        let stale =
            self.triage.db().latest_summary(&chat.chat_jid)?.is_none_or(|s| s.last_message_ts < chat.last_message_at);
        if stale {
            self.triage.triage_chat(&chat.chat_jid, true)?;
        }
        let db = self.triage.db();
        let c = db.chat(&chat.chat_jid)?.context("chat vanished")?;
        let s = db.latest_summary(&chat.chat_jid)?.context("no summary could be made")?;
        let mut out = format!("*{}*\n{}", display_name(&c), s.text);
        let items: Vec<Value> = serde_json::from_str(&s.open_items).unwrap_or_default();
        if !items.is_empty() {
            out.push_str("\n\nOpen items:");
            for i in items {
                let who = match i.get("who").and_then(Value::as_str) {
                    Some("me") => " (me)",
                    Some("them") => " (them)",
                    _ => "",
                };
                out.push_str(&format!(
                    "\n• [{}]{who} {}",
                    i.get("kind").and_then(Value::as_str).unwrap_or("todo"),
                    i.get("text").and_then(Value::as_str).unwrap_or("")
                ));
            }
        }
        if let Some(intent) = c.intent.as_deref().filter(|i| *i != "none") {
            out.push_str(&format!("\n\nIntent: {}", intent.replace('_', " ")));
        }
        Ok(out)
    }
}

/// `[project|all|unassigned] [N|Nh|Nd]` in any order; default all chats, 24 hours.
fn parse_digest_args(args: &str) -> Result<(Option<String>, i64)> {
    let mut project = None;
    let mut hours = 24;
    for tok in args.split_whitespace() {
        let t = tok.to_ascii_lowercase();
        let num = |s: &str| s.parse::<i64>().ok().filter(|n| (1..=24 * 90).contains(n));
        if let Some(n) = num(&t).or_else(|| t.strip_suffix('h').and_then(num)) {
            hours = n;
        } else if let Some(n) = t.strip_suffix('d').and_then(num) {
            hours = n * 24;
        } else if t == "all" {
            project = None;
        } else {
            project = Some(t);
        }
    }
    Ok((project, hours))
}

const HELP: &str = "\
Just write here, no command needed: \"what did Ana ask this week?\", \"tell Ana I'll send it tomorrow\", \"remind me at 5pm to call Bia\", \"create the folder ana with a note in it\".
When a draft comes: *ok* sends it, *no* drops it, or say what to change.

Commands (replies come here, to your own chat):
/resume <chat> — summary and open items of a chat (name or number). In a chat: /resume
/digest [project|unassigned] [24h|3d] — what happened, chats that need you first
/draft <chat>: <instruction> — draft a reply for you to approve. In a chat: /draft <instruction>
/requests — what people asked you for; /requests doing|done|drop <number> changes one, /requests all adds the closed ones; write *do #3* and an agent works on number 3: it shows you its plan and does it after your ok
/reminders — what you asked to be reminded of; /reminders cancel <number> drops one
/morning — the morning summary, now
/tag <chat> <project|none> — set a chat's project. In a chat: /tag <project>
/ai local <chat> — only the AI on this computer reads a chat; /ai cloud <chat> undoes it
/ai off <chat> — keep AI out of a chat; /ai on <chat> undoes it, /ai lists them
/ask <project> <question> — a coding agent reads the project (read-only) and answers here. In a chat: /ask <question>, the answer is also saved as a draft
/ask #<job> <question> — follow up on a job's answer
/do <folder> <task> — an agent works right in one of your open folders, no branch or pull request; /do lists them
/pr <project> <what to change> — a coding agent changes the project on a new branch and opens a pull request for you to review (was /fix). In a chat: /pr <what to change>
/jobs — recent agent jobs; /cancel <job> — stop one
/help — this list
Nothing is ever sent to your contacts without your ok.";

/// Run commands in the background. Returns the channel ingest uses to pass command messages.
pub fn spawn_worker(cfg: ConfigHandle, db: Db, client: DaemonClient) -> Sender<CommandMsg> {
    let (tx, rx) = mpsc::channel::<CommandMsg>();
    std::thread::Builder::new()
        .name("commands".into())
        .spawn(move || {
            let triage = Triage::new(cfg.clone(), db, Some(client.clone()));
            let mut commands = Commands::new(cfg, triage, Box::new(client));
            for m in rx {
                if let Err(e) = commands.handle(&m) {
                    warn!(error = %format!("{e:#}"), message = %m.message_id, "command failed");
                }
            }
        })
        .expect("spawn commands thread");
    tx
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::config::Config;
    use crate::db::SummaryRow;
    use crate::llm::{Llm, LlmReply};

    const CFG: &str = r#"
[pilot]
owner_jids = ["9@s.whatsapp.net"]

[[senders]]
jid = "7@s.whatsapp.net"
name = "Bia"
allow = ["resume"]

[[projects]]
id = "shop"
name = "Shop"
workdir = "."
"#;

    type SentLog = Arc<Mutex<Vec<(String, String)>>>;

    struct Sent(SentLog);
    impl Outbox for Sent {
        fn send_text(&self, jid: &str, text: &str) -> Result<String> {
            let mut v = self.0.lock().unwrap();
            v.push((jid.into(), text.into()));
            Ok(format!("BOT{}", v.len()))
        }
    }

    /// An assistant that always answers and drafts the same thing.
    struct Writes;
    impl Llm for Writes {
        fn complete_json(&self, _s: &str, _u: &str) -> Result<LlmReply> {
            let value = json!({ "reply": "Aqui está.", "drafts": [{ "chat": "Ana", "text": "Mando amanhã!" }] });
            Ok(LlmReply { value, prompt_tokens: 1, completion_tokens: 1, model: "m".into() })
        }
    }

    struct Down;
    impl Outbox for Down {
        fn send_text(&self, _jid: &str, _text: &str) -> Result<String> {
            anyhow::bail!("daemon said 400")
        }
    }

    #[test]
    fn failed_sends_are_audited() {
        let mut db = Db::open_in_memory().unwrap();
        let err = send_bot_message(&mut db, &Down, "1@s.whatsapp.net", "hello there", "job", json!({ "job": 4 }));
        assert!(err.is_err());
        let rows = db.audit_entries(Some("send_failed"), None, 10).unwrap();
        assert_eq!(rows.len(), 1);
        let d = &rows[0].detail;
        assert_eq!(rows[0].chat_jid.as_deref(), Some("1@s.whatsapp.net"));
        assert_eq!(
            (d["origin"].as_str(), d["job"].as_i64(), d["preview"].as_str()),
            (Some("job"), Some(4), Some("🤖 hello there"))
        );
        assert!(d["error"].as_str().unwrap().contains("400"));
        assert_eq!(db.count_audit_since("send_failed", now_secs() - 60).unwrap(), 1);
        assert_eq!(db.audit_kinds().unwrap(), vec![("send_failed".to_string(), 1)]);
        assert!(db.audit_entries(Some("send_failed"), Some(rows[0].id), 10).unwrap().is_empty());
    }

    struct Fake;
    impl Llm for Fake {
        fn complete_json(&self, _s: &str, _u: &str) -> Result<LlmReply> {
            Ok(LlmReply {
                value: json!({"summary": "Fresh summary.", "intent": "needs_reply", "reply": "Já vejo!"}),
                prompt_tokens: 1,
                completion_tokens: 1,
                model: "f".into(),
            })
        }
    }

    fn setup() -> (Commands, SentLog) {
        let cfg = ConfigHandle::fixed(Config::parse(CFG).unwrap());
        let mut db = Db::open_in_memory().unwrap();
        for (id, chat, ts) in
            [("A", "5511@s.whatsapp.net", now_secs() - 30), ("B", "7@s.whatsapp.net", now_secs() - 20)]
        {
            db.insert_message(
                &Message {
                    message_id: id.into(),
                    chat_jid: chat.into(),
                    sender_jid: chat.into(),
                    sender_name: None,
                    from_me: false,
                    kind: "text".into(),
                    text: Some("oi".into()),
                    media_path: None,
                    transcript: None,
                    timestamp: ts,
                },
                Source::Live,
            )
            .unwrap();
        }
        db.set_chat_name("5511@s.whatsapp.net", "Ana").unwrap();
        let triage = Triage::new(cfg.clone(), db, None).with_llm(Box::new(Fake));
        let sent = Arc::new(Mutex::new(Vec::new()));
        (Commands::new(cfg, triage, Box::new(Sent(sent.clone()))), sent)
    }

    fn cmd(id: &str, chat: &str, sender: &str, from_me: bool, text: &str) -> CommandMsg {
        CommandMsg {
            message_id: id.into(),
            chat_jid: chat.into(),
            sender_jid: sender.into(),
            from_me,
            text: text.into(),
            timestamp: now_secs(),
            reply_to: None,
        }
    }

    #[test]
    fn talking_and_approving_in_the_self_chat() {
        let (mut c, sent) = setup();
        let (me, ana) = ("9@s.whatsapp.net", "5511@s.whatsapp.net");
        c.triage = c.triage.with_llm(Box::new(Writes));
        let to = |jid: &str| sent.lock().unwrap().iter().filter(|(j, _)| j == jid).count();

        c.handle(&cmd("Q1", me, me, true, "diz pra Ana que mando amanhã")).unwrap();
        let log = sent.lock().unwrap().clone();
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].1, "🤖 Aqui está.");
        assert!(log[1].1.starts_with("🤖 Draft #1 for *Ana*") && log[1].1.contains("Mando amanhã!"), "{}", log[1].1);
        assert_eq!(to(ana), 0);
        assert!(c.handle(&cmd("Q1", me, me, true, "diz pra Ana que mando amanhã")).unwrap().is_none(), "runs once");

        let r = c.handle(&cmd("Q2", me, me, true, "Ok")).unwrap().unwrap();
        assert!(r.contains("Sent to *Ana*"), "{r}");
        assert_eq!(sent.lock().unwrap().iter().filter(|(j, t)| j == ana && t == "Mando amanhã!").count(), 1);

        // Only the owner, only in their own chat, never the pilot's own messages.
        let before = sent.lock().unwrap().len();
        for m in [
            cmd("N1", ana, me, true, "tell Bia hi"),
            cmd("N2", ana, ana, false, "ok"),
            cmd("N3", me, ana, false, "ok"),
            cmd("N4", me, me, true, "🤖 Draft #9"),
        ] {
            assert!(c.handle(&m).unwrap().is_none());
        }
        let mut old = cmd("N5", me, me, true, "tell Ana hi");
        old.timestamp -= 3600;
        assert!(c.handle(&old).unwrap().is_none());
        assert_eq!(sent.lock().unwrap().len(), before);
    }

    #[test]
    fn what_goes_to_the_assistant() {
        let cfg = Config::parse(CFG).unwrap();
        let me = "9@s.whatsapp.net";
        let msg = |chat: &str, from_me: bool, kind: &str, text: &str, transcript: Option<&str>| Message {
            message_id: "M".into(),
            chat_jid: chat.into(),
            sender_jid: me.into(),
            sender_name: None,
            from_me,
            kind: kind.into(),
            text: Some(text.into()),
            media_path: None,
            transcript: transcript.map(String::from),
            timestamp: now_secs(),
        };
        let goes = |m: Message| CommandMsg::to_assistant(&m, &cfg).map(|c| c.text);
        assert_eq!(goes(msg(me, true, "text", " oi ", None)).as_deref(), Some("oi"));
        assert_eq!(goes(msg(me, true, "audio", "[voice 3s]", Some("oi"))).as_deref(), Some("oi"));
        assert_eq!(goes(msg(me, true, "audio", "[voice 3s]", None)), None, "waits for the transcript");
        assert_eq!(goes(msg(me, true, "image", "[image] x", None)), None);
        assert_eq!(goes(msg("5511@s.whatsapp.net", true, "text", "oi", None)), None);
        assert_eq!(goes(msg(me, true, "text", "🤖 hello", None)), None);
        let off = Config::parse(&format!("{CFG}\n[assistant]\nenabled = false\n")).unwrap();
        assert!(CommandMsg::to_assistant(&msg(me, true, "text", "oi", None), &off).is_none());
    }

    #[test]
    fn parses_commands_only() {
        assert_eq!(parse("/Resume  Ana Paula "), Some(("resume".into(), "Ana Paula".into())));
        assert_eq!(parse("/help"), Some(("help".into(), String::new())));
        assert_eq!(parse("/home/user/file"), None);
        assert_eq!(parse("/ "), None);
        assert_eq!(parse("hello /resume"), None);
    }

    #[test]
    fn ai_off_and_on() {
        let (mut c, sent) = setup();
        let me = c.cfg.current().self_chat();
        let mut run = |id: &str, text: &str| c.handle(&cmd(id, &me, &me, true, text)).unwrap().unwrap();
        assert!(run("1", "/ai").contains("on for every chat"));
        assert!(run("2", "/ai off Ana").contains("*Ana*: AI off"));
        assert!(run("3", "/ai").contains("1 chat(s): Ana"));
        assert!(run("4", "/resume Ana").contains("AI is off for Ana"));
        assert!(run("5", "/ai on Ana").contains("AI on"));
        assert!(run("6", "/ai maybe").contains("usage"));
        assert!(run("7", "/ai local Ana").contains("no AI on this computer yet"));
        assert_eq!(sent.lock().unwrap().len(), 7);
    }

    /// Fails on purpose: a local-only chat must not get here.
    struct Cloud(Arc<Mutex<Vec<String>>>);
    impl Llm for Cloud {
        fn complete_json(&self, _s: &str, user: &str) -> Result<LlmReply> {
            self.0.lock().unwrap().push(user.into());
            let value = json!({ "reply": "ok" });
            Ok(LlmReply { value, prompt_tokens: 1, completion_tokens: 1, model: "cloud".into() })
        }
    }

    struct Local;
    impl Llm for Local {
        fn complete_json(&self, _s: &str, _u: &str) -> Result<LlmReply> {
            let value = json!({"summary": "SECRET summary.", "intent": "needs_reply", "reply": "SECRET draft"});
            Ok(LlmReply { value, prompt_tokens: 1, completion_tokens: 1, model: "local".into() })
        }
        fn is_local(&self) -> bool {
            true
        }
    }

    #[test]
    fn a_local_chat_never_reaches_the_cloud_through_the_self_chat() {
        let (c, sent) = setup();
        let cfg = ConfigHandle::fixed(Config::parse(&format!("{CFG}\n[local]\nenabled = true\n")).unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let triage = Triage::new(cfg.clone(), c.triage.into_db(), None)
            .with_llm(Box::new(Cloud(seen.clone())))
            .with_local_llm(Box::new(Local));
        let mut c = Commands::new(cfg, triage, Box::new(Sent(sent.clone())));
        let me = c.cfg.current().self_chat();
        let mut n = 0;
        let mut run = |c: &mut Commands, text: &str, reply_to: Option<&str>| {
            n += 1;
            let mut m = cmd(&format!("L{n}"), &me, &me, true, text);
            m.reply_to = reply_to.map(String::from);
            c.handle(&m).unwrap().unwrap_or_default()
        };
        assert!(run(&mut c, "/ai local Ana", None).contains("only the AI on this computer"));
        assert!(run(&mut c, "/ai", None).contains("reads 1 chat(s): Ana"));
        assert!(run(&mut c, "/resume Ana", None).contains("SECRET summary"));
        run(&mut c, "/draft Ana: tell her the SECRET result", None);
        let offer = c.triage.db().offered_drafts().unwrap()[0].offer_message_id.clone().unwrap();
        assert!(sent.lock().unwrap().iter().any(|(_, t)| t.contains("SECRET draft")));
        assert!(seen.lock().unwrap().is_empty(), "no cloud call so far");

        // A change to the draft is written by the local model too.
        run(&mut c, "say SECRET twice", Some(&offer));
        assert!(seen.lock().unwrap().is_empty());
        let d = c.triage.db().offered_drafts().unwrap();
        assert_eq!(d.len(), 1, "the new draft replaces the old one");

        // Then the owner talks to the cloud assistant: nothing of the above is in what it gets.
        run(&mut c, "good morning", None);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(!seen[0].contains("SECRET") && !seen[0].contains("Ana"), "{}", seen[0]);
        assert!(c.triage.db().jobs(None, 5).unwrap().is_empty());
    }

    #[test]
    fn parses_digest_args() {
        assert_eq!(parse_digest_args("").unwrap(), (None, 24));
        assert_eq!(parse_digest_args("3d").unwrap(), (None, 72));
        assert_eq!(parse_digest_args("12h").unwrap(), (None, 12));
        assert_eq!(parse_digest_args("all").unwrap(), (None, 24));
        assert_eq!(parse_digest_args("9999").unwrap(), (Some("9999".into()), 24));
        assert_eq!(parse_digest_args("shop 3d").unwrap(), (Some("shop".into()), 72));
        assert_eq!(parse_digest_args("3d shop").unwrap(), (Some("shop".into()), 72));
        assert_eq!(parse_digest_args("12h all").unwrap(), (None, 12));
    }

    #[test]
    fn owner_resume_from_self_chat_refreshes_and_replies_to_self() {
        let (mut c, sent) = setup();
        let me = "9@s.whatsapp.net";
        let reply = c.handle(&cmd("C1", me, me, true, "/resume ana")).unwrap().unwrap();
        assert!(reply.contains("*Ana*\nFresh summary."), "{reply}");
        assert!(reply.contains("Intent: needs reply"));
        let sent = sent.lock().unwrap().clone();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].0, me, "replies only go to the self-chat");
        let db = c.triage.db();
        assert!(db.is_bot_message("BOT1").unwrap());
        let (msgs, _) = db.messages_after(me, i64::MIN, 10).unwrap();
        assert!(msgs.is_empty(), "bot replies are not conversation");
        assert!(c.handle(&cmd("C1", me, me, true, "/resume ana")).unwrap().is_none(), "never runs twice");
    }

    #[test]
    fn allowlist_and_unknown_commands() {
        let (mut c, sent) = setup();
        // Bia may /resume, in her own chat.
        let r = c.handle(&cmd("B1", "7@s.whatsapp.net", "7@s.whatsapp.net", false, "/resume")).unwrap().unwrap();
        assert!(r.starts_with("🤖 /resume (from Bia)"), "{r}");
        // ...but not /tag, and strangers get nothing at all.
        assert!(c.handle(&cmd("B2", "7@s.whatsapp.net", "7@s.whatsapp.net", false, "/tag shop")).unwrap().is_none());
        assert!(c
            .handle(&cmd("S1", "5511@s.whatsapp.net", "5511@s.whatsapp.net", false, "/resume"))
            .unwrap()
            .is_none());
        assert_eq!(sent.lock().unwrap().len(), 1);
        // The owner gets told about unknown commands and missing arguments.
        let me = "9@s.whatsapp.net";
        assert!(c.handle(&cmd("O1", me, me, true, "/foo")).unwrap().unwrap().contains("unknown command"));
        assert!(c.handle(&cmd("O2", me, me, true, "/fix bug")).unwrap().unwrap().contains("which project?"));
        let r = c.handle(&cmd("O4", me, me, true, "/fix shop make it faster")).unwrap().unwrap();
        assert!(r.contains("has no agent configured"), "{r}");
        // Stale commands (replays) are ignored.
        let mut old = cmd("O3", me, me, true, "/help");
        old.timestamp -= 3600;
        assert!(c.handle(&old).unwrap().is_none());
    }

    #[test]
    fn draft_and_tag_from_a_contact_chat() {
        let (mut c, sent) = setup();
        let ana = "5511@s.whatsapp.net";
        c.handle(&cmd("D1", ana, "9@s.whatsapp.net", true, "/draft diga que amanhã")).unwrap().unwrap();
        let r = sent.lock().unwrap().last().unwrap().1.clone();
        assert!(r.contains("Draft #1 for *Ana*") && r.contains("Já vejo!"), "{r}");
        let d = c.triage.db().pending_draft(ana).unwrap().unwrap();
        assert_eq!(d.instruction.as_deref(), Some("diga que amanhã"));
        assert!(sent.lock().unwrap().iter().all(|(jid, _)| jid == "9@s.whatsapp.net"), "nothing goes to Ana");
        let (msgs, _) = c.triage.db().messages_after(ana, i64::MIN, 10).unwrap();
        assert!(msgs.iter().all(|m| m.message_id != "D1"), "the command message is not conversation");

        let r = c.handle(&cmd("T1", ana, "9@s.whatsapp.net", true, "/tag shop")).unwrap().unwrap();
        assert!(r.contains("*Ana* → Shop (manual)."), "{r}");
        let r = c.handle(&cmd("T2", "9@s.whatsapp.net", "9@s.whatsapp.net", true, "/tag Ana nope")).unwrap().unwrap();
        assert!(r.contains("unknown project"), "{r}");
    }

    #[test]
    fn digest_command() {
        let (mut c, _) = setup();
        c.triage
            .db_mut()
            .insert_summary(&SummaryRow {
                id: 0,
                chat_jid: "5511@s.whatsapp.net".into(),
                full: true,
                last_message_id: None,
                last_message_ts: now_secs(),
                covered: 1,
                since_full: 0,
                text: "Ana wants a quote.".into(),
                open_items: "[]".into(),
                intent: None,
                model: "m".into(),
                created_at: 0,
            })
            .unwrap();
        let me = "9@s.whatsapp.net";
        let r = c.handle(&cmd("G1", me, me, true, "/digest 2h")).unwrap().unwrap();
        assert!(r.contains("Last 2h:") && r.contains("*Ana*: Ana wants a quote."), "{r}");
        let r = c.handle(&cmd("G2", me, me, true, "/digest nope")).unwrap().unwrap();
        assert!(r.contains("unknown project"), "{r}");
    }
}
