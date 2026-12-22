//! A small read-only API for dashboards such as Homepage: the account's
//! totals, today's events, what is coming up, birthdays, and whether sync
//! and backups are keeping up.
//!
//! A dashboard reads with a dashboard key, sent as `X-Api-Key: <key>` or
//! `Authorization: Bearer <key>`. Each account makes its own (Settings →
//! Dashboards), sees them once, and Davit keeps only a hash. A key reads
//! these routes, for its own account, and nothing else: it is not a sync
//! password (`/dav/` never accepts it) and not a session (no other `/api/`
//! route does). Someone signed in to the page can read the same routes for
//! their own account, to see what a dashboard would get.

use std::collections::HashMap;

use anyhow::Result;
use axum::extract::{FromRequestParts, Path, Query, State as AxState};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::{delete, get};
use axum::{Json, Router};
use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{ApiError, Auth, R, bad, err, missing, ok};
use crate::guard::Client;
use crate::ical::When;
use crate::{State, about, auth, backup, cal, calapi, db};

/// What every key starts with, so one is easy to recognise (and to find in
/// a file it should not be in).
pub const PREFIX: &str = "davit_";

/// The most items a list answers with.
const MAX_ITEMS: usize = 50;

// ------------------------------------------------------------------ keys

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Key {
    pub id: i64,
    pub label: String,
    /// The zone "today" is counted in, unless a request names another.
    pub timezone: String,
    pub created: i64,
    pub last_used: Option<i64>,
    pub last_ip: String,
    pub last_agent: String,
}

/// Makes a key for an account; returns its id and the only copy of it.
pub fn create(conn: &Connection, user_id: i64, label: &str, timezone: &str) -> Result<(i64, String), ApiError> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 80 {
        return Err(bad("Give the key a name of up to 80 characters, such as the dashboard it is for."));
    }
    let timezone = timezone.trim();
    if timezone.parse::<Tz>().is_err() {
        return Err(bad("That time zone is not one Davit knows."));
    }
    let secret = format!("{PREFIX}{}", auth::new_token());
    conn.execute(
        "INSERT INTO dashboard_keys(user_id, label, token_hash, timezone, created) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![user_id, label, auth::sha256_hex(&secret), timezone, db::now()],
    )?;
    Ok((conn.last_insert_rowid(), secret))
}

pub fn list(conn: &Connection, user_id: i64) -> Result<Vec<Key>> {
    let mut st = conn.prepare(
        "SELECT id, label, timezone, created, last_used, last_ip, last_agent FROM dashboard_keys WHERE user_id = ?1 ORDER BY created",
    )?;
    let rows = st
        .query_map([user_id], |r| {
            Ok(Key {
                id: r.get(0)?,
                label: r.get(1)?,
                timezone: r.get(2)?,
                created: r.get(3)?,
                last_used: r.get(4)?,
                last_ip: r.get(5)?,
                last_agent: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Whether the account had that key to remove.
pub fn revoke(conn: &Connection, user_id: i64, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM dashboard_keys WHERE id = ?1 AND user_id = ?2", params![id, user_id])? > 0)
}

/// The account and zone behind a key, noting when and from where it was
/// used (at most once a minute: dashboards ask every few seconds).
fn use_key(conn: &Connection, secret: &str, client: &Client) -> Result<Option<(i64, String, String)>> {
    let found: Option<(i64, i64, String, String, Option<i64>, String)> = conn
        .query_row(
            "SELECT id, user_id, label, timezone, last_used, last_ip FROM dashboard_keys WHERE token_hash = ?1",
            [auth::sha256_hex(secret)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?;
    let Some((id, user_id, label, timezone, last_used, last_ip)) = found else { return Ok(None) };
    let now = db::now();
    if last_used.is_none_or(|t| now - t >= 60) || last_ip != client.ip {
        conn.execute(
            "UPDATE dashboard_keys SET last_used = ?2, last_ip = ?3, last_agent = ?4 WHERE id = ?1",
            params![id, now, client.ip, client.agent.chars().take(200).collect::<String>()],
        )?;
    }
    Ok(Some((user_id, label, timezone)))
}

/// The key a request carries, if any.
fn presented(headers: &HeaderMap) -> Option<&str> {
    let text = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).map(str::trim);
    text("x-api-key")
        .or_else(|| text(header::AUTHORIZATION.as_str()).and_then(|a| a.strip_prefix("Bearer ")).map(str::trim))
        .filter(|k| !k.is_empty())
}

/// Whoever may read the dashboard routes: a working key, or someone signed
/// in to the page (for their own account).
pub struct Reader {
    pub user: db::User,
    /// The key's zone; `None` for a signed-in browser.
    zone: Option<Tz>,
}

impl Reader {
    /// The zone to count days in: the request's `tz`, else the key's, else UTC.
    fn zone(&self, asked: Option<&str>) -> Tz {
        asked.and_then(|z| z.trim().parse().ok()).or(self.zone).unwrap_or(chrono_tz::UTC)
    }
}

impl FromRequestParts<State> for Reader {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self, ApiError> {
        let Some(secret) = presented(&parts.headers).map(str::to_string) else {
            let signed_in = Auth::from_request_parts(parts, state).await.map_err(|_| {
                err(StatusCode::UNAUTHORIZED, "Send a dashboard key (X-Api-Key header), or sign in.")
            })?;
            return Ok(Self { user: signed_in.user, zone: None });
        };
        let client = parts.extensions.get::<Client>().cloned().ok_or_else(|| err(StatusCode::UNAUTHORIZED, "Please sign in."))?;
        let now = db::now();
        // Wrong keys are counted per address, as wrong passwords are.
        let lock = format!("dash-ip:{}", client.ip);
        if let Err(wait) = state.limiter.check(&lock, now) {
            return Err(err(StatusCode::TOO_MANY_REQUESTS, &format!("Too many wrong keys. Try again in {wait} s.")));
        }
        let conn = state.db.lock();
        if let Some((user_id, _, timezone)) = use_key(&conn, &secret, &client)?
            && let Some(user) = db::user_by_id(&conn, user_id)?
        {
            state.limiter.clear(&lock);
            return Ok(Self { user, zone: timezone.parse().ok() });
        }
        state.limiter.fail(&lock, now);
        // One line per failure, in the shape log watchers match.
        tracing::warn!("auth failure kind=dashboard ip={}", client.ip);
        Err(err(StatusCode::UNAUTHORIZED, "That dashboard key does not work: it was revoked, or its account was removed."))
    }
}

// ---------------------------------------------------------------- routes

pub fn routes() -> Router<State> {
    Router::new()
        .route("/dashboard", get(summary))
        .route("/dashboard/today", get(today))
        .route("/dashboard/upcoming", get(upcoming))
        .route("/dashboard/birthdays", get(birthdays))
        .route("/account/dashboard-keys", get(key_list).post(key_create))
        .route("/account/dashboard-keys/{id}", delete(key_revoke))
}

async fn key_list(AxState(state): AxState<State>, auth: Auth) -> R {
    ok(json!({ "keys": list(&state.db.lock(), auth.user.id)? }))
}

#[derive(Deserialize)]
struct NewKey {
    label: String,
    #[serde(default)]
    timezone: String,
}

async fn key_create(AxState(state): AxState<State>, auth: Auth, Json(body): Json<NewKey>) -> R {
    let conn = state.db.lock();
    let timezone = if body.timezone.trim().is_empty() { "UTC" } else { body.timezone.as_str() };
    let (id, key) = create(&conn, auth.user.id, &body.label, timezone)?;
    auth.audit(&conn, "dashboard-key-created", body.label.trim());
    ok(json!({ "id": id, "key": key }))
}

async fn key_revoke(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    let label = list(&conn, auth.user.id)?.into_iter().find(|k| k.id == id).map(|k| k.label).ok_or_else(missing)?;
    if !revoke(&conn, auth.user.id, id)? {
        return Err(missing());
    }
    auth.audit(&conn, "dashboard-key-revoked", &label);
    ok(json!({ "ok": true }))
}

// ------------------------------------------------------- what is counted

#[derive(Deserialize, Default)]
struct Ask {
    tz: Option<String>,
    /// `12` for a 12-hour clock; 24-hour otherwise.
    clock: Option<u8>,
    /// Shown as the only item when a list would be empty.
    idle: Option<String>,
    days: Option<i64>,
    limit: Option<usize>,
}

impl Ask {
    fn limit(&self) -> usize {
        self.limit.unwrap_or(10).clamp(1, MAX_ITEMS)
    }
    fn days(&self, default: i64, most: i64) -> i64 {
        self.days.unwrap_or(default).clamp(1, most)
    }
    fn twelve(&self) -> bool {
        self.clock == Some(12)
    }
}

/// One occurrence of an event, in the dashboard's zone.
struct Occ {
    title: String,
    calendar: String,
    all_day: bool,
    start: NaiveDateTime,
    /// Exclusive.
    end: NaiveDateTime,
}

fn local_now(home: Tz) -> NaiveDateTime {
    home.from_utc_datetime(&Utc::now().naive_utc()).naive_local()
}

/// The occurrences that overlap `[from, to)` (local days), sorted by start.
fn occurrences(conn: &Connection, user: &db::User, home: Tz, from: NaiveDate, to: NaiveDate) -> Result<Vec<Occ>> {
    let names: HashMap<i64, String> = cal::calendars(conn, user.id)?.into_iter().map(|c| (c.id, c.name)).collect();
    let subs: HashMap<i64, String> = crate::subs::list(conn, user.id)?.into_iter().map(|s| (s.id, s.name)).collect();
    let (start, end) = (When::Date(from).utc(home), When::Date(to).utc(home));
    let mut out: Vec<Occ> = calapi::occurrences_between(conn, user, start, end, home)?
        .iter()
        .filter(|o| o["status"] != "cancelled")
        .filter_map(|o| {
            let all_day = o["allDay"].as_bool().unwrap_or(false);
            let (s, e) = (o["start"].as_str()?, o["end"].as_str()?);
            let (start, end) = if all_day {
                let first = NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
                let last = NaiveDate::parse_from_str(e, "%Y-%m-%d").ok()?;
                (first.and_time(NaiveTime::MIN), (last + Duration::days(1)).and_time(NaiveTime::MIN))
            } else {
                (NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()?, NaiveDateTime::parse_from_str(e, "%Y-%m-%dT%H:%M").ok()?)
            };
            let calendar = o["calId"].as_i64().and_then(|id| names.get(&id)).or_else(|| o["subId"].as_i64().and_then(|id| subs.get(&id)));
            Some(Occ { title: title(o["title"].as_str().unwrap_or("")), calendar: calendar.cloned().unwrap_or_default(), all_day, start, end })
        })
        .collect();
    out.sort_by_key(|o| (o.start, !o.all_day));
    Ok(out)
}

fn title(t: &str) -> String {
    let t = t.trim();
    if t.is_empty() { "(no title)".into() } else { t.into() }
}

fn clock(t: NaiveDateTime, twelve: bool) -> String {
    if twelve { t.format("%-I:%M %p").to_string() } else { t.format("%H:%M").to_string() }
}

/// "in 25 min", "in 3 h", "in 2 days".
fn until(now: NaiveDateTime, then: NaiveDateTime) -> String {
    let mins = (then - now).num_minutes().max(0);
    if mins < 1 {
        "now".into()
    } else if mins < 60 {
        format!("in {mins} min")
    } else if mins < 48 * 60 {
        format!("in {} h", (mins + 30) / 60)
    } else {
        format!("in {} days", (mins + 12 * 60) / (24 * 60))
    }
}

/// "5 min ago", "3 h ago", "2 days ago".
fn ago(seconds: i64) -> String {
    let mins = seconds.max(0) / 60;
    if mins < 1 {
        "just now".into()
    } else if mins < 60 {
        format!("{mins} min ago")
    } else if mins < 48 * 60 {
        format!("{} h ago", mins / 60)
    } else {
        format!("{} days ago", mins / (24 * 60))
    }
}

/// "Today", "Tomorrow", "Fri", or "Fri 2 Jan" beyond a week.
fn day_name(today: NaiveDate, d: NaiveDate) -> String {
    match (d - today).num_days() {
        0 => "Today".into(),
        1 => "Tomorrow".into(),
        2..=6 => d.format("%a").to_string(),
        _ => d.format("%a %-d %b").to_string(),
    }
}

/// What an occurrence says beside its title in a list of today's.
fn today_label(o: &Occ, now: NaiveDateTime, twelve: bool) -> String {
    if o.all_day {
        "All day".into()
    } else if o.start <= now {
        format!("Now · until {}", clock(o.end, twelve))
    } else {
        format!("{} · {}", clock(o.start, twelve), until(now, o.start))
    }
}

fn item(o: &Occ, label: &str) -> Value {
    json!({
        "title": o.title,
        "calendar": o.calendar,
        "all_day": o.all_day,
        "start": o.start.format("%Y-%m-%dT%H:%M").to_string(),
        "end": o.end.format("%Y-%m-%dT%H:%M").to_string(),
        "label": label,
        "line": format!("{} · {}", label, o.title),
    })
}

fn idle(ask: &Ask, items: &mut Vec<Value>) {
    if items.is_empty()
        && let Some(text) = ask.idle.as_deref().map(str::trim).filter(|t| !t.is_empty())
    {
        items.push(json!({ "title": text, "label": "", "line": text }));
    }
}

/// The account's birthdays and anniversaries in the next `days` days.
fn dates_ahead(conn: &Connection, user: &db::User, today: NaiveDate, days: i64) -> Result<Vec<Value>> {
    calapi::contact_dates(conn, user, today, today + Duration::days(days))
}

/// The newest backup's time, if there is one.
fn last_backup(dir: &std::path::Path) -> Result<Option<i64>> {
    Ok(backup::list(dir)?.iter().map(|b| b.created).max())
}

async fn summary(AxState(state): AxState<State>, reader: Reader, Query(ask): Query<Ask>) -> R {
    let home = reader.zone(ask.tz.as_deref());
    let now = local_now(home);
    let today = now.date();
    let user = &reader.user;
    let stamp = db::now();

    // Read under the lock; the counting that takes a moment is done after.
    let (books, summaries, trash, calendars, subscriptions, week, dates, sync, mail) = {
        let conn = state.db.lock();
        let books = db::books(&conn, user.id)?;
        let mut summaries = Vec::new();
        let mut trash = 0;
        for b in &books {
            summaries.push(db::summaries(&conn, b.id)?);
            trash += db::trash(&conn, b.id)?.len();
        }
        let calendars = cal::calendars(&conn, user.id)?.len();
        let subscriptions = crate::subs::list(&conn, user.id)?.len();
        let week = occurrences(&conn, user, home, today, today + Duration::days(7))?;
        let dates = dates_ahead(&conn, user, today, 7)?;
        let sync = db::app_passwords(&conn, user.id)?;
        let mail = crate::mail::settings(&conn, user.id)?;
        (books, summaries, trash, calendars, subscriptions, week, dates, sync, mail)
    };
    let contacts: usize = summaries.iter().map(Vec::len).sum();
    let starred: usize = summaries.iter().flatten().filter(|c| c.starred).count();
    let duplicates: usize = summaries.iter().map(|s| crate::api::duplicate_sets(s).len()).sum();
    let tomorrow = (today + Duration::days(1)).and_time(NaiveTime::MIN);
    let today_start = today.and_time(NaiveTime::MIN);
    let todays: Vec<&Occ> = week.iter().filter(|o| o.start < tomorrow && o.end > today_start).collect();
    let next = week.iter().find(|o| o.start > now && !o.all_day);
    let next_date = dates.first();

    let mut warn = Vec::new();
    let mut badly = Vec::new();
    let last_sync = sync.iter().filter_map(|p| p.last_used).max();
    if let Some(t) = last_sync
        && stamp - t > 86400
    {
        warn.push(format!("no sync for {}", ago(stamp - t).trim_end_matches(" ago")));
    }
    let mail_state = match &mail {
        None => "off",
        Some(m) if !m.check_error.is_empty() => {
            warn.push("invitation mail check failing".into());
            "failing"
        }
        Some(_) => "ok",
    };
    // The server's own state is for the administrator only.
    let (backup_at, unassessed) = if user.is_admin {
        let at = last_backup(&state.cfg.backup_dir())?;
        let every = state.cfg.backup_every_hours;
        if every > 0 {
            match at {
                None => warn.push("no backup yet".into()),
                Some(t) if stamp - t > 7 * 86400 => badly.push(format!("last backup {}", ago(stamp - t))),
                Some(t) if stamp - t > 2 * every * 3600 + 3600 => warn.push(format!("last backup {}", ago(stamp - t))),
                Some(_) => {}
            }
        }
        let open = about::advisories()["list"].as_array().map_or(0, |l| l.iter().filter(|a| a["note"].is_null()).count());
        if open > 0 {
            warn.push(format!("{open} security advisor{} not assessed", if open == 1 { "y" } else { "ies" }));
        }
        (at, Some(open))
    } else {
        (None, None)
    };
    let status = if !badly.is_empty() {
        format!("bad: {}", badly.into_iter().chain(warn).collect::<Vec<_>>().join(", "))
    } else if !warn.is_empty() {
        format!("warn: {}", warn.join(", "))
    } else {
        "ok".into()
    };

    ok(json!({
        "status": status,
        "contacts": contacts,
        "books": books.len(),
        "starred": starred,
        "duplicates": duplicates,
        "trash": trash,
        "calendars": calendars,
        "subscriptions": subscriptions,
        "events_today": todays.len(),
        "events_left_today": todays.iter().filter(|o| o.end > now).count(),
        "events_week": week.iter().filter(|o| o.start >= today_start).count(),
        "next": next.map(|o| format!("{} {} · {}", day_name(today, o.start.date()), clock(o.start, ask.twelve()), o.title)),
        "next_in": next.map(|o| until(now, o.start)),
        "birthdays_week": dates.iter().filter(|d| d["kind"] == "birthday").count(),
        "next_birthday": next_date.map(|d| date_line(today, d)),
        "sync_clients": sync.len(),
        "last_sync": last_sync,
        "last_sync_ago": last_sync.map(|t| ago(stamp - t)),
        "mail": mail_state,
        "last_backup": backup_at,
        "last_backup_ago": backup_at.map(|t| ago(stamp - t)),
        "advisories_unassessed": unassessed,
        "timezone": home.name(),
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// "Ada Lovelace turns 36 · Fri".
fn date_line(today: NaiveDate, d: &Value) -> String {
    let name = d["name"].as_str().unwrap_or("");
    let when = d["date"].as_str().and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok()).map(|day| day_name(today, day)).unwrap_or_default();
    let what = match (d["kind"].as_str(), d["years"].as_i64()) {
        (Some("birthday"), Some(n)) => format!("{name} turns {n}"),
        (Some("birthday"), None) => format!("{name}'s birthday"),
        (_, Some(n)) => format!("{name}: {n} years"),
        _ => format!("{name}: anniversary"),
    };
    format!("{what} · {when}")
}

/// Today's events that have not ended yet, all-day ones first.
async fn today(AxState(state): AxState<State>, reader: Reader, Query(ask): Query<Ask>) -> R {
    let home = reader.zone(ask.tz.as_deref());
    let now = local_now(home);
    let day = now.date();
    let list = occurrences(&state.db.lock(), &reader.user, home, day, day + Duration::days(1))?;
    let mut items: Vec<Value> = list.iter().filter(|o| o.end > now).take(ask.limit()).map(|o| item(o, &today_label(o, now, ask.twelve()))).collect();
    idle(&ask, &mut items);
    ok(json!({ "count": list.iter().filter(|o| o.end > now).count(), "items": items }))
}

/// Events starting from now on, over `days` days (7 unless asked; up to 60).
async fn upcoming(AxState(state): AxState<State>, reader: Reader, Query(ask): Query<Ask>) -> R {
    let home = reader.zone(ask.tz.as_deref());
    let now = local_now(home);
    let today = now.date();
    let days = ask.days(7, 60);
    let list = occurrences(&state.db.lock(), &reader.user, home, today, today + Duration::days(days))?;
    let ahead: Vec<&Occ> = list.iter().filter(|o| o.end > now).collect();
    let mut items: Vec<Value> = ahead
        .iter()
        .take(ask.limit())
        .map(|o| {
            let day = day_name(today, o.start.date().max(today));
            let label = if o.all_day { day } else { format!("{day} {}", clock(o.start, ask.twelve())) };
            item(o, &label)
        })
        .collect();
    idle(&ask, &mut items);
    ok(json!({ "count": ahead.len(), "items": items }))
}

/// Birthdays and anniversaries over `days` days (30 unless asked; up to 366).
async fn birthdays(AxState(state): AxState<State>, reader: Reader, Query(ask): Query<Ask>) -> R {
    let home = reader.zone(ask.tz.as_deref());
    let today = local_now(home).date();
    let days = ask.days(30, 366);
    let dates = dates_ahead(&state.db.lock(), &reader.user, today, days)?;
    let mut items: Vec<Value> = dates
        .iter()
        .take(ask.limit())
        .map(|d| {
            let day = d["date"].as_str().and_then(|t| NaiveDate::parse_from_str(t, "%Y-%m-%d").ok()).unwrap_or(today);
            json!({
                "name": d["name"],
                "kind": d["kind"],
                "date": d["date"],
                "years": d["years"],
                "label": day_name(today, day),
                "in_days": (day - today).num_days(),
                "line": date_line(today, d),
            })
        })
        .collect();
    idle(&ask, &mut items);
    ok(json!({ "count": dates.len(), "items": items }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap()
    }

    #[test]
    fn times_read_as_a_person_says_them() {
        let now = at("2026-03-09T09:00");
        assert_eq!(until(now, at("2026-03-09T09:25")), "in 25 min");
        assert_eq!(until(now, at("2026-03-09T12:10")), "in 3 h");
        assert_eq!(until(now, at("2026-03-12T09:00")), "in 3 days");
        assert_eq!(until(now, at("2026-03-09T08:00")), "now");
        assert_eq!((ago(30), ago(300), ago(7200), ago(3 * 86400)), ("just now".into(), "5 min ago".into(), "2 h ago".into(), "3 days ago".into()));
        assert_eq!((clock(at("2026-03-09T14:05"), false), clock(at("2026-03-09T14:05"), true)), ("14:05".into(), "2:05 PM".into()));
        let today = now.date();
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert_eq!(day_name(today, today), "Today");
        assert_eq!(day_name(today, d("2026-03-10")), "Tomorrow");
        assert_eq!(day_name(today, d("2026-03-13")), "Fri");
        assert_eq!(day_name(today, d("2026-03-20")), "Fri 20 Mar");
    }

    #[test]
    fn a_birthday_line_says_who_and_when() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let b = json!({ "kind": "birthday", "name": "Ada Lovelace", "date": "2026-12-10", "years": 211 });
        assert_eq!(date_line(today, &b), "Ada Lovelace turns 211 · Thu");
        let no_year = json!({ "kind": "birthday", "name": "Bob", "date": "2026-12-08", "years": null });
        assert_eq!(date_line(today, &no_year), "Bob's birthday · Today");
    }

    #[test]
    fn a_key_is_found_by_its_secret_and_stops_working_when_revoked() {
        let conn = db::open_memory();
        let ada = db::create_user(&conn, "ada", "hash", false).unwrap();
        let bob = db::create_user(&conn, "bob", "hash", false).unwrap();
        let Ok((id, secret)) = create(&conn, ada, "Homepage", "Europe/Paris") else { panic!("the key was not made") };
        assert!(secret.starts_with(PREFIX));
        let stored: String = conn.query_row("SELECT token_hash FROM dashboard_keys", [], |r| r.get(0)).unwrap();
        assert_ne!(stored, secret, "only a hash is kept");
        let client = Client { ip: "192.0.2.1".into(), agent: "test".into(), https: false };
        let (user, label, zone) = use_key(&conn, &secret, &client).unwrap().unwrap();
        assert_eq!((user, label.as_str(), zone.as_str()), (ada, "Homepage", "Europe/Paris"));
        assert_eq!(list(&conn, ada).unwrap()[0].last_ip, "192.0.2.1");
        assert!(!revoke(&conn, bob, id).unwrap(), "another account cannot revoke it");
        assert!(revoke(&conn, ada, id).unwrap());
        assert!(use_key(&conn, &secret, &client).unwrap().is_none());
        assert!(create(&conn, ada, " ", "UTC").is_err());
        assert!(create(&conn, ada, "x", "Mars/Olympus").is_err());
    }
}
