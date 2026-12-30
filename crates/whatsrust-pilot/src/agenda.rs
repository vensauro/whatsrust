//! Messages the pilot sends to the owner by the clock: the morning summary and reminders.
//!
//! Both go only to the owner's own chat. The summary is built by plain code from what is
//! already stored, so it costs no LLM call. Times are the local time of this computer, kept as
//! `YYYY-MM-DD HH:MM` text, which sorts in time order.

use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use tracing::{info, warn};

use crate::assist::{digest_items, display_name, missed_chats, needs_attention};
use crate::commands::{send_bot_message, Outbox};
use crate::config::{Config, ConfigHandle};
use crate::db::{now_secs, Db, ReminderRow};
use crate::http::{maybe_sent, DaemonClient};
use crate::jobs::clip;
use crate::requests;
use crate::triage::format_ts;

const TICK: Duration = Duration::from_secs(15);
/// After a failed send, how long to wait before trying again.
const RETRY: Duration = Duration::from_secs(300);
/// After a start, time for missed messages to be read and summarized before the summary.
const WARM_UP: Duration = Duration::from_secs(300);
/// A computer turned on later than this after the set time gets no summary that day.
const MORNING_WINDOW_MINS: i64 = 4 * 60;
/// Chats waiting for the owner are listed when active in the last days.
const WAITING_SECS: i64 = 3 * 86_400;
/// Requests due within this many days are listed one by one.
const SOON_SECS: i64 = 2 * 86_400;
const MAX_LINES: usize = 10;
const MAX_TEXT: usize = 300;

/// `repeat` values and how they are shown.
const REPEATS: &[(&str, &str)] = &[("daily", "every day"), ("weekdays", "Monday to Friday"), ("weekly", "every week")];
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Day of the week of a timestamp that is already in local time.
pub fn weekday(local_ts: i64) -> &'static str {
    // 1970-01-01 was a Thursday.
    DAYS[(local_ts.div_euclid(86_400) + 4).rem_euclid(7) as usize]
}

fn is_weekend(local_ts: i64) -> bool {
    matches!(weekday(local_ts), "Saturday" | "Sunday")
}

/// Now as a local timestamp.
pub fn local_now(db: &Db) -> Result<i64> {
    Ok(now_secs() + db.local_offset_secs()?)
}

// ---- reminders -------------------------------------------------------------------------

/// Fail on a reminder that cannot be stored. `now` is local time as text.
pub fn check(db: &Db, text: Option<&str>, at: Option<&str>, repeat: Option<&str>, now: &str) -> Result<()> {
    if let Some(t) = text {
        if t.trim().is_empty() || t.chars().count() > MAX_TEXT {
            bail!("a reminder needs 1 to {MAX_TEXT} characters");
        }
    }
    if let Some(at) = at {
        // Round trip: refuses 2026-02-30 and any other spelling.
        if db.shift_local(at, "+0 days")?.as_deref() != Some(at) {
            bail!("{at:?} is not a time like 2026-12-31 09:00");
        }
        if at <= now {
            bail!("{at} is in the past (it is {now})");
        }
    }
    if let Some(r) = repeat.filter(|r| !r.is_empty() && !REPEATS.iter().any(|(k, _)| k == r)) {
        bail!("unknown repeat {r:?} (use daily, weekdays or weekly)");
    }
    Ok(())
}

pub fn add(db: &mut Db, text: &str, at: &str, repeat: Option<&str>) -> Result<ReminderRow> {
    let now = format_ts(local_now(db)?);
    check(db, Some(text), Some(at), repeat, &now)?;
    let id = db.insert_reminder(text.trim(), at, repeat.filter(|r| !r.is_empty()))?;
    db.reminder(id)?.context("the reminder is gone")
}

/// Change a waiting reminder. `None` leaves a field as it is; an empty `repeat` clears it.
pub fn update(db: &mut Db, id: i64, text: Option<&str>, at: Option<&str>, repeat: Option<&str>) -> Result<ReminderRow> {
    let r = waiting(db, id)?;
    let now = format_ts(local_now(db)?);
    check(db, text, at, repeat, &now)?;
    let repeat = match repeat {
        Some("") => None,
        Some(x) => Some(x),
        None => r.repeat.as_deref(),
    };
    db.update_reminder(id, text.unwrap_or(&r.text).trim(), at.unwrap_or(&r.at), repeat, "waiting")?;
    db.reminder(id)?.context("the reminder is gone")
}

pub fn cancel(db: &mut Db, id: i64) -> Result<ReminderRow> {
    let r = waiting(db, id)?;
    db.update_reminder(id, &r.text, &r.at, r.repeat.as_deref(), "cancelled")?;
    Ok(r)
}

pub fn waiting(db: &Db, id: i64) -> Result<ReminderRow> {
    db.reminder(id)?.filter(|r| r.status == "waiting").with_context(|| format!("there is no reminder #{id} waiting"))
}

/// One reminder on one line, e.g. `#2 2026-12-26 10:00 (every week): call Ana`.
pub fn line(r: &ReminderRow) -> String {
    let repeat = r
        .repeat
        .as_deref()
        .and_then(|k| REPEATS.iter().find(|(x, _)| *x == k))
        .map(|(_, l)| format!(" ({l})"))
        .unwrap_or_default();
    format!("#{} {}{repeat}: {}", r.id, r.at, r.text)
}

pub fn whatsapp_list(db: &Db) -> Result<String> {
    let rows = db.reminders()?;
    if rows.is_empty() {
        return Ok("No reminders. Write one in your own words: \"remind me tomorrow at 10 to call Ana\".".into());
    }
    let mut lines: Vec<String> = rows.iter().take(40).map(|r| format!("⏰ {}", line(r))).collect();
    if rows.len() > 40 {
        lines.push(format!("…and {} more", rows.len() - 40));
    }
    lines.push("\n/reminders cancel <number> drops one".into());
    Ok(lines.join("\n"))
}

/// The next time of a repeating reminder after `now`, skipping the ones missed.
fn next_time(db: &Db, r: &ReminderRow, now: &str) -> Result<Option<String>> {
    let Some(repeat) = r.repeat.as_deref() else { return Ok(None) };
    let step = if repeat == "weekly" { "+7 days" } else { "+1 day" };
    let mut at = r.at.clone();
    // About ten years of days: far more than any time the pilot was off.
    for _ in 0..4000 {
        at = db.shift_local(&at, step)?.context("invalid reminder time")?;
        if at.as_str() > now && (repeat != "weekdays" || !db.is_weekend(&at)?) {
            return Ok(Some(at));
        }
    }
    bail!("reminder #{} has no next time", r.id)
}

// ---- morning summary -------------------------------------------------------------------

/// The morning summary, or `None` when nothing needs the owner.
pub fn morning(db: &Db, cfg: &Config) -> Result<Option<String>> {
    let now = local_now(db)?;
    let today = format_ts(now)[..10].to_string();
    let mut parts: Vec<String> = Vec::new();
    let section = |title: &str, lines: Vec<String>| {
        let more = lines.len().saturating_sub(MAX_LINES);
        let mut s = format!("*{title}*\n{}", lines[..lines.len().min(MAX_LINES)].join("\n"));
        if more > 0 {
            s.push_str(&format!("\n…and {more} more"));
        }
        (!lines.is_empty()).then_some(s)
    };

    let reminders = db.reminders()?;
    let of_today = reminders.iter().filter(|r| r.at.starts_with(&today));
    parts.extend(section("Reminders today", of_today.map(|r| format!("• {} {}", &r.at[11..], r.text)).collect()));

    let soon = format_ts(now + SOON_SECS)[..10].to_string();
    let open = db.requests(None, i64::MAX)?;
    let (near, far): (Vec<_>, Vec<_>) = open.iter().partition(|r| r.due.as_deref().is_some_and(|d| d <= soon.as_str()));
    let mut lines = Vec::new();
    for r in &near {
        lines.push(format!("• *{}*: {}", chat_name(db, &r.chat_jid)?, requests::line(r, &today)));
    }
    parts.extend(section("Requests due", lines));

    let mut lines = Vec::new();
    for (c, s) in digest_items(db, cfg, None, now_secs() - WAITING_SECS)?.iter().filter(|(c, _)| needs_attention(c)) {
        let what = s.as_ref().map(|s| what_waits(&s.open_items, &s.text)).unwrap_or_default();
        lines.push(format!("• *{}*: {}", display_name(c), clip(&what, 160)));
    }
    parts.extend(section("Waiting for your answer", lines));

    let mut lines = Vec::new();
    for d in db.offered_drafts()?.iter().rev() {
        let Some(c) = db.chat(&d.chat_jid)?.filter(|c| !c.ai_off) else { continue };
        let file = d.file_path.as_deref().map(|p| format!(" 📎 {}", requests::file_name(p))).unwrap_or_default();
        lines.push(format!("• *ok {}* — {}: {}{file}", d.id, display_name(&c), clip(&one_line(&d.text), 80)));
    }
    parts.extend(section("Drafts waiting for your ok", lines));

    // On a quiet day the open requests are the summary; else only how many there are.
    let quiet = parts.is_empty();
    if quiet {
        let mut lines = Vec::new();
        for r in &far {
            lines.push(format!("• *{}*: {}", chat_name(db, &r.chat_jid)?, requests::line(r, &today)));
        }
        parts.extend(section("Open requests", lines));
    }

    let mut tail = Vec::new();
    if !far.is_empty() && !quiet {
        tail.push(format!("{} more open request(s): /requests", far.len()));
    }
    let missed = missed_chats(db, cfg, now_secs())?.len();
    if missed > 0 {
        tail.push(format!(
            "{missed} chat(s) came in while the pilot was off and were not summarized: http://{}/",
            cfg.pilot.bind
        ));
    }
    if !tail.is_empty() {
        parts.push(tail.join("\n"));
    }
    if parts.is_empty() {
        return Ok(None);
    }
    Ok(Some(format!("☀️ Good morning! {}, {today}\n\n{}", weekday(now), parts.join("\n\n"))))
}

/// What a chat waits for: its first open item that is the owner's, or the summary.
fn what_waits(open_items: &str, summary: &str) -> String {
    let items: Vec<Value> = serde_json::from_str(open_items).unwrap_or_default();
    let mine = items.iter().find(|i| i["who"] == "me").or(items.first());
    one_line(mine.and_then(|i| i["text"].as_str()).unwrap_or(summary))
}

fn chat_name(db: &Db, jid: &str) -> Result<String> {
    Ok(db.chat(jid)?.map_or_else(|| jid.to_string(), |c| display_name(&c)))
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether the summary should go out now: once a day, from the set time on.
fn morning_due(db: &Db, cfg: &Config, now: i64) -> Result<bool> {
    let m = &cfg.morning;
    if !m.enabled || (!m.weekends && is_weekend(now)) {
        return Ok(false);
    }
    let late = now.rem_euclid(86_400) / 60 - m.minutes().context("invalid morning.time")?;
    Ok((0..MORNING_WINDOW_MINS).contains(&late) && db.meta("morning_sent")?.as_deref() != Some(&format_ts(now)[..10]))
}

// ---- the clock -------------------------------------------------------------------------

/// Send what is due at `now` (local). What is due is marked before the send, so a message
/// WhatsApp did not confirm is not sent twice; a clear failure takes the mark back.
/// `warm` is false right after a start, when the summary would still be out of date.
pub fn tick(db: &mut Db, cfg: &Config, outbox: &dyn Outbox, now: i64, warm: bool) -> Result<()> {
    let me = cfg.self_chat();
    let text_now = format_ts(now);
    let due: Vec<ReminderRow> = db.reminders()?.into_iter().filter(|r| r.at <= text_now).collect();
    let morning_due = warm && morning_due(db, cfg, now)?;
    if me.is_empty() || (due.is_empty() && !morning_due) || !outbox.ready() {
        return Ok(());
    }

    if !due.is_empty() {
        let late = |r: &ReminderRow| r.at.as_str() < format_ts(now - 600).as_str();
        let lines: Vec<String> = due
            .iter()
            .map(|r| format!("⏰ {}{}", r.text, if late(r) { format!(" _(was for {})_", r.at) } else { String::new() }))
            .collect();
        for r in &due {
            let (at, status) = match next_time(db, r, &text_now)? {
                Some(next) => (next, "waiting"),
                None => (r.at.clone(), "sent"),
            };
            db.update_reminder(r.id, &r.text, &at, r.repeat.as_deref(), status)?;
        }
        let ids: Vec<i64> = due.iter().map(|r| r.id).collect();
        let sent = send_bot_message(db, outbox, &me, &lines.join("\n"), "reminder", json!({ "reminders": ids }));
        if let Err(e) = sent {
            if !maybe_sent(&e) {
                for r in &due {
                    db.update_reminder(r.id, &r.text, &r.at, r.repeat.as_deref(), "waiting")?;
                }
            }
            return Err(e.context("could not send a reminder"));
        }
        info!(count = due.len(), "reminder sent");
    }

    if morning_due {
        let text = morning(db, cfg)?;
        db.set_meta("morning_sent", &text_now[..10])?;
        let Some(text) = text else {
            info!("nothing for the morning summary");
            return Ok(());
        };
        if let Err(e) = send_bot_message(db, outbox, &me, &text, "morning", json!({})) {
            if !maybe_sent(&e) {
                db.set_meta("morning_sent", "")?;
            }
            return Err(e.context("could not send the morning summary"));
        }
        info!("morning summary sent");
    }
    Ok(())
}

/// Run the clock in the background.
pub fn spawn_clock(cfg: ConfigHandle, mut db: Db, client: DaemonClient) -> Result<()> {
    let started = Instant::now();
    std::thread::Builder::new().name("clock".into()).spawn(move || loop {
        std::thread::sleep(TICK);
        let result =
            local_now(&db).and_then(|now| tick(&mut db, &cfg.current(), &client, now, started.elapsed() >= WARM_UP));
        if let Err(e) = result {
            warn!(error = %format!("{e:#}"), "clock");
            std::thread::sleep(RETRY);
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::db::{Message, Source, SummaryRow};

    const ME: &str = "9@s.whatsapp.net";
    const ANA: &str = "1@s.whatsapp.net";
    const BIA: &str = "2@s.whatsapp.net";

    #[derive(Default)]
    struct Sent {
        log: Mutex<Vec<(String, String)>>,
        error: Option<&'static str>,
        offline: bool,
    }
    impl Outbox for Sent {
        fn send_text(&self, jid: &str, text: &str) -> Result<String> {
            if let Some(e) = self.error {
                bail!("{e}");
            }
            let mut log = self.log.lock().unwrap();
            log.push((jid.into(), text.into()));
            Ok(format!("OUT{}", log.len()))
        }
        fn ready(&self) -> bool {
            !self.offline
        }
    }
    impl Sent {
        fn take(&self) -> Vec<String> {
            let all = std::mem::take(&mut *self.log.lock().unwrap());
            assert!(all.iter().all(|(j, _)| j == ME), "only to the owner");
            all.into_iter().map(|(_, t)| t).collect()
        }
    }

    fn setup() -> (Db, Config) {
        let cfg = Config::parse(&format!("[pilot]\nowner_jids = [\"{ME}\"]\n[morning]\ntime = \"08:00\"\n")).unwrap();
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
                timestamp: now_secs() - 60,
            };
            db.insert_message(&m, Source::Live).unwrap();
            db.set_chat_name(jid, name).unwrap();
            db.insert_summary(&SummaryRow {
                id: 0,
                chat_jid: jid.into(),
                full: true,
                last_message_id: None,
                last_message_ts: now_secs(),
                covered: 1,
                since_full: 0,
                text: format!("{name} escreveu."),
                open_items: r#"[{"who":"them","text":"x"},{"who":"me","text":"mandar o preço"}]"#.into(),
                intent: None,
                model: "m".into(),
                created_at: 0,
            })
            .unwrap();
            db.finish_triage(jid, Some("needs_reply"), now_secs()).unwrap();
        }
        (db, cfg)
    }

    /// A local timestamp from its text.
    fn at(db: &Db, text: &str) -> i64 {
        let ts = db.local_text_secs(text).unwrap();
        assert_eq!(format_ts(ts), text);
        ts
    }

    #[test]
    fn reminders_go_out_once_and_repeat() {
        let (mut db, mut cfg) = setup();
        cfg.morning.enabled = false;
        let out = Sent::default();
        add(&mut db, "ligar pra Ana", "2090-01-06 10:00", None).unwrap();
        add(&mut db, "relatório", "2090-01-06 10:00", Some("weekdays")).unwrap(); // a Friday
        add(&mut db, "backup", "2090-01-06 11:00", Some("weekly")).unwrap();

        let t = at(&db, "2090-01-06 09:59");
        tick(&mut db, &cfg, &out, t, true).unwrap();
        assert!(out.take().is_empty());
        tick(&mut db, &cfg, &out, t + 60, true).unwrap();
        tick(&mut db, &cfg, &out, t + 75, true).unwrap();
        assert_eq!(out.take(), ["🤖 ⏰ ligar pra Ana\n⏰ relatório"]);
        assert_eq!(db.reminder(1).unwrap().unwrap().status, "sent");
        assert_eq!(db.reminder(2).unwrap().unwrap().at, "2090-01-09 10:00", "Monday");

        // The pilot was off for two weeks: one late message, then back on schedule.
        let t = at(&db, "2090-01-21 12:00");
        tick(&mut db, &cfg, &out, t, true).unwrap();
        let sent = out.take();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].contains("⏰ backup _(was for 2090-01-06 11:00)_"), "{}", sent[0]);
        assert_eq!(db.reminder(3).unwrap().unwrap().at, "2090-01-27 11:00");
    }

    #[test]
    fn failures_do_not_lose_or_repeat_reminders() {
        let (mut db, mut cfg) = setup();
        cfg.morning.enabled = false;
        add(&mut db, "ligar", "2090-01-06 10:00", None).unwrap();
        let t = at(&db, "2090-01-06 10:00");
        let status = |db: &Db| db.reminder(1).unwrap().unwrap().status;

        tick(&mut db, &cfg, &Sent { offline: true, ..Default::default() }, t, true).unwrap();
        assert_eq!(status(&db), "waiting", "WhatsApp is not connected");
        let refused = Sent { error: Some("POST /api/send returned HTTP 400: no"), ..Default::default() };
        assert!(tick(&mut db, &cfg, &refused, t, true).is_err());
        assert_eq!(status(&db), "waiting");
        let unsure = Sent { error: Some("send timed out (30s)"), ..Default::default() };
        assert!(tick(&mut db, &cfg, &unsure, t, true).is_err());
        assert_eq!(status(&db), "sent", "may have gone out");
    }

    #[test]
    fn changes_are_checked() {
        let (mut db, _) = setup();
        let r = add(&mut db, " ligar ", "2090-01-06 10:00", Some("daily")).unwrap();
        assert_eq!(line(&r), "#1 2090-01-06 10:00 (every day): ligar");
        for (text, at, repeat) in [
            ("", "2090-01-06 10:00", None),
            ("x", "2090-02-30 10:00", None),
            ("x", "2090-01-06", None),
            ("x", "2090-01-06 25:00", None),
            ("x", "now", None),
            ("x", "2020-01-06 10:00", None),
            ("x", "2090-01-06 10:00", Some("hourly")),
        ] {
            assert!(add(&mut db, text, at, repeat).is_err(), "{text:?} {at:?} {repeat:?}");
        }
        let r = update(&mut db, 1, None, Some("2090-01-07 08:30"), Some("")).unwrap();
        assert_eq!(line(&r), "#1 2090-01-07 08:30: ligar");
        assert!(whatsapp_list(&db).unwrap().starts_with("⏰ #1 2090-01-07 08:30: ligar"));
        cancel(&mut db, 1).unwrap();
        assert!(cancel(&mut db, 1).is_err() && update(&mut db, 1, Some("y"), None, None).is_err());
        assert!(whatsapp_list(&db).unwrap().starts_with("No reminders"));
    }

    #[test]
    fn morning_once_a_day_in_its_window() {
        let (mut db, mut cfg) = setup();
        let out = Sent::default();
        let run = |db: &mut Db, cfg: &Config, when: &str, warm: bool| {
            let t = at(db, when);
            tick(db, cfg, &out, t, warm).unwrap();
            out.take().len()
        };
        assert_eq!(run(&mut db, &cfg, "2090-01-05 07:59", true), 0);
        assert_eq!(run(&mut db, &cfg, "2090-01-05 08:00", false), 0, "just started");
        assert_eq!(run(&mut db, &cfg, "2090-01-05 08:05", true), 1);
        assert_eq!(run(&mut db, &cfg, "2090-01-05 08:06", true), 0);
        assert_eq!(run(&mut db, &cfg, "2090-01-06 12:00", true), 0, "too late");
        assert_eq!(run(&mut db, &cfg, "2090-01-06 11:59", true), 1);
        cfg.morning.weekends = false;
        assert_eq!(run(&mut db, &cfg, "2090-01-07 08:00", true), 0, "Saturday");
        cfg.morning.weekends = true;
        assert_eq!(run(&mut db, &cfg, "2090-01-07 08:00", true), 1);
        cfg.morning.enabled = false;
        assert_eq!(run(&mut db, &cfg, "2090-01-09 08:00", true), 0);
    }

    #[test]
    fn morning_text() {
        let (mut db, cfg) = setup();
        let today = format_ts(local_now(&db).unwrap())[..10].to_string();
        requests::add(&mut db, ANA, "Banner", Some("2020-01-01"), "ui").unwrap();
        requests::add(&mut db, BIA, "Site", None, "ui").unwrap();
        db.insert_reminder("ligar", &format!("{today} 23:59"), None).unwrap();
        let draft = db.insert_draft(ANA, None, "Oi Ana", "llm", None).unwrap();
        db.mark_draft_offered(draft, "X").unwrap();
        let text = morning(&db, &cfg).unwrap().unwrap();
        for part in [
            today.as_str(),
            "*Reminders today*\n• 23:59 ligar",
            "*Requests due*\n• *Ana*: #1 Banner (to do, due 2020-01-01 ⚠️ late)",
            "*Waiting for your answer*\n",
            "• *Bia*: mandar o preço",
            "• *ok 1* — Ana: Oi Ana",
            "1 more open request(s): /requests",
        ] {
            assert!(text.contains(part), "{part:?} in {text}");
        }
        // A request without a date is enough for a summary.
        let (mut quiet, cfg2) = setup();
        for jid in [ANA, BIA] {
            quiet.finish_triage(jid, Some("none"), now_secs()).unwrap();
        }
        assert_eq!(morning(&quiet, &cfg2).unwrap(), None);
        requests::add(&mut quiet, BIA, "Site", None, "ui").unwrap();
        let text = morning(&quiet, &cfg2).unwrap().unwrap();
        assert!(text.ends_with("*Open requests*\n• *Bia*: #1 Site (to do)"), "{text}");
        // Chats with AI off are left out; with nothing left there is no message.
        db.set_ai_off(ANA, true).unwrap();
        assert!(!morning(&db, &cfg).unwrap().unwrap().contains("Ana"));
        db.set_ai_off(BIA, true).unwrap();
        cancel(&mut db, 1).unwrap();
        assert_eq!(morning(&db, &cfg).unwrap(), None);
    }

    #[test]
    fn weekdays() {
        assert_eq!(weekday(0), "Thursday");
        assert_eq!(weekday(-1), "Wednesday");
        assert_eq!(weekday(3 * 86_400), "Sunday");
    }
}
