//! `CalDAV` (RFC 4791): calendars for sync clients, beside the address
//! books in `dav.rs`, which signs the request in, checks that the path is
//! the account's own and limits its size before any of this runs.
//!
//! ```text
//! /dav/calendars/<user>/                  the account's calendars
//! /dav/calendars/<user>/<calendar>/       one calendar
//! /dav/calendars/<user>/<calendar>/<name>.ics
//! ```
//!
//! Events are stored and returned exactly as uploaded. Only events are
//! held: a task or journal entry is refused, and the calendars say so, so
//! clients do not offer to put any here.
//!
//! One calendar is not stored: the contacts' birthdays (`bdays.rs`), offered
//! read-only. It has no revisions, so it promises no `sync-token`; clients
//! then see from `getctag` whether to compare its `ETags`.

use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::IntoResponse;
use chrono::{DateTime, NaiveDateTime, Utc};

use crate::dav::{self, Conn, Outcome, QName, Target, Wanted, bad_xml, gone, multistatus, not_found, plain, precondition, q, respond, wrap};
use crate::guard::Client;
use crate::xml::{self, APPLE, CAL, CS, DAV, Element, esc};
use crate::{State, bdays, cal, db, ical, vcard};

pub(crate) fn home_href(user: &str) -> String {
    format!("/dav/calendars/{}/", xml::encode_segment(user))
}
fn cal_href(user: &str, slug: &str) -> String {
    format!("{}{}/", home_href(user), xml::encode_segment(slug))
}
fn event_href(user: &str, slug: &str, name: &str) -> String {
    format!("{}{}", cal_href(user, slug), xml::encode_segment(name))
}

/// A calendar as clients see it: a stored one, or one made up on request.
struct Shelf {
    cal: cal::Calendar,
    made: Option<Vec<cal::Event>>,
}

impl Shelf {
    fn stored(cal: cal::Calendar) -> Self {
        Self { cal, made: None }
    }

    fn birthdays(conn: &Conn, user: &db::User) -> anyhow::Result<Option<Self>> {
        Ok(bdays::calendar(conn, user)?.map(|(cal, events)| Self { cal, made: Some(events) }))
    }

    fn find(conn: &Conn, user: &db::User, slug: &str) -> anyhow::Result<Option<Self>> {
        match cal::calendar_by_slug(conn, user.id, slug)? {
            Some(c) => Ok(Some(Self::stored(c))),
            None if slug == bdays::SLUG => Self::birthdays(conn, user),
            None => Ok(None),
        }
    }

    fn all(conn: &Conn, user: &db::User) -> anyhow::Result<Vec<Self>> {
        let mut out: Vec<Self> = cal::calendars(conn, user.id)?.into_iter().map(Self::stored).collect();
        if !out.iter().any(|s| s.cal.slug == bdays::SLUG) {
            out.extend(Self::birthdays(conn, user)?);
        }
        Ok(out)
    }

    fn read_only(&self) -> bool {
        self.made.is_some()
    }

    fn event(&self, conn: &Conn, href: &str) -> anyhow::Result<Option<cal::Event>> {
        match &self.made {
            Some(events) => Ok(events.iter().find(|e| e.href == href).cloned()),
            None => cal::event_by_href(conn, self.cal.id, href),
        }
    }

    /// The events that may touch `range`; `Query::matches` decides.
    fn between(&self, conn: &Conn, range: Option<(i64, i64)>) -> anyhow::Result<Vec<cal::Event>> {
        match &self.made {
            Some(events) => Ok(events.clone()),
            None => cal::events_between(conn, self.cal.id, range),
        }
    }

    fn metas(&self, conn: &Conn) -> anyhow::Result<Vec<cal::EventMeta>> {
        match &self.made {
            Some(events) => Ok(events.iter().map(meta_of).collect()),
            None => cal::event_metas(conn, self.cal.id),
        }
    }

    /// Changes whenever anything in the calendar does.
    fn ctag(&self, state: &State) -> String {
        match &self.made {
            Some(events) => {
                let tags: Vec<&str> = events.iter().flat_map(|e| [e.href.as_str(), e.etag.as_str()]).collect();
                format!("davit-made-{}", vcard::etag(&tags.join("\n")))
            }
            None => format!("davit-{}-c{}", state.sync_epoch, self.cal.rev),
        }
    }
}

const READ_ONLY: &str = "<D:privilege><D:read/></D:privilege><D:privilege><D:read-current-user-privilege-set/></D:privilege>";

fn sync_token(state: &State, c: &cal::Calendar) -> String {
    dav::token_for(state, 'c', c.id, c.rev)
}

// ---------------------------------------------------------- properties

enum Res<'a> {
    /// `/dav/calendars/` and an account's own folder under it.
    Folder,
    Calendar(&'a Shelf),
    Event(&'a cal::EventMeta, Option<&'a str>),
}

const REPORTS: &str = "<D:supported-report><D:report><CAL:calendar-multiget/></D:report></D:supported-report>\
<D:supported-report><D:report><CAL:calendar-query/></D:report></D:supported-report>";
const SYNC_REPORT: &str = "<D:supported-report><D:report><D:sync-collection/></D:report></D:supported-report>";

/// The value of one property, or `None` if the resource does not have it.
fn prop(state: &State, user: &db::User, res: &Res, ns: &str, name: &str) -> Option<String> {
    let href = |h: String| format!("<D:href>{}</D:href>", esc(&h));
    let inner = match (ns, name, res) {
        (DAV, "current-user-principal" | "owner", _) => href(dav::principal_href(&user.username)),
        (DAV, "resourcetype", Res::Folder) => "<D:collection/>".into(),
        (DAV, "resourcetype", Res::Calendar(_)) => "<D:collection/><CAL:calendar/>".into(),
        (DAV, "resourcetype", Res::Event(..)) => String::new(),
        (DAV, "displayname", Res::Folder) => "Calendars".into(),
        (DAV, "displayname", Res::Calendar(c)) => esc(&c.cal.name),
        (DAV, "current-user-privilege-set", Res::Calendar(c)) if c.read_only() => READ_ONLY.into(),
        (DAV, "current-user-privilege-set", _) => dav::PRIVILEGES.into(),
        (CAL, "calendar-description", Res::Calendar(c)) => esc(&c.cal.description),
        (APPLE, "calendar-color", Res::Calendar(c)) if !c.cal.color.is_empty() => esc(&c.cal.color),
        (CAL, "calendar-timezone", Res::Calendar(c)) if !c.cal.timezone.is_empty() => esc(&c.cal.timezone),
        // Events only: clients read this before offering to store tasks.
        (CAL, "supported-calendar-component-set", Res::Calendar(_)) => "<CAL:comp name=\"VEVENT\"/>".into(),
        (CAL, "supported-calendar-data", Res::Calendar(_)) => "<CAL:calendar-data content-type=\"text/calendar\" version=\"2.0\"/>".into(),
        (CAL, "max-resource-size", Res::Calendar(_)) => state.cfg.max_card.to_string(),
        (CS, "getctag", Res::Calendar(c)) => c.ctag(state),
        (DAV, "sync-token", Res::Calendar(c)) if !c.read_only() => sync_token(state, &c.cal),
        (DAV, "supported-report-set", Res::Calendar(c)) if c.read_only() => REPORTS.into(),
        (DAV, "supported-report-set", Res::Calendar(_)) => format!("{REPORTS}{SYNC_REPORT}"),
        (DAV, "getetag", Res::Event(m, _)) => format!("\"{}\"", m.etag),
        (DAV, "getcontenttype", Res::Event(..)) => "text/calendar; charset=utf-8; component=VEVENT".into(),
        (DAV, "getcontentlength", Res::Event(m, _)) => m.size.to_string(),
        (DAV, "getlastmodified", Res::Event(m, _)) => dav::http_date(m.modified),
        (CAL, "calendar-data", Res::Event(_, Some(text))) => esc(text),
        _ => return None,
    };
    Some(wrap(ns, name, &inner))
}

/// What `allprop` returns for each kind of resource.
fn all_props(res: &Res) -> Vec<QName> {
    let names: &[(&str, &str)] = match res {
        Res::Folder => &[(DAV, "resourcetype"), (DAV, "displayname"), (DAV, "current-user-principal"), (DAV, "owner")],
        Res::Calendar(_) => &[
            (DAV, "resourcetype"),
            (DAV, "displayname"),
            (DAV, "current-user-principal"),
            (DAV, "owner"),
            (DAV, "current-user-privilege-set"),
            (DAV, "supported-report-set"),
            (DAV, "sync-token"),
            (CS, "getctag"),
            (CAL, "calendar-description"),
            (CAL, "supported-calendar-component-set"),
            (CAL, "supported-calendar-data"),
            (CAL, "max-resource-size"),
            (APPLE, "calendar-color"),
        ],
        Res::Event(..) => &[
            (DAV, "resourcetype"),
            (DAV, "getetag"),
            (DAV, "getcontenttype"),
            (DAV, "getcontentlength"),
            (DAV, "getlastmodified"),
        ],
    };
    names.iter().map(|(n, m)| q(n, m)).collect()
}

fn response(state: &State, user: &db::User, href: &str, res: &Res, wanted: &Wanted) -> String {
    respond(href, wanted, &all_props(res), |ns, name| prop(state, user, res, ns, name))
}

fn meta_of(event: &cal::Event) -> cal::EventMeta {
    cal::EventMeta {
        href: event.href.clone(),
        etag: event.etag.clone(),
        size: i64::try_from(event.ical.len()).unwrap_or(i64::MAX),
        modified: event.modified,
    }
}

// ------------------------------------------------------------- handler

pub(crate) fn dispatch(
    state: &State,
    conn: &Conn,
    user: &db::User,
    client: &Client,
    method: &str,
    target: &Target,
    headers: &HeaderMap,
    body: &str,
) -> Outcome {
    // Made from the contacts: nothing written to it could be kept.
    if let Target::Calendar(_, slug) | Target::Event(_, slug, _) = target
        && matches!(method, "PUT" | "DELETE" | "PROPPATCH" | "MKCALENDAR" | "MKCOL")
        && Shelf::find(conn, user, slug)?.is_some_and(|s| s.read_only())
    {
        return Ok(precondition(StatusCode::FORBIDDEN, "<D:need-privileges/>"));
    }
    match method {
        "PROPFIND" => propfind(state, conn, user, target, headers, body),
        "REPORT" => report(state, conn, user, target, body),
        "GET" | "HEAD" => get(conn, user, target, headers),
        "PUT" => put(conn, user, client, target, headers, body),
        "DELETE" => delete(conn, user, client, target, headers),
        "MKCALENDAR" | "MKCOL" => mkcalendar(conn, user, target, body),
        "PROPPATCH" => proppatch(conn, user, target, body),
        "COPY" | "MOVE" => Ok(plain(StatusCode::FORBIDDEN, "Events cannot be copied or moved this way; upload the event to its new place")),
        _ => Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed")),
    }
}

fn propfind(state: &State, conn: &Conn, user: &db::User, target: &Target, headers: &HeaderMap, body: &str) -> Outcome {
    let wanted = if body.trim().is_empty() {
        Wanted::All
    } else {
        match xml::parse(body) {
            Ok(root) if root.is(DAV, "propfind") => dav::wanted_from(&root),
            Ok(_) => return bad_xml("expected a propfind element"),
            Err(e) => return bad_xml(&e),
        }
    };
    // As for address books: no Depth means the members too, and "infinity"
    // goes one level down.
    let deep = headers.get("depth").and_then(|v| v.to_str().ok()).is_none_or(|d| d.trim() != "0");
    let name = &user.username;
    let mut out = String::new();
    match target {
        Target::CalHomes => {
            out.push_str(&response(state, user, "/dav/calendars/", &Res::Folder, &wanted));
            if deep {
                out.push_str(&response(state, user, &home_href(name), &Res::Folder, &wanted));
            }
        }
        Target::CalHome(_) => {
            out.push_str(&response(state, user, &home_href(name), &Res::Folder, &wanted));
            if deep {
                for c in Shelf::all(conn, user)? {
                    out.push_str(&response(state, user, &cal_href(name, &c.cal.slug), &Res::Calendar(&c), &wanted));
                }
            }
        }
        Target::Calendar(_, slug) => {
            let Some(c) = Shelf::find(conn, user, slug)? else { return not_found() };
            out.push_str(&response(state, user, &cal_href(name, slug), &Res::Calendar(&c), &wanted));
            if deep {
                for m in c.metas(conn)? {
                    out.push_str(&response(state, user, &event_href(name, slug, &m.href), &Res::Event(&m, None), &wanted));
                }
            }
        }
        Target::Event(_, slug, file) => {
            let Some(c) = Shelf::find(conn, user, slug)? else { return not_found() };
            let Some(event) = c.event(conn, file)? else { return not_found() };
            let meta = meta_of(&event);
            out.push_str(&response(state, user, &event_href(name, slug, file), &Res::Event(&meta, Some(&event.ical)), &wanted));
        }
        _ => return not_found(),
    }
    Ok(multistatus(&out))
}

fn report(state: &State, conn: &Conn, user: &db::User, target: &Target, body: &str) -> Outcome {
    let Target::Calendar(_, slug) = target else {
        return Ok(plain(StatusCode::FORBIDDEN, "Reports run on a calendar"));
    };
    let Some(c) = Shelf::find(conn, user, slug)? else { return not_found() };
    let root = match xml::parse(body) {
        Ok(r) => r,
        Err(e) => return bad_xml(&e),
    };
    let wanted = dav::wanted_from(&root);
    let name = &user.username;
    let one = |event: &cal::Event| {
        let meta = meta_of(event);
        response(state, user, &event_href(name, slug, &event.href), &Res::Event(&meta, Some(&event.ical)), &wanted)
    };
    let mut out = String::new();
    if root.is(CAL, "calendar-multiget") {
        for href in root.all(DAV, "href") {
            let raw = href.text.trim();
            // Clients may send a full URL; only the path matters.
            let path = raw.find("://").and_then(|i| raw[i + 3..].find('/').map(|j| &raw[i + 3 + j..])).unwrap_or(raw);
            let event = match dav::target(path) {
                Target::Event(u, s, file) if u == *name && s == *slug => c.event(conn, &file)?,
                _ => None,
            };
            match event {
                Some(e) => out.push_str(&one(&e)),
                None => out.push_str(&gone(raw)),
            }
        }
    } else if root.is(DAV, "sync-collection") && !c.read_only() {
        let c = &c.cal;
        let token = root.child(DAV, "sync-token").map_or("", |t| t.text.trim());
        let since = if token.is_empty() {
            None
        } else {
            match dav::token_rev(state, 'c', c.id, c.rev, token) {
                Some(rev) => Some(rev),
                None => return Ok(precondition(StatusCode::FORBIDDEN, "<D:valid-sync-token/>")),
            }
        };
        // A first sync has nothing to forget, so deletions are left out.
        let (changes, cut) = cal::changes_page(conn, c.id, since.unwrap_or(0), since.is_some(), dav::nresults(&root, DAV))?;
        let with_data = matches!(&wanted, Wanted::Props(p) if p.iter().any(|(n, m)| n == CAL && m == "calendar-data"));
        for change in &changes {
            match change {
                db::Change::Changed(m) if with_data => {
                    if let Some(e) = cal::event_by_href(conn, c.id, &m.href)? {
                        out.push_str(&one(&e));
                    }
                }
                db::Change::Changed(m) => out.push_str(&response(state, user, &event_href(name, slug, &m.href), &Res::Event(m, None), &wanted)),
                db::Change::Deleted(href) => out.push_str(&gone(&event_href(name, slug, href))),
            }
        }
        let token = match cut {
            Some(rev) => {
                out.push_str(&dav::truncated(&cal_href(name, slug)));
                dav::token_for(state, 'c', c.id, rev)
            }
            None => sync_token(state, c),
        };
        out.push_str(&format!("<D:sync-token>{}</D:sync-token>", esc(&token)));
    } else if root.is(CAL, "calendar-query") {
        let query = Query::read(root.child(CAL, "filter"));
        if query.nothing {
            return Ok(multistatus(""));
        }
        for event in c.between(conn, query.range)? {
            if query.matches(&event) {
                out.push_str(&one(&event));
            }
        }
    } else {
        // Including free-busy-query, which no sync client asks a calendar
        // server like this one for.
        return Ok(precondition(StatusCode::FORBIDDEN, "<D:supported-report/>"));
    }
    Ok(multistatus(&out))
}

// ------------------------------------------------------- query filters

/// `20260314T090000Z` as seconds since 1970.
fn utc_stamp(text: &str) -> Option<i64> {
    NaiveDateTime::parse_from_str(text.trim().trim_end_matches(['Z', 'z']), "%Y%m%dT%H%M%S").ok().map(|n| n.and_utc().timestamp())
}

/// What a `calendar-query` asks for, as far as sync clients use it: events
/// (optionally those of a period), optionally with conditions on their
/// properties.
struct Query<'a> {
    /// The filter can match no event at all (it asks for tasks, say).
    nothing: bool,
    range: Option<(i64, i64)>,
    props: Vec<&'a Element>,
}

impl<'a> Query<'a> {
    fn read(filter: Option<&'a Element>) -> Self {
        let mut query = Self { nothing: false, range: None, props: Vec::new() };
        let Some(calendar) = filter.and_then(|f| f.child(CAL, "comp-filter")) else { return query };
        if !calendar.attr("name").is_some_and(|n| n.eq_ignore_ascii_case("VCALENDAR")) {
            query.nothing = true;
            return query;
        }
        let Some(inner) = calendar.child(CAL, "comp-filter") else { return query };
        let wants_events = inner.attr("name").is_some_and(|n| n.eq_ignore_ascii_case("VEVENT"));
        // Every object here holds an event and nothing else.
        if wants_events == inner.child(CAL, "is-not-defined").is_some() {
            query.nothing = true;
            return query;
        }
        if let Some(range) = inner.child(CAL, "time-range") {
            let from = range.attr("start").and_then(utc_stamp).unwrap_or(i64::MIN);
            let to = range.attr("end").and_then(utc_stamp).unwrap_or(i64::MAX);
            query.range = Some((from, to));
        }
        query.props = inner.all(CAL, "prop-filter").collect();
        query
    }

    fn matches(&self, event: &cal::Event) -> bool {
        if self.range.is_none() && self.props.is_empty() {
            return true;
        }
        let Ok(parsed) = ical::parse(&event.ical) else { return false };
        if let Some((from, to)) = self.range {
            // The stored span said "maybe". Zone-less times are read as
            // UTC here with the window widened by the most a zone can
            // differ, so an event is never wrongly left out of a sync.
            const SLACK: i64 = 14 * 3600;
            let at = |t: i64| DateTime::<Utc>::from_timestamp(t.clamp(-8_000_000_000, 32_000_000_000), 0).unwrap_or_default();
            if ical::occurrences(&parsed, at(from.saturating_sub(SLACK)), at(to.saturating_add(SLACK)), chrono_tz::UTC).is_empty() {
                return false;
            }
        }
        let Some(main) = parsed.children.iter().find(|c| c.name == "VEVENT" && c.get("RECURRENCE-ID").is_none()) else {
            return self.props.is_empty();
        };
        self.props.iter().all(|filter| {
            let name = filter.attr("name").unwrap_or("").to_ascii_uppercase();
            let found: Vec<_> = main.all(&name).collect();
            if filter.child(CAL, "is-not-defined").is_some() {
                return found.is_empty();
            }
            match filter.child(CAL, "text-match") {
                None => !found.is_empty(),
                Some(m) => {
                    let needle = m.text.to_lowercase();
                    let hit = found.iter().any(|p| crate::vcard::unescape(&p.value).to_lowercase().contains(&needle));
                    hit != (m.attr("negate-condition") == Some("yes"))
                }
            }
        })
    }
}

// ----------------------------------------------- events and calendars

fn get(conn: &Conn, user: &db::User, target: &Target, headers: &HeaderMap) -> Outcome {
    let Target::Event(_, slug, file) = target else {
        return Ok(plain(StatusCode::OK, "This is Davit's CalDAV endpoint. Point a sync client such as DAVx5 at it."));
    };
    let Some(c) = Shelf::find(conn, user, slug)? else { return not_found() };
    let Some(event) = c.event(conn, file)? else { return not_found() };
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|c| dav::names_etag(c, &event.etag, false)) {
        let mut res = StatusCode::NOT_MODIFIED.into_response();
        res.headers_mut().insert(header::ETAG, dav::etag_header(&event.etag));
        return Ok(res);
    }
    let mut res = (StatusCode::OK, event.ical).into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/calendar; charset=utf-8"));
    h.insert(header::ETAG, dav::etag_header(&event.etag));
    if let Ok(v) = HeaderValue::from_str(&dav::http_date(event.modified)) {
        h.insert(header::LAST_MODIFIED, v);
    }
    Ok(res)
}

fn put(conn: &Conn, user: &db::User, client: &Client, target: &Target, headers: &HeaderMap, body: &str) -> Outcome {
    let Target::Event(_, slug, file) = target else {
        return Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "Only events can be uploaded"));
    };
    let Some(c) = cal::calendar_by_slug(conn, user.id, slug)? else {
        return Ok(plain(StatusCode::CONFLICT, "No such calendar"));
    };
    let existing = cal::event_by_href(conn, c.id, file)?;
    let header_of = |n: header::HeaderName| headers.get(n).and_then(|v| v.to_str().ok());
    // These checks are what stop two devices overwriting each other.
    if let Some(cond) = header_of(header::IF_MATCH)
        && !existing.as_ref().is_some_and(|e| dav::names_etag(cond, &e.etag, true))
    {
        return Ok(plain(StatusCode::PRECONDITION_FAILED, "The event changed on the server"));
    }
    if let Some(cond) = header_of(header::IF_NONE_MATCH)
        && existing.as_ref().is_some_and(|e| dav::names_etag(cond, &e.etag, false))
    {
        return Ok(plain(StatusCode::PRECONDITION_FAILED, "An event with this name exists"));
    }
    match cal::put_event(conn, c.id, file, body, &dav::source(client)) {
        Ok(put) => {
            let mut res = if put.created { StatusCode::CREATED } else { StatusCode::NO_CONTENT }.into_response();
            // The text is stored as sent, so the client's copy is current.
            res.headers_mut().insert(header::ETAG, dav::etag_header(&put.etag));
            Ok(res)
        }
        Err(cal::PutError::Invalid(why)) => {
            tracing::info!("rejected upload of {file}: {why}");
            Ok(precondition(StatusCode::FORBIDDEN, "<CAL:valid-calendar-data/>"))
        }
        Err(cal::PutError::Unsupported(why)) => {
            tracing::info!("rejected upload of {file}: {why}");
            Ok(precondition(StatusCode::FORBIDDEN, "<CAL:valid-calendar-object-resource/>"))
        }
        Err(cal::PutError::UidConflict(other)) => Ok(precondition(
            StatusCode::CONFLICT,
            &format!("<CAL:no-uid-conflict><D:href>{}</D:href></CAL:no-uid-conflict>", esc(&event_href(&user.username, slug, &other))),
        )),
        Err(cal::PutError::Other(e)) => Err(e),
    }
}

fn delete(conn: &Conn, user: &db::User, client: &Client, target: &Target, headers: &HeaderMap) -> Outcome {
    match target {
        Target::Event(_, slug, file) => {
            let Some(c) = cal::calendar_by_slug(conn, user.id, slug)? else { return not_found() };
            let Some(event) = cal::event_by_href(conn, c.id, file)? else { return not_found() };
            if let Some(cond) = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok())
                && !dav::names_etag(cond, &event.etag, true)
            {
                return Ok(plain(StatusCode::PRECONDITION_FAILED, "The event changed on the server"));
            }
            cal::delete_event(conn, c.id, file, &dav::source(client))?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        Target::Calendar(_, slug) => {
            let Some(c) = cal::calendar_by_slug(conn, user.id, slug)? else { return not_found() };
            // Removing a calendar takes its trash and history with it, so a
            // sync client may only remove one that holds nothing.
            if cal::calendars(conn, user.id)?.len() <= 1 || !cal::delete_calendar(conn, c.id)? {
                return Ok(plain(
                    StatusCode::FORBIDDEN,
                    "Only a calendar with no events and an empty trash can be deleted, and one must remain",
                ));
            }
            db::audit(conn, Some((user.id, &user.username)), &client.ip, &client.agent, "calendar-deleted", &c.name);
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        _ => Ok(plain(StatusCode::FORBIDDEN, "That cannot be deleted")),
    }
}

/// What a client may set on a calendar, read from a `<prop>` element. A
/// property that is present but unusable (a colour that is not one) is
/// reported in `refused`.
#[derive(Default)]
struct CalendarProps {
    name: Option<String>,
    description: Option<String>,
    color: Option<String>,
    timezone: Option<String>,
    accepted: String,
    refused: String,
}

impl CalendarProps {
    fn take(&mut self, p: &Element, removing: bool) {
        if !dav::plain_name(&p.name) {
            return;
        }
        let value = if removing { String::new() } else { p.text.trim().to_string() };
        let ok = if p.is(DAV, "displayname") && !value.is_empty() {
            self.name = Some(value);
            true
        } else if p.is(CAL, "calendar-description") {
            self.description = Some(value);
            true
        } else if p.is(APPLE, "calendar-color") && (value.is_empty() || cal::valid_color(&value)) {
            self.color = Some(value);
            true
        } else if p.is(CAL, "calendar-timezone") && (value.is_empty() || value.to_ascii_uppercase().contains("BEGIN:VTIMEZONE")) {
            self.timezone = Some(value);
            true
        } else {
            false
        };
        let entry = wrap(&p.ns, &p.name, "");
        if ok { self.accepted.push_str(&entry) } else { self.refused.push_str(&entry) }
    }

    fn change(&self) -> cal::CalendarChange<'_> {
        cal::CalendarChange {
            name: self.name.as_deref(),
            description: self.description.as_deref(),
            color: self.color.as_deref(),
            timezone: self.timezone.as_deref(),
        }
    }
}

/// `MKCALENDAR`, and `MKCOL` asking for a calendar (RFC 5689).
fn mkcalendar(conn: &Conn, user: &db::User, target: &Target, body: &str) -> Outcome {
    let Target::Calendar(_, slug) = target else {
        return Ok(plain(StatusCode::FORBIDDEN, "Calendars can only be created in your own collection"));
    };
    if cal::calendar_by_slug(conn, user.id, slug)?.is_some() {
        return Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "That calendar exists"));
    }
    if !db::valid_slug(slug) {
        return Ok(plain(StatusCode::FORBIDDEN, "Use letters, digits, '-', '_' and '.' in the calendar's URL"));
    }
    let mut props = CalendarProps::default();
    if !body.trim().is_empty() {
        let root = match xml::parse(body) {
            Ok(r) => r,
            Err(e) => return bad_xml(&e),
        };
        let prop = root.child(DAV, "set").and_then(|s| s.child(DAV, "prop"));
        // A list for tasks only is not something this server keeps.
        let components = prop.and_then(|p| p.child(CAL, "supported-calendar-component-set"));
        let events = components.is_none_or(|set| set.all(CAL, "comp").any(|c| c.attr("name").is_some_and(|n| n.eq_ignore_ascii_case("VEVENT"))));
        let is_calendar = prop.and_then(|p| p.child(DAV, "resourcetype")).is_none_or(|rt| rt.child(CAL, "calendar").is_some());
        if !events || !is_calendar {
            return Ok(precondition(StatusCode::FORBIDDEN, "<CAL:supported-calendar-component-set/>"));
        }
        for p in prop.map_or(&[][..], |p| &p.children[..]) {
            if !p.is(DAV, "resourcetype") && !p.is(CAL, "supported-calendar-component-set") {
                props.take(p, false);
            }
        }
    }
    let name = props.name.clone().unwrap_or_else(|| slug.clone());
    db::atomic(conn, || -> anyhow::Result<()> {
        let created = cal::create_calendar(conn, user.id, slug, &name, props.description.as_deref().unwrap_or(""), props.color.as_deref().unwrap_or(""))?;
        if props.timezone.is_some() {
            cal::update_calendar(conn, created.id, &cal::CalendarChange { timezone: props.timezone.as_deref(), ..cal::CalendarChange::default() })?;
        }
        Ok(())
    })?;
    Ok(StatusCode::CREATED.into_response())
}

fn proppatch(conn: &Conn, user: &db::User, target: &Target, body: &str) -> Outcome {
    let Target::Calendar(_, slug) = target else {
        return Ok(plain(StatusCode::FORBIDDEN, "Only calendar properties can be changed"));
    };
    let Some(c) = cal::calendar_by_slug(conn, user.id, slug)? else { return not_found() };
    let root = match xml::parse(body) {
        Ok(r) => r,
        Err(e) => return bad_xml(&e),
    };
    let mut props = CalendarProps::default();
    for action in &root.children {
        let removing = action.is(DAV, "remove");
        if !removing && !action.is(DAV, "set") {
            continue;
        }
        for p in action.child(DAV, "prop").map_or(&[][..], |p| &p.children[..]) {
            props.take(p, removing);
        }
    }
    // All or nothing, as WebDAV requires.
    let mut out = format!("<D:response><D:href>{}</D:href>", esc(&cal_href(&user.username, slug)));
    if props.refused.is_empty() {
        if !props.accepted.is_empty() {
            cal::update_calendar(conn, c.id, &props.change())?;
        }
        out.push_str(&format!("<D:propstat><D:prop>{}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>", props.accepted));
    } else {
        out.push_str(&format!("<D:propstat><D:prop>{}</D:prop><D:status>HTTP/1.1 403 Forbidden</D:status></D:propstat>", props.refused));
        if !props.accepted.is_empty() {
            out.push_str(&format!(
                "<D:propstat><D:prop>{}</D:prop><D:status>HTTP/1.1 424 Failed Dependency</D:status></D:propstat>",
                props.accepted
            ));
        }
    }
    out.push_str("</D:response>");
    Ok(multistatus(&out))
}
