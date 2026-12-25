//! Calendar feeds: an account's calendars at a private `.ics` address, for
//! programs that can only be given an address (Homepage's calendar, say).
//!
//! The address is the key: whoever has it can read the feed, and nothing
//! else. So each feed has its own, shown once and kept as a hash; it is
//! never logged; and a feed says only what a calendar needs to be drawn.
//! What is passed on is listed (`FULL`, `BUSY`) rather than what is held
//! back, so a property nobody thought of stays private: guests and their
//! addresses, reminders, attachments, links and other programs' own fields.

use std::collections::HashSet;

use anyhow::Result;
use axum::Extension;
use axum::extract::{Path, State as AxState};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{ApiError, Auth, R, bad, missing, ok};
use crate::guard::Client;
use crate::ical::{self, Component};
use crate::vcard::{self, Prop, escape};
use crate::{State, auth, bdays, cal, calapi, dav, db, event};

/// The schema step that adds feeds (`db::migrate` step 8). A feed with
/// `every_calendar` includes calendars made later; otherwise
/// `feed_calendars` lists its own.
pub const SCHEMA: &str = "
    CREATE TABLE feeds(
        id INTEGER PRIMARY KEY,
        user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        label TEXT NOT NULL,
        token_hash TEXT NOT NULL UNIQUE,
        every_calendar INTEGER NOT NULL,
        birthdays INTEGER NOT NULL,
        busy_only INTEGER NOT NULL,
        created INTEGER NOT NULL,
        last_used INTEGER,
        last_ip TEXT NOT NULL DEFAULT '',
        last_agent TEXT NOT NULL DEFAULT ''
    );
    CREATE TABLE feed_calendars(
        feed_id INTEGER NOT NULL REFERENCES feeds(id) ON DELETE CASCADE,
        cal_id INTEGER NOT NULL REFERENCES calendars(id) ON DELETE CASCADE,
        PRIMARY KEY(feed_id, cal_id)
    );
";

/// How far back a feed goes. Everything ahead is in it.
const PAST: i64 = 366 * 24 * 3600;

/// When an event is, and whether it takes up the time.
const BUSY: &[&str] = &["DTSTART", "DTEND", "DURATION", "RRULE", "RDATE", "EXDATE", "RECURRENCE-ID", "DTSTAMP", "SEQUENCE", "STATUS", "TRANSP"];
/// And what it is.
const FULL: &[&str] = &["UID", "SUMMARY", "LOCATION", "DESCRIPTION", "CATEGORIES", "COLOR", "CLASS"];

// ----------------------------------------------------------------- feeds

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Feed {
    pub id: i64,
    #[serde(skip)]
    pub user_id: i64,
    pub label: String,
    pub every_calendar: bool,
    /// Its calendars, when it does not include every one.
    pub calendars: Vec<i64>,
    pub birthdays: bool,
    pub busy_only: bool,
    pub created: i64,
    pub last_used: Option<i64>,
    pub last_ip: String,
    pub last_agent: String,
}

const COLS: &str = "id, user_id, label, every_calendar, birthdays, busy_only, created, last_used, last_ip, last_agent";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Feed> {
    Ok(Feed {
        id: r.get(0)?,
        user_id: r.get(1)?,
        label: r.get(2)?,
        every_calendar: r.get(3)?,
        calendars: Vec::new(),
        birthdays: r.get(4)?,
        busy_only: r.get(5)?,
        created: r.get(6)?,
        last_used: r.get(7)?,
        last_ip: r.get(8)?,
        last_agent: r.get(9)?,
    })
}

fn with_calendars(conn: &Connection, mut feed: Feed) -> Result<Feed> {
    let mut st = conn.prepare("SELECT cal_id FROM feed_calendars WHERE feed_id = ?1 ORDER BY cal_id")?;
    feed.calendars = st.query_map([feed.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(feed)
}

fn list(conn: &Connection, user_id: i64) -> Result<Vec<Feed>> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM feeds WHERE user_id = ?1 ORDER BY created, id"))?;
    let feeds = st.query_map([user_id], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    feeds.into_iter().map(|f| with_calendars(conn, f)).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewFeed {
    label: String,
    /// `None` for every calendar, later ones too.
    calendars: Option<Vec<i64>>,
    #[serde(default)]
    birthdays: bool,
    #[serde(default)]
    busy_only: bool,
}

/// Makes a feed; returns its id and the only copy of its key.
fn create(conn: &Connection, user_id: i64, new: &NewFeed) -> Result<(i64, String), ApiError> {
    let label = new.label.trim();
    if label.is_empty() || label.chars().count() > 80 {
        return Err(bad("Give the feed a name of up to 80 characters, such as the program it is for."));
    }
    // A birthday without its name says nothing.
    let birthdays = new.birthdays && !new.busy_only;
    let mine: HashSet<i64> = cal::calendars(conn, user_id)?.iter().map(|c| c.id).collect();
    let chosen: HashSet<i64> = new.calendars.iter().flatten().copied().collect();
    if !chosen.is_subset(&mine) {
        return Err(missing());
    }
    if new.calendars.is_some() && chosen.is_empty() && !birthdays {
        return Err(bad("Choose at least one calendar for the feed."));
    }
    let key = auth::new_token();
    let id = db::atomic(conn, || -> Result<i64> {
        conn.execute(
            "INSERT INTO feeds(user_id, label, token_hash, every_calendar, birthdays, busy_only, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![user_id, label, auth::sha256_hex(&key), new.calendars.is_none(), birthdays, new.busy_only, db::now()],
        )?;
        let id = conn.last_insert_rowid();
        for c in &chosen {
            conn.execute("INSERT INTO feed_calendars(feed_id, cal_id) VALUES (?1, ?2)", params![id, c])?;
        }
        Ok(id)
    })?;
    Ok((id, key))
}

/// The feed behind a key, noting when and from where it was read (at most
/// once a minute).
fn use_key(conn: &Connection, key: &str, client: &Client) -> Result<Option<Feed>> {
    let found = conn.query_row(&format!("SELECT {COLS} FROM feeds WHERE token_hash = ?1"), [auth::sha256_hex(key)], row).optional()?;
    let Some(feed) = found else { return Ok(None) };
    let now = db::now();
    if feed.last_used.is_none_or(|t| now - t >= 60) || feed.last_ip != client.ip {
        conn.execute(
            "UPDATE feeds SET last_used = ?2, last_ip = ?3, last_agent = ?4 WHERE id = ?1",
            params![feed.id, now, client.ip, client.agent.chars().take(200).collect::<String>()],
        )?;
    }
    Ok(Some(with_calendars(conn, feed)?))
}

// ------------------------------------------------------------- its text

/// An event as the feed shows it. `mine` are the owner's own addresses: an
/// invitation they declined is shown as cancelled.
fn shown(event: &Component, busy_only: bool, mine: &[String]) -> Component {
    // Marked private by its owner: the time is all others may know.
    let busy_only = busy_only || matches!(event.text("CLASS").trim().to_ascii_uppercase().as_str(), "PRIVATE" | "CONFIDENTIAL");
    let declined = event::my_status(event, mine).as_deref() == Some("declined");
    let mut props: Vec<Prop> = event
        .props
        .iter()
        .filter(|p| BUSY.contains(&p.name.as_str()) || !busy_only && FULL.contains(&p.name.as_str()))
        .filter(|p| !(declined && p.name == "STATUS"))
        .cloned()
        .collect();
    if declined {
        props.push(Prop::new("STATUS", "CANCELLED"));
    }
    if busy_only {
        // Some programs put names or addresses in the UID. The hash still
        // ties a changed occurrence to its series.
        props.push(Prop::new("UID", auth::sha256_hex(&event.text("UID"))));
        props.push(Prop::new("SUMMARY", "Busy"));
    }
    Component { name: event.name.clone(), props, children: Vec::new() }
}

fn cancelled(event: &Component) -> bool {
    event.text("STATUS").trim().eq_ignore_ascii_case("CANCELLED")
}

fn text(conn: &Connection, user: &db::User, feed: &Feed) -> Result<String> {
    let mine = calapi::my_addresses(conn, user)?;
    let since = db::now() - PAST;
    let mut zones: HashSet<String> = HashSet::new();
    let mut children = Vec::new();
    let mut events = Vec::new();
    for c in cal::calendars(conn, user.id)? {
        if !feed.every_calendar && !feed.calendars.contains(&c.id) {
            continue;
        }
        for stored in cal::events_between(conn, c.id, Some((since, i64::MAX)))? {
            let Ok(parsed) = ical::parse(&stored.ical) else { continue };
            let copies: Vec<Component> = parsed.children_named("VEVENT").map(|e| shown(e, feed.busy_only, &mine)).collect();
            // Not every reader knows what "cancelled" means, so an event that
            // is cancelled altogether is left out. A cancelled occurrence
            // must stay, or its series would show it as planned.
            if copies.iter().all(cancelled) {
                continue;
            }
            events.extend(copies);
            children.extend(parsed.children.into_iter().filter(|z| z.name == "VTIMEZONE" && zones.insert(z.text("TZID"))));
        }
    }
    if feed.birthdays {
        events.extend(bdays::dates(conn, user)?.iter().filter_map(|d| bdays::event(d, None)));
    }
    children.extend(events);
    let feed = Component {
        name: "VCALENDAR".into(),
        props: vec![
            Prop::new("VERSION", "2.0"),
            Prop::new("PRODID", "-//Davit//Feed//EN"),
            Prop::new("X-WR-CALNAME", escape(&feed.label)),
            Prop::new("REFRESH-INTERVAL", "PT1H").with_param("VALUE", "DURATION"),
            Prop::new("X-PUBLISHED-TTL", "PT1H"),
        ],
        children,
    };
    Ok(feed.to_text())
}

/// `GET /feed/<key>.ics`
pub async fn serve(AxState(state): AxState<State>, Extension(client): Extension<Client>, Path(file): Path<String>, headers: HeaderMap) -> Response {
    let now = db::now();
    // Wrong keys are counted per address, as wrong passwords are.
    let lock = format!("feed-ip:{}", client.ip);
    if let Err(wait) = state.limiter.check(&lock, now) {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, wait.to_string())], "Too many wrong addresses. Try again later.").into_response();
    }
    let conn = state.db.lock();
    let found = use_key(&conn, file.strip_suffix(".ics").unwrap_or(&file), &client)
        .and_then(|feed| feed.map(|f| Ok((db::user_by_id(&conn, f.user_id)?, f))).transpose());
    let made = match found {
        Ok(Some((Some(user), feed))) => {
            state.limiter.clear(&lock);
            text(&conn, &user, &feed)
        }
        Ok(_) => {
            state.limiter.fail(&lock, now);
            // One line per failure, in the shape log watchers match; never
            // the address, which may be a working one with a letter missing.
            tracing::warn!("auth failure kind=feed ip={}", client.ip);
            return (StatusCode::NOT_FOUND, "No such feed: the address is wrong, or it was revoked.").into_response();
        }
        Err(e) => Err(e),
    };
    drop(conn);
    let body = match made {
        Ok(body) => body,
        Err(e) => {
            tracing::error!("calendar feed failed: {e:#}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "Internal error").into_response();
        }
    };
    let etag = vcard::etag(&body);
    let unchanged = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|c| dav::names_etag(c, &etag, false));
    let mut res = if unchanged { StatusCode::NOT_MODIFIED.into_response() } else { body.into_response() };
    let h = res.headers_mut();
    h.insert(header::ETAG, dav::etag_header(&etag));
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/calendar; charset=utf-8"));
    // Only its reader may keep it, and must ask whether it is current.
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    res
}

// ---------------------------------------------------------------- routes

pub fn routes() -> Router<State> {
    Router::new().route("/feeds", get(api_list).post(api_create)).route("/feeds/{id}", delete(api_revoke))
}

async fn api_list(AxState(state): AxState<State>, auth: Auth) -> R {
    ok(json!({ "feeds": list(&state.db.lock(), auth.user.id)? }))
}

async fn api_create(AxState(state): AxState<State>, auth: Auth, Json(body): Json<NewFeed>) -> R {
    let conn = state.db.lock();
    let (id, key) = create(&conn, auth.user.id, &body)?;
    auth.audit(&conn, "feed-created", body.label.trim());
    ok(json!({ "id": id, "path": format!("/feed/{key}.ics") }))
}

async fn api_revoke(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    let feed = list(&conn, auth.user.id)?.into_iter().find(|f| f.id == id).ok_or_else(missing)?;
    conn.execute("DELETE FROM feeds WHERE id = ?1 AND user_id = ?2", params![id, auth.user.id])?;
    auth.audit(&conn, "feed-revoked", &feed.label);
    ok(json!({ "ok": true }))
}
