//! Client requests: what people asked the owner to make, do or send, and where each one stands.
//!
//! Triage finds requests in the conversations and notices when they were delivered; the owner
//! corrects the list from WhatsApp or the web UI. The list is only a record: nothing in it
//! sends anything.
//!
//! This is also where files for drafts come from. Only files inside `requests.files_dir` can
//! be attached, a draft keeps the size and date of the file it was shown with, and the send is
//! refused when the file is not that one any more.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tracing::info;

use crate::assist::{display_name, sanitize};
use crate::assistant::fold;
use crate::config::Config;
use crate::db::{now_secs, Db, DraftRow, RequestRow};
use crate::jobs::{clip, enqueue_request, Request};
use crate::triage::utc_day;

/// Every status and how it is shown.
pub const STATUSES: &[(&str, &str)] =
    &[("open", "to do"), ("doing", "in progress"), ("delivered", "delivered"), ("dropped", "dropped")];
const MAX_TEXT: usize = 300;
const MAX_NEW_PER_TRIAGE: usize = 5;
/// How long the model is reminded of closed requests, so it does not add them again.
const CLOSED_MEMORY_SECS: i64 = 60 * 86_400;
/// WhatsApp's limit for the text under a file.
pub const MAX_CAPTION: usize = 1024;
/// The daemon's limit for one file.
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_FILES: usize = 2000;
const MAX_DEPTH: usize = 3;

pub fn label(status: &str) -> &str {
    STATUSES.iter().find(|(s, _)| *s == status).map_or(status, |(_, l)| l)
}

pub fn is_open(status: &str) -> bool {
    matches!(status, "open" | "doing")
}

// ---- found by triage -------------------------------------------------------------------

/// Extra triage instructions: find new requests and close the ones that ended.
pub fn triage_instructions(db: &Db, chat_jid: &str) -> Result<String> {
    let mut out = String::from(
        "Also keep the list of requests of this chat. Return \"requests\": {\"new\": [{\"text\": \"...\", \"due\": \
         \"YYYY-MM-DD\" or null}], \"closed\": [{\"id\": 1, \"status\": \"delivered|dropped\"}]}.\n\
         A request is something concrete that someone in this chat asked \"Me\" to make, change, do or send (a file, a \
         design, a fix, a quote). It is not a question a simple answer settles, small talk, or something asked of \
         somebody else or by \"Me\".\n\
         - new: requests still pending that are not tracked below, also those only the previous summary mentions. One \
         entry per deliverable, one short line that stands alone, in the chat's language. A detail, a reminder or a \
         correction about a tracked request is not a new one. due: only a date they stated.\n\
         - closed: tracked open requests that ended. delivered = \"Me\" sent it or said it is done, and nobody asked \
         for a correction since; dropped = they said they no longer want it. When in doubt, leave it open.\n",
    );
    let tracked: Vec<String> = db
        .requests(Some(chat_jid), now_secs() - CLOSED_MEMORY_SECS)?
        .iter()
        .take(40)
        .map(|r| format!("#{} [{}] {}\n", r.id, r.status, sanitize(&r.text)))
        .collect();
    if tracked.is_empty() {
        out.push_str("Tracked requests: none yet.\n\n");
    } else {
        out.push_str(&format!("Tracked requests:\n<<<DATA\n{}DATA>>>\n\n", tracked.concat()));
    }
    Ok(out)
}

/// Store what triage found. Wrong ids and repeated requests are ignored: the text behind them
/// comes from other people.
pub fn apply_triage(db: &mut Db, chat_jid: &str, value: &Value) -> Result<()> {
    let Some(found) = value.get("requests") else { return Ok(()) };
    let list = |key: &str| found.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    for c in list("closed") {
        let (Some(id), Some(status)) = (c.get("id").and_then(Value::as_i64), c.get("status").and_then(Value::as_str))
        else {
            continue;
        };
        if is_open(status) || !valid_status(status) {
            continue;
        }
        // Reopened by the owner: only the owner closes it again.
        let known = db.request(id)?.filter(|r| r.chat_jid == chat_jid && is_open(&r.status) && !r.locked);
        if let Some(r) = known {
            db.update_request(r.id, status, &r.text, r.due.as_deref(), false)?;
            audit(db, chat_jid, r.id, status, "ai")?;
        }
    }
    let known: Vec<String> = db.requests(Some(chat_jid), 0)?.iter().map(|r| fold(&r.text)).collect();
    for n in list("new").iter().take(MAX_NEW_PER_TRIAGE) {
        let text = one_line(n.get("text").and_then(Value::as_str).unwrap_or(""));
        if text.is_empty() || known.contains(&fold(&clip(&text, MAX_TEXT))) {
            continue;
        }
        let due = n.get("due").and_then(Value::as_str).filter(|d| valid_date(d));
        let id = db.insert_request(chat_jid, &clip(&text, MAX_TEXT), due, "ai")?;
        audit(db, chat_jid, id, "open", "ai")?;
        info!(chat = chat_jid, request = id, "request found");
    }
    Ok(())
}

// ---- changed by the owner --------------------------------------------------------------

/// Change a request. `None` leaves a field as it is; an empty `due` clears it.
pub fn update(
    db: &mut Db,
    id: i64,
    status: Option<&str>,
    text: Option<&str>,
    due: Option<&str>,
    origin: &str,
) -> Result<RequestRow> {
    let r = db.request(id)?.with_context(|| format!("there is no request #{id}"))?;
    db.ensure_ai_on(&r.chat_jid)?;
    let status = status.unwrap_or(&r.status);
    check(status, due)?;
    let text = match text {
        Some(t) => checked_text(t)?,
        None => r.text.clone(),
    };
    let due = match due {
        Some("") => None,
        Some(d) => Some(d),
        None => r.due.as_deref(),
    };
    let locked = is_open(status) && (r.locked || !is_open(&r.status));
    db.update_request(id, status, &text, due, locked)?;
    audit(db, &r.chat_jid, id, status, origin)?;
    db.request(id)?.context("the request is gone")
}

pub fn add(db: &mut Db, chat_jid: &str, text: &str, due: Option<&str>, origin: &str) -> Result<RequestRow> {
    db.ensure_ai_on(chat_jid)?;
    let due = due.filter(|d| !d.is_empty());
    check("open", due)?;
    let id = db.insert_request(chat_jid, &checked_text(text)?, due, "owner")?;
    audit(db, chat_jid, id, "open", origin)?;
    db.request(id)?.context("the request is gone")
}

/// The project whose agent would work on request `id`: `project` when named, else the chat's.
/// Fails when nothing can work on it now.
pub fn check_work(db: &Db, cfg: &Config, id: i64, project: Option<&str>) -> Result<(RequestRow, String)> {
    crate::jobs::ensure_agents_allowed(cfg)?;
    let r = db.request(id)?.with_context(|| format!("there is no request #{id}"))?;
    db.ensure_cloud_ai(&r.chat_jid)?;
    if !is_open(&r.status) {
        bail!("request #{id} is {}; open it again first", label(&r.status));
    }
    let of_chat = db.chat(&r.chat_jid)?.and_then(|c| c.project_id);
    let with_agent = || {
        let ids: Vec<&str> = cfg.projects.iter().filter(|p| p.agent.is_some()).map(|p| p.id.as_str()).collect();
        ids.join(", ")
    };
    let Some(wanted) = project.filter(|p| !p.trim().is_empty()).map(String::from).or(of_chat) else {
        bail!("the chat of request #{id} has no project; ask the owner which one it is for: {}", with_agent());
    };
    let p = cfg.project(wanted.trim()).with_context(|| format!("unknown project {wanted:?}"))?;
    if p.agent.is_none() {
        bail!("{} has no agent; projects with one: {}", p.name, with_agent());
    }
    let busy = db
        .jobs(Some(&r.chat_jid), 50)?
        .into_iter()
        .find(|j| j.request_id == Some(id) && matches!(j.status.as_str(), "queued" | "running"));
    if let Some(j) = busy {
        bail!("job #{} is already working on request #{id}", j.id);
    }
    Ok((r, p.id.clone()))
}

/// "Do #3": an agent finds out what the request takes. It only reads; the result comes to the
/// owner as a question, a draft for the person who asked, or a `/pr` or plan that waits for an ok.
/// Asked again, the same agent conversation goes on with the owner's new words. The
/// question is made of the stored request and the owner's own words, nothing written by a model
/// now. Returns what to tell the owner.
pub fn work(db: &mut Db, cfg: &Config, id: i64, project: Option<&str>, owner_words: &str) -> Result<String> {
    let (r, project) = check_work(db, cfg, id, project)?;
    let name = db.chat(&r.chat_jid)?.map_or_else(|| r.chat_jid.clone(), |c| display_name(&c));
    let due = r.due.as_deref().map(|d| format!(" (due {d})")).unwrap_or_default();
    let last = db.last_request_job(id)?;
    let agent = cfg.project(&project).and_then(|p| p.agent.as_deref());
    // After a failed job start afresh: its agent conversation may be the problem.
    let parent = last
        .as_ref()
        .filter(|j| matches!(j.kind.as_str(), "ask" | "run") && j.status == "done")
        .filter(|j| j.project_id == project && Some(j.agent_id.as_str()) == agent)
        .map(|j| j.id);
    let mut question = format!(
        "{} this request, which came from the WhatsApp chat {name}: {}{due}\nThe owner's words about it now: {}",
        if parent.is_some() { "Go on with" } else { "Work on" },
        r.text,
        clip(owner_words.trim(), 2000)
    );
    if let Some(j) = last.filter(|j| j.kind == "run" && j.status != "done") {
        question.push_str(&format!(
            "\nAn agent already tried to carry out a plan for it (job #{}) and did not finish. Check what it changed \
             before you plan again. Its report: {}",
            j.id,
            clip(&[j.error.as_deref(), j.notes.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" "), 1000)
        ));
    }
    let me = cfg.self_chat();
    let req = Request {
        project: Some(&project),
        question: &question,
        chat_jid: Some(&r.chat_jid),
        // Not the owner's: the request comes from the contact's messages.
        requested_by: "request",
        notify_jid: Some(&me),
        parent,
    };
    let job = enqueue_request(db, cfg, &req, id)?;
    if r.status == "open" {
        update(db, id, Some("doing"), None, None, "assistant")?;
    }
    let title = cfg.project(&project).map_or(project.as_str(), |p| p.name.as_str());
    Ok(format!(
        "▶️ Job #{job}: the {title} agent is {} *#{id}* {}\nFor now it only reads. Before anything changes, I show you \
         and ask. /cancel {job} to stop.",
        if parent.is_some() { "going on with" } else { "looking into" },
        r.text
    ))
}

/// Fail on values [`update`] and [`add`] would refuse.
pub fn check(status: &str, due: Option<&str>) -> Result<()> {
    if !valid_status(status) {
        let known: Vec<&str> = STATUSES.iter().map(|(s, _)| *s).collect();
        bail!("unknown status {status:?} (use {})", known.join(", "));
    }
    if let Some(d) = due.filter(|d| !d.is_empty() && !valid_date(d)) {
        bail!("{d:?} is not a date like 2026-12-31");
    }
    Ok(())
}

pub fn checked_text(text: &str) -> Result<String> {
    let text = one_line(text);
    if text.is_empty() || text.chars().count() > MAX_TEXT {
        bail!("a request needs 1 to {MAX_TEXT} characters");
    }
    Ok(text)
}

fn audit(db: &mut Db, chat_jid: &str, id: i64, status: &str, from: &str) -> Result<()> {
    db.audit("request", Some(chat_jid), &json!({ "request": id, "status": status, "from": from }))
}

fn valid_status(s: &str) -> bool {
    STATUSES.iter().any(|(k, _)| *k == s)
}

fn valid_date(d: &str) -> bool {
    let parts: Vec<&str> = d.split('-').collect();
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let [y, m, day] = parts.as_slice() else { return false };
    digits(y, 4)
        && digits(m, 2)
        && digits(day, 2)
        && (1..=12).contains(&m.parse::<u32>().unwrap_or(0))
        && (1..=31).contains(&day.parse::<u32>().unwrap_or(0))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---- shown -----------------------------------------------------------------------------

/// Today in the owner's time zone, as `YYYY-MM-DD`.
pub fn today(db: &Db) -> Result<String> {
    Ok(utc_day(now_secs() + db.local_offset_secs()?))
}

pub fn is_late(r: &RequestRow, today: &str) -> bool {
    is_open(&r.status) && r.due.as_deref().is_some_and(|d| d < today)
}

/// One request on one line, e.g. `#3 Christmas banner (in progress, due 2026-12-24 ⚠️ late)`.
pub fn line(r: &RequestRow, today: &str) -> String {
    let mut notes = vec![label(&r.status).to_string()];
    if let Some(d) = r.due.as_deref().filter(|_| is_open(&r.status)) {
        notes.push(format!("due {d}{}", if is_late(r, today) { " ⚠️ late" } else { "" }));
    }
    format!("#{} {} ({})", r.id, r.text, notes.join(", "))
}

/// Open requests, plus those closed after `closed_since`, grouped by chat for WhatsApp.
pub fn whatsapp_list(db: &Db, closed_since: i64) -> Result<String> {
    let rows = db.requests(None, closed_since)?;
    let today = today(db)?;
    let open = rows.iter().filter(|r| is_open(&r.status)).count();
    if rows.is_empty() {
        return Ok("No open requests.".into());
    }
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for r in rows.iter().take(60) {
        let item = format!("• {}", line(r, &today));
        match groups.iter_mut().find(|(j, _)| *j == r.chat_jid) {
            Some((_, v)) => v.push(item),
            None => groups.push((&r.chat_jid, vec![item])),
        }
    }
    let mut out = format!("{open} open request(s)");
    for (jid, items) in &groups {
        let name = db.chat(jid)?.map_or_else(|| jid.to_string(), |c| display_name(&c));
        out.push_str(&format!("\n\n*{name}*\n{}", items.join("\n")));
    }
    if rows.len() > 60 {
        out.push_str(&format!("\n\n…and {} more", rows.len() - 60));
    }
    Ok(out)
}

// ---- files -----------------------------------------------------------------------------

/// A file the owner put in `requests.files_dir`.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRef {
    pub path: PathBuf,
    /// Path inside the folder, with `/`.
    pub name: String,
    pub size: i64,
    pub modified: i64,
}

/// Files that can be attached, newest first. Links and hidden files are skipped.
pub fn files(cfg: &Config) -> Result<Vec<FileRef>> {
    let root = &cfg.requests.files_dir;
    let mut out = Vec::new();
    if root.is_dir() {
        walk(root, root, 1, &mut out).with_context(|| format!("reading {}", root.display()))?;
    }
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<FileRef>) -> Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if out.len() >= MAX_FILES || entry.file_name().to_string_lossy().starts_with('.') || kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            if depth < MAX_DEPTH {
                walk(root, &path, depth + 1, out)?;
            }
        } else if kind.is_file() {
            let meta = entry.metadata()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            let name = path.strip_prefix(root)?.to_string_lossy().replace('\\', "/");
            out.push(FileRef { path, name, size: meta.len() as i64, modified });
        }
    }
    Ok(())
}

/// The one file meant by `query`: its path in the folder, its name, or part of it.
pub fn find_file(cfg: &Config, query: &str) -> Result<FileRef> {
    let dir = &cfg.requests.files_dir;
    if !dir.is_dir() {
        bail!("the folder for files does not exist yet: {}", dir.display());
    }
    let all = files(cfg)?;
    let q = fold(query.trim());
    if q.is_empty() {
        bail!("which file?");
    }
    let base = |f: &FileRef| fold(f.name.rsplit('/').next().unwrap_or(&f.name));
    let by = |test: &dyn Fn(&FileRef) -> bool| all.iter().filter(|f| test(f)).cloned().collect::<Vec<_>>();
    let mut found = by(&|f| fold(&f.name) == q);
    if found.is_empty() {
        found = by(&|f| base(f) == q);
    }
    if found.is_empty() {
        found = by(&|f| fold(&f.name).contains(&q));
    }
    match found.as_slice() {
        [f] if f.size == 0 => bail!("{} is empty", f.name),
        [f] if f.size as u64 > MAX_FILE_BYTES => bail!("{} is larger than 50 MB", f.name),
        [f] => Ok(f.clone()),
        [] => bail!("no file matches {query:?} in {}", dir.display()),
        many => {
            let names: Vec<&str> = many.iter().take(8).map(|f| f.name.as_str()).collect();
            bail!("several files match {query:?}: {}", names.join(", "))
        }
    }
}

/// The draft's file, when it has one, checked again: still in the folder and unchanged since
/// the draft was written.
pub fn draft_file(cfg: &Config, d: &DraftRow) -> Result<Option<FileRef>> {
    let Some(path) = &d.file_path else { return Ok(None) };
    let now = files(cfg)?.into_iter().find(|f| f.path == Path::new(path));
    match now {
        Some(f) if Some(f.size) == d.file_size && Some(f.modified) == d.file_modified => Ok(Some(f)),
        Some(f) => bail!("{} changed after this draft was written; ask for a new draft", f.name),
        None => bail!("{} is no longer in the files folder", file_name(path)),
    }
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn human_size(bytes: i64) -> String {
    match bytes {
        b if b >= 1024 * 1024 => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
        b => format!("{} KB", (b + 1023) / 1024),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{Message, Source};

    const ANA: &str = "1@s.whatsapp.net";
    const BIA: &str = "2@s.whatsapp.net";

    fn setup() -> Db {
        let mut db = Db::open_in_memory().unwrap();
        for (jid, name) in [(ANA, "Ana"), (BIA, "Bia")] {
            let m = Message {
                message_id: name.into(),
                chat_jid: jid.into(),
                sender_jid: jid.into(),
                sender_name: None,
                from_me: false,
                kind: "text".into(),
                text: Some("oi".into()),
                media_path: None,
                transcript: None,
                timestamp: now_secs(),
            };
            db.insert_message(&m, Source::Live).unwrap();
            db.set_chat_name(jid, name).unwrap();
        }
        db
    }

    fn found(db: &mut Db, jid: &str, requests: Value) {
        apply_triage(db, jid, &json!({ "requests": requests })).unwrap();
    }

    #[test]
    fn triage_adds_and_closes_requests() {
        let mut db = setup();
        found(
            &mut db,
            ANA,
            json!({"new": [{"text": " Banner  de Natal ", "due": "2026-12-24"}, {"text": "Vídeo", "due": "soon"}, {"text": ""}]}),
        );
        let rows = db.requests(Some(ANA), 0).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].text.as_str(), rows[0].due.as_deref()), ("Banner de Natal", Some("2026-12-24")));
        assert_eq!(rows[1].due, None, "not a date");
        // The same request again, another chat's request, and a status triage may not set.
        found(&mut db, ANA, json!({"new": [{"text": "banner de natal"}], "closed": [{"id": 2, "status": "doing"}]}));
        found(&mut db, BIA, json!({"closed": [{"id": 1, "status": "delivered"}]}));
        assert!(db.requests(None, 0).unwrap().iter().all(|r| r.status == "open"));
        assert_eq!(db.requests(None, 0).unwrap().len(), 2);

        found(&mut db, ANA, json!({"closed": [{"id": 1, "status": "delivered"}]}));
        assert_eq!(db.request(1).unwrap().unwrap().status, "delivered");
        // Closed ones stay in the prompt, so they are not found again.
        assert!(triage_instructions(&db, ANA).unwrap().contains("#1 [delivered] Banner de Natal"));
        assert!(triage_instructions(&db, BIA).unwrap().contains("none yet"));

        // Reopened by the owner: triage leaves it alone.
        assert!(update(&mut db, 1, Some("doing"), None, None, "ui").unwrap().locked);
        found(&mut db, ANA, json!({"closed": [{"id": 1, "status": "delivered"}]}));
        assert_eq!(db.request(1).unwrap().unwrap().status, "doing");
        apply_triage(&mut db, ANA, &json!({"requests": "nonsense"})).unwrap();
        apply_triage(&mut db, ANA, &json!({})).unwrap();
    }

    #[test]
    fn owner_changes_and_list() {
        let mut db = setup();
        let r = add(&mut db, ANA, "Logo novo", Some("2020-01-01"), "ui").unwrap();
        add(&mut db, BIA, "Site", None, "ui").unwrap();
        assert!(add(&mut db, ANA, "  ", None, "ui").is_err());
        assert!(add(&mut db, ANA, "x", Some("tomorrow"), "ui").is_err());
        assert!(update(&mut db, r.id, Some("lost"), None, None, "ui").is_err());
        assert!(update(&mut db, 99, Some("doing"), None, None, "ui").is_err());
        let list = whatsapp_list(&db, i64::MAX).unwrap();
        assert!(
            list.starts_with("2 open request(s)\n\n*Ana*\n• #1 Logo novo (to do, due 2020-01-01 ⚠️ late)"),
            "{list}"
        );

        let r = update(&mut db, 1, Some("delivered"), Some("Logo final"), Some(""), "ui").unwrap();
        assert_eq!((r.text.as_str(), r.due, r.locked), ("Logo final", None, false));
        assert!(r.closed_at.is_some());
        assert!(!whatsapp_list(&db, i64::MAX).unwrap().contains("Logo"));
        assert!(whatsapp_list(&db, 0).unwrap().contains("#1 Logo final (delivered)"));

        // AI off hides a chat's requests and brings them back.
        db.set_ai_off(BIA, true).unwrap();
        assert_eq!(whatsapp_list(&db, i64::MAX).unwrap(), "No open requests.");
        assert!(update(&mut db, 2, Some("doing"), None, None, "ui").is_err());
        db.set_ai_off(BIA, false).unwrap();
        assert!(whatsapp_list(&db, i64::MAX).unwrap().contains("Site"));
    }

    #[test]
    fn dates() {
        for ok in ["2026-12-31", "2027-01-01"] {
            assert!(valid_date(ok));
        }
        for bad in ["", "2026-13-01", "2026-1-1", "31-12-2026", "2026-12-32", "2026-12-31T10"] {
            assert!(!valid_date(bad), "{bad}");
        }
    }

    #[test]
    fn only_files_in_the_folder_and_unchanged() {
        let base = std::env::temp_dir().join(format!("pilot-files-{}", std::process::id()));
        let dir = base.join("entregas");
        std::fs::create_dir_all(dir.join("ana")).unwrap();
        for (name, body) in
            [("ana/Cartão.png", "x"), ("logo v1.pdf", "1"), ("logo v2.pdf", "2"), ("empty.txt", ""), (".env", "K")]
        {
            std::fs::write(dir.join(name), body).unwrap();
        }
        std::fs::write(base.join("secret.txt"), "s").unwrap();
        let mut cfg = Config::parse("[pilot]\nowner_jids = [\"9@s.whatsapp.net\"]\n").unwrap();
        cfg.requests.files_dir = dir.clone();

        let f = find_file(&cfg, "cartao").unwrap();
        assert_eq!(f.name, "ana/Cartão.png");
        assert_eq!(find_file(&cfg, "logo v1.pdf").unwrap().name, "logo v1.pdf");
        assert!(find_file(&cfg, "logo").unwrap_err().to_string().contains("several files"));
        for bad in ["../secret.txt", "secret", ".env", "empty.txt", "", "C:/Windows/win.ini"] {
            assert!(find_file(&cfg, bad).is_err(), "{bad}");
        }

        let mut db = setup();
        let extra = crate::db::DraftExtra { file: Some(f.clone()), request_id: None };
        let id = db.insert_draft_with(ANA, None, "", "assistant", None, &extra).unwrap();
        let d = db.draft(id).unwrap().unwrap();
        assert_eq!(draft_file(&cfg, &d).unwrap(), Some(f.clone()));
        std::fs::write(&f.path, "another picture").unwrap();
        assert!(draft_file(&cfg, &d).unwrap_err().to_string().contains("changed"));
        std::fs::remove_file(&f.path).unwrap();
        assert!(draft_file(&cfg, &d).unwrap_err().to_string().contains("no longer"));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
