//! `CardDAV` (RFC 6352) over `WebDAV`: what `DAVx5` and other sync clients talk.
//!
//! Layout under `/dav/`:
//!
//! ```text
//! /dav/                               start; says who you are
//! /dav/principals/<user>/             the account; points at its books
//! /dav/addressbooks/<user>/           the account's address books
//! /dav/addressbooks/<user>/<book>/    one address book
//! /dav/addressbooks/<user>/<book>/<name>.vcf
//! ```
//!
//! Cards are stored and returned exactly as uploaded, so the `ETag` given
//! after a `PUT` stays valid and nothing is reformatted on the way through.

use axum::Extension;
use axum::extract::{Request, State as AxState};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::guard::Client;
use crate::xml::{self, CAL, CARD, CS, DAV, Element, esc};
use crate::{State, auth, caldav, db, vcard};

const ALLOW: &str = "OPTIONS, GET, HEAD, PUT, DELETE, COPY, MOVE, PROPFIND, PROPPATCH, REPORT, MKCOL, MKCALENDAR";
const MULTI_STATUS: u16 = 207;

pub async fn well_known() -> Response {
    (StatusCode::MOVED_PERMANENTLY, [(header::LOCATION, "/dav/")]).into_response()
}

// ------------------------------------------------------------- targets

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Root,
    /// `/dav/principals/` and `/dav/addressbooks/`: the folders above the
    /// account's own entries.
    Principals,
    Homes,
    Principal(String),
    Home(String),
    Book(String, String),
    Card(String, String, String),
    /// `/dav/calendars/`, the folder above the accounts' calendars.
    CalHomes,
    CalHome(String),
    Calendar(String, String),
    Event(String, String, String),
    Unknown,
}

pub(crate) fn target(path: &str) -> Target {
    let Some(rest) = path.strip_prefix("/dav") else { return Target::Unknown };
    let Some(parts) = rest
        .split('/')
        .filter(|s| !s.is_empty())
        .map(xml::decode_path)
        .collect::<Option<Vec<String>>>()
    else {
        return Target::Unknown;
    };
    let p: Vec<&str> = parts.iter().map(String::as_str).collect();
    match p.as_slice() {
        [] => Target::Root,
        ["principals"] => Target::Principals,
        ["addressbooks"] => Target::Homes,
        ["principals", u] => Target::Principal((*u).into()),
        ["addressbooks", u] => Target::Home((*u).into()),
        ["addressbooks", u, b] => Target::Book((*u).into(), (*b).into()),
        ["addressbooks", u, b, f] => Target::Card((*u).into(), (*b).into(), (*f).into()),
        ["calendars"] => Target::CalHomes,
        ["calendars", u] => Target::CalHome((*u).into()),
        ["calendars", u, c] => Target::Calendar((*u).into(), (*c).into()),
        ["calendars", u, c, f] => Target::Event((*u).into(), (*c).into(), (*f).into()),
        _ => Target::Unknown,
    }
}

pub(crate) fn principal_href(user: &str) -> String {
    format!("/dav/principals/{}/", xml::encode_segment(user))
}
fn home_href(user: &str) -> String {
    format!("/dav/addressbooks/{}/", xml::encode_segment(user))
}
fn book_href(user: &str, slug: &str) -> String {
    format!("{}{}/", home_href(user), xml::encode_segment(slug))
}
fn card_href(user: &str, slug: &str, name: &str) -> String {
    format!("{}{}", book_href(user, slug), xml::encode_segment(name))
}

fn sync_token(state: &State, book: &db::Book) -> String {
    sync_token_at(state, book, book.rev)
}

fn sync_token_at(state: &State, book: &db::Book, rev: i64) -> String {
    format!("urn:x-davit:sync:{}:{}-{rev}", state.sync_epoch, book.id)
}

/// A sync token for a collection of another kind (`kind` keeps a calendar's
/// token from ever being read as an address book's).
pub(crate) fn token_for(state: &State, kind: char, id: i64, rev: i64) -> String {
    format!("urn:x-davit:sync:{}:{kind}{id}-{rev}", state.sync_epoch)
}

/// The revision such a token names, if it is one for this collection.
pub(crate) fn token_rev(state: &State, kind: char, id: i64, current: i64, token: &str) -> Option<i64> {
    let (epoch, rest) = token.trim().strip_prefix("urn:x-davit:sync:")?.split_once(':')?;
    if epoch != state.sync_epoch {
        return None;
    }
    let (owner, rev) = rest.strip_prefix(kind)?.split_once('-')?;
    let rev: i64 = rev.parse().ok()?;
    (owner.parse::<i64>().ok()? == id && (0..=current).contains(&rev)).then_some(rev)
}

/// Says that an answer was cut short at the client's own limit and that
/// there is more to ask for (RFC 6578 §3.6, RFC 6352 §8.6.2).
pub(crate) fn truncated(href: &str) -> String {
    format!(
        "<D:response><D:href>{}</D:href><D:status>HTTP/1.1 507 Insufficient Storage</D:status>\
         <D:error><D:number-of-matches-within-limits/></D:error></D:response>",
        esc(href)
    )
}

/// `<limit><nresults>` under `parent`, in namespace `ns`.
pub(crate) fn nresults(parent: &Element, ns: &str) -> Option<usize> {
    parent.child(ns, "limit")?.child(ns, "nresults")?.text.trim().parse().ok()
}

/// The revision a client's token names, if it is a token for this book.
fn parse_token(state: &State, book: &db::Book, token: &str) -> Option<i64> {
    let (epoch, rest) = token.trim().strip_prefix("urn:x-davit:sync:")?.split_once(':')?;
    if epoch != state.sync_epoch {
        return None;
    }
    let (id, rev) = rest.split_once('-')?;
    let rev: i64 = rev.parse().ok()?;
    (id.parse::<i64>().ok()? == book.id && (0..=book.rev).contains(&rev)).then_some(rev)
}

// ---------------------------------------------------------- properties

enum Res<'a> {
    Root,
    Principal,
    Home,
    Book(&'a db::Book),
    Card(&'a db::CardMeta, Option<&'a str>),
}

pub(crate) type QName = (String, String);

pub(crate) fn q(ns: &str, name: &str) -> QName {
    (ns.to_string(), name.to_string())
}

fn tag(ns: &str, name: &str) -> (String, String) {
    match ns {
        DAV => (format!("D:{name}"), String::new()),
        CARD => (format!("C:{name}"), String::new()),
        CAL => (format!("CAL:{name}"), String::new()),
        CS => (format!("CS:{name}"), String::new()),
        other => (name.to_string(), format!(" xmlns=\"{}\"", esc(other))),
    }
}

pub(crate) fn wrap(ns: &str, name: &str, inner: &str) -> String {
    let (t, x) = tag(ns, name);
    if inner.is_empty() { format!("<{t}{x}/>") } else { format!("<{t}{x}>{inner}</{t}>") }
}

pub(crate) fn http_date(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .unwrap_or_default()
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string()
}

pub(crate) const PRIVILEGES: &str = "<D:privilege><D:read/></D:privilege><D:privilege><D:write/></D:privilege>\
<D:privilege><D:write-properties/></D:privilege><D:privilege><D:write-content/></D:privilege>\
<D:privilege><D:bind/></D:privilege><D:privilege><D:unbind/></D:privilege>\
<D:privilege><D:read-current-user-privilege-set/></D:privilege>";

const REPORTS: &str = "<D:supported-report><D:report><C:addressbook-multiget/></D:report></D:supported-report>\
<D:supported-report><D:report><C:addressbook-query/></D:report></D:supported-report>\
<D:supported-report><D:report><D:sync-collection/></D:report></D:supported-report>";

/// The value of one property, or `None` if the resource does not have it.
fn prop(state: &State, user: &db::User, res: &Res, ns: &str, name: &str) -> Option<String> {
    let href = |h: String| format!("<D:href>{}</D:href>", esc(&h));
    let inner = match (ns, name, res) {
        (DAV, "current-user-principal" | "principal-URL" | "owner", _) => href(principal_href(&user.username)),
        (DAV, "resourcetype", Res::Root | Res::Home) => "<D:collection/>".into(),
        (DAV, "resourcetype", Res::Principal) => "<D:principal/>".into(),
        (DAV, "resourcetype", Res::Book(_)) => "<D:collection/><C:addressbook/>".into(),
        (DAV, "resourcetype", Res::Card(..)) => String::new(),
        (DAV, "displayname", Res::Root) => "Davit".into(),
        (DAV, "displayname", Res::Principal) => {
            esc(if user.display_name.is_empty() { &user.username } else { &user.display_name })
        }
        (DAV, "displayname", Res::Home) => "Address books".into(),
        (DAV, "displayname", Res::Book(b)) => esc(&b.name),
        (DAV, "current-user-privilege-set", Res::Home | Res::Book(_) | Res::Card(..)) => PRIVILEGES.into(),
        (DAV, "principal-collection-set", _) => href("/dav/principals/".into()),
        (CARD, "addressbook-home-set", Res::Principal | Res::Root) => href(home_href(&user.username)),
        (CAL, "calendar-home-set", Res::Principal | Res::Root) => href(caldav::home_href(&user.username)),
        (CARD, "addressbook-description", Res::Book(b)) => esc(&b.description),
        // Only 3.0 is offered, so clients that can write either (DAVx5)
        // write the one every client can read (Apple's read nothing newer).
        // A 4.0 card is still accepted and stored as sent.
        (CARD, "supported-address-data", Res::Book(_)) => {
            "<C:address-data-type content-type=\"text/vcard\" version=\"3.0\"/>".into()
        }
        (CARD, "max-resource-size", Res::Book(_)) => state.cfg.max_card.to_string(),
        (CS, "getctag", Res::Book(b)) => format!("davit-{}-{}", state.sync_epoch, b.rev),
        (DAV, "sync-token", Res::Book(b)) => sync_token(state, b),
        (DAV, "supported-report-set", Res::Book(_)) => REPORTS.into(),
        (DAV, "getetag", Res::Card(m, _)) => format!("\"{}\"", m.etag),
        (DAV, "getcontenttype", Res::Card(..)) => "text/vcard; charset=utf-8".into(),
        (DAV, "getcontentlength", Res::Card(m, _)) => m.size.to_string(),
        (DAV, "getlastmodified", Res::Card(m, _)) => http_date(m.modified),
        (CARD, "address-data", Res::Card(_, Some(text))) => esc(text),
        _ => return None,
    };
    Some(wrap(ns, name, &inner))
}

/// What `allprop` returns for each kind of resource.
fn all_props(res: &Res) -> Vec<QName> {
    let names: &[(&str, &str)] = match res {
        Res::Root => &[(DAV, "resourcetype"), (DAV, "displayname"), (DAV, "current-user-principal")],
        Res::Principal => &[
            (DAV, "resourcetype"),
            (DAV, "displayname"),
            (DAV, "current-user-principal"),
            (DAV, "principal-URL"),
            (CARD, "addressbook-home-set"),
            (CAL, "calendar-home-set"),
        ],
        Res::Home => &[(DAV, "resourcetype"), (DAV, "displayname"), (DAV, "current-user-principal"), (DAV, "owner")],
        Res::Book(_) => &[
            (DAV, "resourcetype"),
            (DAV, "displayname"),
            (DAV, "current-user-principal"),
            (DAV, "owner"),
            (DAV, "current-user-privilege-set"),
            (DAV, "supported-report-set"),
            (DAV, "sync-token"),
            (CS, "getctag"),
            (CARD, "addressbook-description"),
            (CARD, "supported-address-data"),
            (CARD, "max-resource-size"),
        ],
        Res::Card(..) => &[
            (DAV, "resourcetype"),
            (DAV, "getetag"),
            (DAV, "getcontenttype"),
            (DAV, "getcontentlength"),
            (DAV, "getlastmodified"),
        ],
    };
    names.iter().map(|(n, m)| q(n, m)).collect()
}

pub(crate) enum Wanted {
    All,
    Names,
    Props(Vec<QName>),
}

/// Property names are echoed into the answer, so only ones that are safe to
/// write back as an element name are accepted.
pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

pub(crate) fn wanted_from(parent: &Element) -> Wanted {
    if parent.child(DAV, "propname").is_some() {
        return Wanted::Names;
    }
    match parent.child(DAV, "prop") {
        Some(p) => Wanted::Props(p.children.iter().filter(|c| plain_name(&c.name)).map(|c| q(&c.ns, &c.name)).collect()),
        None => Wanted::All,
    }
}

fn response(state: &State, user: &db::User, href: &str, res: &Res, wanted: &Wanted) -> String {
    respond(href, wanted, &all_props(res), |ns, name| prop(state, user, res, ns, name))
}

/// One `<response>` of a multi-status answer: the wanted properties of the
/// resource at `href`, found ones under 200 and unknown ones under 404.
/// `all` names what `allprop` covers; `lookup` gives a property's element,
/// or `None` if the resource does not have it.
pub(crate) fn respond(href: &str, wanted: &Wanted, all: &[QName], lookup: impl Fn(&str, &str) -> Option<String>) -> String {
    let mut found = String::new();
    let mut missing = String::new();
    match wanted {
        Wanted::Names => {
            for (ns, name) in all {
                found.push_str(&wrap(ns, name, ""));
            }
        }
        Wanted::All => {
            for (ns, name) in all {
                found.extend(lookup(ns, name));
            }
        }
        Wanted::Props(list) => {
            for (ns, name) in list {
                match lookup(ns, name) {
                    Some(x) => found.push_str(&x),
                    None => missing.push_str(&wrap(ns, name, "")),
                }
            }
        }
    }
    let mut out = format!("<D:response><D:href>{}</D:href>", esc(href));
    if !found.is_empty() || missing.is_empty() {
        out.push_str(&format!("<D:propstat><D:prop>{found}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>"));
    }
    if !missing.is_empty() {
        out.push_str(&format!(
            "<D:propstat><D:prop>{missing}</D:prop><D:status>HTTP/1.1 404 Not Found</D:status></D:propstat>"
        ));
    }
    out.push_str("</D:response>");
    out
}

pub(crate) fn gone(href: &str) -> String {
    format!("<D:response><D:href>{}</D:href><D:status>HTTP/1.1 404 Not Found</D:status></D:response>", esc(href))
}

pub(crate) fn multistatus(body: &str) -> Response {
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"{CARD}\" xmlns:CAL=\"{CAL}\" xmlns:CS=\"{CS}\">{body}</D:multistatus>"
    );
    (
        StatusCode::from_u16(MULTI_STATUS).unwrap(),
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    )
        .into_response()
}

/// An error with the precondition element clients look for.
pub(crate) fn precondition(status: StatusCode, element: &str) -> Response {
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<D:error xmlns:D=\"DAV:\" xmlns:C=\"{CARD}\" xmlns:CAL=\"{CAL}\">{element}</D:error>"
    );
    (status, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response()
}

pub(crate) fn plain(status: StatusCode, text: &str) -> Response {
    (status, text.to_string()).into_response()
}

fn server_error(e: &anyhow::Error) -> Response {
    tracing::error!("sync request failed: {e:#}");
    plain(StatusCode::INTERNAL_SERVER_ERROR, "Internal error")
}

// ------------------------------------------------------------- sign-in

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Basic realm=\"Davit\", charset=\"UTF-8\"")],
        "Sign in with your user name and a sync password from Davit's settings.",
    )
        .into_response()
}

/// Sync clients sign in with a sync (app) password, never the account
/// password: that one can be protected by a second step, which clients like
/// `DAVx5` cannot perform.
fn authenticate(state: &State, headers: &HeaderMap, client: &Client) -> Result<db::User, Response> {
    let Some((name, password)) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(auth::basic)
    else {
        return Err(unauthorized());
    };
    let now = db::now();
    let name = name.trim().to_ascii_lowercase();
    // Wrong guesses are counted per address, not per account: a lock on the
    // account would let anyone who knows a user name stop its owner's
    // phone from syncing, and a sync password is too long to guess anyway.
    let ip_key = format!("sync-ip:{}", client.ip);
    if let Err(wait) = state.limiter.check(&ip_key, now) {
        let mut res = plain(StatusCode::TOO_MANY_REQUESTS, "Too many wrong passwords. Try again later.");
        res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(u64::try_from(wait).unwrap_or(60)));
        return Err(res);
    }
    let conn = state.db.lock();
    let user = db::user_by_name(&conn, &name).map_err(|e| server_error(&e))?;
    let hash = auth::app_password_hash(&password);
    let matched = match &user {
        Some(u) => db::use_app_password(&conn, u.id, &hash, &client.ip, &client.agent).map_err(|e| server_error(&e))?,
        None => None,
    };
    match (user, matched) {
        (Some(u), Some(_)) => {
            state.limiter.clear(&ip_key);
            Ok(u)
        }
        (user, _) => {
            state.limiter.fail(&ip_key, now);
            // One line per failure, in a fixed shape a log watcher can match.
            tracing::warn!("auth failure kind=sync user={name:?} ip={}", client.ip);
            db::audit(&conn, user.as_ref().map(|u| (u.id, u.username.as_str())), &client.ip, &client.agent, "sync-denied", &name);
            Err(unauthorized())
        }
    }
}

// ------------------------------------------------------------- handler

/// The most XML a request may carry: far more than any real `PROPFIND` or
/// `REPORT`, far less than it takes to hurt.
const MAX_XML: usize = 1024 * 1024;

pub async fn handle(AxState(state): AxState<State>, Extension(client): Extension<Client>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let mut res = if parts.method == Method::OPTIONS {
        StatusCode::OK.into_response()
    } else {
        // Sign-in comes first: nothing of the body is read, let alone kept
        // in memory, for a client that has not proved who it is.
        match authenticate(&state, &parts.headers, &client) {
            Ok(user) => {
                let limit = if parts.method == Method::PUT { state.cfg.max_card } else { MAX_XML };
                match axum::body::to_bytes(body, limit).await {
                    Ok(body) => dispatch(&state, &user, &client, &parts.method, parts.uri.path(), &parts.headers, &body),
                    Err(_) if parts.method == Method::PUT => precondition(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        if parts.uri.path().starts_with("/dav/calendars/") { "<CAL:max-resource-size/>" } else { "<C:max-resource-size/>" },
                    ),
                    Err(_) => plain(StatusCode::PAYLOAD_TOO_LARGE, "The request is too large"),
                }
            }
            Err(res) => res,
        }
    };
    let h = res.headers_mut();
    h.insert("DAV", HeaderValue::from_static("1, 3, addressbook, calendar-access, extended-mkcol"));
    h.insert(header::ALLOW, HeaderValue::from_static(ALLOW));
    res
}

fn dispatch(
    state: &State,
    user: &db::User,
    client: &Client,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    body: &[u8],
) -> Response {
    let target = target(path);
    // Each account sees only its own part of the tree.
    let owner = match &target {
        Target::Principal(u)
        | Target::Home(u)
        | Target::Book(u, _)
        | Target::Card(u, _, _)
        | Target::CalHome(u)
        | Target::Calendar(u, _)
        | Target::Event(u, _, _) => Some(u.as_str()),
        Target::Root | Target::Principals | Target::Homes | Target::CalHomes | Target::Unknown => None,
    };
    if owner.is_some_and(|u| u != user.username) {
        return plain(StatusCode::FORBIDDEN, "That belongs to another account");
    }
    if target == Target::Unknown {
        return plain(StatusCode::NOT_FOUND, "Not found");
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return plain(StatusCode::BAD_REQUEST, "The request body is not UTF-8");
    };
    let conn = state.db.lock();
    // Calendars have their own handlers; everything above (sign-in, the
    // account's own tree, body limits) is shared.
    if matches!(target, Target::CalHomes | Target::CalHome(_) | Target::Calendar(..) | Target::Event(..)) {
        return caldav::dispatch(state, &conn, user, client, method.as_str(), &target, headers, text).unwrap_or_else(|e| server_error(&e));
    }
    let result = match method.as_str() {
        "PROPFIND" => propfind(state, &conn, user, &target, headers, text),
        "REPORT" => report(state, &conn, user, &target, text),
        "GET" | "HEAD" => get(&conn, user, &target, headers),
        "COPY" | "MOVE" => copy_or_move(&conn, user, client, &target, headers, method.as_str() == "MOVE"),
        "PUT" => put(&conn, user, client, &target, headers, text),
        "DELETE" => delete(&conn, user, client, &target, headers),
        "MKCOL" => mkcol(&conn, user, &target, text),
        "PROPPATCH" => proppatch(&conn, user, &target, text),
        _ => Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed")),
    };
    result.unwrap_or_else(|e| server_error(&e))
}

pub(crate) type Conn = rusqlite::Connection;
pub(crate) type Outcome = anyhow::Result<Response>;

pub(crate) fn not_found() -> Outcome {
    Ok(plain(StatusCode::NOT_FOUND, "Not found"))
}

pub(crate) fn bad_xml(e: &str) -> Outcome {
    Ok(plain(StatusCode::BAD_REQUEST, e))
}

fn propfind(state: &State, conn: &Conn, user: &db::User, target: &Target, headers: &HeaderMap, body: &str) -> Outcome {
    let wanted = if body.trim().is_empty() {
        Wanted::All
    } else {
        match xml::parse(body) {
            Ok(root) if root.is(DAV, "propfind") => wanted_from(&root),
            Ok(_) => return bad_xml("expected a propfind element"),
            Err(e) => return bad_xml(&e),
        }
    };
    // A missing Depth means "infinity" (RFC 4918 §9.1). Infinity is answered
    // as depth 1: clients ask per collection, and walking the whole tree in
    // one answer is what the RFC lets a server decline.
    let deep = headers.get("depth").and_then(|v| v.to_str().ok()).is_none_or(|d| d.trim() != "0");
    let name = &user.username;
    let mut out = String::new();
    match target {
        Target::Root => {
            out.push_str(&response(state, user, "/dav/", &Res::Root, &wanted));
            if deep {
                out.push_str(&response(state, user, "/dav/principals/", &Res::Root, &wanted));
                out.push_str(&response(state, user, "/dav/addressbooks/", &Res::Root, &wanted));
                out.push_str(&response(state, user, "/dav/calendars/", &Res::Root, &wanted));
            }
        }
        // Each answers under its own address and lists only this account.
        Target::Principals => {
            out.push_str(&response(state, user, "/dav/principals/", &Res::Root, &wanted));
            if deep {
                out.push_str(&response(state, user, &principal_href(name), &Res::Principal, &wanted));
            }
        }
        Target::Homes => {
            out.push_str(&response(state, user, "/dav/addressbooks/", &Res::Root, &wanted));
            if deep {
                out.push_str(&response(state, user, &home_href(name), &Res::Home, &wanted));
            }
        }
        Target::Principal(_) => out.push_str(&response(state, user, &principal_href(name), &Res::Principal, &wanted)),
        Target::Home(_) => {
            out.push_str(&response(state, user, &home_href(name), &Res::Home, &wanted));
            if deep {
                for b in db::books(conn, user.id)? {
                    out.push_str(&response(state, user, &book_href(name, &b.slug), &Res::Book(&b), &wanted));
                }
            }
        }
        Target::Book(_, slug) => {
            let Some(book) = db::book_by_slug(conn, user.id, slug)? else { return not_found() };
            out.push_str(&response(state, user, &book_href(name, slug), &Res::Book(&book), &wanted));
            if deep {
                for m in db::card_metas(conn, book.id)? {
                    out.push_str(&response(state, user, &card_href(name, slug, &m.href), &Res::Card(&m, None), &wanted));
                }
            }
        }
        Target::Card(_, slug, file) => {
            let Some(book) = db::book_by_slug(conn, user.id, slug)? else { return not_found() };
            let Some(card) = db::card_by_href(conn, book.id, file)? else { return not_found() };
            let meta = meta_of(&card);
            out.push_str(&response(state, user, &card_href(name, slug, file), &Res::Card(&meta, Some(&card.vcard)), &wanted));
        }
        Target::CalHomes | Target::CalHome(_) | Target::Calendar(..) | Target::Event(..) | Target::Unknown => return not_found(),
    }
    Ok(multistatus(&out))
}

fn meta_of(card: &db::Card) -> db::CardMeta {
    db::CardMeta {
        href: card.href.clone(),
        etag: card.etag.clone(),
        size: i64::try_from(card.vcard.len()).unwrap_or(i64::MAX),
        modified: card.modified,
    }
}

fn report(state: &State, conn: &Conn, user: &db::User, target: &Target, body: &str) -> Outcome {
    let Target::Book(_, slug) = target else {
        return Ok(plain(StatusCode::FORBIDDEN, "Reports run on an address book"));
    };
    let Some(book) = db::book_by_slug(conn, user.id, slug)? else { return not_found() };
    let root = match xml::parse(body) {
        Ok(r) => r,
        Err(e) => return bad_xml(&e),
    };
    let wanted = wanted_from(&root);
    let name = &user.username;
    let one = |card: &db::Card| {
        let meta = meta_of(card);
        response(state, user, &card_href(name, slug, &card.href), &Res::Card(&meta, Some(&card.vcard)), &wanted)
    };
    let mut out = String::new();
    if root.is(CARD, "addressbook-multiget") {
        let prefix = book_href(name, slug);
        for href in root.all(DAV, "href") {
            let raw = href.text.trim();
            // Clients may send a full URL; only the path matters.
            let path = raw.find("://").and_then(|i| raw[i + 3..].find('/').map(|j| &raw[i + 3 + j..])).unwrap_or(raw);
            let file = path.strip_prefix(prefix.as_str()).or_else(|| {
                // The same path with different percent-encoding.
                match self::target(path) {
                    Target::Card(u, b, _) if u == *name && b == *slug => path.rsplit('/').next(),
                    _ => None,
                }
            });
            let card = match file.and_then(xml::decode_path) {
                Some(f) => db::card_by_href(conn, book.id, &f)?,
                None => None,
            };
            match card {
                Some(c) => out.push_str(&one(&c)),
                None => out.push_str(&gone(raw)),
            }
        }
    } else if root.is(DAV, "sync-collection") {
        let token = root.child(DAV, "sync-token").map_or("", |t| t.text.trim());
        let since = if token.is_empty() {
            None
        } else {
            match parse_token(state, &book, token) {
                Some(rev) => Some(rev),
                None => return Ok(precondition(StatusCode::FORBIDDEN, "<D:valid-sync-token/>")),
            }
        };
        // A first sync has nothing to forget, so deletions are left out.
        let (changes, cut) = db::changes_page(conn, book.id, since.unwrap_or(0), since.is_some(), nresults(&root, DAV))?;
        let with_data = matches!(&wanted, Wanted::Props(p) if p.iter().any(|(n, m)| n == CARD && m == "address-data"));
        for change in &changes {
            match change {
                db::Change::Changed(m) if with_data => {
                    if let Some(c) = db::card_by_href(conn, book.id, &m.href)? {
                        out.push_str(&one(&c));
                    }
                }
                db::Change::Changed(m) => {
                    out.push_str(&response(state, user, &card_href(name, slug, &m.href), &Res::Card(m, None), &wanted));
                }
                db::Change::Deleted(href) => out.push_str(&gone(&card_href(name, slug, href))),
            }
        }
        // Cut short at the client's limit: the token names how far this
        // answer reaches, so the next request carries on from there.
        let token = match cut {
            Some(rev) => {
                out.push_str(&truncated(&book_href(name, slug)));
                sync_token_at(state, &book, rev)
            }
            None => sync_token(state, &book),
        };
        out.push_str(&format!("<D:sync-token>{}</D:sync-token>", esc(&token)));
    } else if root.is(CARD, "addressbook-query") {
        let filter = root.child(CARD, "filter");
        let limit = nresults(&root, CARD).unwrap_or(usize::MAX);
        let mut n = 0;
        for card in db::cards(conn, book.id)? {
            if n >= limit {
                out.push_str(&truncated(&book_href(name, slug)));
                break;
            }
            let matches = match (filter, vcard::parse_one(&card.vcard)) {
                (None, _) => true,
                (Some(f), Ok(parsed)) => filter_matches(f, &parsed),
                (Some(_), Err(_)) => false,
            };
            if matches {
                out.push_str(&one(&card));
                n += 1;
            }
        }
    } else {
        return Ok(precondition(StatusCode::FORBIDDEN, "<D:supported-report/>"));
    }
    Ok(multistatus(&out))
}

// ------------------------------------------------------- query filters

fn all_or_any(el: &Element, results: impl Iterator<Item = bool>) -> bool {
    let mut results = results.peekable();
    if results.peek().is_none() {
        return true;
    }
    // Every result is evaluated either way; filters have no side effects.
    if el.attr("test") == Some("allof") { results.all(|r| r) } else { results.any(|r| r) }
}

fn text_match(el: &Element, value: &str) -> bool {
    let needle = el.text.to_lowercase();
    let hay = value.to_lowercase();
    let hit = match el.attr("match-type").unwrap_or("contains") {
        "equals" => hay == needle,
        "starts-with" => hay.starts_with(&needle),
        "ends-with" => hay.ends_with(&needle),
        _ => hay.contains(&needle),
    };
    hit != (el.attr("negate-condition") == Some("yes"))
}

fn prop_filter(el: &Element, card: &vcard::VCard) -> bool {
    let name = el.attr("name").unwrap_or("").to_ascii_uppercase();
    let props: Vec<&vcard::Prop> = card.props.iter().filter(|p| p.name == name).collect();
    if el.child(CARD, "is-not-defined").is_some() {
        return props.is_empty();
    }
    if el.children.is_empty() {
        return !props.is_empty();
    }
    // The filter holds if any one instance of the property satisfies it.
    props.iter().any(|p| {
        let value = vcard::unescape(&p.value);
        let checks = el.children.iter().filter_map(|c| {
            if c.is(CARD, "text-match") {
                Some(text_match(c, &value))
            } else if c.is(CARD, "param-filter") {
                let pname = c.attr("name").unwrap_or("").to_ascii_uppercase();
                let values: Vec<&String> = p.params.iter().filter(|x| x.name == pname).flat_map(|x| &x.values).collect();
                Some(if c.child(CARD, "is-not-defined").is_some() {
                    values.is_empty()
                } else {
                    match c.child(CARD, "text-match") {
                        Some(tm) => values.iter().any(|v| text_match(tm, v)),
                        None => !values.is_empty(),
                    }
                })
            } else {
                None
            }
        });
        all_or_any(el, checks)
    })
}

fn filter_matches(filter: &Element, card: &vcard::VCard) -> bool {
    all_or_any(filter, filter.all(CARD, "prop-filter").map(|pf| prop_filter(pf, card)))
}

// ------------------------------------------------------ cards and books

pub(crate) fn etag_header(etag: &str) -> HeaderValue {
    HeaderValue::from_str(&format!("\"{etag}\"")).expect("etags are hex")
}

/// Does an `If-Match` / `If-None-Match` value name this `ETag`? `If-Match`
/// compares strongly: a weak tag (`W/"…"`) never matches (RFC 9110 §13.1.1).
pub(crate) fn names_etag(header: &str, etag: &str, strong: bool) -> bool {
    header.split(',').map(str::trim).any(|t| {
        if t == "*" {
            return true;
        }
        match t.strip_prefix("W/") {
            Some(weak) => !strong && weak.trim_matches('"') == etag,
            None => t.trim_matches('"') == etag,
        }
    })
}

fn get(conn: &Conn, user: &db::User, target: &Target, headers: &HeaderMap) -> Outcome {
    let Target::Card(_, slug, file) = target else {
        return Ok(plain(StatusCode::OK, "This is Davit's CardDAV endpoint. Point a sync client such as DAVx5 at it."));
    };
    let Some(book) = db::book_by_slug(conn, user.id, slug)? else { return not_found() };
    let Some(card) = db::card_by_href(conn, book.id, file)? else { return not_found() };
    // The client already holds this version: say so instead of sending it.
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|c| names_etag(c, &card.etag, false)) {
        let mut res = StatusCode::NOT_MODIFIED.into_response();
        res.headers_mut().insert(header::ETAG, etag_header(&card.etag));
        return Ok(res);
    }
    let mut res = (StatusCode::OK, card.vcard).into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/vcard; charset=utf-8"));
    h.insert(header::ETAG, etag_header(&card.etag));
    if let Ok(v) = HeaderValue::from_str(&http_date(card.modified)) {
        h.insert(header::LAST_MODIFIED, v);
    }
    Ok(res)
}

/// A short name for the client, for history and trash ("sync: `DAVx5`").
pub(crate) fn source(client: &Client) -> String {
    let app: String = client.agent.split(['/', ' ', '(']).next().unwrap_or("").chars().take(40).collect();
    if app.is_empty() { "sync".into() } else { format!("sync: {app}") }
}

fn put(conn: &Conn, user: &db::User, client: &Client, target: &Target, headers: &HeaderMap, body: &str) -> Outcome {
    let Target::Card(_, slug, file) = target else {
        return Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "Only contacts can be uploaded"));
    };
    let Some(book) = db::book_by_slug(conn, user.id, slug)? else {
        return Ok(plain(StatusCode::CONFLICT, "No such address book"));
    };
    let existing = db::card_by_href(conn, book.id, file)?;
    let header_of = |n: header::HeaderName| headers.get(n).and_then(|v| v.to_str().ok());
    // These checks are what stop two devices overwriting each other.
    if let Some(cond) = header_of(header::IF_MATCH)
        && !existing.as_ref().is_some_and(|c| names_etag(cond, &c.etag, true))
    {
        return Ok(plain(StatusCode::PRECONDITION_FAILED, "The contact changed on the server"));
    }
    if let Some(cond) = header_of(header::IF_NONE_MATCH)
        && existing.as_ref().is_some_and(|c| names_etag(cond, &c.etag, false))
    {
        return Ok(plain(StatusCode::PRECONDITION_FAILED, "A contact with this name exists"));
    }
    match db::put_card(conn, book.id, file, body, &source(client)) {
        Ok(put) => {
            let status = if put.created { StatusCode::CREATED } else { StatusCode::NO_CONTENT };
            let mut res = status.into_response();
            // Without an ETag the client fetches the card again, which it
            // must when the stored text differs from what it sent.
            if put.verbatim {
                res.headers_mut().insert(header::ETAG, etag_header(&put.etag));
            }
            Ok(res)
        }
        Err(db::PutError::Invalid(why)) => {
            tracing::info!("rejected upload of {file}: {why}");
            Ok(precondition(StatusCode::FORBIDDEN, "<C:valid-address-data/>"))
        }
        Err(db::PutError::UidConflict(other)) => Ok(precondition(
            StatusCode::CONFLICT,
            &format!("<C:no-uid-conflict><D:href>{}</D:href></C:no-uid-conflict>", esc(&card_href(&user.username, slug, &other))),
        )),
        Err(db::PutError::Other(e)) => Err(e),
    }
}

fn delete(conn: &Conn, user: &db::User, client: &Client, target: &Target, headers: &HeaderMap) -> Outcome {
    match target {
        Target::Card(_, slug, file) => {
            let Some(book) = db::book_by_slug(conn, user.id, slug)? else { return not_found() };
            let Some(card) = db::card_by_href(conn, book.id, file)? else { return not_found() };
            if let Some(cond) = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok())
                && !names_etag(cond, &card.etag, true)
            {
                return Ok(plain(StatusCode::PRECONDITION_FAILED, "The contact changed on the server"));
            }
            db::delete_card(conn, book.id, file, &source(client))?;
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        Target::Book(_, slug) => {
            let Some(book) = db::book_by_slug(conn, user.id, slug)? else { return not_found() };
            // Removing a book takes its trash and history with it, so a sync
            // client may only remove one that holds nothing, trash included.
            if db::books(conn, user.id)?.len() <= 1 || !db::delete_book(conn, book.id)? {
                return Ok(plain(
                    StatusCode::FORBIDDEN,
                    "Only an address book with no contacts and an empty trash can be deleted, and one must remain",
                ));
            }
            db::audit(conn, Some((user.id, &user.username)), &client.ip, &client.agent, "book-deleted", &book.name);
            Ok(StatusCode::NO_CONTENT.into_response())
        }
        _ => Ok(plain(StatusCode::FORBIDDEN, "That cannot be deleted")),
    }
}

/// `COPY` and `MOVE` of one contact, to another name or another of the
/// account's address books (RFC 4918 §9.8, §9.9).
fn copy_or_move(conn: &Conn, user: &db::User, client: &Client, from: &Target, headers: &HeaderMap, moving: bool) -> Outcome {
    let Target::Card(_, slug, file) = from else {
        return Ok(plain(StatusCode::FORBIDDEN, "Only contacts can be copied or moved"));
    };
    let Some(book) = db::book_by_slug(conn, user.id, slug)? else { return not_found() };
    let Some(card) = db::card_by_href(conn, book.id, file)? else { return not_found() };
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    let Some(dest) = text("destination") else {
        return Ok(plain(StatusCode::BAD_REQUEST, "A Destination header is needed"));
    };
    // A full URL or a path; only the path matters, and it must be the
    // account's own.
    let path = dest.find("://").and_then(|i| dest[i + 3..].find('/').map(|j| &dest[i + 3 + j..])).unwrap_or(dest);
    let Target::Card(owner, to_slug, to_file) = target(path) else {
        return Ok(plain(StatusCode::FORBIDDEN, "The destination must be a contact in one of your address books"));
    };
    if owner != user.username {
        return Ok(plain(StatusCode::FORBIDDEN, "That belongs to another account"));
    }
    let Some(to_book) = db::book_by_slug(conn, user.id, &to_slug)? else {
        return Ok(plain(StatusCode::CONFLICT, "No such address book"));
    };
    if to_book.id == book.id && to_file == *file {
        return Ok(plain(StatusCode::FORBIDDEN, "Source and destination are the same"));
    }
    let existed = db::card_by_href(conn, to_book.id, &to_file)?.is_some();
    if existed && text("overwrite").is_some_and(|o| o.eq_ignore_ascii_case("F")) {
        return Ok(plain(StatusCode::PRECONDITION_FAILED, "A contact with that name exists"));
    }
    let result = if moving {
        db::move_card(conn, book.id, file, to_book.id, &to_file, &source(client))
    } else {
        db::put_card(conn, to_book.id, &to_file, &card.vcard, &source(client))
    };
    match result {
        Ok(_) => Ok(if existed { StatusCode::NO_CONTENT } else { StatusCode::CREATED }.into_response()),
        Err(db::PutError::Invalid(_)) => Ok(plain(StatusCode::FORBIDDEN, "That name cannot be used")),
        // A copy beside its original would be two contacts with one UID.
        Err(db::PutError::UidConflict(other)) => Ok(precondition(
            StatusCode::CONFLICT,
            &format!("<C:no-uid-conflict><D:href>{}</D:href></C:no-uid-conflict>", esc(&card_href(&user.username, &to_slug, &other))),
        )),
        Err(db::PutError::Other(e)) => Err(e),
    }
}

/// `displayname` and `addressbook-description` from a `<prop>` element.
fn book_props(prop: Option<&Element>) -> (Option<String>, Option<String>) {
    let text = |ns, name| prop.and_then(|p| p.child(ns, name)).map(|e| e.text.trim().to_string());
    (text(DAV, "displayname"), text(CARD, "addressbook-description"))
}

fn mkcol(conn: &Conn, user: &db::User, target: &Target, body: &str) -> Outcome {
    let Target::Book(_, slug) = target else {
        return Ok(plain(StatusCode::FORBIDDEN, "Address books can only be created in your own collection"));
    };
    if db::book_by_slug(conn, user.id, slug)?.is_some() {
        return Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "That address book exists"));
    }
    if !db::valid_slug(slug) {
        return Ok(plain(StatusCode::FORBIDDEN, "Use letters, digits, '-', '_' and '.' in the address book's URL"));
    }
    let (mut name, mut description) = (None, None);
    if !body.trim().is_empty() {
        let root = match xml::parse(body) {
            Ok(r) => r,
            Err(e) => return bad_xml(&e),
        };
        let prop = root.child(DAV, "set").and_then(|s| s.child(DAV, "prop"));
        let is_book = prop
            .and_then(|p| p.child(DAV, "resourcetype"))
            .is_none_or(|rt| rt.child(CARD, "addressbook").is_some());
        if !is_book {
            return Ok(plain(StatusCode::FORBIDDEN, "Only address books can be created here"));
        }
        (name, description) = book_props(prop);
    }
    let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| slug.clone());
    db::create_book(conn, user.id, slug, &name, description.as_deref().unwrap_or(""))?;
    Ok(StatusCode::CREATED.into_response())
}

fn proppatch(conn: &Conn, user: &db::User, target: &Target, body: &str) -> Outcome {
    let Target::Book(_, slug) = target else {
        return Ok(plain(StatusCode::FORBIDDEN, "Only address book properties can be changed"));
    };
    let Some(book) = db::book_by_slug(conn, user.id, slug)? else { return not_found() };
    let root = match xml::parse(body) {
        Ok(r) => r,
        Err(e) => return bad_xml(&e),
    };
    let (mut ok, mut refused) = (String::new(), String::new());
    let mut name = None;
    let mut description = None;
    for action in &root.children {
        let removing = action.is(DAV, "remove");
        if !removing && !action.is(DAV, "set") {
            continue;
        }
        for p in action.child(DAV, "prop").map_or(&[][..], |p| &p.children[..]) {
            if !plain_name(&p.name) {
                continue;
            }
            let value = if removing { String::new() } else { p.text.trim().to_string() };
            if p.is(DAV, "displayname") && !value.is_empty() {
                name = Some(value);
                ok.push_str(&wrap(&p.ns, &p.name, ""));
            } else if p.is(CARD, "addressbook-description") {
                description = Some(value);
                ok.push_str(&wrap(&p.ns, &p.name, ""));
            } else {
                refused.push_str(&wrap(&p.ns, &p.name, ""));
            }
        }
    }
    // All or nothing, as WebDAV requires.
    let mut out = format!("<D:response><D:href>{}</D:href>", esc(&book_href(&user.username, slug)));
    if refused.is_empty() {
        if name.is_some() || description.is_some() {
            db::update_book(conn, book.id, name.as_deref(), description.as_deref())?;
        }
        out.push_str(&format!("<D:propstat><D:prop>{ok}</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>"));
    } else {
        out.push_str(&format!(
            "<D:propstat><D:prop>{refused}</D:prop><D:status>HTTP/1.1 403 Forbidden</D:status></D:propstat>"
        ));
        if !ok.is_empty() {
            out.push_str(&format!(
                "<D:propstat><D:prop>{ok}</D:prop><D:status>HTTP/1.1 424 Failed Dependency</D:status></D:propstat>"
            ));
        }
    }
    out.push_str("</D:response>");
    Ok(multistatus(&out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(target("/dav/"), Target::Root);
        assert_eq!(target("/dav"), Target::Root);
        assert_eq!(target("/dav/principals/"), Target::Principals);
        assert_eq!(target("/dav/addressbooks"), Target::Homes);
        assert_eq!(target("/dav/principals/ada/"), Target::Principal("ada".into()));
        assert_eq!(target("/dav/addressbooks/ada/contacts/"), Target::Book("ada".into(), "contacts".into()));
        assert_eq!(
            target("/dav/addressbooks/ada/contacts/a%20b.vcf"),
            Target::Card("ada".into(), "contacts".into(), "a b.vcf".into())
        );
        assert_eq!(target("/dav/addressbooks/ada/contacts/x/y"), Target::Unknown);
        assert_eq!(target("/dav/other"), Target::Unknown);
        assert_eq!(target("/dav/calendars/"), Target::CalHomes);
        assert_eq!(target("/dav/calendars/ada/"), Target::CalHome("ada".into()));
        assert_eq!(target("/dav/calendars/ada/work/"), Target::Calendar("ada".into(), "work".into()));
        assert_eq!(target("/dav/calendars/ada/work/a%20b.ics"), Target::Event("ada".into(), "work".into(), "a b.ics".into()));
        assert_eq!(target("/dav/calendars/ada/work/x/y"), Target::Unknown);
    }

    #[test]
    fn etag_conditions() {
        assert!(names_etag("\"abc\"", "abc", true));
        assert!(names_etag("W/\"x\", \"abc\"", "abc", true));
        assert!(names_etag("*", "abc", true));
        assert!(!names_etag("\"abd\"", "abc", true));
        assert!(!names_etag("W/\"abc\"", "abc", true), "If-Match is a strong comparison");
        assert!(names_etag("W/\"abc\"", "abc", false), "If-None-Match is a weak one");
    }

    #[test]
    fn filters() {
        let card = vcard::parse_one("BEGIN:VCARD\nVERSION:3.0\nFN:Ada Lovelace\nEMAIL;TYPE=WORK:ada@example.com\nEND:VCARD\n").unwrap();
        let f = |x: &str| {
            let root = xml::parse(&format!("<C:filter xmlns:C=\"{CARD}\" {x}</C:filter>")).unwrap();
            filter_matches(&root, &card)
        };
        assert!(f("><C:prop-filter name=\"FN\"><C:text-match match-type=\"contains\">love</C:text-match></C:prop-filter>"));
        assert!(!f("><C:prop-filter name=\"FN\"><C:text-match match-type=\"starts-with\">love</C:text-match></C:prop-filter>"));
        assert!(f("><C:prop-filter name=\"TEL\"><C:is-not-defined/></C:prop-filter>"));
        assert!(f("><C:prop-filter name=\"email\"/>"));
        assert!(f("><C:prop-filter name=\"EMAIL\"><C:param-filter name=\"TYPE\"><C:text-match>work</C:text-match></C:param-filter></C:prop-filter>"));
        assert!(!f(" test=\"allof\"><C:prop-filter name=\"FN\"/><C:prop-filter name=\"TEL\"/>"));
        assert!(f(" test=\"anyof\"><C:prop-filter name=\"FN\"/><C:prop-filter name=\"TEL\"/>"));
    }
}
