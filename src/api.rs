//! The JSON API behind the web UI (`/api/...`).
//!
//! Every handler except sign-in and health takes an `Auth`, which only
//! exists for a valid session, and every lookup of a book or card is scoped
//! to that session's account (`book_of`, `card_of`).

use std::collections::{HashMap, HashSet};

use axum::body::{Body, Bytes};
use axum::extract::{FromRequestParts, Path, Query, Request, State as AxState};
use axum::http::request::Parts;
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Extension, Json, Router};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::guard::Client;
use crate::{State, about, auth, backup, contact, db, fetch, labels, photo, vcard};

// --------------------------------------------------------------- errors

pub struct ApiError {
    status: StatusCode,
    body: Value,
}

pub(crate) fn err(status: StatusCode, message: &str) -> ApiError {
    ApiError { status, body: json!({ "error": message }) }
}

pub(crate) fn bad(message: &str) -> ApiError {
    err(StatusCode::BAD_REQUEST, message)
}

pub(crate) fn missing() -> ApiError {
    err(StatusCode::NOT_FOUND, "Not found.")
}

impl ApiError {
    pub(crate) fn new(status: StatusCode, body: Value) -> Self {
        Self { status, body }
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::error!("request failed: {e:#}");
        err(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong on the server.")
    }
}

impl From<db::PutError> for ApiError {
    fn from(e: db::PutError) -> Self {
        match e {
            db::PutError::Other(e) => e.into(),
            other => bad(&other.to_string()),
        }
    }
}

pub(crate) type R<T = Json<Value>> = Result<T, ApiError>;

pub(crate) fn ok(v: Value) -> R {
    Ok(Json(v))
}

// ----------------------------------------------------------------- auth

pub struct Auth {
    pub user: db::User,
    pub session_id: i64,
    pub client: Client,
}

impl Auth {
    pub(crate) fn who(&self) -> Option<(i64, &str)> {
        Some((self.user.id, self.user.username.as_str()))
    }

    pub(crate) fn audit(&self, conn: &Connection, action: &str, detail: &str) {
        db::audit(conn, self.who(), &self.client.ip, &self.client.agent, action, detail);
    }

    fn admin(&self) -> Result<(), ApiError> {
        if self.user.is_admin { Ok(()) } else { Err(err(StatusCode::FORBIDDEN, "Only an administrator can do that.")) }
    }
}

impl FromRequestParts<State> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &State) -> Result<Self, ApiError> {
        let denied = || err(StatusCode::UNAUTHORIZED, "Please sign in.");
        let client = parts.extensions.get::<Client>().cloned().ok_or_else(denied)?;
        let token = parts
            .headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|h| auth::cookie(h, auth::SESSION_COOKIE))
            .ok_or_else(denied)?;
        let conn = state.db.lock();
        let ttl = state.cfg.session_days * 86400;
        let session = db::session_by_token(&conn, &auth::sha256_hex(token), ttl, &client.ip)?.ok_or_else(denied)?;
        let user = db::user_by_id(&conn, session.user_id)?.ok_or_else(denied)?;
        Ok(Self { user, session_id: session.id, client })
    }
}

/// Cross-site request protection. The session cookie is `SameSite=Strict`
/// already; on top of that, anything that changes data must carry a header
/// that another site cannot add, and a matching `Origin` when one is sent.
async fn csrf(req: Request, next: Next) -> Response {
    if !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        let h = req.headers();
        let text = |n: header::HeaderName| h.get(n).and_then(|v| v.to_str().ok());
        let origin_ok = match text(header::ORIGIN) {
            None => true,
            Some(origin) => {
                let origin_host = origin.split_once("://").map_or(origin, |(_, rest)| rest);
                // Same host and port, exactly: another port is another site.
                text(header::HOST).is_some_and(|host| origin_host.eq_ignore_ascii_case(host))
            }
        };
        if !origin_ok || h.get("x-davit").is_none() {
            return err(StatusCode::FORBIDDEN, "Request refused (cross-site check).").into_response();
        }
    }
    next.run(req).await
}

pub fn routes(state: State) -> Router<State> {
    Router::new()
        .route("/health", get(health))
        // The one request with a body that is read before sign-in.
        .route("/login", post(login).layer(axum::extract::DefaultBodyLimit::max(16 * 1024)))
        .route("/logout", post(logout))
        .route("/session", get(session))
        .route("/books", post(create_book))
        .route("/books/{b}", put(update_book).delete(delete_book))
        .route("/books/{b}/contacts", get(list).post(create_contact))
        .route("/books/{b}/delete", post(delete_contacts))
        .route("/books/{b}/star", post(star))
        .route("/books/{b}/move", post(move_contacts))
        .route("/books/{b}/labels", post(create_label))
        .route("/books/{b}/labels/apply", post(apply_labels))
        .route("/books/{b}/labels/rename", post(rename_label))
        .route("/books/{b}/labels/delete", post(delete_label))
        .route("/books/{b}/duplicates", get(duplicates))
        .route("/books/{b}/merge", post(merge))
        .route("/books/{b}/photo-links", get(photo_links))
        .route("/books/{b}/photo-links/fetch", post(fetch_photo_links))
        .route("/books/{b}/vcard4", get(vcard4_count).post(vcard4_convert))
        .route("/books/{b}/junk", get(junk_count).post(junk_clean))
        .route("/books/{b}/import", post(import))
        .route("/books/{b}/export", get(export))
        .route("/books/{b}/trash", get(trash))
        .route("/books/{b}/trash/restore", post(restore_trash))
        .route("/books/{b}/trash/purge", post(purge_trash))
        .route("/contacts/{id}", get(get_contact).put(update_contact))
        .route("/contacts/{id}/photo", get(get_photo).put(put_photo).delete(delete_photo))
        .route("/contacts/{id}/vcard", get(download_vcard))
        .route("/contacts/{id}/qr", get(qr))
        .route("/contacts/{id}/history", get(history))
        .route("/history/{id}", get(history_entry))
        .route("/history/{id}/restore", post(restore_history))
        .route("/account", put(update_account))
        .route("/account/me", put(set_me))
        .route("/account/password", post(change_password))
        .route("/account/security", get(security))
        .route("/account/totp/start", post(totp_start))
        .route("/account/totp/enable", post(totp_enable))
        .route("/account/totp/disable", post(totp_disable))
        .route("/account/app-passwords", post(create_app_password))
        .route("/account/app-passwords/{id}", delete(delete_app_password))
        .route("/account/sessions/{id}", delete(delete_session))
        .route("/users", get(users).post(create_user))
        .route("/users/{id}", delete(delete_user))
        .route("/users/{id}/password", post(set_user_password))
        .route("/users/{id}/two-step-off", post(user_two_step_off))
        .route("/server", get(server))
        .route("/backups", get(backups).post(create_backup))
        .route("/backups/upload", post(upload_backup))
        .route("/backups/restore", post(restore_backup))
        .route("/backups/{name}", get(download_backup).delete(delete_backup))
        .merge(crate::calapi::routes())
        .merge(crate::dash::routes())
        .merge(crate::subs::routes())
        .merge(crate::feeds::routes())
        .merge(crate::mail::routes())
        .fallback(|| async { missing() })
        .layer(middleware::from_fn(csrf))
        .with_state(state)
}

async fn health() -> R {
    ok(json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }))
}

// -------------------------------------------------------------- sign-in

#[derive(Deserialize)]
struct LoginBody {
    username: String,
    password: String,
    #[serde(default)]
    code: String,
}

/// A hash to check against when the account does not exist, so a wrong user
/// name takes as long as a wrong password.
fn decoy_hash() -> &'static str {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HASH.get_or_init(|| auth::hash_password("decoy").unwrap_or_default())
}

fn session_cookie(value: &str, max_age: i64, https: bool) -> HeaderValue {
    let secure = if https { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}",
        auth::SESSION_COOKIE
    ))
    .expect("cookie values are ASCII")
}

async fn login(AxState(state): AxState<State>, Extension(client): Extension<Client>, Json(body): Json<LoginBody>) -> R<Response> {
    let now = db::now();
    let name = body.username.trim().to_ascii_lowercase();
    // Web and sync count wrong guesses separately: a phone retrying an old
    // sync password must not lock its owner out of the website.
    // They are counted per address, not per account: a lock on the account
    // would let anyone who knows a user name keep its owner out.
    let ip_key = format!("web-ip:{}", client.ip);
    if let Err(wait) = state.limiter.check(&ip_key, now) {
        let mins = (wait + 59) / 60;
        return Err(err(
            StatusCode::TOO_MANY_REQUESTS,
            &format!("Too many wrong attempts. Try again in {mins} minute{}.", if mins == 1 { "" } else { "s" }),
        ));
    }
    let user = db::user_by_name(&state.db.lock(), &name)?;
    let hash = user.as_ref().map_or_else(|| decoy_hash().to_string(), |u| u.password_hash.clone());
    let password = body.password.clone();
    let password_ok = tokio::task::spawn_blocking(move || auth::verify_password(&password, &hash))
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    let deny = |state: &State, detail: &str| {
        state.limiter.fail(&ip_key, now);
        tracing::warn!("auth failure kind=web user={name:?} ip={}", client.ip);
        let conn = state.db.lock();
        db::audit(&conn, user.as_ref().map(|u| (u.id, u.username.as_str())), &client.ip, &client.agent, "login-denied", detail);
    };
    let Some(u) = user.as_ref().filter(|_| password_ok) else {
        deny(&state, &name);
        return Err(err(StatusCode::UNAUTHORIZED, "Wrong user name or password."));
    };
    if u.totp_enabled {
        let code = body.code.trim();
        if code.is_empty() {
            return Err(ApiError {
                status: StatusCode::UNAUTHORIZED,
                body: json!({ "error": "Enter the code from your authenticator app.", "needCode": true }),
            });
        }
        let conn = state.db.lock();
        // Read again under the lock: of two sign-ins racing with the same
        // code, the second must see that the first has used it.
        let Some(u) = db::user_by_id(&conn, u.id)? else {
            return Err(err(StatusCode::UNAUTHORIZED, "Wrong user name or password."));
        };
        let step = u.totp_secret.as_deref().and_then(|s| auth::verify_totp(s, code, now, u.totp_last_step));
        if let Some(step) = step {
            db::set_totp_step(&conn, u.id, step)?;
        } else if let Some(rest) = auth::use_recovery_code(&u.recovery, code) {
            db::set_recovery(&conn, u.id, &rest)?;
            db::audit(&conn, Some((u.id, &u.username)), &client.ip, &client.agent, "recovery-code-used", "");
        } else {
            drop(conn);
            deny(&state, "wrong code");
            return Err(ApiError {
                status: StatusCode::UNAUTHORIZED,
                body: json!({ "error": "That code is not right.", "needCode": true }),
            });
        }
    }
    state.limiter.clear(&ip_key);
    let token = auth::new_token();
    let ttl = state.cfg.session_days * 86400;
    {
        let conn = state.db.lock();
        db::create_session(&conn, u.id, &auth::sha256_hex(&token), ttl, &client.ip, &client.agent)?;
        db::audit(&conn, Some((u.id, &u.username)), &client.ip, &client.agent, "login", "");
    }
    let mut res = Json(json!({ "ok": true })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie(&token, ttl, client.https));
    Ok(res)
}

async fn logout(AxState(state): AxState<State>, auth: Auth) -> R<Response> {
    {
        let conn = state.db.lock();
        db::delete_session(&conn, auth.user.id, auth.session_id)?;
        auth.audit(&conn, "logout", "");
    }
    let mut res = Json(json!({ "ok": true })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, session_cookie("", 0, auth.client.https));
    Ok(res)
}

fn books_json(conn: &Connection, user_id: i64) -> anyhow::Result<Value> {
    let mut out = Vec::new();
    for b in db::books(conn, user_id)? {
        out.push(json!({ "id": b.id, "slug": b.slug, "name": b.name, "description": b.description }));
    }
    Ok(Value::Array(out))
}

async fn session(AxState(state): AxState<State>, auth: Auth) -> R {
    let conn = state.db.lock();
    let settings: Value = serde_json::from_str(&auth.user.settings).unwrap_or_else(|_| json!({}));
    let me = db::me_card(&conn, &auth.user)?
        .map(|(id, name, etag, has_photo)| json!({ "id": id, "name": name, "etag": etag, "hasPhoto": has_photo }));
    ok(json!({
        "user": {
            "username": auth.user.username,
            "displayName": auth.user.display_name,
            "admin": auth.user.is_admin,
            "totp": auth.user.totp_enabled,
            "me": me,
        },
        "books": books_json(&conn, auth.user.id)?,
        "settings": settings,
        "version": env!("CARGO_PKG_VERSION"),
        "trashDays": state.cfg.trash_days,
    }))
}

// ---------------------------------------------------------------- books

fn book_of(conn: &Connection, auth: &Auth, id: i64) -> Result<db::Book, ApiError> {
    db::book(conn, auth.user.id, id)?.ok_or_else(missing)
}

fn card_of(conn: &Connection, auth: &Auth, id: i64) -> Result<db::Card, ApiError> {
    db::card(conn, auth.user.id, id)?.ok_or_else(missing)
}

/// The cards with these ids, all of which must be in `book`.
fn cards_in(conn: &Connection, auth: &Auth, book: &db::Book, ids: &[i64]) -> Result<Vec<db::Card>, ApiError> {
    let mut out = Vec::with_capacity(ids.len());
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(*id) {
            continue;
        }
        let card = card_of(conn, auth, *id)?;
        if card.book_id != book.id {
            return Err(missing());
        }
        out.push(card);
    }
    Ok(out)
}

fn clean_name(name: &str, what: &str) -> Result<String, ApiError> {
    let n = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if n.is_empty() || n.chars().count() > 80 {
        return Err(bad(&format!("{what} needs a name of up to 80 characters.")));
    }
    Ok(n)
}

#[derive(Deserialize)]
struct BookBody {
    name: String,
    #[serde(default)]
    description: Option<String>,
}

async fn create_book(AxState(state): AxState<State>, auth: Auth, Json(body): Json<BookBody>) -> R {
    let name = clean_name(&body.name, "An address book")?;
    let conn = state.db.lock();
    let book = db::create_book_named(&conn, auth.user.id, &name)?;
    ok(json!({ "id": book.id, "books": books_json(&conn, auth.user.id)? }))
}

async fn update_book(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<BookBody>) -> R {
    let name = clean_name(&body.name, "An address book")?;
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    db::update_book(&conn, book.id, Some(&name), body.description.as_deref())?;
    ok(json!({ "books": books_json(&conn, auth.user.id)? }))
}

async fn delete_book(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    if db::books(&conn, auth.user.id)?.len() <= 1 {
        return Err(bad("This is your only address book."));
    }
    if db::card_count(&conn, book.id)? > 0 {
        return Err(bad("Move or delete this address book's contacts first."));
    }
    if !db::delete_book(&conn, book.id)? {
        return Err(bad("This address book's trash still holds contacts. Restore them or empty its trash first; deleting the address book would remove them for good."));
    }
    auth.audit(&conn, "book-deleted", &book.name);
    ok(json!({ "books": books_json(&conn, auth.user.id)? }))
}

// ------------------------------------------------------------- contacts

async fn list(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let groups = labels::groups(&conn, book.id)?;
    let member = labels::memberships(&groups);
    let mut contacts = db::summaries(&conn, book.id)?;
    let mut names: Vec<String> = db::empty_labels(&conn, book.id)?;
    names.extend(groups.iter().map(|g| g.name.clone()));
    for c in &mut contacts {
        c.labels = labels::merged(&c.labels, member.get(c.uid.as_str()));
        names.extend(c.labels.iter().cloned());
    }
    let mut seen = HashSet::new();
    names.retain(|n| seen.insert(n.to_lowercase()));
    names.sort_by_key(|n| n.to_lowercase());
    let trash: i64 = conn
        .query_row("SELECT COUNT(*) FROM trash WHERE book_id = ?1", [book.id], |r| r.get(0))
        .map_err(anyhow::Error::from)?;
    ok(json!({ "rev": book.rev, "contacts": contacts, "labels": names, "trash": trash }))
}

fn contact_json(conn: &Connection, card: &db::Card) -> Result<Value, ApiError> {
    let parsed = vcard::parse_one(&card.vcard).map_err(|e| anyhow::anyhow!("stored card {} is unreadable: {}", card.id, e.0))?;
    let mut v = contact::view(&parsed);
    let groups = labels::groups(conn, card.book_id)?;
    v.labels = labels::merged(&v.labels, labels::memberships(&groups).get(card.uid.as_str()));
    Ok(json!({
        "id": card.id,
        "bookId": card.book_id,
        "etag": card.etag,
        "modified": card.modified,
        "contact": v,
    }))
}

async fn get_contact(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    let card = card_of(&conn, &auth, id)?;
    Ok(Json(contact_json(&conn, &card)?))
}

#[derive(Deserialize)]
struct SaveBody {
    #[serde(default)]
    etag: String,
    contact: contact::View,
}

fn has_substance(v: &contact::View) -> bool {
    let filled = |s: &String| !s.trim().is_empty();
    [&v.full_name, &v.given, &v.family, &v.middle, &v.company, &v.nickname].into_iter().any(filled)
        || v.emails.iter().chain(&v.phones).any(|i| filled(&i.value))
}

const EMPTY_CONTACT: &str = "Add a name, a company, an email address or a phone number.";
const CONFLICT: &str = "This contact was changed somewhere else while you were editing. Reload it to see the current version.";

pub(crate) fn conflict() -> ApiError {
    ApiError { status: StatusCode::CONFLICT, body: json!({ "error": CONFLICT, "conflict": true }) }
}

async fn create_contact(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<SaveBody>) -> R {
    if !has_substance(&body.contact) {
        return Err(bad(EMPTY_CONTACT));
    }
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let groups = labels::groups(&conn, book.id)?;
    let (in_groups, as_categories): (Vec<String>, Vec<String>) = body
        .contact
        .labels
        .iter()
        .cloned()
        .partition(|l| groups.iter().any(|g| g.name.eq_ignore_ascii_case(l)));
    let mut v = body.contact;
    v.labels = as_categories;
    let mut card = contact::create(&v).map_err(|e| bad(&e))?;
    contact::touch_rev(&mut card);
    let href = format!("{}.vcf", card.uid().unwrap_or_default());
    let put = db::put_card(&conn, book.id, &href, &card.to_text(), "web")?;
    for l in &v.labels {
        db::remove_label(&conn, book.id, l)?;
    }
    let stored = card_of(&conn, &auth, put.id)?;
    if !in_groups.is_empty() {
        labels::apply(&conn, book.id, std::slice::from_ref(&stored), &in_groups, &[], "web")?;
    }
    Ok(Json(contact_json(&conn, &stored)?))
}

async fn update_contact(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<SaveBody>) -> R {
    if !has_substance(&body.contact) {
        return Err(bad(EMPTY_CONTACT));
    }
    let conn = state.db.lock();
    let card = card_of(&conn, &auth, id)?;
    // The same check sync clients get: never overwrite a newer version.
    if body.etag != card.etag {
        return Err(conflict());
    }
    let mut parsed = vcard::parse_one(&card.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
    let categories_now = contact::view(&parsed).labels;
    let mut v = body.contact;
    v.labels = labels::set_for_contact(&conn, card.book_id, &card.uid, &categories_now, &v.labels, "web")?;
    contact::apply(&mut parsed, &v).map_err(|e| bad(&e))?;
    if parsed.to_text() != card.vcard {
        contact::touch_rev(&mut parsed);
        db::put_card(&conn, card.book_id, &card.href, &parsed.to_text(), "web")?;
    }
    let fresh = card_of(&conn, &auth, id)?;
    Ok(Json(contact_json(&conn, &fresh)?))
}

#[derive(Deserialize)]
struct Ids {
    #[serde(default)]
    ids: Vec<i64>,
    #[serde(default)]
    all: bool,
}

async fn delete_contacts(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<Ids>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let cards = cards_in(&conn, &auth, &book, &body.ids)?;
    let mut trashed = Vec::new();
    for c in &cards {
        trashed.extend(db::delete_card(&conn, book.id, &c.href, "web")?);
    }
    ok(json!({ "trash": trashed }))
}

#[derive(Deserialize)]
struct StarBody {
    ids: Vec<i64>,
    starred: bool,
}

async fn star(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<StarBody>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    for c in cards_in(&conn, &auth, &book, &body.ids)? {
        let mut parsed = vcard::parse_one(&c.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
        if contact::set_starred(&mut parsed, body.starred) {
            contact::touch_rev(&mut parsed);
            db::put_card(&conn, book.id, &c.href, &parsed.to_text(), "web")?;
        }
    }
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct MoveBody {
    ids: Vec<i64>,
    to: i64,
}

async fn move_contacts(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<MoveBody>) -> R {
    let conn = state.db.lock();
    let from = book_of(&conn, &auth, b)?;
    let to = book_of(&conn, &auth, body.to)?;
    if from.id == to.id {
        return Err(bad("The contacts are already in that address book."));
    }
    let cards = cards_in(&conn, &auth, &from, &body.ids)?;
    let mut moved = 0;
    for c in &cards {
        if db::card_by_uid(&conn, to.id, &c.uid)?.is_some() {
            continue;
        }
        let href = if db::card_by_href(&conn, to.id, &c.href)?.is_some() {
            format!("{}.vcf", uuid::Uuid::new_v4())
        } else {
            c.href.clone()
        };
        db::put_card(&conn, to.id, &href, &c.vcard, "web: moved")?;
        db::delete_card(&conn, from.id, &c.href, &format!("web: moved to {}", to.name))?;
        moved += 1;
    }
    ok(json!({ "moved": moved, "skipped": cards.len() - moved }))
}

// --------------------------------------------------------------- labels

fn clean_label(name: &str) -> Result<String, ApiError> {
    let n = clean_name(name, "A label")?;
    if n.eq_ignore_ascii_case(contact::STARRED) {
        return Err(bad("That name is reserved for starred contacts."));
    }
    Ok(n)
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

async fn create_label(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<NameBody>) -> R {
    let name = clean_label(&body.name)?;
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    db::add_label(&conn, book.id, &name)?;
    ok(json!({ "name": name }))
}

#[derive(Deserialize)]
struct ApplyBody {
    ids: Vec<i64>,
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    remove: Vec<String>,
}

async fn apply_labels(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<ApplyBody>) -> R {
    let add = body.add.iter().map(|l| clean_label(l)).collect::<Result<Vec<_>, _>>()?;
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let cards = cards_in(&conn, &auth, &book, &body.ids)?;
    labels::apply(&conn, book.id, &cards, &add, &body.remove, "web")?;
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct RenameBody {
    from: String,
    to: String,
}

async fn rename_label(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<RenameBody>) -> R {
    let to = clean_label(&body.to)?;
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    labels::rename(&conn, book.id, &body.from, &to, "web")?;
    ok(json!({ "name": to }))
}

async fn delete_label(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<NameBody>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    labels::delete(&conn, book.id, &body.name, "web")?;
    ok(json!({ "ok": true }))
}

// ---------------------------------------------------------------- photo

async fn get_photo(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R<Response> {
    let conn = state.db.lock();
    let card = card_of(&conn, &auth, id)?;
    let parsed = vcard::parse_one(&card.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
    let (_, bytes) = contact::photo(&parsed).ok_or_else(missing)?;
    let mime = photo::safe_type(&bytes).ok_or_else(missing)?;
    // The address carries the card's version, so the answer never changes.
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=31536000, immutable")], bytes).into_response())
}

#[derive(Deserialize)]
struct EtagQuery {
    #[serde(default)]
    etag: String,
}

fn change_card(
    state: &State,
    auth: &Auth,
    id: i64,
    etag: &str,
    change: impl FnOnce(&mut vcard::VCard),
) -> R {
    let conn = state.db.lock();
    let card = card_of(&conn, auth, id)?;
    if !etag.is_empty() && etag != card.etag {
        return Err(conflict());
    }
    let mut parsed = vcard::parse_one(&card.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
    change(&mut parsed);
    contact::touch_rev(&mut parsed);
    db::put_card(&conn, card.book_id, &card.href, &parsed.to_text(), "web")?;
    let fresh = card_of(&conn, auth, id)?;
    Ok(Json(contact_json(&conn, &fresh)?))
}

async fn put_photo(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Query(q): Query<EtagQuery>, body: Bytes) -> R {
    if body.len() > 25 * 1024 * 1024 {
        return Err(bad("That picture is too large (25 MB at most)."));
    }
    let jpeg = tokio::task::spawn_blocking(move || photo::normalize(&body))
        .await
        .map_err(|e| anyhow::anyhow!(e))?
        .map_err(|e| bad(&e))?;
    change_card(&state, &auth, id, &q.etag, |card| contact::set_photo(card, &jpeg))
}

async fn delete_photo(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Query(q): Query<EtagQuery>) -> R {
    change_card(&state, &auth, id, &q.etag, |card| card.remove_all("PHOTO"))
}

// ---------------------------------------------------------- photo links

/// Contacts in `book` after id `after` whose photo is only a web link, as
/// (card, link).
fn linked_photos(conn: &Connection, auth: &Auth, book: &db::Book, after: i64) -> Result<Vec<(db::Card, String)>, ApiError> {
    let mut out = Vec::new();
    for id in db::photo_link_candidates(conn, book.id, after)? {
        let card = card_of(conn, auth, id)?;
        if let Ok(parsed) = vcard::parse_one(&card.vcard)
            && let Some(link) = contact::photo_link(&parsed)
        {
            out.push((card, link));
        }
    }
    Ok(out)
}

async fn photo_links(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    ok(json!({ "count": linked_photos(&conn, &auth, &book, 0)?.len() }))
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: i64,
}

/// How many linked photos one request downloads; the page asks again from
/// `next` until there are none left, showing progress in between.
const PHOTO_LINKS_PER_REQUEST: usize = 6;

/// Downloads the next few linked photos and stores each inside its card, so
/// the contact no longer depends on the link staying alive.
async fn fetch_photo_links(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<After>) -> R {
    let (batch, more) = {
        let conn = state.db.lock();
        let book = book_of(&conn, &auth, b)?;
        let mut all = linked_photos(&conn, &auth, &book, body.after)?;
        let more = all.len() > PHOTO_LINKS_PER_REQUEST;
        all.truncate(PHOTO_LINKS_PER_REQUEST);
        (all, more)
    };
    let next = batch.last().map(|(c, _)| c.id).filter(|_| more);
    let mut saved = 0;
    let mut failed = Vec::new();
    for (card, link) in batch {
        let outcome = match tokio::task::spawn_blocking(move || fetch::picture(&link)).await.map_err(|e| anyhow::anyhow!(e))? {
            // The ETag makes sure a change that arrived meanwhile is not overwritten.
            Ok(jpeg) => change_card(&state, &auth, card.id, &card.etag, |c| contact::set_photo(c, &jpeg))
                .map(|_| ())
                .map_err(|_| "The contact changed while its photo was downloading; try again.".to_string()),
            Err(reason) => Err(reason),
        };
        match outcome {
            Ok(()) => saved += 1,
            Err(reason) => failed.push(json!({ "id": card.id, "name": card.name, "reason": reason })),
        }
    }
    if saved > 0 {
        tracing::info!(user = %auth.user.username, saved, failed = failed.len(), "linked photos downloaded");
    }
    ok(json!({ "saved": saved, "failed": failed, "next": next }))
}

// --------------------------------------------------------- vCard 4.0

/// The cards in `book` written as vCard 4.0, parsed.
fn vcard4_cards(conn: &Connection, book: &db::Book) -> anyhow::Result<Vec<(db::Card, vcard::VCard)>> {
    Ok(db::cards(conn, book.id)?
        .into_iter()
        .filter_map(|c| vcard::parse_one(&c.vcard).ok().filter(vcard::VCard::is_v4).map(|parsed| (c, parsed)))
        .collect())
}

async fn vcard4_count(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    ok(json!({ "count": vcard4_cards(&conn, &book)?.len() }))
}

/// Rewrites the book's vCard 4.0 cards as 3.0, at the owner's request. The
/// earlier version of each stays in its history.
async fn vcard4_convert(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let cards = vcard4_cards(&conn, &book)?;
    let converted = db::atomic(&conn, || -> anyhow::Result<usize> {
        let mut n = 0;
        for (card, mut parsed) in cards {
            if vcard::downgrade_to_30(&mut parsed) {
                contact::touch_rev(&mut parsed);
                db::put_card(&conn, book.id, &card.href, &parsed.to_text(), "web: converted to vCard 3.0")
                    .map_err(|e| anyhow::anyhow!("{}: {e}", card.name))?;
                n += 1;
            }
        }
        Ok(n)
    })?;
    auth.audit(&conn, "converted-to-vcard-3", &format!("{converted} contacts"));
    ok(json!({ "converted": converted }))
}

// ------------------------------------------------- invisible characters

/// The cards in `book` that hold junk characters, already cleaned.
fn junk_cards(conn: &Connection, book: &db::Book) -> anyhow::Result<Vec<(db::Card, vcard::VCard)>> {
    Ok(db::cards(conn, book.id)?
        .into_iter()
        // Cheap test first: most cards have none and need not be parsed.
        .filter(|c| c.vcard.contains(vcard::is_junk))
        .filter_map(|c| {
            let mut parsed = vcard::parse_one(&c.vcard).ok()?;
            (vcard::strip_junk(&mut parsed) > 0).then_some((c, parsed))
        })
        .collect())
}

async fn junk_count(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let cards = junk_cards(&conn, &book)?;
    let names: Vec<&str> = cards.iter().take(8).map(|(c, _)| c.name.as_str()).collect();
    ok(json!({ "count": cards.len(), "names": names }))
}

/// Takes invisible junk characters out of the book's contacts, at the
/// owner's request. The earlier version of each stays in its history.
async fn junk_clean(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let cards = junk_cards(&conn, &book)?;
    let cleaned = db::atomic(&conn, || -> anyhow::Result<usize> {
        for (card, parsed) in &cards {
            let mut parsed = parsed.clone();
            contact::touch_rev(&mut parsed);
            db::put_card(&conn, book.id, &card.href, &parsed.to_text(), "web: cleaned invisible characters")
                .map_err(|e| anyhow::anyhow!("{}: {e}", card.name))?;
        }
        Ok(cards.len())
    })?;
    auth.audit(&conn, "invisible-characters-cleaned", &format!("{cleaned} contacts"));
    ok(json!({ "cleaned": cleaned }))
}

// ------------------------------------------------------ export and share

pub(crate) fn file_name(name: &str) -> String {
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).take(60).collect();
    let safe = safe.trim_matches('_').to_string();
    if safe.is_empty() { "contact".into() } else { safe }
}

fn vcf_download(name: &str, text: String) -> Response {
    let disposition = format!("attachment; filename=\"{}.vcf\"", file_name(name));
    (
        [
            (header::CONTENT_TYPE, "text/vcard; charset=utf-8".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        text,
    )
        .into_response()
}

async fn download_vcard(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R<Response> {
    let conn = state.db.lock();
    let card = card_of(&conn, &auth, id)?;
    Ok(vcf_download(&card.name, card.vcard))
}

#[derive(Deserialize)]
struct ExportQuery {
    ids: Option<String>,
    label: Option<String>,
}

async fn export(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Query(q): Query<ExportQuery>) -> R<Response> {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let (cards, name) = if let Some(ids) = q.ids.as_deref().filter(|s| !s.is_empty()) {
        let ids: Vec<i64> = ids.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        (cards_in(&conn, &auth, &book, &ids)?, "contacts".to_string())
    } else if let Some(label) = q.label.as_deref().filter(|s| !s.is_empty()) {
        let groups = labels::groups(&conn, book.id)?;
        let member = labels::memberships(&groups);
        let mut picked = Vec::new();
        for c in db::cards(&conn, book.id)? {
            if c.is_group {
                continue;
            }
            let Ok(parsed) = vcard::parse_one(&c.vcard) else { continue };
            let all = labels::merged(&contact::view(&parsed).labels, member.get(c.uid.as_str()));
            if all.iter().any(|l| l.eq_ignore_ascii_case(label)) {
                picked.push(c);
            }
        }
        (picked, label.to_string())
    } else {
        // Everything, group cards included: a complete copy of the book.
        (db::cards(&conn, book.id)?, book.name.clone())
    };
    let mut text = String::new();
    for c in &cards {
        text.push_str(&c.vcard);
        if !c.vcard.ends_with('\n') {
            text.push_str("\r\n");
        }
    }
    auth.audit(&conn, "export", &format!("{} contacts", cards.len()));
    Ok(vcf_download(&name, text))
}

/// A QR code another phone can scan to add the contact: name, numbers,
/// addresses and company only, to keep the code readable.
async fn qr(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R<Response> {
    let conn = state.db.lock();
    let card = card_of(&conn, &auth, id)?;
    let parsed = vcard::parse_one(&card.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
    let v = contact::view(&parsed);
    let mut slim = vcard::VCard::new("3.0");
    let parts = [v.family.clone(), v.given.clone(), v.middle.clone(), v.prefix.clone(), v.suffix.clone()];
    slim.props.push(vcard::Prop::new("N", vcard::join(&parts, ';')));
    slim.props.push(vcard::Prop::new("FN", vcard::escape(&card.name)));
    if !v.company.is_empty() {
        slim.props.push(vcard::Prop::new("ORG", vcard::escape(&v.company)));
    }
    if !v.title.is_empty() {
        slim.props.push(vcard::Prop::new("TITLE", vcard::escape(&v.title)));
    }
    for p in v.phones.iter().take(3) {
        slim.props.push(vcard::Prop::new("TEL", p.value.clone()));
    }
    for e in v.emails.iter().take(3) {
        slim.props.push(vcard::Prop::new("EMAIL", e.value.clone()));
    }
    for u in v.urls.iter().take(1) {
        slim.props.push(vcard::Prop::new("URL", u.value.clone()));
    }
    let code = qrcode::QrCode::new(slim.to_text().as_bytes()).map_err(|_| bad("This contact has too much text for a QR code."))?;
    let svg = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(260, 260)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();
    Ok(([(header::CONTENT_TYPE, "image/svg+xml")], svg).into_response())
}

// -------------------------------------------------------------- history

async fn history(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    let card = card_of(&conn, &auth, id)?;
    ok(json!({ "versions": db::history(&conn, card.book_id, &card.uid)? }))
}

async fn history_entry(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    let h = db::history_entry(&conn, auth.user.id, id)?.ok_or_else(missing)?;
    let parsed = vcard::parse_one(&h.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
    ok(json!({ "id": h.id, "saved": h.saved, "source": h.source, "contact": contact::view(&parsed) }))
}

async fn restore_history(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    let h = db::history_entry(&conn, auth.user.id, id)?.ok_or_else(missing)?;
    let card = db::card_by_uid(&conn, h.book_id, &h.uid)?.ok_or_else(|| bad("That contact no longer exists. Look in the trash."))?;
    // Stored with a fresh REV so clients see it as the newest version.
    let mut parsed = vcard::parse_one(&h.vcard).map_err(|e| anyhow::anyhow!(e.0))?;
    contact::touch_rev(&mut parsed);
    db::put_card(&conn, h.book_id, &card.href, &parsed.to_text(), "web: restored version")?;
    let fresh = card_of(&conn, &auth, card.id)?;
    Ok(Json(contact_json(&conn, &fresh)?))
}

// ------------------------------------------------------ merge duplicates

fn find(parent: &mut [usize], i: usize) -> usize {
    let mut root = i;
    while parent[root] != root {
        root = parent[root];
    }
    let mut cur = i;
    while parent[cur] != root {
        let next = parent[cur];
        parent[cur] = root;
        cur = next;
    }
    root
}

/// Whether two display names could belong to one person: the same first
/// word ("Sam Lee" / "Sam L."), or one made of words from the other
/// ("Lee" / "Sam Lee").
fn names_agree(a: &str, b: &str) -> bool {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    a.first() == b.first() || a.iter().all(|w| b.contains(w)) || b.iter().all(|w| a.contains(w))
}

/// Sets of contacts that look like the same person: the same name, or a
/// shared email address or phone number under names that agree. A shared
/// number alone is not enough: households and offices share numbers, and
/// merging two people is worse than missing a duplicate.
pub(crate) fn duplicate_sets(list: &[db::Summary]) -> Vec<Vec<i64>> {
    let mut parent: Vec<usize> = (0..list.len()).collect();
    // What each contact matches on, and its name; "" for a card that is
    // shown under its own email or number because it has no real name.
    let mut names: Vec<String> = Vec::with_capacity(list.len());
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, c) in list.iter().enumerate() {
        let nameless = c.emails.iter().chain(&c.phones).any(|x| x.eq_ignore_ascii_case(&c.name));
        let name = if nameless { String::new() } else { c.name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase() };
        if !name.is_empty() {
            by_key.entry(format!("n:{name}")).or_default().push(i);
        }
        names.push(name);
        for e in &c.emails {
            by_key.entry(format!("e:{}", e.to_lowercase())).or_default().push(i);
        }
        for p in &c.phones {
            let digits: String = p.chars().filter(char::is_ascii_digit).collect();
            if digits.len() >= 7 {
                // The last nine digits: the same number with or without a
                // country code.
                by_key.entry(format!("p:{}", &digits[digits.len().saturating_sub(9)..])).or_default().push(i);
            }
        }
    }
    for (key, members) in &by_key {
        for (n, &i) in members.iter().enumerate() {
            for &j in &members[..n] {
                if key.starts_with("n:") || names[i].is_empty() || names[j].is_empty() || names_agree(&names[i], &names[j]) {
                    let (a, b) = (find(&mut parent, i), find(&mut parent, j));
                    parent[a] = b;
                }
            }
        }
    }
    let mut sets: HashMap<usize, Vec<i64>> = HashMap::new();
    for (i, c) in list.iter().enumerate() {
        let root = find(&mut parent, i);
        sets.entry(root).or_default().push(c.id);
    }
    let mut groups: Vec<Vec<i64>> = sets.into_values().filter(|g| g.len() > 1).collect();
    for g in &mut groups {
        g.sort_unstable();
    }
    groups.sort();
    groups
}

async fn duplicates(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    ok(json!({ "groups": duplicate_sets(&db::summaries(&conn, book.id)?) }))
}

async fn merge(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<Ids>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let cards = cards_in(&conn, &auth, &book, &body.ids)?;
    if cards.len() < 2 {
        return Err(bad("Choose at least two contacts to merge."));
    }
    let parsed: Vec<vcard::VCard> = cards
        .iter()
        .map(|c| vcard::parse_one(&c.vcard).map_err(|e| anyhow::anyhow!(e.0)))
        .collect::<Result<_, _>>()?;
    // Labels held in group cards follow the contacts being folded in.
    let groups = labels::groups(&conn, book.id)?;
    let member = labels::memberships(&groups);
    let inherited: Vec<String> = cards[1..]
        .iter()
        .flat_map(|c| member.get(c.uid.as_str()).into_iter().flatten())
        .map(|s| (*s).to_string())
        .collect();
    let mut merged = contact::merge(&parsed[0], &parsed[1..]);
    contact::touch_rev(&mut merged);
    db::put_card(&conn, book.id, &cards[0].href, &merged.to_text(), "web: merged")?;
    for c in &cards[1..] {
        db::delete_card(&conn, book.id, &c.href, &format!("web: merged into {}", cards[0].name))?;
    }
    let primary = card_of(&conn, &auth, cards[0].id)?;
    if !inherited.is_empty() {
        labels::apply(&conn, book.id, std::slice::from_ref(&primary), &inherited, &[], "web: merged")?;
    }
    ok(json!({ "id": primary.id }))
}

// --------------------------------------------------------------- import

#[derive(Deserialize)]
struct ImportQuery {
    label: Option<String>,
}

/// Cuts a file into its `BEGIN:VCARD … END:VCARD` blocks, so one unreadable
/// card does not sink the rest.
fn vcard_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    let mut depth = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim().to_ascii_uppercase();
        if t == "BEGIN:VCARD" {
            depth += 1;
            if depth == 1 {
                current = Some(String::new());
            }
        }
        if let Some(c) = current.as_mut() {
            c.push_str(line);
        }
        if t == "END:VCARD" && depth > 0 {
            depth -= 1;
            if depth == 0 {
                blocks.extend(current.take());
            }
        }
    }
    // A last card without END:VCARD is reported, not dropped.
    blocks.extend(current);
    blocks
}

fn href_for(conn: &Connection, book_id: i64, uid: &str) -> anyhow::Result<String> {
    let simple = uid.len() <= 100 && uid.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'));
    let candidate = format!("{uid}.vcf");
    if simple && !uid.starts_with('.') && db::card_by_href(conn, book_id, &candidate)?.is_none() {
        Ok(candidate)
    } else {
        Ok(format!("{}.vcf", uuid::Uuid::new_v4()))
    }
}

async fn import(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Query(q): Query<ImportQuery>, body: Bytes) -> R {
    let text = String::from_utf8(body.to_vec())
        .map_err(|_| bad("That file is not UTF-8 text. Export it again as a vCard (.vcf) file."))?;
    let label = match q.label.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
        Some(l) => Some(clean_label(l)?),
        None => None,
    };
    let blocks = vcard_blocks(&text);
    if blocks.is_empty() {
        return Err(bad("No contacts found. Davit imports vCard (.vcf) files."));
    }
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let (mut created, mut updated, mut unchanged) = (0, 0, 0);
    let mut failed: Vec<String> = Vec::new();
    // One transaction: a single write to disk instead of one per contact,
    // and a server fault midway leaves the book as it was. A contact that
    // cannot be read is reported and skipped; the rest still go in.
    db::atomic(&conn, || -> anyhow::Result<()> {
        for (n, block) in blocks.iter().enumerate() {
            let mut card = match vcard::parse_one(block) {
                Ok(c) => c,
                Err(e) => {
                    failed.push(format!("Contact {}: {}", n + 1, e.0));
                    continue;
                }
            };
            vcard::upgrade_from_21(&mut card);
            let v = contact::view(&card);
            // Google marks every contact "myContacts"; as a label it is noise.
            let mut wanted: Vec<String> = v.labels.iter().filter(|l| l.as_str() != "myContacts").cloned().collect();
            if let Some(l) = &label
                && !card.is_group()
                && !wanted.iter().any(|w| w.eq_ignore_ascii_case(l))
            {
                wanted.push(l.clone());
            }
            if wanted != v.labels {
                contact::set_categories(&mut card, &wanted, v.starred);
            }
            let uid = if let Some(u) = card.uid() { u } else {
                let u = uuid::Uuid::new_v4().to_string();
                card.props.push(vcard::Prop::new("UID", u.clone()));
                u
            };
            let existing = db::card_by_uid(&conn, book.id, &uid)?;
            let href = match &existing {
                Some(c) => c.href.clone(),
                None => href_for(&conn, book.id, &uid)?,
            };
            let text = card.to_text();
            match db::put_card(&conn, book.id, &href, &text, "import") {
                Ok(put) if put.created => created += 1,
                Ok(put) if existing.as_ref().is_some_and(|c| c.etag == put.etag) => unchanged += 1,
                Ok(_) => updated += 1,
                Err(db::PutError::Other(e)) => return Err(e),
                Err(e) => failed.push(format!("{}: {e}", if v.full_name.is_empty() { format!("Contact {}", n + 1) } else { v.full_name.clone() })),
            }
        }
        Ok(())
    })?;
    auth.audit(&conn, "import", &format!("{created} new, {updated} updated, {} failed", failed.len()));
    let failed_count = failed.len();
    failed.truncate(25);
    ok(json!({ "created": created, "updated": updated, "unchanged": unchanged, "failed": failed, "failedCount": failed_count }))
}

// ---------------------------------------------------------------- trash

async fn trash(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let rows = db::trash(&conn, book.id)?;
    let items: Vec<Value> = rows
        .iter()
        .map(|t| {
            let idx = vcard::parse_one(&t.vcard).map(|c| contact::index(&c)).unwrap_or_default();
            json!({
                "id": t.id, "name": t.name, "deleted": t.deleted, "source": t.source,
                "emails": idx.emails.lines().collect::<Vec<_>>(), "phones": idx.phones.lines().collect::<Vec<_>>(),
                "group": idx.is_group,
            })
        })
        .collect();
    ok(json!({ "items": items }))
}

async fn restore_trash(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<Ids>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let mut restored = Vec::new();
    for id in &body.ids {
        restored.extend(db::restore_trash(&conn, book.id, *id)?);
    }
    ok(json!({ "restored": restored }))
}

async fn purge_trash(AxState(state): AxState<State>, auth: Auth, Path(b): Path<i64>, Json(body): Json<Ids>) -> R {
    let conn = state.db.lock();
    let book = book_of(&conn, &auth, b)?;
    let ids: Vec<i64> = if body.all { db::trash(&conn, book.id)?.iter().map(|t| t.id).collect() } else { body.ids };
    let n = db::purge_trash(&conn, book.id, &ids)?;
    auth.audit(&conn, "trash-emptied", &format!("{n} contacts deleted for good"));
    ok(json!({ "deleted": n }))
}

// -------------------------------------------------------------- account

#[derive(Deserialize)]
struct MeBody {
    #[serde(default, rename = "contactId")]
    contact_id: Option<i64>,
}

/// Marks one of the account's own contacts as its owner, or clears the
/// mark. Only the link is stored: the contact is not changed, and neither
/// are the user name, the display name or the password.
async fn set_me(AxState(state): AxState<State>, auth: Auth, Json(body): Json<MeBody>) -> R {
    let conn = state.db.lock();
    let uid = match body.contact_id {
        Some(id) => {
            let card = card_of(&conn, &auth, id)?;
            if card.is_group {
                return Err(bad("That is a label, not a person."));
            }
            Some(card.uid)
        }
        None => None,
    };
    db::set_me(&conn, auth.user.id, uid.as_deref())?;
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct AccountBody {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default, rename = "displayName")]
    display_name_camel: Option<String>,
    #[serde(default)]
    settings: Option<Value>,
}

async fn update_account(AxState(state): AxState<State>, auth: Auth, Json(body): Json<AccountBody>) -> R {
    let name = body.display_name_camel.or(body.display_name).unwrap_or_else(|| auth.user.display_name.clone());
    let name: String = name.trim().chars().take(80).collect();
    let settings = match body.settings {
        Some(s) if s.is_object() => {
            let text = s.to_string();
            if text.len() > 16_384 {
                return Err(bad("Too many settings."));
            }
            text
        }
        Some(_) => return Err(bad("Settings must be an object.")),
        None => auth.user.settings.clone(),
    };
    db::set_profile(&state.db.lock(), auth.user.id, &name, &settings)?;
    ok(json!({ "ok": true }))
}

async fn verify_current(state: &State, auth: &Auth, password: String) -> Result<(), ApiError> {
    let now = db::now();
    let key = format!("web-user:{}", auth.user.username);
    if state.limiter.check(&key, now).is_err() {
        return Err(err(StatusCode::TOO_MANY_REQUESTS, "Too many wrong attempts. Try again later."));
    }
    let hash = auth.user.password_hash.clone();
    let good = tokio::task::spawn_blocking(move || auth::verify_password(&password, &hash))
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    if good {
        state.limiter.clear(&key);
        Ok(())
    } else {
        state.limiter.fail(&key, now);
        Err(err(StatusCode::FORBIDDEN, "Your current password is not right."))
    }
}

#[derive(Deserialize)]
struct PasswordBody {
    current: String,
    new: String,
}

async fn change_password(AxState(state): AxState<State>, auth: Auth, Json(body): Json<PasswordBody>) -> R {
    if body.new.chars().count() < auth::MIN_PASSWORD {
        return Err(bad(&format!("Use at least {} characters.", auth::MIN_PASSWORD)));
    }
    verify_current(&state, &auth, body.current).await?;
    let new = body.new;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&new)).await.map_err(|e| anyhow::anyhow!(e))??;
    let conn = state.db.lock();
    db::set_password(&conn, auth.user.id, &hash)?;
    // Every other browser is signed out; sync passwords are separate.
    db::delete_sessions(&conn, auth.user.id, Some(auth.session_id))?;
    auth.audit(&conn, "password-changed", "");
    ok(json!({ "ok": true }))
}

async fn security(AxState(state): AxState<State>, auth: Auth) -> R {
    let conn = state.db.lock();
    let sessions: Vec<Value> = db::sessions_for(&conn, auth.user.id)?
        .into_iter()
        .map(|s| {
            let current = s.id == auth.session_id;
            let mut v = serde_json::to_value(s).unwrap_or_default();
            v["current"] = json!(current);
            v
        })
        .collect();
    ok(json!({
        "totp": auth.user.totp_enabled,
        "recoveryLeft": auth.user.recovery.lines().count(),
        "appPasswords": db::app_passwords(&conn, auth.user.id)?,
        "sessions": sessions,
        "audit": db::audit_for(&conn, &auth.user, 200)?,
    }))
}

async fn totp_start(AxState(state): AxState<State>, auth: Auth) -> R {
    if auth.user.totp_enabled {
        return Err(bad("Two-step sign-in is already on."));
    }
    let secret = auth::new_totp_secret();
    let uri = auth::totp_uri(&auth.user.username, &secret);
    let qr = qrcode::QrCode::new(uri.as_bytes())
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .build();
    state.pending_totp.lock().insert(auth.user.id, (secret.clone(), db::now()));
    ok(json!({ "secret": secret, "uri": uri, "qr": qr }))
}

#[derive(Deserialize)]
struct CodeBody {
    code: String,
}

async fn totp_enable(AxState(state): AxState<State>, auth: Auth, Json(body): Json<CodeBody>) -> R {
    let now = db::now();
    let pending = state.pending_totp.lock().get(&auth.user.id).cloned();
    let Some((secret, started)) = pending.filter(|(_, t)| now - t < 900) else {
        return Err(bad("Setup timed out. Start again."));
    };
    let Some(step) = auth::verify_totp(&secret, &body.code, now, 0) else {
        return Err(bad("That code is not right. Check the app and try again."));
    };
    let _ = started;
    let (codes, stored) = auth::new_recovery_codes();
    let conn = state.db.lock();
    db::set_totp(&conn, auth.user.id, Some(&secret), true, &stored)?;
    db::set_totp_step(&conn, auth.user.id, step)?;
    db::delete_sessions(&conn, auth.user.id, Some(auth.session_id))?;
    auth.audit(&conn, "two-step-enabled", "");
    state.pending_totp.lock().remove(&auth.user.id);
    ok(json!({ "recovery": codes }))
}

#[derive(Deserialize)]
struct ConfirmBody {
    password: String,
}

async fn totp_disable(AxState(state): AxState<State>, auth: Auth, Json(body): Json<ConfirmBody>) -> R {
    verify_current(&state, &auth, body.password).await?;
    let conn = state.db.lock();
    db::set_totp(&conn, auth.user.id, None, false, "")?;
    auth.audit(&conn, "two-step-disabled", "");
    ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
struct LabelBody {
    label: String,
}

async fn create_app_password(AxState(state): AxState<State>, auth: Auth, Json(body): Json<LabelBody>) -> R {
    let label = clean_name(&body.label, "A sync password")?;
    let (shown, hash) = auth::new_app_password();
    let conn = state.db.lock();
    let id = db::create_app_password(&conn, auth.user.id, &label, &hash)?;
    auth.audit(&conn, "sync-password-created", &label);
    ok(json!({ "id": id, "password": shown, "username": auth.user.username }))
}

async fn delete_app_password(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    if !db::delete_app_password(&conn, auth.user.id, id)? {
        return Err(missing());
    }
    auth.audit(&conn, "sync-password-revoked", "");
    ok(json!({ "ok": true }))
}

async fn delete_session(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>) -> R {
    let conn = state.db.lock();
    db::delete_session(&conn, auth.user.id, id)?;
    auth.audit(&conn, "session-ended", "");
    ok(json!({ "ok": true }))
}

// -------------------------------------------------------------- backups

// --------------------------------------------------------------- people
//
// An administrator can add and remove accounts and help someone back in.
// They cannot read another account's contacts through any of this. Every
// change asks for the administrator's own password again, so a browser left
// signed in is not enough to take over or delete an account.

async fn users(AxState(state): AxState<State>, auth: Auth) -> R {
    auth.admin()?;
    ok(json!({ "users": db::accounts(&state.db.lock())?, "you": auth.user.id }))
}

#[derive(Deserialize)]
struct UserBody {
    #[serde(default)]
    username: String,
    /// The password for the account being created or reset.
    #[serde(default)]
    password: String,
    /// The administrator's own password.
    #[serde(default)]
    confirm: String,
}

async fn hash_new_password(password: String) -> Result<String, ApiError> {
    if password.chars().count() < auth::MIN_PASSWORD {
        return Err(bad(&format!("Use at least {} characters for the password.", auth::MIN_PASSWORD)));
    }
    Ok(tokio::task::spawn_blocking(move || auth::hash_password(&password)).await.map_err(|e| anyhow::anyhow!(e))??)
}

/// The account an administrative request is about; never the
/// administrator's own, which is managed under Account and Security.
fn other_user(conn: &Connection, auth: &Auth, id: i64) -> Result<db::User, ApiError> {
    if id == auth.user.id {
        return Err(bad("Manage your own account under Account and Security."));
    }
    db::user_by_id(conn, id)?.ok_or_else(missing)
}

async fn create_user(AxState(state): AxState<State>, auth: Auth, Json(body): Json<UserBody>) -> R {
    auth.admin()?;
    let name = body.username.trim().to_ascii_lowercase();
    if !db::valid_username(&name) {
        return Err(bad("User names use a-z, 0-9, '-', '_' and '.', up to 32 characters."));
    }
    if db::user_by_name(&state.db.lock(), &name)?.is_some() {
        return Err(bad("That user name is taken."));
    }
    let hash = hash_new_password(body.password).await?;
    verify_current(&state, &auth, body.confirm).await?;
    let conn = state.db.lock();
    let id = db::create_user(&conn, &name, &hash, false)?;
    auth.audit(&conn, "account-created", &name);
    ok(json!({ "id": id, "username": name }))
}

async fn set_user_password(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<UserBody>) -> R {
    auth.admin()?;
    let user = other_user(&state.db.lock(), &auth, id)?;
    let hash = hash_new_password(body.password).await?;
    verify_current(&state, &auth, body.confirm).await?;
    let conn = state.db.lock();
    db::set_password(&conn, user.id, &hash)?;
    // Whoever was signed in with the old password is signed out.
    db::delete_sessions(&conn, user.id, None)?;
    auth.audit(&conn, "account-password-set", &user.username);
    db::audit(&conn, Some((user.id, &user.username)), &auth.client.ip, &auth.client.agent, "password-changed", "by an administrator");
    ok(json!({ "ok": true }))
}

async fn user_two_step_off(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<UserBody>) -> R {
    auth.admin()?;
    let user = other_user(&state.db.lock(), &auth, id)?;
    verify_current(&state, &auth, body.confirm).await?;
    let conn = state.db.lock();
    db::set_totp(&conn, user.id, None, false, "")?;
    auth.audit(&conn, "account-two-step-off", &user.username);
    db::audit(&conn, Some((user.id, &user.username)), &auth.client.ip, &auth.client.agent, "two-step-disabled", "by an administrator");
    ok(json!({ "ok": true }))
}

/// Deletes an account with all its contacts. A backup is written first, so
/// the one way back exists before anything is removed.
async fn delete_user(AxState(state): AxState<State>, auth: Auth, Path(id): Path<i64>, Json(body): Json<UserBody>) -> R {
    auth.admin()?;
    let user = other_user(&state.db.lock(), &auth, id)?;
    if body.username.trim() != user.username {
        return Err(bad("Type the account's user name to confirm."));
    }
    verify_current(&state, &auth, body.confirm).await?;
    let st = state.clone();
    let backup = tokio::task::spawn_blocking(move || {
        let _guard = st.backup_lock.blocking_lock();
        backup::create_live(&st.db, &st.cfg.backup_dir(), st.cfg.backup_passphrase.as_deref(), "before-account-delete")
    })
    .await
    .map_err(|e| anyhow::anyhow!(e))??;
    let conn = state.db.lock();
    db::delete_user(&conn, user.id)?;
    auth.audit(&conn, "account-deleted", &format!("{} (backup {backup})", user.username));
    ok(json!({ "backup": backup }))
}

/// The Server tab: how full the server is and what this build is made of.
async fn server(AxState(state): AxState<State>, auth: Auth) -> R {
    auth.admin()?;
    let status = about::status(&state.db.lock(), &state.cfg)?;
    ok(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "status": status,
        "libraries": about::libraries(),
        "advisories": about::advisories(),
    }))
}

async fn backups(AxState(state): AxState<State>, auth: Auth) -> R {
    auth.admin()?;
    ok(json!({
        "backups": backup::list(&state.cfg.backup_dir())?,
        "encrypted": state.cfg.backup_passphrase.is_some(),
        "everyHours": state.cfg.backup_every_hours,
        "keep": state.cfg.backup_keep,
    }))
}

async fn create_backup(AxState(state): AxState<State>, auth: Auth) -> R {
    auth.admin()?;
    let st = state.clone();
    let name = tokio::task::spawn_blocking(move || {
        let _guard = st.backup_lock.blocking_lock();
        backup::create_live(&st.db, &st.cfg.backup_dir(), st.cfg.backup_passphrase.as_deref(), "manual")
    })
    .await
    .map_err(|e| anyhow::anyhow!(e))??;
    auth.audit(&state.db.lock(), "backup-created", &name);
    ok(json!({ "name": name }))
}

fn backup_path(state: &State, name: &str) -> Result<std::path::PathBuf, ApiError> {
    if !backup::valid_name(name) {
        return Err(missing());
    }
    let path = state.cfg.backup_dir().join(name);
    if path.is_file() { Ok(path) } else { Err(missing()) }
}

async fn download_backup(AxState(state): AxState<State>, auth: Auth, Path(name): Path<String>) -> R<Response> {
    auth.admin()?;
    let path = backup_path(&state, &name)?;
    let file = tokio::fs::File::open(&path).await.map_err(anyhow::Error::from)?;
    let len = file.metadata().await.map_err(anyhow::Error::from)?.len();
    auth.audit(&state.db.lock(), "backup-downloaded", &name);
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
            (header::CONTENT_LENGTH, len.to_string()),
        ],
        body,
    )
        .into_response())
}

async fn delete_backup(AxState(state): AxState<State>, auth: Auth, Path(name): Path<String>) -> R {
    auth.admin()?;
    let path = backup_path(&state, &name)?;
    let _guard = state.backup_lock.lock().await;
    tokio::fs::remove_file(&path).await.map_err(anyhow::Error::from)?;
    auth.audit(&state.db.lock(), "backup-deleted", &name);
    ok(json!({ "ok": true }))
}

/// Stores an uploaded backup file beside the others, so it can be restored.
async fn upload_backup(AxState(state): AxState<State>, auth: Auth, body: Bytes) -> R {
    auth.admin()?;
    if body.len() < 4 {
        return Err(bad("That file is empty."));
    }
    let encrypted = &body[..2] != b"PK";
    if encrypted && !body.starts_with(b"age-encryption.org/") {
        return Err(bad("That file is not a Davit backup."));
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let name = format!("davit-{stamp}-uploaded.zip{}", if encrypted { ".age" } else { "" });
    let dir = state.cfg.backup_dir();
    tokio::fs::create_dir_all(&dir).await.map_err(anyhow::Error::from)?;
    tokio::fs::write(dir.join(&name), &body).await.map_err(anyhow::Error::from)?;
    ok(json!({ "name": name, "encrypted": encrypted }))
}

#[derive(Deserialize)]
struct RestoreBody {
    name: String,
    #[serde(default)]
    passphrase: String,
}

/// Restores the signed-in account's contacts from a backup. Everything it
/// replaces goes to the trash first.
async fn restore_backup(AxState(state): AxState<State>, auth: Auth, Json(body): Json<RestoreBody>) -> R {
    auth.admin()?;
    let path = backup_path(&state, &body.name)?;
    let st = state.clone();
    let user = auth.user.clone();
    let typed = body.passphrase;
    let result = tokio::task::spawn_blocking(move || -> anyhow::Result<Result<backup::Restored, String>> {
        let _guard = st.backup_lock.blocking_lock();
        let mut file = std::fs::File::open(&path)?;
        let encrypted = backup::looks_encrypted(&mut file)?;
        let pass = if typed.is_empty() { st.cfg.backup_passphrase.clone() } else { Some(typed) };
        // Problems with the file or passphrase are the user's to fix, so
        // they come back as a message, not a server error.
        let mut opened = match backup::open(file, encrypted, pass.as_deref(), &st.cfg.backup_dir()) {
            Ok(o) => o,
            Err(e) => return Ok(Err(e.to_string())),
        };
        let conn = st.db.lock();
        match opened.restore_contacts(&conn, &user) {
            Ok(r) => Ok(Ok(r)),
            Err(e) => Ok(Err(e.to_string())),
        }
    })
    .await
    .map_err(|e| anyhow::anyhow!(e))??;
    let restored = result.map_err(|m| bad(&m))?;
    auth.audit(&state.db.lock(), "backup-restored", &body.name);
    ok(serde_json::to_value(restored).map_err(anyhow::Error::from)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_file_into_cards() {
        let text = "junk\r\nBEGIN:VCARD\r\nFN:a\r\nEND:VCARD\r\n\r\nbegin:vcard\nFN:b\nend:vcard\nBEGIN:VCARD\nFN:cut off\n";
        let blocks = vcard_blocks(text);
        assert_eq!(blocks.len(), 3);
        assert!(blocks[0].starts_with("BEGIN:VCARD") && blocks[0].ends_with("END:VCARD\r\n"));
        assert!(vcard::parse_one(&blocks[2]).is_err());
    }

    #[test]
    fn download_names_are_plain() {
        assert_eq!(file_name("Ada \"Lovelace\"/../x"), "Ada__Lovelace_____x");
        assert_eq!(file_name("¿?"), "contact");
    }

    fn person(id: i64, name: &str, emails: &[&str], phones: &[&str]) -> db::Summary {
        db::Summary {
            id,
            uid: id.to_string(),
            etag: String::new(),
            name: name.into(),
            sort_given: String::new(),
            sort_family: String::new(),
            org: String::new(),
            title: String::new(),
            emails: emails.iter().map(ToString::to_string).collect(),
            phones: phones.iter().map(ToString::to_string).collect(),
            labels: Vec::new(),
            starred: false,
            has_photo: false,
            search: String::new(),
            modified: 0,
            extra: serde_json::Value::Null,
        }
    }

    #[test]
    fn two_people_sharing_a_number_are_not_duplicates() {
        let list = [
            person(1, "Ada Example", &[], &["+1 555-010-0001"]),
            person(2, "Ben Sample", &[], &["+1 555-010-0002", "+15550100001"]),
            person(3, "Cy Other", &["home@example.com"], &[]),
            person(4, "Di Other", &["home@example.com"], &[]),
        ];
        assert_eq!(duplicate_sets(&list), Vec::<Vec<i64>>::new());
    }

    #[test]
    fn the_same_person_twice_is_found() {
        let list = [
            person(1, "Ada Example", &[], &["+1 555-010-0001"]),
            person(2, "Ada E.", &[], &["5550100001"]),
            person(3, "Ben Sample", &["ben@example.com"], &[]),
            person(4, "Sample", &["BEN@example.com"], &[]),
            person(5, "cy@example.com", &["cy@example.com"], &[]),
            person(6, "Cy Other", &["cy@example.com"], &[]),
            person(7, "Di  Other", &[], &[]),
            person(8, "di other", &[], &["+1 555-010-0009"]),
            person(9, "Ed Alone", &["ed@example.com"], &["+1 555-010-0010"]),
        ];
        assert_eq!(duplicate_sets(&list), vec![vec![1, 2], vec![3, 4], vec![5, 6], vec![7, 8]]);
    }
}
