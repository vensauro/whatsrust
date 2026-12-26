//! Approving drafts from WhatsApp.
//!
//! A draft is *offered*: its full text is sent to the owner's own chat. The owner answers
//! "ok" to send it or "no" to drop it. Reading that answer is plain code, never a model, and
//! what is sent is exactly the stored text that was shown. When it is not certain which
//! draft an "ok" is about, nothing is sent and the owner is asked for the number.

use anyhow::{bail, Context, Result};
use serde_json::json;
use tracing::{info, warn};

use crate::assist::display_name;
use crate::commands::{send_bot_message, CommandMsg, Outbox};
use crate::config::Config;
use crate::db::{now_secs, Db, DraftRow, Message, Source};
use crate::http::{file_kind, maybe_sent};
use crate::jobs::clip;
use crate::requests;

const APPROVE: &[&str] = &[
    "ok",
    "okay",
    "sim",
    "yes",
    "send",
    "send it",
    "envia",
    "envie",
    "enviar",
    "manda",
    "mande",
    "mandar",
    "pode enviar",
    "pode mandar",
    "aprovado",
    "👍",
];
const REJECT: &[&str] = &[
    "no",
    "não",
    "nao",
    "discard",
    "drop it",
    "descarta",
    "descarte",
    "descartar",
    "cancela",
    "não envia",
    "nao envia",
    "não manda",
    "nao manda",
];

/// The owner's answer to an offered draft, with the draft number when they gave one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Approve(Option<i64>),
    Reject(Option<i64>),
}

/// Read a message that is nothing but an approval or a refusal, e.g. `ok`, `Ok 12!`, `não #12`.
/// Anything longer ("ok, but change the date") is not a verdict.
pub fn parse_verdict(text: &str) -> Option<Verdict> {
    let t = text.trim().trim_end_matches(['.', '!', ' ']).to_lowercase();
    let (words, id) = match t.rsplit_once(char::is_whitespace) {
        Some((w, n)) => match n.trim_start_matches('#').parse::<i64>() {
            Ok(id) if id > 0 => (w.trim_end().to_string(), Some(id)),
            _ => (t.clone(), None),
        },
        None => (t.clone(), None),
    };
    if APPROVE.contains(&words.as_str()) {
        Some(Verdict::Approve(id))
    } else if REJECT.contains(&words.as_str()) {
        Some(Verdict::Reject(id))
    } else {
        None
    }
}

/// Show a pending draft in the owner's own chat and wait for their answer there.
pub fn offer(db: &mut Db, cfg: &Config, outbox: &dyn Outbox, draft_id: i64) -> Result<()> {
    let d = db.draft(draft_id)?.filter(|d| d.status == "pending").context("the draft is no longer pending")?;
    let name = chat_name(db, &d.chat_jid)?;
    let (recent, _) = db.messages_after(&d.chat_jid, i64::MIN, 1)?;
    let last = recent
        .last()
        .filter(|m| !m.from_me)
        .map(|m| format!("_They wrote:_ {}\n\n", clip(&one_line(&m.prompt_text()), 200)))
        .unwrap_or_default();
    let first = match d.chat_jid.split_once('@') {
        Some((number, "s.whatsapp.net")) if recent.is_empty() => format!("_First message to +{number}_\n\n"),
        _ => String::new(),
    };
    let file = requests::draft_file(cfg, &d)?
        .map(|f| format!("📎 {} ({})\n\n", f.name, requests::human_size(f.size)))
        .unwrap_or_default();
    let body = if d.text.is_empty() { "_(only the file, no text)_" } else { d.text.as_str() };
    let delivers = match d.request_id {
        Some(id) => db.request(id)?.map(|r| format!("_Delivers request #{}: {}_\n\n", r.id, r.text)),
        None => None,
    }
    .unwrap_or_default();
    // The assistant in this chat may be a cloud model: only an answer to the draft itself stays here.
    let change = if db.chat(&d.chat_jid)?.is_some_and(|c| c.ai_local) {
        "or *reply to this message* with what to change (written by the AI on this computer)"
    } else {
        "or tell me what to change"
    };
    let text = format!(
        "🤖 Draft #{} for *{name}*\n\n{first}{last}{file}{body}\n\n{delivers}Send it? *ok* or *no*, {change}.",
        d.id
    );
    let id = send_bot_message(db, outbox, &cfg.self_chat(), &text, "offer", json!({ "draft_id": d.id }))?;
    db.mark_draft_offered(d.id, &id)
}

/// Act on the owner's verdict. `None` when it is not about a draft: no draft is waiting, or the
/// pilot's last message was something else, so a bare "ok" belongs to the conversation.
pub fn decide(
    db: &mut Db,
    cfg: &Config,
    outbox: &dyn Outbox,
    m: &CommandMsg,
    verdict: Verdict,
) -> Result<Option<String>> {
    let (approve, number) = match verdict {
        Verdict::Approve(n) => (true, n),
        Verdict::Reject(n) => (false, n),
    };
    let quoted = match m.reply_to.as_deref() {
        Some(id) => db.draft_by_offer(id)?,
        None => None,
    };
    let draft = if let Some(n) = number {
        match db.draft(n)? {
            Some(d) if d.offered_at.is_some() => d,
            _ => bail!("there is no draft #{n} waiting here"),
        }
    } else if let Some(d) = quoted {
        d
    } else {
        let waiting = db.offered_drafts()?;
        let last_bot = db.last_bot_message(&m.chat_jid)?;
        let is_last = |d: &DraftRow| d.offer_message_id.is_some() && d.offer_message_id == last_bot;
        if !waiting.iter().any(is_last) {
            return Ok(None);
        }
        // Certain only with one draft waiting, shown before the owner wrote.
        match waiting.as_slice() {
            [d] if d.offered_at.is_some_and(|t| t <= m.timestamp) => d.clone(),
            _ => return Ok(Some(which_one(db, &waiting, approve)?)),
        }
    };
    let name = chat_name(db, &draft.chat_jid)?;
    match draft.status.as_str() {
        "pending" => {}
        "sent" => return Ok(Some(format!("Draft #{} to *{name}* was already sent.", draft.id))),
        "superseded" => return Ok(Some(format!("Draft #{} was replaced or is out of date. Nothing sent.", draft.id))),
        "unconfirmed" => {
            return Ok(Some(format!(
                "Draft #{} may already have reached *{name}*: WhatsApp did not confirm it. Check that chat.",
                draft.id
            )))
        }
        "sending" => return Ok(Some(format!("Draft #{} is being sent.", draft.id))),
        _ => return Ok(Some(format!("Draft #{} was discarded.", draft.id))),
    }
    if !approve {
        db.discard_draft(draft.id)?;
        return Ok(Some(format!("Draft #{} for *{name}* discarded.", draft.id)));
    }
    // The chat moved on after the draft was written: only an explicit number sends it.
    if number.is_none() {
        let (newer, _) = db.messages_after(&draft.chat_jid, draft.created_at, 1)?;
        if let Some(n) = newer.last() {
            let who = if n.from_me { "You" } else { "They" };
            return Ok(Some(format!(
                "Not sent yet. {who} wrote in *{name}* after this draft: {}\n\nReply *ok {}* to send it anyway.",
                clip(&one_line(&n.prompt_text()), 200),
                draft.id
            )));
        }
    }
    send_message(db, cfg, outbox, &draft.chat_jid, &draft.text, Some(draft.id), "whatsapp")?;
    let delivered = draft.request_id.map(|r| format!(" Request #{r} is delivered.")).unwrap_or_default();
    Ok(Some(format!("✅ Sent to *{name}* (draft #{}).{delivered}", draft.id)))
}

fn which_one(db: &Db, waiting: &[DraftRow], approve: bool) -> Result<String> {
    let word = if approve { "ok" } else { "no" };
    let mut out = String::from("Which one?");
    for d in waiting.iter().rev().take(10) {
        let name = chat_name(db, &d.chat_jid)?;
        out.push_str(&format!("\n• *{word} {}* — {name}: {}{}", d.id, clip(&one_line(&d.text), 80), attached(d)));
    }
    Ok(out)
}

/// ` 📎 name` for a draft with a file.
fn attached(d: &DraftRow) -> String {
    d.file_path.as_deref().map(|p| format!(" 📎 {}", requests::file_name(p))).unwrap_or_default()
}

/// Send `text`, and the draft's file if it has one, to a contact and record it. The only path to a contact: the web UI's
/// Approve & Send and the owner's "ok" both end here. A draft is claimed first, so
/// approving it in two places sends it once.
pub fn send_message(
    db: &mut Db,
    cfg: &Config,
    outbox: &dyn Outbox,
    jid: &str,
    text: &str,
    draft_id: Option<i64>,
    origin: &str,
) -> Result<String> {
    let draft = match draft_id {
        Some(id) => db.draft(id)?,
        None => None,
    };
    let file = match &draft {
        Some(d) => requests::draft_file(cfg, d)?,
        None => None,
    };
    if file.is_some() && text.chars().count() > requests::MAX_CAPTION {
        bail!("the text under a file can have at most {} characters", requests::MAX_CAPTION);
    }
    if file.is_none() && text.trim().is_empty() {
        bail!("nothing to send");
    }
    if let Some(id) = draft_id {
        if !db.claim_draft(id)? {
            bail!("draft #{id} is no longer pending");
        }
    }
    let result = match &file {
        Some(f) => outbox.send_file(jid, &f.path, text),
        None => outbox.send_text(jid, text),
    };
    let message_id = match result {
        Ok(id) => id,
        Err(e) => {
            db.audit_send_failure(jid, origin, &format!("{e:#}"), text, json!({ "draft_id": draft_id }))?;
            // It may have gone out: never offer to send it a second time.
            if maybe_sent(&e) {
                if let Some(id) = draft_id {
                    db.mark_draft_unconfirmed(id)?;
                }
                return Err(e.context("WhatsApp did not confirm the message; check the chat before sending it again"));
            }
            if let Some(id) = draft_id {
                db.release_draft(id)?;
            }
            return Err(e.context("send failed"));
        }
    };
    if let Some(id) = draft_id {
        db.mark_draft_sent(id, text, &message_id)?;
    }
    if let Some(id) = draft.as_ref().and_then(|d| d.request_id) {
        if let Err(e) = requests::update(db, id, Some("delivered"), None, None, origin) {
            warn!(request = id, error = %format!("{e:#}"), "could not mark the request delivered");
        }
    }
    // Stored the way ingest stores the same message from the phone.
    let (kind, stored) = match &file {
        Some(f) => {
            let (kind, label) = match file_kind(&f.path).0 {
                "image" => ("image", "[image]".to_string()),
                "video" => ("video", "[video]".to_string()),
                _ => ("document", format!("[doc: {}]", requests::file_name(&f.name))),
            };
            (kind, format!("{label} {text}").trim_end().to_string())
        }
        None => ("text", text.to_string()),
    };
    db.insert_message(
        &Message {
            message_id: message_id.clone(),
            chat_jid: jid.to_string(),
            sender_jid: cfg.self_chat(),
            sender_name: None,
            from_me: true,
            kind: kind.into(),
            text: Some(stored),
            media_path: file.as_ref().map(|f| f.path.to_string_lossy().into_owned()),
            transcript: None,
            timestamp: now_secs(),
        },
        Source::Pilot,
    )?;
    db.mark_seen(jid, now_secs())?;
    db.audit(
        "send",
        Some(jid),
        &json!({ "draft_id": draft_id, "message_id": message_id, "chars": text.chars().count(), "from": origin,
                 "file": file.as_ref().map(|f| &f.name) }),
    )?;
    info!(chat = %jid, draft = ?draft_id, origin, "message sent");
    Ok(message_id)
}

fn chat_name(db: &Db, jid: &str) -> Result<String> {
    Ok(db.chat(jid)?.map_or_else(|| jid.to_string(), |c| display_name(&c)))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    const ME: &str = "9@s.whatsapp.net";
    const ANA: &str = "1@s.whatsapp.net";
    const BIA: &str = "2@s.whatsapp.net";

    #[derive(Default)]
    struct Sent {
        log: Mutex<Vec<(String, String)>>,
        down: bool,
        lost: bool,
    }
    impl Outbox for Sent {
        fn send_text(&self, jid: &str, text: &str) -> Result<String> {
            if self.down && jid != ME {
                bail!("daemon said 500");
            }
            if self.lost && jid != ME {
                bail!("POST /api/send returned HTTP 500: send timed out (30s)");
            }
            let mut log = self.log.lock().unwrap();
            log.push((jid.into(), text.into()));
            Ok(format!("OUT{}", log.len()))
        }
        fn send_file(&self, jid: &str, path: &std::path::Path, caption: &str) -> Result<String> {
            self.send_text(jid, &format!("FILE {} {caption}", path.file_name().unwrap().to_string_lossy()))
        }
    }
    impl Sent {
        fn to(&self, jid: &str) -> Vec<String> {
            self.log.lock().unwrap().iter().filter(|(j, _)| j == jid).map(|(_, t)| t.clone()).collect()
        }
    }

    fn setup() -> (Db, Config) {
        let cfg = Config::parse(&format!("[pilot]\nowner_jids = [\"{ME}\"]\n")).unwrap();
        let mut db = Db::open_in_memory().unwrap();
        for (id, chat, name) in [("A", ANA, "Ana"), ("B", BIA, "Bia")] {
            incoming(&mut db, id, chat, now_secs() - 100, "when?");
            db.set_chat_name(chat, name).unwrap();
        }
        (db, cfg)
    }

    fn incoming(db: &mut Db, id: &str, chat: &str, ts: i64, text: &str) {
        let m = Message {
            message_id: id.into(),
            chat_jid: chat.into(),
            sender_jid: chat.into(),
            sender_name: None,
            from_me: false,
            kind: "text".into(),
            text: Some(text.into()),
            media_path: None,
            transcript: None,
            timestamp: ts,
        };
        db.insert_message(&m, Source::Live).unwrap();
    }

    #[test]
    fn a_file_delivers_its_request_once() {
        let (mut db, mut cfg) = setup();
        let dir = std::env::temp_dir().join(format!("pilot-deliver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("banner.png"), "png").unwrap();
        cfg.requests.files_dir = dir.clone();
        let out = Sent::default();
        let r = requests::add(&mut db, ANA, "Banner", None, "ui").unwrap();
        let draft = |db: &mut Db, text: &str| {
            let file = Some(requests::find_file(&cfg, "banner").unwrap());
            let extra = crate::db::DraftExtra { file, request_id: Some(r.id) };
            let id = db.insert_draft_with(ANA, None, text, "assistant", None, &extra).unwrap();
            offer(db, &cfg, &out, id).unwrap();
        };
        draft(&mut db, "Segue!");
        let shown = out.to(ME).pop().unwrap();
        assert!(
            shown.contains("📎 banner.png (1 KB)\n\nSegue!") && shown.contains("Delivers request #1: Banner"),
            "{shown}"
        );

        // The file changed after it was shown: nothing goes out, and the draft can be redone.
        std::fs::write(dir.join("banner.png"), "another png").unwrap();
        let m = CommandMsg {
            message_id: "X".into(),
            chat_jid: ME.into(),
            sender_jid: ME.into(),
            from_me: true,
            text: "ok".into(),
            timestamp: now_secs(),
            reply_to: None,
        };
        let e = decide(&mut db, &cfg, &out, &m, Verdict::Approve(None)).unwrap_err();
        assert!(e.to_string().contains("changed"), "{e}");
        assert!(out.to(ANA).is_empty());

        draft(&mut db, "");
        assert!(out.to(ME).pop().unwrap().contains("only the file"));
        let said = say(&mut db, &cfg, &out, "ok", None).unwrap();
        assert!(said.contains("Request #1 is delivered"), "{said}");
        assert_eq!(out.to(ANA), ["FILE banner.png "]);
        assert_eq!(db.request(r.id).unwrap().unwrap().status, "delivered");
        let (msgs, _) = db.messages_after(ANA, now_secs() - 5, 5).unwrap();
        assert_eq!((msgs[0].kind.as_str(), msgs[0].text.as_deref()), ("image", Some("[image]")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unconfirmed_send_is_never_repeated() {
        let (mut db, cfg) = setup();
        let mut out = Sent { lost: true, ..Default::default() };
        let id = offered(&mut db, &cfg, &out, ANA, "Oi");
        assert!(send_message(&mut db, &cfg, &out, ANA, "Oi", Some(id), "ui").is_err());
        assert_eq!(db.draft(id).unwrap().unwrap().status, "unconfirmed");
        out.lost = false;
        let said = say(&mut db, &cfg, &out, &format!("ok {id}"), None).unwrap();
        assert!(said.contains("may already have reached *Ana*"), "{said}");
        assert!(out.to(ANA).is_empty());
    }

    fn offered(db: &mut Db, cfg: &Config, out: &Sent, chat: &str, text: &str) -> i64 {
        let id = db.insert_draft(chat, None, text, "llm", None).unwrap();
        offer(db, cfg, out, id).unwrap();
        id
    }

    fn say(db: &mut Db, cfg: &Config, out: &Sent, text: &str, reply_to: Option<&str>) -> Option<String> {
        let m = CommandMsg {
            message_id: "X".into(),
            chat_jid: ME.into(),
            sender_jid: ME.into(),
            from_me: true,
            text: text.into(),
            timestamp: now_secs(),
            reply_to: reply_to.map(String::from),
        };
        decide(db, cfg, out, &m, parse_verdict(text).unwrap()).unwrap()
    }

    #[test]
    fn only_whole_messages_are_verdicts() {
        assert_eq!(parse_verdict(" Ok! "), Some(Verdict::Approve(None)));
        assert_eq!(parse_verdict("Pode enviar"), Some(Verdict::Approve(None)));
        assert_eq!(parse_verdict("ok #12"), Some(Verdict::Approve(Some(12))));
        assert_eq!(parse_verdict("Não"), Some(Verdict::Reject(None)));
        assert_eq!(parse_verdict("no 7"), Some(Verdict::Reject(Some(7))));
        for t in ["ok, but change the date", "não sei", "send Ana the file", "12", "", "envia amanhã", "ok -3"] {
            assert_eq!(parse_verdict(t), None, "{t}");
        }
    }

    #[test]
    fn ok_sends_exactly_the_shown_text_once() {
        let (mut db, cfg) = setup();
        let out = Sent::default();
        let text = format!("Tomorrow at 10.\n{}", "long ".repeat(700));
        offered(&mut db, &cfg, &out, ANA, text.trim());
        assert!(out.to(ME)[0].contains(text.trim()), "the whole text is shown");
        assert!(out.to(ANA).is_empty(), "an offer sends nothing to the contact");
        assert!(say(&mut db, &cfg, &out, "ok", None).unwrap().contains("Sent to *Ana*"));
        assert_eq!(out.to(ANA), [text.trim()]);
        assert_eq!(say(&mut db, &cfg, &out, "ok", None), None, "nothing waits any more");
        assert!(say(&mut db, &cfg, &out, "ok 1", None).unwrap().contains("already sent"));
        assert_eq!(out.to(ANA).len(), 1);
    }

    #[test]
    fn an_unclear_ok_sends_nothing() {
        let (mut db, cfg) = setup();
        let out = Sent::default();
        let a = offered(&mut db, &cfg, &out, ANA, "to Ana");
        let b = offered(&mut db, &cfg, &out, BIA, "to Bia");
        let r = say(&mut db, &cfg, &out, "ok", None).unwrap();
        assert!(r.contains("Which one?") && r.contains(&format!("ok {a}")) && r.contains(&format!("ok {b}")), "{r}");
        assert!(out.to(ANA).is_empty() && out.to(BIA).is_empty());

        // Answering the offer itself, or giving the number, is clear.
        say(&mut db, &cfg, &out, "ok", Some("OUT1")).unwrap();
        assert_eq!((out.to(ANA).len(), out.to(BIA).len()), (1, 0));

        // After another message from the pilot, a bare "ok" is conversation.
        send_bot_message(&mut db, &out, ME, "Anything else?", "assistant", json!({})).unwrap();
        assert_eq!(say(&mut db, &cfg, &out, "ok", None), None);
        assert!(out.to(BIA).is_empty());
        say(&mut db, &cfg, &out, &format!("no {b}"), None).unwrap();
        assert_eq!(db.draft(b).unwrap().unwrap().status, "discarded");
        assert!(out.to(BIA).is_empty());
    }

    #[test]
    fn a_draft_the_owner_was_not_shown_cannot_be_sent() {
        let (mut db, cfg) = setup();
        let out = Sent::default();
        let id = db.insert_draft(ANA, None, "hidden", "llm:ui", None).unwrap();
        let m = CommandMsg {
            message_id: "X".into(),
            chat_jid: ME.into(),
            sender_jid: ME.into(),
            from_me: true,
            text: String::new(),
            timestamp: now_secs(),
            reply_to: None,
        };
        assert!(decide(&mut db, &cfg, &out, &m, Verdict::Approve(Some(id))).is_err());
        // One shown after the owner wrote "ok" does not count either.
        offer(&mut db, &cfg, &out, id).unwrap();
        let early = CommandMsg { timestamp: now_secs() - 60, ..m };
        assert!(decide(&mut db, &cfg, &out, &early, Verdict::Approve(None)).unwrap().unwrap().contains("Which one?"));
        assert!(out.to(ANA).is_empty());
    }

    #[test]
    fn a_chat_that_moved_on_needs_the_number() {
        let (mut db, cfg) = setup();
        let out = Sent::default();
        let id = offered(&mut db, &cfg, &out, ANA, "Tomorrow");
        incoming(&mut db, "A2", ANA, now_secs() + 5, "never mind");
        let r = say(&mut db, &cfg, &out, "ok", None).unwrap();
        assert!(r.contains("Not sent yet") && r.contains("never mind"), "{r}");
        assert!(out.to(ANA).is_empty());
        say(&mut db, &cfg, &out, &format!("ok {id}"), None).unwrap();
        assert_eq!(out.to(ANA), ["Tomorrow"]);
    }

    #[test]
    fn a_failed_send_keeps_the_draft() {
        let (mut db, cfg) = setup();
        let out = Sent { down: true, ..Default::default() };
        let id = offered(&mut db, &cfg, &out, ANA, "Tomorrow");
        assert!(send_message(&mut db, &cfg, &out, ANA, "Tomorrow", Some(id), "whatsapp").is_err());
        assert_eq!(db.draft(id).unwrap().unwrap().status, "pending");
        assert_eq!(db.audit_entries(Some("send_failed"), None, 5).unwrap().len(), 1);
    }
}
