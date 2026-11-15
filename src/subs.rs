//! Calendars subscribed to by web address (`.ics`, `webcal://`): a family
//! calendar kept at Google, public holidays, a team's schedule. Read-only:
//! Davit fetches them, never writes back.
//!
//! The address often works as a password (Google calls it "secret"), so it
//! is never logged, and only its owner sees it. Fetched events are split
//! into one row per event, with the span they cover, so finding a week's
//! events does not mean reading the whole feed.

use std::time::Duration;

use anyhow::Result;
use axum::extract::{Path, State as AxState};
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{ApiError, Auth, R, bad, missing, ok};
use crate::db::{atomic, now};
use crate::{State, cal, calapi, fetch, ical};

pub const SCHEMA: &str = "
    CREATE TABLE subscriptions(
        id INTEGER PRIMARY KEY,
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        url TEXT NOT NULL,
        color TEXT NOT NULL DEFAULT '',
        every_hours INTEGER NOT NULL DEFAULT 6,
        fetched INTEGER NOT NULL DEFAULT 0,
        updated INTEGER NOT NULL DEFAULT 0,
        error TEXT NOT NULL DEFAULT '',
        etag TEXT NOT NULL DEFAULT '',
        modified TEXT NOT NULL DEFAULT '',
        created INTEGER NOT NULL
    );
    CREATE TABLE sub_events(
        id INTEGER PRIMARY KEY,
        sub_id INTEGER NOT NULL REFERENCES subscriptions(id) ON DELETE CASCADE,
        uid TEXT NOT NULL,
        ical TEXT NOT NULL,
        first INTEGER NOT NULL,
        last INTEGER NOT NULL
    );
    CREATE INDEX sub_events_span ON sub_events(sub_id, first, last);
";

/// More events than this in one feed are not kept: such a feed is almost
/// certainly not a calendar a person reads.
const MAX_EVENTS: usize = 50_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub id: i64,
    #[serde(skip)]
    pub user_id: i64,
    pub name: String,
    pub url: String,
    pub color: String,
    pub every_hours: i64,
    /// Last attempt, and last time the content actually changed.
    pub fetched: i64,
    pub updated: i64,
    /// Why the last attempt failed; empty when it worked.
    pub error: String,
    #[serde(skip)]
    pub etag: String,
    #[serde(skip)]
    pub modified: String,
}

const COLS: &str = "id, user_id, name, url, color, every_hours, fetched, updated, error, etag, modified";

fn row(r: &Row) -> rusqlite::Result<Subscription> {
    Ok(Subscription {
        id: r.get(0)?,
        user_id: r.get(1)?,
        name: r.get(2)?,
        url: r.get(3)?,
        color: r.get(4)?,
        every_hours: r.get(5)?,
        fetched: r.get(6)?,
        updated: r.get(7)?,
        error: r.get(8)?,
        etag: r.get(9)?,
        modified: r.get(10)?,
    })
}

pub fn list(conn: &Connection, user_id: i64) -> Result<Vec<Subscription>> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM subscriptions WHERE user_id = ?1 ORDER BY id"))?;
    let rows = st.query_map([user_id], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// A subscription, only if it belongs to `user_id`.
pub fn get_one(conn: &Connection, user_id: i64, id: i64) -> Result<Option<Subscription>> {
    Ok(conn.query_row(&format!("SELECT {COLS} FROM subscriptions WHERE id = ?1 AND user_id = ?2"), params![id, user_id], row).optional()?)
}

fn due(conn: &Connection) -> Result<Vec<Subscription>> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM subscriptions WHERE fetched + every_hours * 3600 <= ?1 ORDER BY fetched"))?;
    let rows = st.query_map([now()], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub struct Stored {
    pub event_id: i64,
    pub ical: String,
}

/// The feed's events whose span touches `[from, to)`.
pub fn events_between(conn: &Connection, sub_id: i64, from: i64, to: i64) -> Result<Vec<Stored>> {
    let mut st = conn.prepare("SELECT id, ical FROM sub_events WHERE sub_id = ?1 AND first < ?3 AND last >= ?2 ORDER BY id")?;
    let rows = st.query_map(params![sub_id, from, to], |r| Ok(Stored { event_id: r.get(0)?, ical: r.get(1)? }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// One stored event of a feed, if the feed belongs to `user_id`: (feed id, text).
pub fn event(conn: &Connection, user_id: i64, id: i64) -> Result<Option<(i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT e.sub_id, e.ical FROM sub_events e JOIN subscriptions s ON s.id = e.sub_id WHERE e.id = ?1 AND s.user_id = ?2",
            params![id, user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// The name a feed gives itself (`X-WR-CALNAME`), if any.
fn own_name(text: &str) -> Option<String> {
    let block = calapi::calendar_blocks(text).into_iter().next()?;
    let root = ical::parse(block).ok()?;
    let name = root.text("X-WR-CALNAME").trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// Replaces the feed's stored events with those in `text`. Events that
/// cannot be read are skipped; a feed with none readable is refused, so a
/// broken download never empties a calendar that worked yesterday.
pub fn store(conn: &Connection, sub_id: i64, text: &str) -> Result<usize, String> {
    let mut rows: Vec<(String, String, i64, i64)> = Vec::new();
    for block in calapi::calendar_blocks(text) {
        let Ok(root) = ical::parse(block) else { continue };
        for object in calapi::split_objects(&root).0 {
            if let Ok(facts) = ical::facts(&object) {
                rows.push((facts.uid, object.to_text(), facts.first, facts.last));
            }
            if rows.len() > MAX_EVENTS {
                return Err(format!("The calendar has more than {MAX_EVENTS} events, which is more than Davit keeps."));
            }
        }
    }
    if rows.is_empty() && text.to_ascii_uppercase().contains("BEGIN:VEVENT") {
        return Err("None of the calendar's events could be read.".into());
    }
    let n = rows.len();
    atomic(conn, || -> rusqlite::Result<()> {
        conn.execute("DELETE FROM sub_events WHERE sub_id = ?1", [sub_id])?;
        let mut st = conn.prepare("INSERT INTO sub_events(sub_id, uid, ical, first, last) VALUES (?1,?2,?3,?4,?5)")?;
        for (uid, ical, first, last) in &rows {
            st.execute(params![sub_id, uid, ical, first, last])?;
        }
        conn.execute("UPDATE subscriptions SET updated = ?2, error = '' WHERE id = ?1", params![sub_id, now()])?;
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    Ok(n)
}

/// Fetches one feed and stores what came. The network is used without the
/// database lock held; the lock is taken only to read and to write.
pub fn refresh(db: &parking_lot::Mutex<Connection>, sub: &Subscription) -> Result<(), String> {
    let result = fetch::calendar(&sub.url, &sub.etag, &sub.modified);
    let conn = db.lock();
    let _ = conn.execute("UPDATE subscriptions SET fetched = ?2 WHERE id = ?1", params![sub.id, now()]);
    let outcome = match result {
        Ok(fetch::Fetched::Unchanged) => Ok(()),
        Ok(fetch::Fetched::Calendar { text, etag, modified }) => store(&conn, sub.id, &text).map(|_| {
            let _ = conn.execute("UPDATE subscriptions SET etag = ?2, modified = ?3 WHERE id = ?1", params![sub.id, etag, modified]);
        }),
        Err(e) => Err(e),
    };
    if let Err(why) = &outcome {
        let _ = conn.execute("UPDATE subscriptions SET error = ?2 WHERE id = ?1", params![sub.id, why]);
        // The name only: the address can be a secret.
        tracing::warn!("subscription {:?} could not be refreshed: {why}", sub.name);
    }
    outcome
}

/// Runs in the background: refreshes every feed whose time has come.
pub async fn scheduler(state: State) {
    let mut tick = tokio::time::interval(Duration::from_secs(600));
    loop {
        tick.tick().await;
        let st = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(list) = due(&st.db.lock()) else { return };
            for sub in list {
                let _ = refresh(&st.db, &sub);
            }
        })
        .await;
    }
}

// --------------------------------------------------------------- the API

pub fn routes() -> Router<State> {
    Router::new()
        .route("/subscriptions", get(api_list).post(api_add))
        .route("/subscriptions/{id}", axum::routing::put(api_update).delete(api_remove))
        .route("/subscriptions/{id}/refresh", post(api_refresh))
        .route("/subscribed/{id}", get(api_event))
        .route("/subscribed/{id}/copy", post(api_copy))
}

fn sub_of(conn: &Connection, auth: &Auth, id: i64) -> Result<Subscription, ApiError> {
    get_one(conn, auth.user.id, id)?.ok_or_else(missing)
}

async fn api_list(AxState(state): AxState<State>, auth: Auth) -> R {
    ok(json!({ "subscriptions": list(&state.db.lock(), auth.user.id)? }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Body {
    url: Option<String>,
    name: Option<String>,
    color: Option<String>,
    #[serde(rename = "everyHours")]
    every_hours: Option<i64>,
}

fn clean_color(color: Option<&str>) -> Result<Option<String>, ApiError> {
    match color.map(str::trim) {
        None => Ok(None),
        Some(c) if c.is_empty() || cal::valid_color(c) => Ok(Some(c.to_string())),
        Some(_) => Err(bad("Choose a colour from the list.")),
    }
}

fn clean_hours(h: Option<i64>) -> Result<Option<i64>, ApiError> {
    match h {
        None => Ok(None),
        Some(n @ (1 | 3 | 6 | 12 | 24 | 168)) => Ok(Some(n)),
        Some(_) => Err(bad("Choose how often from the list.")),
    }
}

/// Subscribes: fetches the address at once, so a wrong one is reported
/// now rather than discovered later.
async fn api_add(AxState(state): AxState<State>, auth: Auth, Json(body): Json<Body>) -> R {
    let url = fetch::calendar_url(body.url.as_deref().unwrap_or(""));
    if url.is_empty() {
        return Err(bad("Paste the calendar's address."));
    }
    let color = clean_color(body.color.as_deref())?.unwrap_or_default();
    let every = clean_hours(body.every_hours)?.unwrap_or(6);
    let fetch_url = url.clone();
    let fetched = tokio::task::spawn_blocking(move || fetch::calendar(&fetch_url, "", "")).await.map_err(|e| anyhow::anyhow!(e))?;
    let (text, etag, modified) = match fetched {
        Ok(fetch::Fetched::Calendar { text, etag, modified }) => (text, etag, modified),
        Ok(fetch::Fetched::Unchanged) => return Err(bad("The server sent nothing.")),
        Err(why) => return Err(bad(&why)),
    };
    let name: String = body.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).or_else(|| own_name(&text)).unwrap_or_else(|| "Subscribed calendar".into()).chars().take(80).collect();
    let conn = state.db.lock();
    conn.execute(
        "INSERT INTO subscriptions(user_id, name, url, color, every_hours, fetched, etag, modified, created) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?6)",
        params![auth.user.id, name, url, color, every, now(), etag, modified],
    )?;
    let id = conn.last_insert_rowid();
    let count = match store(&conn, id, &text) {
        Ok(n) => n,
        Err(why) => {
            conn.execute("DELETE FROM subscriptions WHERE id = ?1", [id])?;
            return Err(bad(&why));
        }
    };
    auth.audit(&conn, "subscription-added", &name);
    ok(json!({ "id": id, "name": name, "events": count }))
}

async fn api_update(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<Body>) -> R {
    let color = clean_color(body.color.as_deref())?;
    let every = clean_hours(body.every_hours)?;
    let name = body.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(80).collect::<String>());
    let url = body.url.as_deref().map(fetch::calendar_url).filter(|u| !u.is_empty());
    let conn = state.db.lock();
    let sub = sub_of(&conn, &auth, id)?;
    conn.execute(
        "UPDATE subscriptions SET name = COALESCE(?2, name), color = COALESCE(?3, color), every_hours = COALESCE(?4, every_hours),
         url = COALESCE(?5, url), fetched = CASE WHEN ?5 IS NULL OR ?5 = url THEN fetched ELSE 0 END WHERE id = ?1",
        params![sub.id, name, color, every, url],
    )?;
    ok(json!({ "subscriptions": list(&conn, auth.user.id)? }))
}

async fn api_remove(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    let sub = sub_of(&conn, &auth, id)?;
    conn.execute("DELETE FROM subscriptions WHERE id = ?1", [sub.id])?;
    auth.audit(&conn, "subscription-removed", &sub.name);
    ok(json!({ "ok": true }))
}

async fn api_refresh(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let sub = sub_of(&state.db.lock(), &auth, id)?;
    // Asked for by hand: fetch the whole thing, not "if changed".
    let fresh = Subscription { etag: String::new(), modified: String::new(), ..sub };
    let st = state.clone();
    let result = tokio::task::spawn_blocking(move || refresh(&st.db, &fresh)).await.map_err(|e| anyhow::anyhow!(e))?;
    result.map_err(|why| bad(&why))?;
    ok(json!({ "subscriptions": list(&state.db.lock(), auth.user.id)? }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct EventQuery {
    at: Option<String>,
    tz: Option<String>,
}

/// One event of a feed, for its card.
async fn api_event(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, axum::extract::Query(q): axum::extract::Query<EventQuery>) -> R {
    let home = q.tz.as_deref().and_then(|z| z.parse().ok()).unwrap_or(chrono_tz::UTC);
    let at = q.at.as_deref().and_then(|a| chrono::DateTime::parse_from_rfc3339(&a.replace(' ', "+")).ok()).map(|t| t.with_timezone(&chrono::Utc));
    let conn = state.db.lock();
    let (sub_id, text) = event(&conn, auth.user.id, id)?.ok_or_else(missing)?;
    let parsed = ical::parse(&text).map_err(|e| anyhow::anyhow!(e.0))?;
    let view = crate::event::view_at(&parsed, home, at).ok_or_else(|| bad("That event cannot be read."))?;
    let repeats = parsed.children.iter().any(|c| c.name == "VEVENT" && c.get("RECURRENCE-ID").is_none() && c.get("RRULE").is_some());
    ok(json!({ "id": id, "subId": sub_id, "repeats": repeats, "event": view }))
}

#[derive(Deserialize)]
struct Copy {
    #[serde(rename = "calId")]
    cal_id: i64,
}

/// Copies a feed's event into one of the account's own calendars, as an
/// event of its own (a new UID), which can then be changed and shared.
async fn api_copy(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<Copy>) -> R {
    let conn = state.db.lock();
    let (_, text) = event(&conn, auth.user.id, id)?.ok_or_else(missing)?;
    let calendar = cal::calendar(&conn, auth.user.id, body.cal_id)?.ok_or_else(missing)?;
    let mut parsed = ical::parse(&text).map_err(|e| anyhow::anyhow!(e.0))?;
    let uid = uuid::Uuid::new_v4().to_string();
    for child in parsed.children.iter_mut().filter(|c| c.name == "VEVENT") {
        for p in child.props.iter_mut().filter(|p| p.name == "UID") {
            p.set_value(uid.clone());
        }
    }
    let href = cal::href_for(&conn, calendar.id, &uid)?;
    let put = cal::put_event(&conn, calendar.id, &href, &parsed.to_text(), "web: copied from a subscription").map_err(|e| match e {
        cal::PutError::Other(e) => ApiError::from(e),
        other => bad(&other.to_string()),
    })?;
    ok(json!({ "id": put.id }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    const FEED: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Family\r\nMETHOD:PUBLISH\r\n\
        BEGIN:VEVENT\r\nUID:a\r\nDTSTART;VALUE=DATE:20261225\r\nSUMMARY:Christmas\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:b\r\nDTSTART:20261210T180000Z\r\nDTEND:20261210T200000Z\r\nSUMMARY:Recital\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nSUMMARY:Broken, no start\r\nUID:c\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn setup() -> (Connection, i64) {
        let conn = db::open_memory();
        let user = db::create_user(&conn, "ada", "hash", false).unwrap();
        conn.execute("INSERT INTO subscriptions(user_id, name, url, created) VALUES (?1, 'x', 'https://example.com/a.ics', 0)", [user]).unwrap();
        let id = conn.last_insert_rowid();
        (conn, id)
    }

    #[test]
    #[ignore = "needs the internet: cargo test -- --ignored"]
    fn fetches_and_stores_a_real_public_calendar() {
        let (conn, sub) = setup();
        let url = "webcal://calendar.google.com/calendar/ical/en.usa%23holiday%40group.v.calendar.google.com/public/basic.ics";
        let fetch::Fetched::Calendar { text, etag, .. } = fetch::calendar(url, "", "").unwrap() else { panic!("expected a calendar") };
        assert!(store(&conn, sub, &text).unwrap() > 10);
        assert!(own_name(&text).is_some());
        // Asked again with the tag it gave, the server may say "unchanged".
        assert!(fetch::calendar(url, &etag, "").is_ok());
    }

    #[test]
    fn a_feed_is_stored_one_event_per_row_and_replaced_whole() {
        let (conn, sub) = setup();
        assert_eq!(own_name(FEED).as_deref(), Some("Family"));
        assert_eq!(store(&conn, sub, FEED).unwrap(), 2, "the unreadable one is skipped");
        let ts = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap().and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp();
        assert_eq!(events_between(&conn, sub, ts("2026-12-24"), ts("2026-12-27")).unwrap().len(), 1);
        assert_eq!(events_between(&conn, sub, ts("2026-12-01"), ts("2026-12-31")).unwrap().len(), 2);
        // Next time the feed has one event: the other goes.
        let smaller = FEED.replace("BEGIN:VEVENT\r\nUID:a\r\nDTSTART;VALUE=DATE:20261225\r\nSUMMARY:Christmas\r\nEND:VEVENT\r\n", "");
        assert_eq!(store(&conn, sub, &smaller).unwrap(), 1);
        // A download in which nothing can be read keeps what was there.
        assert!(store(&conn, sub, "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n").is_err());
        assert_eq!(events_between(&conn, sub, i64::MIN, i64::MAX).unwrap().len(), 1);
        // Removing the subscription removes its events.
        conn.execute("DELETE FROM subscriptions WHERE id = ?1", [sub]).unwrap();
        assert_eq!(events_between(&conn, sub, i64::MIN, i64::MAX).unwrap().len(), 0);
    }
}
