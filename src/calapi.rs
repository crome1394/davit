//! The web calendar's side of `/api/`: calendars, the events of a period,
//! editing (including one or following occurrences of a series), the
//! trash, and import and export of `.ics` files.
//!
//! The rules of `api.rs` hold: every handler takes `Auth` and reaches
//! calendars and events only through `calendar_of` / `event_of`, which
//! scope them to the signed-in account; saves carry the `ETag` they loaded.
//!
//! Times travel as clock readings (`2026-03-14T09:30`, or a date for a
//! whole day) in the zone the browser names with `tz`, so the page never
//! does time-zone arithmetic of its own.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, Query, State as AxState};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, Auth, R, bad, missing, ok};
use crate::ical::{Component, When};
use crate::vcard::Prop;
use crate::{State, cal, contact, db, event, ical, vcard};

pub fn routes() -> Router<State> {
    Router::new()
        .route("/calendars", get(list_calendars).post(create_calendar))
        .route("/calendars/{c}", axum::routing::put(update_calendar).delete(delete_calendar))
        .route("/calendars/{c}/events", post(create_event))
        .route("/calendars/{c}/trash", get(trash))
        .route("/calendars/{c}/trash/restore", post(restore_trash))
        .route("/calendars/{c}/trash/purge", post(purge_trash))
        .route("/calendars/{c}/import", post(import))
        .route("/calendars/{c}/export", get(export))
        .route("/events", get(events))
        .route("/events/{id}", get(get_event).put(update_event))
        .route("/events/{id}/delete", post(delete_event))
        .route("/events/{id}/reply", post(reply))
}

/// The browser's zone; UTC when it names none Davit knows.
pub(crate) fn zone(name: Option<&str>) -> Tz {
    name.and_then(|n| n.trim().parse().ok()).unwrap_or(chrono_tz::UTC)
}

fn calendar_of(conn: &Connection, auth: &Auth, id: i64) -> Result<cal::Calendar, ApiError> {
    cal::calendar(conn, auth.user.id, id)?.ok_or_else(missing)
}

fn event_of(conn: &Connection, auth: &Auth, id: i64) -> Result<cal::Event, ApiError> {
    cal::event(conn, auth.user.id, id)?.ok_or_else(missing)
}

fn changed_elsewhere() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        json!({ "error": "This event was changed somewhere else while you were editing. Reload it to see the current version.", "conflict": true }),
    )
}

fn parse_stored(e: &cal::Event) -> Result<Component, ApiError> {
    Ok(ical::parse(&e.ical).map_err(|x| anyhow::anyhow!("stored event {} is unreadable: {}", e.id, x.0))?)
}

fn put_err(e: cal::PutError) -> ApiError {
    match e {
        cal::PutError::Other(e) => e.into(),
        other => bad(&other.to_string()),
    }
}

// ------------------------------------------------------------ calendars

fn calendars_json(conn: &Connection, user: &db::User) -> anyhow::Result<Value> {
    let mut out = Vec::new();
    for c in cal::calendars(conn, user.id)? {
        out.push(json!({
            "id": c.id,
            "slug": c.slug,
            "name": c.name,
            "description": c.description,
            "color": c.color,
            "events": cal::event_count(conn, c.id)?,
            "trash": cal::trash_count(conn, c.id)?,
            "syncPath": format!("/dav/calendars/{}/{}/", user.username, c.slug),
        }));
    }
    Ok(Value::Array(out))
}

async fn list_calendars(AxState(state): AxState<State>, auth: Auth) -> R {
    ok(json!({ "calendars": calendars_json(&state.db.lock(), &auth.user)? }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CalendarBody {
    name: Option<String>,
    color: Option<String>,
    description: Option<String>,
}

fn clean_name(name: &str) -> Result<String, ApiError> {
    let name: String = name.trim().chars().take(80).collect();
    if name.is_empty() { Err(bad("Give the calendar a name.")) } else { Ok(name) }
}

fn clean_color(color: Option<&str>) -> Result<Option<String>, ApiError> {
    match color.map(str::trim) {
        None => Ok(None),
        Some(c) if c.is_empty() || cal::valid_color(c) => Ok(Some(c.to_string())),
        Some(_) => Err(bad("Choose a colour from the list.")),
    }
}

async fn create_calendar(AxState(state): AxState<State>, auth: Auth, Json(body): Json<CalendarBody>) -> R {
    let name = clean_name(body.name.as_deref().unwrap_or(""))?;
    let color = clean_color(body.color.as_deref())?.unwrap_or_default();
    let conn = state.db.lock();
    let base = db::slugify(&name);
    let mut slug = base.clone();
    let mut n = 2;
    while cal::calendar_by_slug(&conn, auth.user.id, &slug)?.is_some() {
        slug = format!("{base}-{n}");
        n += 1;
    }
    let created = cal::create_calendar(&conn, auth.user.id, &slug, &name, body.description.as_deref().unwrap_or("").trim(), &color)?;
    auth.audit(&conn, "calendar-created", &name);
    ok(json!({ "id": created.id, "calendars": calendars_json(&conn, &auth.user)? }))
}

async fn update_calendar(AxState(state): AxState<State>, auth: Auth, Path(c): Path<i64>, Json(body): Json<CalendarBody>) -> R {
    let name = body.name.as_deref().map(clean_name).transpose()?;
    let color = clean_color(body.color.as_deref())?;
    let description = body.description.as_deref().map(str::trim);
    let conn = state.db.lock();
    let calendar = calendar_of(&conn, &auth, c)?;
    cal::update_calendar(&conn, calendar.id, &cal::CalendarChange { name: name.as_deref(), description, color: color.as_deref(), timezone: None })?;
    ok(json!({ "calendars": calendars_json(&conn, &auth.user)? }))
}

async fn delete_calendar(AxState(state): AxState<State>, auth: Auth, Path(c): Path<i64>) -> R {
    let conn = state.db.lock();
    let calendar = calendar_of(&conn, &auth, c)?;
    if cal::calendars(&conn, auth.user.id)?.len() <= 1 {
        return Err(bad("This is your only calendar."));
    }
    if cal::event_count(&conn, calendar.id)? > 0 {
        return Err(bad("Move or delete this calendar's events first."));
    }
    if !cal::delete_calendar(&conn, calendar.id)? {
        return Err(bad("This calendar's trash still holds events. Restore them or empty its trash first; deleting the calendar would remove them for good."));
    }
    auth.audit(&conn, "calendar-deleted", &calendar.name);
    ok(json!({ "calendars": calendars_json(&conn, &auth.user)? }))
}

// ---------------------------------------------------------------- events

#[derive(Deserialize)]
struct Period {
    /// First day, `YYYY-MM-DD`.
    from: String,
    /// The day after the last, `YYYY-MM-DD`.
    to: String,
    tz: Option<String>,
}

/// The longest period one request may cover.
const MAX_DAYS: i64 = 400;

fn day(text: &str, what: &str) -> Result<NaiveDate, ApiError> {
    NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").map_err(|_| bad(&format!("The {what} day is not a date.")))
}

fn is_main(c: &Component) -> bool {
    c.name == "VEVENT" && c.get("RECURRENCE-ID").is_none()
}

fn repeats(calendar: &Component) -> bool {
    calendar.children.iter().any(|c| is_main(c) && (c.get("RRULE").is_some() || c.get("RDATE").is_some()))
}

/// The addresses invitations to this account are sent to: its mail
/// settings' address, and those of the contact marked as its own.
pub(crate) fn my_addresses(conn: &Connection, user: &db::User) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    if let Some(s) = crate::mail::settings(conn, user.id)? {
        out.push(s.address.to_ascii_lowercase());
    }
    if let Some((id, ..)) = db::me_card(conn, user)?
        && let Some(card) = db::card(conn, user.id, id)?
        && let Ok(parsed) = vcard::parse_one(&card.vcard)
    {
        out.extend(contact::view(&parsed).emails.iter().map(|e| e.value.trim().to_ascii_lowercase()).filter(|e| !e.is_empty()));
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Birthdays and anniversaries from the account's contacts that fall in
/// `[from, to)`. A 29 February comes on the 28th in other years.
pub(crate) fn contact_dates(conn: &Connection, user: &db::User, from: NaiveDate, to: NaiveDate) -> anyhow::Result<Vec<Value>> {
    let mut out = Vec::new();
    for book in db::books(conn, user.id)? {
        for card in db::cards(conn, book.id)? {
            if card.is_group || !card.vcard.contains("BDAY") && !card.vcard.to_ascii_uppercase().contains("ANNIVERSARY") && !card.vcard.contains("X-ABDATE") {
                continue;
            }
            let Ok(parsed) = vcard::parse_one(&card.vcard) else { continue };
            let view = contact::view(&parsed);
            for item in view.dates.iter().filter(|d| matches!(d.r#type.as_str(), "birthday" | "anniversary")) {
                let v = item.value.trim();
                let (year, rest) = match v.strip_prefix("--") {
                    Some(md) => (None, md.to_string()),
                    None => (v.get(..4).and_then(|y| y.parse::<i32>().ok()), v.get(5..).unwrap_or("").to_string()),
                };
                let mut md = rest.split('-');
                let (Some(Ok(m)), Some(Ok(d))) = (md.next().map(str::parse::<u32>), md.next().map(str::parse::<u32>)) else { continue };
                for y in from.year()..=to.year() {
                    let Some(date) = NaiveDate::from_ymd_opt(y, m, d).or_else(|| (m == 2 && d == 29).then(|| NaiveDate::from_ymd_opt(y, 2, 28)).flatten()) else {
                        continue;
                    };
                    if date < from || date >= to {
                        continue;
                    }
                    out.push(json!({
                        "kind": item.r#type,
                        "contactId": card.id,
                        "name": card.name,
                        "date": date.format("%Y-%m-%d").to_string(),
                        "years": year.map(|b| y - b).filter(|n| *n > 0 && *n < 150),
                    }));
                }
            }
        }
    }
    out.sort_by(|a, b| a["date"].as_str().cmp(&b["date"].as_str()));
    Ok(out)
}

fn local_day(at: DateTime<Utc>, home: Tz) -> String {
    home.from_utc_datetime(&at.naive_utc()).format("%Y-%m-%d").to_string()
}

/// Every occurrence in `[start, end)` of the account's events, its own
/// calendars' and those it subscribes to, in the order they are stored.
pub(crate) fn occurrences_between(conn: &Connection, user: &db::User, start: DateTime<Utc>, end: DateTime<Utc>, home: Tz) -> anyhow::Result<Vec<Value>> {
    let mine = my_addresses(conn, user)?;
    let mut out = Vec::new();
    for c in cal::calendars(conn, user.id)? {
        for stored in cal::events_between(conn, c.id, Some((start.timestamp(), end.timestamp())))? {
            let Ok(parsed) = ical::parse(&stored.ical) else { continue };
            let series = repeats(&parsed);
            for o in ical::occurrences(&parsed, start, end, home) {
                let comp = &parsed.children[o.component];
                let (first, last) = if o.all_day {
                    (local_day(o.start, home), local_day(o.end - Duration::seconds(1), home).max(local_day(o.start, home)))
                } else {
                    (event::local(o.start, home), event::local(o.end, home))
                };
                out.push(json!({
                    "id": stored.id,
                    "calId": c.id,
                    "at": o.recurrence.filter(|_| series).map(stamp),
                    "title": event::plain(comp, "SUMMARY"),
                    "location": event::plain(comp, "LOCATION"),
                    "allDay": o.all_day,
                    "start": first,
                    "end": last,
                    "repeats": series,
                    "status": event::plain(comp, "STATUS").to_ascii_lowercase(),
                    "busy": !event::plain(comp, "TRANSP").eq_ignore_ascii_case("TRANSPARENT"),
                    "color": event::plain(comp, "COLOR"),
                    "rsvp": event::my_status(comp, &mine),
                    "reminders": event::reminders(comp),
                }));
            }
        }
    }
    // Calendars subscribed to by web address: read-only, so marked as such.
    for s in crate::subs::list(conn, user.id)? {
        for stored in crate::subs::events_between(conn, s.id, start.timestamp(), end.timestamp())? {
            let Ok(parsed) = ical::parse(&stored.ical) else { continue };
            let series = repeats(&parsed);
            for o in ical::occurrences(&parsed, start, end, home) {
                let comp = &parsed.children[o.component];
                let (first, last) = if o.all_day {
                    (local_day(o.start, home), local_day(o.end - Duration::seconds(1), home).max(local_day(o.start, home)))
                } else {
                    (event::local(o.start, home), event::local(o.end, home))
                };
                out.push(json!({
                    "id": stored.event_id,
                    "subId": s.id,
                    "at": o.recurrence.filter(|_| series).map(stamp),
                    "title": event::plain(comp, "SUMMARY"),
                    "location": event::plain(comp, "LOCATION"),
                    "allDay": o.all_day,
                    "start": first,
                    "end": last,
                    "repeats": series,
                    "status": event::plain(comp, "STATUS").to_ascii_lowercase(),
                    "busy": !event::plain(comp, "TRANSP").eq_ignore_ascii_case("TRANSPARENT"),
                    "color": "",
                    "rsvp": null,
                    "reminders": [],
                }));
            }
        }
    }
    Ok(out)
}

/// The events of every calendar of the account in a period, one entry per
/// occurrence, plus birthdays and anniversaries from the contacts.
async fn events(AxState(state): AxState<State>, auth: Auth, Query(q): Query<Period>) -> R {
    let home = zone(q.tz.as_deref());
    let (from, to) = (day(&q.from, "first")?, day(&q.to, "last")?);
    if to <= from || (to - from).num_days() > MAX_DAYS {
        return Err(bad("Ask for a period of up to 400 days."));
    }
    let (start, end) = (When::Date(from).utc(home), When::Date(to).utc(home));
    let conn = state.db.lock();
    let out = occurrences_between(&conn, &auth.user, start, end, home)?;
    let dates = contact_dates(&conn, &auth.user, from, to)?;
    ok(json!({ "events": out, "dates": dates }))
}

#[derive(Deserialize)]
struct At {
    at: Option<String>,
    tz: Option<String>,
}

/// An occurrence's moment as it travels: `2026-03-09T15:00:00Z` (no `+`,
/// which a query string would turn into a space).
fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn moment(at: Option<&str>) -> Result<Option<DateTime<Utc>>, ApiError> {
    at.filter(|a| !a.trim().is_empty())
        .map(|a| DateTime::parse_from_rfc3339(&a.trim().replace(' ', "+")).map(|t| t.with_timezone(&Utc)).map_err(|_| bad("That occurrence is not a time.")))
        .transpose()
}

async fn get_event(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Query(q): Query<At>) -> R {
    let home = zone(q.tz.as_deref());
    let at = moment(q.at.as_deref())?;
    let conn = state.db.lock();
    let stored = event_of(&conn, &auth, id)?;
    let parsed = parse_stored(&stored)?;
    let series = repeats(&parsed);
    let view = event::view_at(&parsed, home, at.filter(|_| series)).ok_or_else(|| bad("That event cannot be read."))?;
    ok(json!({ "id": stored.id, "calId": stored.cal_id, "etag": stored.etag, "at": at.map(stamp), "repeats": series, "event": view }))
}

#[derive(Deserialize)]
struct NewEvent {
    tz: Option<String>,
    event: event::View,
    /// Email the guests.
    #[serde(default)]
    notify: bool,
}

// ------------------------------------------------------------ invitations

/// Messages to send once the database work is done, through the account's
/// mail server.
struct Outbox {
    settings: crate::mail::Settings,
    secret: String,
    mails: Vec<crate::mail::Mail>,
}

/// Makes the account the organiser of an event that has guests (with its
/// mail address, or its own contact's) and returns that address.
fn organize(conn: &Connection, user: &db::User, object: &mut Component) -> anyhow::Result<Option<String>> {
    let s = crate::mail::settings(conn, user.id)?;
    let email = match &s {
        Some(s) => Some(s.address.clone()),
        None => my_addresses(conn, user)?.into_iter().next(),
    };
    if let Some(email) = &email {
        let name = s.as_ref().map(|s| s.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| user.display_name.clone());
        crate::itip::organize(object, &name, email);
    }
    Ok(email)
}

/// Invitations for an event this account organises, as Google Calendar
/// sends them: an invitation to each new guest, a cancellation to each one
/// taken off, and an update to the others only when the event itself
/// changed (`changed`). Anyone may be a guest, the account's other
/// addresses included; only the organiser is not mailed.
fn invitations(conn: &Connection, data: &std::path::Path, user: &db::User, before: &[(String, String)], object: &Component, home: Tz, changed: bool) -> anyhow::Result<Option<Outbox>> {
    let Some((settings, secret)) = crate::mail::ready(conn, data, user.id)? else { return Ok(None) };
    let mine = my_addresses(conn, user)?;
    if !crate::itip::organizer(object).is_some_and(|o| mine.contains(&o)) {
        return Ok(None);
    }
    let organizer = crate::itip::organizer(object);
    let now: Vec<(String, String)> = crate::itip::guests(object);
    let mut mails = Vec::new();
    let calendar = crate::itip::request(object);
    for (email, name) in &now {
        let known = before.iter().any(|(e, _)| e == email);
        if known && !changed {
            continue;
        }
        let kind = if known { "update" } else { "invite" };
        let (subject, text) = crate::itip::describe(object, kind, home);
        mails.push(crate::mail::Mail { to: email.clone(), to_name: name.clone(), subject, text, method: "REQUEST".into(), calendar: calendar.clone() });
    }
    let gone: Vec<&(String, String)> = before.iter().filter(|(e, _)| !now.iter().any(|(n, _)| n == e) && Some(e) != organizer.as_ref()).collect();
    if !gone.is_empty() {
        let calendar = crate::itip::cancel(object, None);
        let (subject, text) = crate::itip::describe(object, "cancel", home);
        for (email, name) in gone {
            mails.push(crate::mail::Mail { to: email.clone(), to_name: name.clone(), subject: subject.clone(), text: text.clone(), method: "CANCEL".into(), calendar: calendar.clone() });
        }
    }
    Ok((!mails.is_empty()).then_some(Outbox { settings, secret, mails }))
}

/// Cancellations for everyone invited to an event (or one occurrence).
fn cancellations(conn: &Connection, data: &std::path::Path, user: &db::User, object: &Component, at: Option<Prop>, home: Tz) -> anyhow::Result<Option<Outbox>> {
    let Some((settings, secret)) = crate::mail::ready(conn, data, user.id)? else { return Ok(None) };
    let mine = my_addresses(conn, user)?;
    if !crate::itip::organizer(object).is_some_and(|o| mine.contains(&o)) {
        return Ok(None);
    }
    let calendar = crate::itip::cancel(object, at);
    let (subject, text) = crate::itip::describe(object, "cancel", home);
    let mails: Vec<_> = crate::itip::guests(object)
        .into_iter()
        .map(|(to, to_name)| crate::mail::Mail { to, to_name, subject: subject.clone(), text: text.clone(), method: "CANCEL".into(), calendar: calendar.clone() })
        .collect();
    Ok((!mails.is_empty()).then_some(Outbox { settings, secret, mails }))
}

/// Sends what is in the outbox, with no lock held, and says how it went.
async fn deliver(outbox: Option<Outbox>) -> Value {
    let Some(o) = outbox else { return Value::Null };
    let results = tokio::task::spawn_blocking(move || crate::mail::send(&o.settings, &o.secret, &o.mails)).await.unwrap_or_default();
    let failed: Vec<Value> = results.iter().filter_map(|(to, r)| r.as_ref().err().map(|e| json!({ "to": to, "error": e }))).collect();
    json!({ "sent": results.len() - failed.len(), "failed": failed })
}

async fn create_event(AxState(state): AxState<State>, auth: Auth, Path(c): Path<i64>, Json(body): Json<NewEvent>) -> R {
    let home = zone(body.tz.as_deref());
    let mut object = event::create(&body.event, home).map_err(|e| bad(&e))?;
    let uid = object.children[0].text("UID");
    let (put, outbox) = {
        let conn = state.db.lock();
        let calendar = calendar_of(&conn, &auth, c)?;
        organize(&conn, &auth.user, &mut object)?;
        let href = cal::href_for(&conn, calendar.id, &uid)?;
        let put = cal::put_event(&conn, calendar.id, &href, &object.to_text(), "web").map_err(put_err)?;
        let outbox = if body.notify { invitations(&conn, &state.cfg.data, &auth.user, &[], &object, home, true).map_err(|e| crate::mail::as_api(&e))? } else { None };
        (put, outbox)
    };
    let mailed = deliver(outbox).await;
    ok(json!({ "id": put.id, "etag": put.etag, "mailed": mailed }))
}

#[derive(Deserialize)]
struct Change {
    #[serde(default)]
    etag: String,
    tz: Option<String>,
    /// `all` (the default), `one` or `following`, for a repeating event.
    #[serde(default)]
    scope: String,
    at: Option<String>,
    #[serde(rename = "calId")]
    cal_id: Option<i64>,
    event: Option<event::View>,
    /// Email the guests.
    #[serde(default)]
    notify: bool,
}

fn clock(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M")
        .ok()
        .or_else(|| NaiveDate::parse_from_str(text.get(..10)?, "%Y-%m-%d").ok().map(|d| d.and_time(chrono::NaiveTime::MIN)))
}

/// A form filled in from one occurrence, applied to the whole series: the
/// series keeps its own first date and moves by as much as the occurrence
/// was moved.
fn rebase(series: &event::View, shown: &event::View, new: &event::View) -> event::View {
    let mut out = new.clone();
    let (Some(s), Some(o), Some(ns), Some(ne)) = (clock(&series.start), clock(&shown.start), clock(&new.start), clock(&new.end)) else { return out };
    let begins = s + (ns - o);
    let ends = begins + (ne - ns);
    let fmt = if new.all_day { "%Y-%m-%d" } else { "%Y-%m-%dT%H:%M" };
    out.start = begins.format(fmt).to_string();
    out.end = ends.format(fmt).to_string();
    out
}

async fn update_event(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<Change>) -> R {
    let home = zone(body.tz.as_deref());
    let at = moment(body.at.as_deref())?;
    let (out, outbox) = {
        let conn = state.db.lock();
        let stored = event_of(&conn, &auth, id)?;
        if !body.etag.is_empty() && body.etag != stored.etag {
            return Err(changed_elsewhere());
        }
        let target = match body.cal_id {
            Some(c) if c != stored.cal_id => Some(calendar_of(&conn, &auth, c)?),
            _ => None,
        };
        let mut parsed = parse_stored(&stored)?;
        let original = parsed.clone();
        let before = crate::itip::guests(&parsed);
        let series = repeats(&parsed);
        let scope = if series && at.is_some() { body.scope.as_str() } else { "all" };
        if target.is_some() && scope != "all" {
            return Err(bad("Only the whole series can move to another calendar."));
        }
        let mut split_off: Option<Component> = None;
        let result = db::atomic(&conn, || -> Result<(i64, String), ApiError> {
            let mut id_out = stored.id;
            if let Some(form) = &body.event {
                match (scope, at) {
                    ("one", Some(due)) => event::edit_one(&mut parsed, home, due, form).map_err(|e| bad(&e))?,
                    ("following", Some(due)) if !is_first(&parsed, home, due) => {
                        let mut next = event::split_at(&mut parsed, home, due, form).map_err(|e| bad(&e))?;
                        organize(&conn, &auth.user, &mut next)?;
                        let uid = next.children.iter().find(|c| c.name == "VEVENT").map(|c| c.text("UID")).unwrap_or_default();
                        let href = cal::href_for(&conn, stored.cal_id, &uid)?;
                        id_out = cal::put_event(&conn, stored.cal_id, &href, &next.to_text(), "web").map_err(put_err)?.id;
                        split_off = Some(next);
                    }
                    (_, due) => {
                        let form = match due {
                            Some(due) => {
                                let series_view = event::view_at(&parsed, home, None).ok_or_else(|| bad("That event cannot be read."))?;
                                let shown = event::view_at(&parsed, home, Some(due)).ok_or_else(|| bad("That event cannot be read."))?;
                                rebase(&series_view, &shown, form)
                            }
                            None => form.clone(),
                        };
                        event::edit_all(&mut parsed, home, &form).map_err(|e| bad(&e))?;
                    }
                }
                organize(&conn, &auth.user, &mut parsed)?;
                let put = cal::put_event(&conn, stored.cal_id, &stored.href, &parsed.to_text(), "web").map_err(put_err)?;
                if id_out == stored.id {
                    id_out = put.id;
                }
            }
            if let Some(to) = &target {
                id_out = cal::move_event(&conn, stored.cal_id, &stored.href, to.id, "web: moved").map_err(put_err)?.id;
            }
            let etag = cal::event(&conn, auth.user.id, id_out)?.map(|e| e.etag).unwrap_or_default();
            Ok((id_out, etag))
        })?;
        let mut outbox = None;
        if body.notify && body.event.is_some() {
            let changed = crate::itip::details(&original) != crate::itip::details(&parsed);
            outbox = invitations(&conn, &state.cfg.data, &auth.user, &before, &parsed, home, changed).map_err(|e| crate::mail::as_api(&e))?;
            if let Some(next) = &split_off
                && let Some(more) = invitations(&conn, &state.cfg.data, &auth.user, &[], next, home, true).map_err(|e| crate::mail::as_api(&e))?
            {
                match outbox.as_mut() {
                    Some(o) => o.mails.extend(more.mails),
                    None => outbox = Some(more),
                }
            }
        }
        (result, outbox)
    };
    let mailed = deliver(outbox).await;
    ok(json!({ "id": out.0, "etag": out.1, "mailed": mailed }))
}

/// Whether `due` is the series' first occurrence (then "this and
/// following" is simply all of it).
fn is_first(calendar: &Component, home: Tz, due: DateTime<Utc>) -> bool {
    calendar
        .children
        .iter()
        .find(|c| is_main(c))
        .and_then(|c| c.get("DTSTART"))
        .and_then(ical::when)
        .is_some_and(|start| due <= start.utc(home))
}

async fn delete_event(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<Change>) -> R {
    let home = zone(body.tz.as_deref());
    let at = moment(body.at.as_deref())?;
    let (reply, outbox) = {
        let conn = state.db.lock();
        let stored = event_of(&conn, &auth, id)?;
        if !body.etag.is_empty() && body.etag != stored.etag {
            return Err(changed_elsewhere());
        }
        let mut parsed = parse_stored(&stored)?;
        let original = parsed.clone();
        let scope = if repeats(&parsed) && at.is_some() { body.scope.as_str() } else { "all" };
        let whole = match (scope, at) {
            ("one", Some(due)) => {
                event::remove_one(&mut parsed, home, due).map_err(|e| bad(&e))?;
                false
            }
            ("following", Some(due)) => !event::remove_following(&mut parsed, home, due).map_err(|e| bad(&e))?,
            _ => true,
        };
        let trash = if whole {
            cal::delete_event(&conn, stored.cal_id, &stored.href, "web")?
        } else {
            cal::put_event(&conn, stored.cal_id, &stored.href, &parsed.to_text(), "web").map_err(put_err)?;
            None
        };
        let outbox = if body.notify {
            let mapped = |e: anyhow::Error| crate::mail::as_api(&e);
            match (scope, at) {
                ("one", Some(due)) => cancellations(&conn, &state.cfg.data, &auth.user, &original, event::occurrence_id(&original, home, due), home).map_err(mapped)?,
                // The series now ends earlier: guests get the shortened one.
                ("following", Some(_)) if !whole => invitations(&conn, &state.cfg.data, &auth.user, &crate::itip::guests(&parsed), &parsed, home, true).map_err(mapped)?,
                _ => cancellations(&conn, &state.cfg.data, &auth.user, &original, None, home).map_err(mapped)?,
            }
        } else {
            None
        };
        (json!({ "deleted": whole, "trashId": trash }), outbox)
    };
    let mailed = deliver(outbox).await;
    let mut reply = reply;
    reply["mailed"] = mailed;
    ok(reply)
}

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    etag: String,
    answer: String,
}

/// Answers an invitation: yes, no or maybe, for every occurrence.
async fn reply(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<Answer>) -> R {
    let (put, outbox) = {
        let conn = state.db.lock();
        let stored = event_of(&conn, &auth, id)?;
        if !body.etag.is_empty() && body.etag != stored.etag {
            return Err(changed_elsewhere());
        }
        let mine = my_addresses(&conn, &auth.user)?;
        let mut parsed = parse_stored(&stored)?;
        if !event::set_my_status(&mut parsed, &mine, &body.answer).map_err(|e| bad(&e))? {
            return Err(bad("You are not among this event's guests, so there is nothing to answer."));
        }
        let put = cal::put_event(&conn, stored.cal_id, &stored.href, &parsed.to_text(), "web: answered").map_err(put_err)?;
        // Tell the organiser, if mail is set up and it is someone else.
        let mut outbox = None;
        if let (Some((settings, secret)), Some(org)) = (crate::mail::ready(&conn, &state.cfg.data, auth.user.id).map_err(|e| crate::mail::as_api(&e))?, crate::itip::organizer(&parsed))
            && !mine.contains(&org)
            && let Some(me) = parsed.children.iter().flat_map(|c| c.all("ATTENDEE")).map(event::address).find(|a| mine.contains(a))
            && let Some(calendar) = crate::itip::reply(&parsed, &me)
        {
            let (subject, text) = crate::itip::describe(&parsed, &format!("reply-{}", body.answer), chrono_tz::UTC);
            let name = parsed.children.iter().flat_map(|c| c.all("ORGANIZER")).find_map(|o| o.param("CN").and_then(|p| p.values.first()).cloned()).unwrap_or_default();
            outbox = Some(Outbox { settings, secret, mails: vec![crate::mail::Mail { to: org, to_name: name, subject, text, method: "REPLY".into(), calendar }] });
        }
        (put, outbox)
    };
    let mailed = deliver(outbox).await;
    ok(json!({ "id": put.id, "etag": put.etag, "answer": body.answer, "mailed": mailed }))
}

// ----------------------------------------------------------------- trash

async fn trash(AxState(state): AxState<State>, auth: Auth, Path(c): Path<i64>) -> R {
    let conn = state.db.lock();
    let calendar = calendar_of(&conn, &auth, c)?;
    ok(json!({ "items": cal::trash(&conn, calendar.id)? }))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Ids {
    ids: Vec<i64>,
    all: bool,
}

async fn restore_trash(AxState(state): AxState<State>, auth: Auth, Path(c): Path<i64>, Json(body): Json<Ids>) -> R {
    let conn = state.db.lock();
    let calendar = calendar_of(&conn, &auth, c)?;
    let restored = db::atomic(&conn, || -> anyhow::Result<usize> {
        let mut n = 0;
        for id in &body.ids {
            n += usize::from(cal::restore_trash(&conn, calendar.id, *id)?.is_some());
        }
        Ok(n)
    })?;
    ok(json!({ "restored": restored }))
}

async fn purge_trash(AxState(state): AxState<State>, auth: Auth, Path(c): Path<i64>, Json(body): Json<Ids>) -> R {
    let conn = state.db.lock();
    let calendar = calendar_of(&conn, &auth, c)?;
    let ids: Vec<i64> = if body.all { cal::trash(&conn, calendar.id)?.iter().map(|t| t.id).collect() } else { body.ids };
    let n = cal::purge_trash(&conn, calendar.id, &ids)?;
    auth.audit(&conn, "event-trash-emptied", &format!("{n} events deleted for good"));
    ok(json!({ "deleted": n }))
}

// ------------------------------------------------------ import and export

/// Cuts a file into its `BEGIN:VCALENDAR … END:VCALENDAR` blocks.
pub(crate) fn calendar_blocks(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = find_line(rest, "BEGIN:VCALENDAR") {
        let after = &rest[start..];
        let Some(end) = find_line(after, "END:VCALENDAR") else {
            out.push(after);
            break;
        };
        let stop = after[end..].find('\n').map_or(after.len(), |i| end + i + 1);
        out.push(&after[..stop]);
        rest = &after[stop..];
    }
    out
}

/// Byte offset of the first line that is `what` (any case, any line ending).
fn find_line(text: &str, what: &str) -> Option<usize> {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.trim().eq_ignore_ascii_case(what) {
            return Some(at);
        }
        at += line.len();
    }
    None
}

/// Every `TZID` a component or its children name.
fn zones_named(c: &Component, out: &mut Vec<String>) {
    for p in &c.props {
        if let Some(z) = p.param("TZID").and_then(|z| z.values.first())
            && !out.contains(z)
        {
            out.push(z.clone());
        }
    }
    for child in &c.children {
        zones_named(child, out);
    }
}

/// Splits one calendar file into stored objects: one per event (with its
/// changed occurrences and the zone definitions it names). Returns them
/// with the number of entries that are not events (tasks, notes).
pub(crate) fn split_objects(root: &Component) -> (Vec<Component>, usize) {
    // A stored object may not carry METHOD, and a calendar's own name and
    // colour (`X-WR-…`) belong to the calendar, not to each event.
    let head: Vec<Prop> = root.props.iter().filter(|p| matches!(p.name.as_str(), "VERSION" | "PRODID" | "CALSCALE")).cloned().collect();
    let zones: HashMap<String, &Component> = root.children.iter().filter(|c| c.name == "VTIMEZONE").map(|c| (c.text("TZID"), c)).collect();
    let mut groups: Vec<(String, Vec<Component>)> = Vec::new();
    let mut other = 0;
    for child in &root.children {
        match child.name.as_str() {
            "VEVENT" => {
                let mut ev = child.clone();
                let mut uid = ev.text("UID").trim().to_string();
                if uid.is_empty() {
                    uid = uuid::Uuid::new_v4().to_string();
                    ev.props.insert(0, Prop::new("UID", uid.clone()));
                }
                match groups.iter_mut().find(|(u, _)| *u == uid) {
                    Some((_, list)) => list.push(ev),
                    None => groups.push((uid, vec![ev])),
                }
            }
            "VTIMEZONE" => {}
            _ => other += 1,
        }
    }
    let objects = groups
        .into_iter()
        .map(|(_, events)| {
            let mut named = Vec::new();
            for e in &events {
                zones_named(e, &mut named);
            }
            let mut children: Vec<Component> = named.iter().filter_map(|z| zones.get(z).map(|c| (*c).clone())).collect();
            children.extend(events);
            Component { name: "VCALENDAR".into(), props: head.clone(), children }
        })
        .collect();
    (objects, other)
}

async fn import(AxState(state): AxState<State>, auth: Auth, Path(c): Path<i64>, body: Bytes) -> R {
    let text = std::str::from_utf8(&body).map_err(|_| bad("That file is not UTF-8 text. Export it again as an .ics file."))?;
    let blocks = calendar_blocks(text);
    if blocks.is_empty() {
        return Err(bad("No calendar found. Davit imports iCalendar (.ics) files."));
    }
    let conn = state.db.lock();
    let calendar = calendar_of(&conn, &auth, c)?;
    let (mut created, mut updated, mut unchanged, mut skipped) = (0, 0, 0, 0);
    let mut failed: Vec<String> = Vec::new();
    // One transaction: one write to disk, and a fault midway leaves the
    // calendar as it was. An event that cannot be stored is reported and
    // skipped; the rest still go in.
    db::atomic(&conn, || -> anyhow::Result<()> {
        for (n, block) in blocks.iter().enumerate() {
            let root = match ical::parse(block) {
                Ok(r) => r,
                Err(e) => {
                    failed.push(format!("Calendar {}: {}", n + 1, e.0));
                    continue;
                }
            };
            let (objects, other) = split_objects(&root);
            skipped += other;
            for object in objects {
                let main = object.children.iter().find(|c| is_main(c)).or_else(|| object.children.iter().find(|c| c.name == "VEVENT"));
                let (uid, title) = main.map(|m| (m.text("UID"), m.text("SUMMARY"))).unwrap_or_default();
                let existing = cal::event_by_uid(&conn, calendar.id, uid.trim())?;
                let href = match &existing {
                    Some(e) => e.href.clone(),
                    None => cal::href_for(&conn, calendar.id, uid.trim())?,
                };
                match cal::put_event(&conn, calendar.id, &href, &object.to_text(), "import") {
                    Ok(put) if put.created => created += 1,
                    Ok(put) if existing.as_ref().is_some_and(|e| e.etag == put.etag) => unchanged += 1,
                    Ok(_) => updated += 1,
                    Err(cal::PutError::Other(e)) => return Err(e),
                    Err(e) => failed.push(format!("{}: {e}", if title.trim().is_empty() { "(No title)" } else { title.trim() })),
                }
            }
        }
        Ok(())
    })?;
    auth.audit(&conn, "calendar-import", &format!("{created} new, {updated} updated, {} failed", failed.len()));
    let failed_count = failed.len();
    failed.truncate(25);
    ok(json!({ "created": created, "updated": updated, "unchanged": unchanged, "skipped": skipped, "failed": failed, "failedCount": failed_count }))
}

/// The whole calendar as one `.ics` file, every event as stored.
async fn export(AxState(state): AxState<State>, auth: Auth, Path(c): Path<i64>) -> R<Response> {
    let conn = state.db.lock();
    let calendar = calendar_of(&conn, &auth, c)?;
    let mut out = Component {
        name: "VCALENDAR".into(),
        props: vec![
            Prop::new("VERSION", "2.0"),
            Prop::new("PRODID", concat!("-//Davit//", env!("CARGO_PKG_VERSION"), "//EN")),
            Prop::new("X-WR-CALNAME", vcard::escape(&calendar.name)),
        ],
        children: Vec::new(),
    };
    let mut zones: Vec<String> = Vec::new();
    let mut events = Vec::new();
    for stored in cal::events_between(&conn, calendar.id, None)? {
        let Ok(parsed) = ical::parse(&stored.ical) else { continue };
        for child in parsed.children {
            if child.name == "VTIMEZONE" {
                let id = child.text("TZID");
                if !zones.contains(&id) {
                    zones.push(id);
                    out.children.push(child);
                }
            } else {
                events.push(child);
            }
        }
    }
    let count = events.len();
    out.children.extend(events);
    auth.audit(&conn, "calendar-export", &format!("{count} entries"));
    let disposition = format!("attachment; filename=\"{}.ics\"", crate::api::file_name(&calendar.name));
    Ok(([(header::CONTENT_TYPE, "text/calendar; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, disposition)], out.to_text()).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_google_export_splits_into_one_object_per_event() {
        let file = "BEGIN:VCALENDAR\r\nPRODID:-//Google Inc//Google Calendar 70.9054//EN\r\nVERSION:2.0\r\nCALSCALE:GREGORIAN\r\nMETHOD:PUBLISH\r\nX-WR-CALNAME:Me\r\n\
            BEGIN:VTIMEZONE\r\nTZID:America/New_York\r\nBEGIN:STANDARD\r\nDTSTART:19701101T020000\r\nTZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
            BEGIN:VTIMEZONE\r\nTZID:Europe/Paris\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
            BEGIN:VEVENT\r\nDTSTART;TZID=America/New_York:20260302T100000\r\nRRULE:FREQ=WEEKLY\r\nUID:series@google.com\r\nSUMMARY:Weekly\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nDTSTART;TZID=America/New_York:20260310T150000\r\nRECURRENCE-ID;TZID=America/New_York:20260309T100000\r\nUID:series@google.com\r\nSUMMARY:Moved\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20260401\r\nSUMMARY:No UID\r\nEND:VEVENT\r\n\
            BEGIN:VTODO\r\nUID:t\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";
        let blocks = calendar_blocks(file);
        assert_eq!(blocks.len(), 1);
        let (objects, other) = split_objects(&ical::parse(blocks[0]).unwrap());
        assert_eq!((objects.len(), other), (2, 1));
        let first = objects[0].to_text();
        assert!(first.contains("TZID:America/New_York") && !first.contains("Europe/Paris"), "only the zone it names: {first}");
        assert!(first.contains("SUMMARY:Moved") && !first.contains("METHOD") && !first.contains("X-WR-CALNAME"), "{first}");
        assert!(ical::facts(&objects[0]).is_ok() && ical::facts(&objects[1]).is_ok(), "both can be stored");
        assert_eq!(calendar_blocks("junk\nBEGIN:VCALENDAR\nEND:VCALENDAR\nBEGIN:VCALENDAR\nEND:VCALENDAR\n").len(), 2);
    }

    #[test]
    fn a_whole_series_edit_from_one_occurrence_keeps_the_series_start() {
        let v = |start: &str, end: &str| event::View { start: start.into(), end: end.into(), ..event::View::default() };
        // Shown on 16 March; moved an hour later there.
        let out = rebase(&v("2026-03-02T10:00", "2026-03-02T11:00"), &v("2026-03-16T10:00", "2026-03-16T11:00"), &v("2026-03-16T11:00", "2026-03-16T12:30"));
        assert_eq!((out.start.as_str(), out.end.as_str()), ("2026-03-02T11:00", "2026-03-02T12:30"));
    }
}
