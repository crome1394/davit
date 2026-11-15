//! Calendars and their events in the database.
//!
//! The rules are the ones contacts follow (`db.rs`): an event is stored
//! exactly as it arrived; every write goes through `put_event` /
//! `delete_event`, which keep the calendar's revision, tombstones, history
//! and trash consistent; a deleted event waits in the trash.

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::db::{self, atomic, now};
use crate::{ical, vcard};

/// Earlier versions of one event kept for its history.
const HISTORY_PER_EVENT: i64 = 25;

/// The schema step that adds calendars (`db::migrate` step 3).
pub const SCHEMA: &str = "
    CREATE TABLE calendars(
        id INTEGER PRIMARY KEY,
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        slug TEXT NOT NULL,
        name TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        color TEXT NOT NULL DEFAULT '',
        timezone TEXT NOT NULL DEFAULT '',
        rev INTEGER NOT NULL DEFAULT 1,
        created INTEGER NOT NULL,
        UNIQUE(user_id, slug)
    );
    CREATE TABLE events(
        id INTEGER PRIMARY KEY,
        cal_id INTEGER NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
        href TEXT NOT NULL,
        uid TEXT NOT NULL,
        etag TEXT NOT NULL,
        ical TEXT NOT NULL,
        summary TEXT NOT NULL DEFAULT '',
        first INTEGER NOT NULL,
        last INTEGER NOT NULL,
        all_day INTEGER NOT NULL DEFAULT 0,
        repeats INTEGER NOT NULL DEFAULT 0,
        rev INTEGER NOT NULL,
        created INTEGER NOT NULL,
        modified INTEGER NOT NULL,
        UNIQUE(cal_id, href)
    );
    CREATE INDEX events_uid ON events(cal_id, uid);
    CREATE INDEX events_rev ON events(cal_id, rev);
    CREATE INDEX events_span ON events(cal_id, first, last);
    CREATE TABLE event_tombstones(
        cal_id INTEGER NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
        href TEXT NOT NULL,
        rev INTEGER NOT NULL,
        PRIMARY KEY(cal_id, href)
    );
    CREATE TABLE event_trash(
        id INTEGER PRIMARY KEY,
        cal_id INTEGER NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
        href TEXT NOT NULL,
        uid TEXT NOT NULL,
        summary TEXT NOT NULL,
        ical TEXT NOT NULL,
        deleted INTEGER NOT NULL,
        source TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE event_history(
        id INTEGER PRIMARY KEY,
        cal_id INTEGER NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
        uid TEXT NOT NULL,
        summary TEXT NOT NULL,
        ical TEXT NOT NULL,
        saved INTEGER NOT NULL,
        source TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX event_history_uid ON event_history(cal_id, uid);
    INSERT INTO calendars(user_id, slug, name, created)
        SELECT id, 'calendar', 'Calendar', CAST(strftime('%s', 'now') AS INTEGER) FROM users;
";

#[derive(Debug, Clone, Serialize)]
pub struct Calendar {
    pub id: i64,
    #[serde(skip)]
    pub user_id: i64,
    pub slug: String,
    pub name: String,
    pub description: String,
    /// `#RRGGBB` or `#RRGGBBAA` as clients send it; empty when unset.
    pub color: String,
    /// The `VTIMEZONE` text a client gave the calendar, kept for it.
    #[serde(skip)]
    pub timezone: String,
    pub rev: i64,
}

const CAL_COLS: &str = "id, user_id, slug, name, description, color, timezone, rev";

fn cal_row(r: &Row) -> rusqlite::Result<Calendar> {
    Ok(Calendar {
        id: r.get(0)?,
        user_id: r.get(1)?,
        slug: r.get(2)?,
        name: r.get(3)?,
        description: r.get(4)?,
        color: r.get(5)?,
        timezone: r.get(6)?,
        rev: r.get(7)?,
    })
}

pub fn calendars(conn: &Connection, user_id: i64) -> Result<Vec<Calendar>> {
    let mut st = conn.prepare(&format!("SELECT {CAL_COLS} FROM calendars WHERE user_id = ?1 ORDER BY id"))?;
    let rows = st.query_map([user_id], cal_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn calendar_by_slug(conn: &Connection, user_id: i64, slug: &str) -> Result<Option<Calendar>> {
    Ok(conn
        .query_row(&format!("SELECT {CAL_COLS} FROM calendars WHERE user_id = ?1 AND slug = ?2"), params![user_id, slug], cal_row)
        .optional()?)
}

/// A calendar by id, only if it belongs to `user_id`.
pub fn calendar(conn: &Connection, user_id: i64, id: i64) -> Result<Option<Calendar>> {
    Ok(conn
        .query_row(&format!("SELECT {CAL_COLS} FROM calendars WHERE id = ?1 AND user_id = ?2"), params![id, user_id], cal_row)
        .optional()?)
}

/// A colour as clients write one: `#` and six or eight hex digits.
pub fn valid_color(color: &str) -> bool {
    color.strip_prefix('#').is_some_and(|hex| matches!(hex.len(), 6 | 8) && hex.chars().all(|c| c.is_ascii_hexdigit()))
}

pub fn create_calendar(conn: &Connection, user_id: i64, slug: &str, name: &str, description: &str, color: &str) -> Result<Calendar> {
    if !db::valid_slug(slug) {
        bail!("invalid calendar name");
    }
    conn.execute(
        "INSERT INTO calendars(user_id, slug, name, description, color, created) VALUES (?1,?2,?3,?4,?5,?6)",
        params![user_id, slug, name, description, if valid_color(color) { color } else { "" }, now()],
    )
    .context("a calendar with that name exists")?;
    Ok(calendar_by_slug(conn, user_id, slug)?.expect("just inserted"))
}

/// What a client may change about a calendar; `None` leaves a value alone.
#[derive(Debug, Default)]
pub struct CalendarChange<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub color: Option<&'a str>,
    pub timezone: Option<&'a str>,
}

pub fn update_calendar(conn: &Connection, id: i64, change: &CalendarChange) -> Result<()> {
    // The revision moves so clients notice the changed properties.
    conn.execute(
        "UPDATE calendars SET name = COALESCE(?2, name), description = COALESCE(?3, description),
         color = COALESCE(?4, color), timezone = COALESCE(?5, timezone), rev = rev + 1 WHERE id = ?1",
        params![id, change.name, change.description, change.color, change.timezone],
    )?;
    Ok(())
}

pub fn event_count(conn: &Connection, cal_id: i64) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM events WHERE cal_id = ?1", [cal_id], |r| r.get(0))?)
}

pub fn trash_count(conn: &Connection, cal_id: i64) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM event_trash WHERE cal_id = ?1", [cal_id], |r| r.get(0))?)
}

/// Removes a calendar. Whatever it holds goes with it for good, the trash
/// included, so it must hold nothing: no events and an empty trash.
/// Returns false, and removes nothing, when it is not empty.
pub fn delete_calendar(conn: &Connection, id: i64) -> Result<bool> {
    if event_count(conn, id)? > 0 || trash_count(conn, id)? > 0 {
        return Ok(false);
    }
    conn.execute("DELETE FROM calendars WHERE id = ?1", [id])?;
    Ok(true)
}

fn bump(conn: &Connection, cal_id: i64) -> Result<i64> {
    conn.execute("UPDATE calendars SET rev = rev + 1 WHERE id = ?1", [cal_id])?;
    Ok(conn.query_row("SELECT rev FROM calendars WHERE id = ?1", [cal_id], |r| r.get(0))?)
}

// --------------------------------------------------------------- events

#[derive(Debug, Clone)]
pub struct Event {
    pub id: i64,
    pub cal_id: i64,
    pub href: String,
    pub uid: String,
    pub etag: String,
    pub ical: String,
    pub summary: String,
    pub modified: i64,
}

const EVENT_COLS: &str = "id, cal_id, href, uid, etag, ical, summary, modified";

fn event_row(r: &Row) -> rusqlite::Result<Event> {
    Ok(Event {
        id: r.get(0)?,
        cal_id: r.get(1)?,
        href: r.get(2)?,
        uid: r.get(3)?,
        etag: r.get(4)?,
        ical: r.get(5)?,
        summary: r.get(6)?,
        modified: r.get(7)?,
    })
}

pub fn event_by_href(conn: &Connection, cal_id: i64, href: &str) -> Result<Option<Event>> {
    Ok(conn
        .query_row(&format!("SELECT {EVENT_COLS} FROM events WHERE cal_id = ?1 AND href = ?2"), params![cal_id, href], event_row)
        .optional()?)
}

/// Events whose stored span touches `[from, to)` (seconds since 1970), or
/// all of them. The span is a superset: a repeating event is in it for the
/// whole run of its series, so callers that need exact days ask
/// `ical::occurrences`.
pub fn events_between(conn: &Connection, cal_id: i64, range: Option<(i64, i64)>) -> Result<Vec<Event>> {
    let (from, to) = range.unwrap_or((i64::MIN, i64::MAX));
    let mut st = conn.prepare(&format!("SELECT {EVENT_COLS} FROM events WHERE cal_id = ?1 AND first < ?3 AND last >= ?2 ORDER BY id"))?;
    let rows = st.query_map(params![cal_id, from, to], event_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// An event by id, only if its calendar belongs to `user_id`.
pub fn event(conn: &Connection, user_id: i64, id: i64) -> Result<Option<Event>> {
    Ok(conn
        .query_row(
            &format!("SELECT {EVENT_COLS} FROM events WHERE id = ?1 AND cal_id IN (SELECT id FROM calendars WHERE user_id = ?2)"),
            params![id, user_id],
            event_row,
        )
        .optional()?)
}

pub fn event_by_uid(conn: &Connection, cal_id: i64, uid: &str) -> Result<Option<Event>> {
    Ok(conn
        .query_row(&format!("SELECT {EVENT_COLS} FROM events WHERE cal_id = ?1 AND uid = ?2"), params![cal_id, uid], event_row)
        .optional()?)
}

/// A file name for a new event: its UID when that is a plain one and free,
/// otherwise a random one.
pub fn href_for(conn: &Connection, cal_id: i64, uid: &str) -> Result<String> {
    let simple = uid.len() <= 100 && uid.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'));
    let candidate = format!("{uid}.ics");
    if simple && !uid.starts_with('.') && event_by_href(conn, cal_id, &candidate)?.is_none() {
        Ok(candidate)
    } else {
        Ok(format!("{}.ics", uuid::Uuid::new_v4()))
    }
}

/// Moves an event to another calendar in one step. Nothing is lost, so
/// nothing is left in the trash; the old place gets a tombstone so sync
/// clients forget it there.
pub fn move_event(conn: &Connection, from_cal: i64, href: &str, to_cal: i64, source: &str) -> Result<Put, PutError> {
    atomic(conn, || {
        let event = event_by_href(conn, from_cal, href)?.ok_or_else(|| PutError::Invalid("no such event".into()))?;
        let to_href = if event_by_href(conn, to_cal, href)?.is_some() { format!("{}.ics", uuid::Uuid::new_v4()) } else { href.to_string() };
        let trashed = delete_event(conn, from_cal, href, source)?;
        let put = put_event(conn, to_cal, &to_href, &event.ical, source)?;
        if let Some(id) = trashed {
            conn.execute("DELETE FROM event_trash WHERE id = ?1", [id])?;
        }
        Ok(put)
    })
}

#[derive(Debug, Serialize)]
pub struct TrashRow {
    pub id: i64,
    pub summary: String,
    pub deleted: i64,
    pub source: String,
}

pub fn trash(conn: &Connection, cal_id: i64) -> Result<Vec<TrashRow>> {
    let mut st = conn.prepare("SELECT id, summary, deleted, source FROM event_trash WHERE cal_id = ?1 ORDER BY deleted DESC, id DESC")?;
    let rows = st
        .query_map([cal_id], |r| Ok(TrashRow { id: r.get(0)?, summary: r.get(1)?, deleted: r.get(2)?, source: r.get(3)? }))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Puts a trashed event back. If its file name or UID has been taken since,
/// it returns under a new name (and UID) rather than overwriting anything.
pub fn restore_trash(conn: &Connection, cal_id: i64, trash_id: i64) -> Result<Option<i64>> {
    let row: Option<(String, String, String)> = conn
        .query_row("SELECT href, uid, ical FROM event_trash WHERE id = ?1 AND cal_id = ?2", params![trash_id, cal_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((mut href, uid, mut text)) = row else { return Ok(None) };
    if event_by_href(conn, cal_id, &href)?.is_some() {
        href = format!("{}.ics", uuid::Uuid::new_v4());
    }
    if event_by_uid(conn, cal_id, &uid)?.is_some() {
        let mut parsed = ical::parse(&text).map_err(|e| anyhow::anyhow!(e.0))?;
        let fresh = uuid::Uuid::new_v4().to_string();
        for child in parsed.children.iter_mut().filter(|c| c.name == "VEVENT") {
            for p in child.props.iter_mut().filter(|p| p.name == "UID") {
                p.set_value(fresh.clone());
            }
        }
        text = parsed.to_text();
    }
    atomic(conn, || {
        let put = put_event(conn, cal_id, &href, &text, "restored from trash").map_err(|e| anyhow::anyhow!("{e}"))?;
        conn.execute("DELETE FROM event_trash WHERE id = ?1", [trash_id])?;
        Ok(Some(put.id))
    })
}

/// Deletes trashed events for good, and the history of each.
pub fn purge_trash(conn: &Connection, cal_id: i64, ids: &[i64]) -> Result<usize> {
    atomic(conn, || {
        let mut n = 0;
        for id in ids {
            n += conn.execute("DELETE FROM event_trash WHERE id = ?1 AND cal_id = ?2", params![id, cal_id])?;
        }
        tidy(conn, 0)?;
        Ok(n)
    })
}

/// What a sync client needs to know about an event without its text.
pub type EventMeta = db::CardMeta;

fn meta_row(r: &Row) -> rusqlite::Result<EventMeta> {
    Ok(EventMeta { href: r.get(0)?, etag: r.get(1)?, size: r.get(2)?, modified: r.get(3)? })
}

pub fn event_metas(conn: &Connection, cal_id: i64) -> Result<Vec<EventMeta>> {
    let mut st = conn.prepare("SELECT href, etag, LENGTH(CAST(ical AS BLOB)), modified FROM events WHERE cal_id = ?1 ORDER BY id")?;
    let rows = st.query_map([cal_id], meta_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Changes after revision `since`, oldest first, at most `limit` of them;
/// see `db::changes_page`, which this mirrors for events.
pub fn changes_page(conn: &Connection, cal_id: i64, since: i64, deletions: bool, limit: Option<usize>) -> Result<(Vec<db::Change>, Option<i64>)> {
    let mut st = conn.prepare(
        "SELECT href, etag, LENGTH(CAST(ical AS BLOB)), modified, rev FROM events WHERE cal_id = ?1 AND rev > ?2 ORDER BY rev",
    )?;
    let mut all: Vec<(i64, db::Change)> = st
        .query_map(params![cal_id, since], |r| Ok((r.get(4)?, db::Change::Changed(meta_row(r)?))))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if deletions {
        let mut st = conn.prepare("SELECT href, rev FROM event_tombstones WHERE cal_id = ?1 AND rev > ?2 ORDER BY rev")?;
        let gone = st.query_map(params![cal_id, since], |r| Ok((r.get(1)?, db::Change::Deleted(r.get(0)?))))?;
        all.extend(gone.collect::<rusqlite::Result<Vec<_>>>()?);
        all.sort_by_key(|(rev, _)| *rev);
    }
    let reached = match limit {
        Some(n) if all.len() > n => {
            all.truncate(n);
            Some(all.last().map_or(since, |(rev, _)| *rev))
        }
        _ => None,
    };
    Ok((all.into_iter().map(|(_, change)| change).collect(), reached))
}

#[derive(Debug)]
pub enum PutError {
    /// Not readable as a calendar object.
    Invalid(String),
    /// Readable, but not something a calendar holds (a task, two events).
    Unsupported(String),
    /// Another event in the calendar has this UID; holds that one's href.
    UidConflict(String),
    Other(anyhow::Error),
}

impl std::fmt::Display for PutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) => write!(f, "not a valid calendar event: {m}"),
            Self::Unsupported(m) => write!(f, "{m}"),
            Self::UidConflict(h) => write!(f, "another event ({h}) has the same UID"),
            Self::Other(e) => write!(f, "{e}"),
        }
    }
}

impl<E: Into<anyhow::Error>> From<E> for PutError {
    fn from(e: E) -> Self {
        Self::Other(e.into())
    }
}

#[derive(Debug)]
pub struct Put {
    pub id: i64,
    pub etag: String,
    pub created: bool,
}

/// Stores an event under `href`, creating or replacing it. The text is
/// kept exactly as given. `source` says who made the change.
pub fn put_event(conn: &Connection, cal_id: i64, href: &str, text: &str, source: &str) -> Result<Put, PutError> {
    if !db::valid_href(href) {
        return Err(PutError::Invalid("bad file name".into()));
    }
    let parsed = ical::parse(text).map_err(|e| PutError::Invalid(e.0))?;
    let facts = ical::facts(&parsed).map_err(PutError::Unsupported)?;
    let etag = vcard::etag(text);
    atomic::<Put, PutError>(conn, || {
        let clash: Option<String> = conn
            .query_row("SELECT href FROM events WHERE cal_id = ?1 AND uid = ?2 AND href <> ?3", params![cal_id, facts.uid, href], |r| r.get(0))
            .optional()?;
        if let Some(other) = clash {
            return Err(PutError::UidConflict(other));
        }
        let existing = event_by_href(conn, cal_id, href)?;
        if let Some(old) = &existing
            && old.ical == text
        {
            // Saving identical text is not a change: no new revision, no history.
            return Ok(Put { id: old.id, etag: old.etag.clone(), created: false });
        }
        let rev = bump(conn, cal_id)?;
        let t = now();
        let id = if let Some(old) = &existing {
            remember(conn, cal_id, &old.uid, &old.summary, &old.ical, source)?;
            conn.execute(
                "UPDATE events SET uid=?2, etag=?3, ical=?4, summary=?5, first=?6, last=?7, all_day=?8, repeats=?9, rev=?10, modified=?11 WHERE id=?1",
                params![old.id, facts.uid, etag, text, facts.summary, facts.first, facts.last, facts.all_day, facts.repeats, rev, t],
            )?;
            old.id
        } else {
            conn.execute(
                "INSERT INTO events(cal_id, href, uid, etag, ical, summary, first, last, all_day, repeats, rev, created, modified)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?12)",
                params![cal_id, href, facts.uid, etag, text, facts.summary, facts.first, facts.last, facts.all_day, facts.repeats, rev, t],
            )?;
            conn.last_insert_rowid()
        };
        conn.execute("DELETE FROM event_tombstones WHERE cal_id = ?1 AND href = ?2", params![cal_id, href])?;
        Ok(Put { id, etag: etag.clone(), created: existing.is_none() })
    })
}

/// Keeps the outgoing version of an event, trimming the list per event.
fn remember(conn: &Connection, cal_id: i64, uid: &str, summary: &str, text: &str, source: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO event_history(cal_id, uid, summary, ical, saved, source) VALUES (?1,?2,?3,?4,?5,?6)",
        params![cal_id, uid, summary, text, now(), source],
    )?;
    conn.execute(
        "DELETE FROM event_history WHERE cal_id = ?1 AND uid = ?2 AND id NOT IN
         (SELECT id FROM event_history WHERE cal_id = ?1 AND uid = ?2 ORDER BY id DESC LIMIT ?3)",
        params![cal_id, uid, HISTORY_PER_EVENT],
    )?;
    Ok(())
}

/// Moves an event to the trash and leaves a tombstone for sync clients.
/// Returns the trash entry's id, or `None` if there was no such event.
pub fn delete_event(conn: &Connection, cal_id: i64, href: &str, source: &str) -> Result<Option<i64>> {
    atomic::<Option<i64>, anyhow::Error>(conn, || {
        let Some(event) = event_by_href(conn, cal_id, href)? else { return Ok(None) };
        let rev = bump(conn, cal_id)?;
        conn.execute(
            "INSERT INTO event_trash(cal_id, href, uid, summary, ical, deleted, source) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![cal_id, href, event.uid, event.summary, event.ical, now(), source],
        )?;
        let trash_id = conn.last_insert_rowid();
        conn.execute("DELETE FROM events WHERE id = ?1", [event.id])?;
        conn.execute(
            "INSERT INTO event_tombstones(cal_id, href, rev) VALUES (?1,?2,?3)
             ON CONFLICT(cal_id, href) DO UPDATE SET rev = excluded.rev",
            params![cal_id, href, rev],
        )?;
        Ok(Some(trash_id))
    })
}

/// Housekeeping, beside `db::tidy`: empties event trash older than
/// `trash_days` and drops the history of events deleted for good.
pub fn tidy(conn: &Connection, trash_days: i64) -> Result<()> {
    if trash_days > 0 {
        conn.execute("DELETE FROM event_trash WHERE deleted < ?1", [now() - trash_days * 86400])?;
    }
    conn.execute(
        "DELETE FROM event_history WHERE
         NOT EXISTS (SELECT 1 FROM events e WHERE e.cal_id = event_history.cal_id AND e.uid = event_history.uid)
         AND NOT EXISTS (SELECT 1 FROM event_trash t WHERE t.cal_id = event_history.cal_id AND t.uid = event_history.uid)",
        [],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(uid: &str, summary: &str, start: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Test//EN\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20260101T000000Z\r\nDTSTART:{start}\r\nSUMMARY:{summary}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")
    }

    fn setup() -> (Connection, i64) {
        let conn = db::open_memory();
        let user = db::create_user(&conn, "ada", "hash", false).unwrap();
        let cal = calendars(&conn, user).unwrap().remove(0);
        (conn, cal.id)
    }

    #[test]
    fn every_account_gets_a_calendar() {
        let (conn, _) = setup();
        let bob = db::create_user(&conn, "bob", "hash", false).unwrap();
        let cals = calendars(&conn, bob).unwrap();
        assert_eq!((cals.len(), cals[0].slug.as_str(), cals[0].name.as_str()), (1, "calendar", "Calendar"));
        let ada = db::user_by_name(&conn, "ada").unwrap().unwrap().id;
        assert!(calendar(&conn, ada, cals[0].id).unwrap().is_none(), "one account cannot reach another's calendar");
    }

    #[test]
    fn put_keeps_the_text_and_tracks_revisions_history_and_conflicts() {
        let (conn, cal) = setup();
        let rev = |c: &Connection| c.query_row("SELECT rev FROM calendars WHERE id=?1", [cal], |r| r.get::<_, i64>(0)).unwrap();
        let start = rev(&conn);
        let text = event("u1", "Lunch", "20260314T120000Z");
        let a = put_event(&conn, cal, "a.ics", &text, "test").unwrap();
        assert!(a.created);
        assert_eq!(event_by_href(&conn, cal, "a.ics").unwrap().unwrap().ical, text, "stored as sent");
        assert!(!put_event(&conn, cal, "a.ics", &text, "test").unwrap().created);
        assert_eq!(rev(&conn), start + 1, "identical text is not a change");
        let b = put_event(&conn, cal, "a.ics", &event("u1", "Late lunch", "20260314T130000Z"), "test").unwrap();
        assert_ne!(a.etag, b.etag);
        let kept: i64 = conn.query_row("SELECT COUNT(*) FROM event_history WHERE uid = 'u1'", [], |r| r.get(0)).unwrap();
        assert_eq!(kept, 1);
        assert!(matches!(put_event(&conn, cal, "b.ics", &event("u1", "Dup", "20260314T120000Z"), "test"), Err(PutError::UidConflict(h)) if h == "a.ics"));
        assert!(matches!(put_event(&conn, cal, "c.ics", "nope", "test"), Err(PutError::Invalid(_))));
        assert!(matches!(put_event(&conn, cal, "../c.ics", &text, "test"), Err(PutError::Invalid(_))));
        let task = "BEGIN:VCALENDAR\r\nBEGIN:VTODO\r\nUID:t\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
        assert!(matches!(put_event(&conn, cal, "t.ics", task, "test"), Err(PutError::Unsupported(_))));
        assert_eq!(event_count(&conn, cal).unwrap(), 1, "nothing that was refused was stored");
    }

    #[test]
    fn delete_goes_to_trash_and_sync_hears_of_it() {
        let (conn, cal) = setup();
        put_event(&conn, cal, "a.ics", &event("u1", "Lunch", "20260314T120000Z"), "test").unwrap();
        put_event(&conn, cal, "b.ics", &event("u2", "Dinner", "20260314T190000Z"), "test").unwrap();
        let (all, _) = changes_page(&conn, cal, 0, true, None).unwrap();
        assert_eq!(all.len(), 2);
        let seen: i64 = conn.query_row("SELECT rev FROM calendars WHERE id=?1", [cal], |r| r.get(0)).unwrap();
        assert!(delete_event(&conn, cal, "a.ics", "test").unwrap().is_some());
        assert!(delete_event(&conn, cal, "a.ics", "test").unwrap().is_none());
        let (delta, _) = changes_page(&conn, cal, seen, true, None).unwrap();
        assert!(matches!(&delta[..], [db::Change::Deleted(h)] if h == "a.ics"));
        assert_eq!((event_count(&conn, cal).unwrap(), trash_count(&conn, cal).unwrap()), (1, 1));
        // A calendar that still holds something, in use or in its trash, stays.
        assert!(!delete_calendar(&conn, cal).unwrap());
        // Created again under the same name: no longer reported as deleted.
        put_event(&conn, cal, "a.ics", &event("u1", "Lunch", "20260314T120000Z"), "test").unwrap();
        let (delta, _) = changes_page(&conn, cal, seen, true, None).unwrap();
        assert!(matches!(&delta[..], [db::Change::Changed(m)] if m.href == "a.ics"));
    }

    #[test]
    fn finds_the_events_of_a_period() {
        let (conn, cal) = setup();
        put_event(&conn, cal, "a.ics", &event("u1", "March", "20260314T120000Z"), "test").unwrap();
        put_event(&conn, cal, "b.ics", &event("u2", "June", "20260614T120000Z"), "test").unwrap();
        let yearly = event("u3", "Every year", "20200101T090000Z").replace("SUMMARY:", "RRULE:FREQ=YEARLY\r\nSUMMARY:");
        put_event(&conn, cal, "c.ics", &yearly, "test").unwrap();
        let ts = |s: &str| chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap().and_utc().timestamp();
        let names = |from: &str, to: &str| {
            events_between(&conn, cal, Some((ts(from), ts(to)))).unwrap().into_iter().map(|e| e.summary).collect::<Vec<_>>()
        };
        assert_eq!(names("2026-03-01 00:00", "2026-04-01 00:00"), vec!["March", "Every year"]);
        assert_eq!(names("2019-01-01 00:00", "2019-12-31 00:00"), Vec::<String>::new());
        assert_eq!(events_between(&conn, cal, None).unwrap().len(), 3);
    }

    #[test]
    fn events_move_between_calendars_and_come_back_from_the_trash() {
        let (conn, cal) = setup();
        let user = db::user_by_name(&conn, "ada").unwrap().unwrap().id;
        let work = create_calendar(&conn, user, "work", "Work", "", "").unwrap().id;
        put_event(&conn, cal, "a.ics", &event("u1", "Lunch", "20260314T120000Z"), "test").unwrap();
        move_event(&conn, cal, "a.ics", work, "test").unwrap();
        assert!(event_by_href(&conn, cal, "a.ics").unwrap().is_none());
        assert_eq!(event_by_href(&conn, work, "a.ics").unwrap().unwrap().summary, "Lunch");
        assert_eq!((trash_count(&conn, cal).unwrap(), trash_count(&conn, work).unwrap()), (0, 0), "a move leaves no trash");
        // Another account cannot reach it by id.
        let id = event_by_href(&conn, work, "a.ics").unwrap().unwrap().id;
        let bob = db::create_user(&conn, "bob", "hash", false).unwrap();
        assert!(super::event(&conn, bob, id).unwrap().is_none() && super::event(&conn, user, id).unwrap().is_some());

        delete_event(&conn, work, "a.ics", "test").unwrap();
        // Meanwhile a new event took the same UID: the restored one gets its own.
        put_event(&conn, work, "b.ics", &event("u1", "Other", "20260315T120000Z"), "test").unwrap();
        let t = trash(&conn, work).unwrap();
        assert_eq!(t[0].summary, "Lunch");
        let back = restore_trash(&conn, work, t[0].id).unwrap().unwrap();
        assert!(trash(&conn, work).unwrap().is_empty());
        let restored = super::event(&conn, user, back).unwrap().unwrap();
        assert!(restored.summary == "Lunch" && restored.uid != "u1");
        delete_event(&conn, work, "b.ics", "test").unwrap();
        let t = trash(&conn, work).unwrap();
        assert_eq!(purge_trash(&conn, work, &[t[0].id]).unwrap(), 1);
        assert!(trash(&conn, work).unwrap().is_empty());
    }

    #[test]
    fn calendar_properties_and_colours() {
        let (conn, cal) = setup();
        let user = db::user_by_name(&conn, "ada").unwrap().unwrap().id;
        assert!(valid_color("#1A2b3C") && valid_color("#1A2B3CFF") && !valid_color("red") && !valid_color("#12345"));
        update_calendar(&conn, cal, &CalendarChange { name: Some("Home"), color: Some("#0F766E"), ..CalendarChange::default() }).unwrap();
        let c = calendar(&conn, user, cal).unwrap().unwrap();
        assert_eq!((c.name.as_str(), c.color.as_str(), c.description.as_str()), ("Home", "#0F766E", ""));
        let work = create_calendar(&conn, user, "work", "Work", "", "not a colour").unwrap();
        assert_eq!(work.color, "");
        assert!(create_calendar(&conn, user, "work", "Again", "", "").is_err());
        assert!(delete_calendar(&conn, work.id).unwrap());
    }
}
