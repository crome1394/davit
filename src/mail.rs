//! Email for invitations: each account's own mail settings (any provider
//! that offers SMTP and IMAP with an app password: Gmail, iCloud, Yahoo,
//! Fastmail, a server of one's own), sending invitations, updates,
//! cancellations and answers, and reading the inbox for replies and for
//! invitations from others.
//!
//! The mail password is stored sealed with a key that lives beside the
//! database, never inside it, so backups (which hold the database) do not
//! carry a usable password.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::time::Duration;

use age::secrecy::ExposeSecret;
use anyhow::{Context, Result};
use axum::extract::State as AxState;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use mail_parser::MimeHeaders as _;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::api::{ApiError, Auth, R, bad, ok};
use crate::db::now;
use crate::{State, cal, db, event, ical, imap, itip};

pub const SCHEMA: &str = "
    CREATE TABLE mail_settings(
        user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
        name TEXT NOT NULL DEFAULT '',
        address TEXT NOT NULL,
        smtp_host TEXT NOT NULL,
        smtp_port INTEGER NOT NULL,
        smtp_security TEXT NOT NULL,
        imap_host TEXT NOT NULL DEFAULT '',
        imap_port INTEGER NOT NULL DEFAULT 993,
        username TEXT NOT NULL,
        secret TEXT NOT NULL,
        read_replies INTEGER NOT NULL DEFAULT 1,
        add_invitations INTEGER NOT NULL DEFAULT 1,
        invite_calendar INTEGER,
        uidvalidity INTEGER NOT NULL DEFAULT 0,
        last_uid INTEGER NOT NULL DEFAULT 0,
        checked INTEGER NOT NULL DEFAULT 0,
        check_error TEXT NOT NULL DEFAULT '',
        updated INTEGER NOT NULL
    );
";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(skip)]
    pub user_id: i64,
    pub name: String,
    pub address: String,
    pub smtp_host: String,
    pub smtp_port: u16,
    /// `starttls` (usually port 587), `tls` (465), or `none` for a test
    /// server on this machine only.
    pub smtp_security: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub username: String,
    #[serde(skip)]
    pub secret: String,
    pub read_replies: bool,
    pub add_invitations: bool,
    pub invite_calendar: Option<i64>,
    #[serde(skip)]
    pub uidvalidity: i64,
    #[serde(skip)]
    pub last_uid: i64,
    pub checked: i64,
    pub check_error: String,
}

const COLS: &str = "user_id, name, address, smtp_host, smtp_port, smtp_security, imap_host, imap_port, username, secret, read_replies, add_invitations, invite_calendar, uidvalidity, last_uid, checked, check_error";

fn row(r: &Row) -> rusqlite::Result<Settings> {
    Ok(Settings {
        user_id: r.get(0)?,
        name: r.get(1)?,
        address: r.get(2)?,
        smtp_host: r.get(3)?,
        smtp_port: r.get(4)?,
        smtp_security: r.get(5)?,
        imap_host: r.get(6)?,
        imap_port: r.get(7)?,
        username: r.get(8)?,
        secret: r.get(9)?,
        read_replies: r.get(10)?,
        add_invitations: r.get(11)?,
        invite_calendar: r.get(12)?,
        uidvalidity: r.get(13)?,
        last_uid: r.get(14)?,
        checked: r.get(15)?,
        check_error: r.get(16)?,
    })
}

pub fn settings(conn: &Connection, user_id: i64) -> Result<Option<Settings>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLS} FROM mail_settings WHERE user_id = ?1"),
            [user_id],
            row,
        )
        .optional()?)
}

fn readers(conn: &Connection) -> Result<Vec<Settings>> {
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM mail_settings WHERE imap_host <> '' AND (read_replies OR add_invitations)"))?;
    let rows = st
        .query_map([], row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

// ------------------------------------------------------- the sealed secret

/// The key the mail passwords are sealed with: an age identity in
/// `<data>/mail.key`, made on first use, readable by the service only.
///
/// `age` now steers new keys to its post-quantum kind. This one only guards
/// against someone with a copy of the database but not of `mail.key`, and
/// keeping the kind keeps every password already sealed readable.
#[allow(deprecated)]
fn key(data: &Path) -> Result<age::x25519::Identity> {
    let path = data.join("mail.key");
    if let Ok(text) = fs::read_to_string(&path) {
        return text
            .trim()
            .parse()
            .map_err(|e: &str| anyhow::anyhow!("{} is damaged: {e}", path.display()));
    }
    let identity = age::x25519::Identity::generate();
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("creating {}", path.display()))?;
    f.write_all(identity.to_string().expose_secret().as_bytes())?;
    f.sync_all()?;
    Ok(identity)
}

pub fn seal(data: &Path, secret: &str) -> Result<String> {
    let recipient = key(data)?.to_public();
    let enc = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut out = Vec::new();
    let mut w = enc.wrap_output(&mut out)?;
    w.write_all(secret.as_bytes())?;
    w.finish()?;
    Ok(base64::engine::general_purpose::STANDARD.encode(out))
}

pub fn unseal(data: &Path, sealed: &str) -> Result<String> {
    let identity = key(data)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(sealed.trim())
        .context("the stored mail password is damaged")?;
    let dec = age::Decryptor::new(&bytes[..])
        .map_err(|_| anyhow::anyhow!("the stored mail password is damaged"))?;
    let mut r = dec
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|_| anyhow::anyhow!("the mail password cannot be unsealed (was mail.key replaced?); enter it again in Settings → Invitations"))?;
    let mut out = String::new();
    r.read_to_string(&mut out)?;
    Ok(out)
}

// ----------------------------------------------------------------- servers

/// Checks a mail server's address. Only an administrator may point at a
/// server inside the network (their own mail server, say): for anyone
/// else this would be a way to reach machines the network hides.
fn check_server(host: &str, port: u16, admin: bool, security: &str) -> Result<(), String> {
    use std::net::ToSocketAddrs;
    let host = host.trim();
    if host.is_empty()
        || host.len() > 253
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
    {
        return Err("Enter the mail server's name, such as smtp.gmail.com.".into());
    }
    if port == 0 {
        return Err("Enter the mail server's port.".into());
    }
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|_| format!("The mail server {host} was not found."))?
        .collect();
    if security == "none" && !addrs.iter().all(|a| a.ip().is_loopback()) {
        return Err("Mail without encryption is only allowed to a server on this machine.".into());
    }
    if !admin && !addrs.iter().all(|a| crate::fetch::is_public(a.ip())) {
        return Err("Only the administrator can use a mail server inside the network.".into());
    }
    Ok(())
}

// ----------------------------------------------------------------- sending

/// One message to one person.
pub struct Mail {
    pub to: String,
    pub to_name: String,
    pub subject: String,
    pub text: String,
    /// `REQUEST`, `CANCEL` or `REPLY`, and the calendar text.
    pub method: String,
    pub calendar: String,
}

fn message(s: &Settings, m: &Mail) -> Result<lettre::Message, String> {
    use lettre::message::header::ContentType;
    use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
    let from_addr = s
        .address
        .parse()
        .map_err(|_| format!("{} is not an email address.", s.address))?;
    let from = Mailbox::new(
        (!s.name.trim().is_empty()).then(|| s.name.trim().to_string()),
        from_addr,
    );
    let to_addr =
        m.to.parse()
            .map_err(|_| format!("{} is not an email address.", m.to))?;
    let to = Mailbox::new(
        (!m.to_name.trim().is_empty()).then(|| m.to_name.trim().to_string()),
        to_addr,
    );
    let calendar_type = ContentType::parse(&format!(
        "text/calendar; method={}; charset=UTF-8",
        m.method
    ))
    .map_err(|e| e.to_string())?;
    let ics_type = ContentType::parse("application/ics").map_err(|e| e.to_string())?;
    lettre::Message::builder()
        .from(from.clone())
        .reply_to(from)
        .to(to)
        .subject(&m.subject)
        .multipart(
            MultiPart::mixed()
                .multipart(
                    MultiPart::alternative()
                        .singlepart(SinglePart::plain(m.text.clone()))
                        .singlepart(
                            SinglePart::builder()
                                .header(calendar_type)
                                .body(m.calendar.clone()),
                        ),
                )
                .singlepart(
                    Attachment::new("invite.ics".into()).body(m.calendar.clone(), ics_type),
                ),
        )
        .map_err(|e| e.to_string())
}

/// Sends `mails` through the account's server. Returns each recipient
/// with what happened. Runs on a blocking thread; holds no lock.
pub fn send(s: &Settings, secret: &str, mails: &[Mail]) -> Vec<(String, Result<(), String>)> {
    use lettre::Transport;
    use lettre::transport::smtp::authentication::Credentials;
    use lettre::transport::smtp::client::Tls;
    let builder = match s.smtp_security.as_str() {
        "tls" => lettre::SmtpTransport::relay(&s.smtp_host),
        "none" => Ok(lettre::SmtpTransport::builder_dangerous(&s.smtp_host).tls(Tls::None)),
        _ => lettre::SmtpTransport::starttls_relay(&s.smtp_host),
    };
    let transport = match builder {
        Ok(b) => b
            .port(s.smtp_port)
            .credentials(Credentials::new(s.username.clone(), secret.to_string()))
            .timeout(Some(Duration::from_secs(30)))
            .build(),
        Err(e) => {
            return mails
                .iter()
                .map(|m| {
                    (
                        m.to.clone(),
                        Err(format!("The mail server cannot be used: {e}")),
                    )
                })
                .collect();
        }
    };
    mails
        .iter()
        .map(|m| {
            let result = message(s, m).and_then(|msg| {
                transport
                    .send(&msg)
                    .map(|_| ())
                    .map_err(|e| sending_error(&e))
            });
            (m.to.clone(), result)
        })
        .collect()
}

fn sending_error(e: &lettre::transport::smtp::Error) -> String {
    let text = e.to_string();
    if text.contains("535") || text.to_ascii_lowercase().contains("authentication") {
        "The mail server refused the user name or app password.".into()
    } else if e.is_transient() {
        format!("The mail server is busy; try again later ({text}).")
    } else {
        format!("The mail server refused the message ({text}).")
    }
}

/// The account's settings and its unsealed password, if mail is set up.
pub fn ready(conn: &Connection, data: &Path, user_id: i64) -> Result<Option<(Settings, String)>> {
    let Some(s) = settings(conn, user_id)? else {
        return Ok(None);
    };
    let secret = unseal(data, &s.secret)?;
    Ok(Some((s, secret)))
}

// ----------------------------------------------------------------- reading

fn imap_date(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .unwrap_or_default()
        .format("%d-%b-%Y")
        .to_string()
}

/// What a check of the inbox did.
#[derive(Debug, Default, Serialize)]
pub struct Checked {
    pub replies: usize,
    pub invitations: usize,
    pub cancellations: usize,
    /// For each calendar message looked at: what it was and what became of
    /// it. Without addresses, so it can be logged and shown.
    pub notes: Vec<String>,
}

/// Whether the provider's own checks said the sender is forged.
fn forged(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.contains("dmarc=fail") || (lower.contains("spf=fail") && lower.contains("dkim=fail"))
}

/// What became of one calendar message: the kind of change it made, or
/// why it changed nothing.
pub type Outcome = std::result::Result<&'static str, &'static str>;

/// Applies one calendar message that arrived from `from` to the account's
/// calendars.
pub fn apply(
    conn: &Connection,
    user: &db::User,
    s: &Settings,
    from: &str,
    text: &str,
) -> Result<Outcome> {
    let Some(msg) = itip::incoming(text) else {
        return Ok(Err("not a calendar message Davit can read (no METHOD or UID)"));
    };
    let mine = crate::calapi::my_addresses(conn, user)?;
    let home = chrono_tz::UTC;
    // The stored copy with that UID, in whichever calendar it is.
    let mut found = None;
    for c in cal::calendars(conn, user.id)? {
        if let Some(e) = cal::event_by_uid(conn, c.id, &msg.uid)? {
            found = Some(e);
            break;
        }
    }
    let store = |cal_id: i64, href: &str, object: &ical::Component, source: &str| -> Result<()> {
        cal::put_event(conn, cal_id, href, &object.to_text(), source)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        Ok(())
    };
    match msg.method.as_str() {
        "REPLY" if s.read_replies => {
            let Some(e) = found else { return Ok(Err("a reply to an event that is not in any of your calendars")) };
            let mut stored = ical::parse(&e.ical).map_err(|x| anyhow::anyhow!(x.0))?;
            // Only for events this account organises, and only the line of
            // the guest who sent the answer.
            if !itip::organizer(&stored).is_some_and(|o| mine.contains(&o)) {
                return Ok(Err("a reply to an event you do not organise"));
            }
            if !itip::guests(&stored).iter().any(|(g, _)| g == from) {
                return Ok(Err("a reply sent from an address that is not among the guests"));
            }
            if !itip::apply_reply(&mut stored, &msg.object, from) {
                return Ok(Err("a reply that changes nothing (already recorded, or it names another guest)"));
            }
            store(e.cal_id, &e.href, &stored, "email: reply")?;
            Ok(Ok("reply"))
        }
        "REQUEST" if s.add_invitations => {
            // From the organiser only, and only if it invites this account.
            if itip::organizer(&msg.object).as_deref() != Some(from) {
                return Ok(Err("an invitation not sent by its organiser"));
            }
            if mine.contains(&from.to_string()) {
                return Ok(Err("an invitation you sent yourself"));
            }
            let invites_me = msg
                .object
                .children
                .iter()
                .flat_map(|c| c.all("ATTENDEE"))
                .any(|a| mine.contains(&event::address(a)));
            if !invites_me {
                return Ok(Err("an invitation that does not invite any of your addresses"));
            }
            let old = found.as_ref().and_then(|e| ical::parse(&e.ical).ok());
            let Some(fresh) = itip::apply_request(old.as_ref(), &msg.object, &mine) else {
                return Ok(Err("an older version of an invitation already stored"));
            };
            if let Some(e) = found {
                store(e.cal_id, &e.href, &fresh, "email: invitation updated")?;
            } else {
                let cals = cal::calendars(conn, user.id)?;
                let target = s.invite_calendar.and_then(|id| cals.iter().find(|c| c.id == id)).or(cals.first()).map(|c| c.id).context("no calendar")?;
                let href = cal::href_for(conn, target, &msg.uid)?;
                store(target, &href, &fresh, "email: invitation")?;
            }
            Ok(Ok("invitation"))
        }
        "CANCEL" if s.add_invitations => {
            let Some(e) = found else { return Ok(Err("a cancellation of an event that is not in any of your calendars")) };
            let mut stored = ical::parse(&e.ical).map_err(|x| anyhow::anyhow!(x.0))?;
            if itip::organizer(&stored).as_deref() != Some(from) {
                return Ok(Err("a cancellation not sent by the organiser"));
            }
            if !itip::apply_cancel(&mut stored, &msg.object, home) {
                return Ok(Err("a cancellation that changes nothing"));
            }
            store(e.cal_id, &e.href, &stored, "email: cancelled")?;
            Ok(Ok("cancellation"))
        }
        "REPLY" => Ok(Err("a reply, but recording replies is turned off")),
        "REQUEST" | "CANCEL" => Ok(Err("an invitation, but adding invitations is turned off")),
        _ => Ok(Err("a calendar message of a kind Davit does not act on (such as PUBLISH)")),
    }
}

/// Reads new calendar messages from the account's inbox. The network is
/// used without the database lock; the lock is taken to apply each one.
pub fn check(
    db: &parking_lot::Mutex<Connection>,
    data: &Path,
    user_id: i64,
    rescan_days: Option<i64>,
) -> Result<Checked, String> {
    let (s, secret, user) = {
        let conn = db.lock();
        let (s, secret) = ready(&conn, data, user_id)
            .map_err(|e| e.to_string())?
            .ok_or("Mail is not set up.")?;
        let user = db::user_by_id(&conn, user_id)
            .map_err(|e| e.to_string())?
            .ok_or("No such account.")?;
        (s, secret, user)
    };
    if s.imap_host.is_empty() {
        return Err("No incoming mail server is set.".into());
    }
    let result = (|| -> Result<(Checked, i64, i64), String> {
        let mut session = imap::connect(&s.imap_host, s.imap_port, !user.is_admin)?;
        session.login(&s.username, &secret)?;
        let validity = i64::try_from(session.inbox()?).unwrap_or(0);
        // A new UIDVALIDITY means old numbers mean nothing: start afresh
        // from two weeks back.
        let known = if validity == s.uidvalidity { u64::try_from(s.last_uid).unwrap_or(0) } else { 0 };
        // Asked to look again: everything of the last few days, whether
        // seen before or not (applying a message twice changes nothing).
        let after = if rescan_days.is_some() { 0 } else { known };
        let uids = session.search(after, &imap_date(now() - rescan_days.unwrap_or(14) * 86400))?;
        let last = uids.last().copied().map_or(known, |u| u.max(known));
        let mut done = Checked::default();
        for uid in session.with_calendar(&uids)? {
            let raw = session.fetch(uid)?;
            let Some(parsed) = mail_parser::MessageParser::default().parse(&raw) else {
                continue;
            };
            let from = parsed
                .from()
                .and_then(|a| a.first())
                .and_then(|a| a.address())
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let domain = from.rsplit('@').next().unwrap_or("").to_string();
            if from.is_empty() {
                done.notes.push(format!("message {uid}: skipped, it names no sender"));
                continue;
            }
            if parsed.header_raw("Authentication-Results").is_some_and(forged) {
                done.notes.push(format!("message {uid} from @{domain}: skipped, your provider marked the sender as forged"));
                continue;
            }
            let mut any = false;
            for part in &parsed.parts {
                let is_calendar = part.is_content_type("text", "calendar")
                    || part
                        .attachment_name()
                        .is_some_and(|n| n.to_ascii_lowercase().ends_with(".ics"));
                if !is_calendar {
                    continue;
                }
                let text = String::from_utf8_lossy(part.contents()).into_owned();
                let conn = db.lock();
                any = true;
                let note = match apply(&conn, &user, &s, &from, &text) {
                    Ok(Ok(kind)) => {
                        match kind {
                            "reply" => done.replies += 1,
                            "invitation" => done.invitations += 1,
                            _ => done.cancellations += 1,
                        }
                        format!("applied: {kind}")
                    }
                    Ok(Err(why)) => format!("skipped, {why}"),
                    Err(e) => format!("could not be applied: {e:#}"),
                };
                done.notes.push(format!("message {uid} from @{domain}: {note}"));
                // One calendar per message is enough.
                break;
            }
            if !any {
                done.notes.push(format!("message {uid} from @{domain}: skipped, no calendar part found in it"));
            }
        }
        session.logout();
        Ok((done, validity, i64::try_from(last).unwrap_or(0)))
    })();
    let conn = db.lock();
    match result {
        Ok((done, validity, last)) => {
            let _ = conn.execute(
                "UPDATE mail_settings SET uidvalidity = ?2, last_uid = ?3, checked = ?4, check_error = '' WHERE user_id = ?1",
                params![user_id, validity, last, now()],
            );
            Ok(done)
        }
        Err(why) => {
            let _ = conn.execute(
                "UPDATE mail_settings SET checked = ?2, check_error = ?3 WHERE user_id = ?1",
                params![user_id, now(), why],
            );
            Err(why)
        }
    }
}

/// Runs in the background: reads every account's inbox every ten minutes.
pub async fn scheduler(state: State) {
    let mut tick = tokio::time::interval(Duration::from_secs(600));
    loop {
        tick.tick().await;
        let st = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(list) = readers(&st.db.lock()) else {
                return;
            };
            for s in list {
                match check(&st.db, &st.cfg.data, s.user_id, None) {
                    Ok(done) => {
                        for note in &done.notes {
                            tracing::info!("mail for account {}: {note}", s.user_id);
                        }
                    }
                    Err(why) => tracing::warn!("checking mail for account {} failed: {why}", s.user_id),
                }
            }
        })
        .await;
    }
}

// ------------------------------------------------------------------ the API

pub fn routes() -> Router<State> {
    Router::new()
        .route("/mail", get(api_get).put(api_put).delete(api_delete))
        .route("/mail/test", post(api_test))
        .route("/mail/check", post(api_check))
}

async fn api_get(AxState(state): AxState<State>, auth: Auth) -> R {
    let conn = state.db.lock();
    let s = settings(&conn, auth.user.id)?;
    // Every address that counts as this account's (for "am I the organiser").
    let mine = crate::calapi::my_addresses(&conn, &auth.user)?;
    ok(json!({ "configured": s.is_some(), "settings": s, "mine": mine }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Body {
    #[serde(default)]
    name: String,
    address: String,
    smtp_host: String,
    smtp_port: u16,
    smtp_security: String,
    #[serde(default)]
    imap_host: String,
    #[serde(default)]
    imap_port: Option<u16>,
    #[serde(default)]
    username: String,
    /// Empty keeps the stored password.
    #[serde(default)]
    secret: String,
    #[serde(default = "yes")]
    read_replies: bool,
    #[serde(default = "yes")]
    add_invitations: bool,
    #[serde(default)]
    invite_calendar: Option<i64>,
}

fn yes() -> bool {
    true
}

fn valid_address(a: &str) -> bool {
    let a = a.trim();
    a.len() <= 254
        && a.split_once('@').is_some_and(|(l, d)| {
            !l.is_empty() && d.contains('.') && !a.contains(char::is_whitespace)
        })
}

async fn api_put(AxState(state): AxState<State>, auth: Auth, Json(body): Json<Body>) -> R {
    let address = body.address.trim().to_ascii_lowercase();
    if !valid_address(&address) {
        return Err(bad("Enter your email address."));
    }
    if !matches!(body.smtp_security.as_str(), "starttls" | "tls" | "none") {
        return Err(bad("Choose how the connection is encrypted."));
    }
    let username = if body.username.trim().is_empty() {
        address.clone()
    } else {
        body.username.trim().to_string()
    };
    let imap_host = body.imap_host.trim().to_string();
    let imap_port = body.imap_port.unwrap_or(993);
    let admin = auth.user.is_admin;
    let (smtp_host, smtp_port, security) = (
        body.smtp_host.trim().to_string(),
        body.smtp_port,
        body.smtp_security.clone(),
    );
    let (ih, ip) = (imap_host.clone(), imap_port);
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        check_server(&smtp_host, smtp_port, admin, &security)?;
        if !ih.is_empty() {
            check_server(&ih, ip, admin, "tls")?;
        }
        Ok(())
    })
    .await
    .map_err(|e| anyhow::anyhow!(e))?
    .map_err(|why| bad(&why))?;
    let conn = state.db.lock();
    let old = settings(&conn, auth.user.id)?;
    let secret = match (body.secret.trim(), &old) {
        ("", Some(o)) => o.secret.clone(),
        ("", None) => return Err(bad("Enter the app password.")),
        // Spaces as Google shows them are not part of the password.
        (typed, _) => seal(&state.cfg.data, &typed.replace(' ', ""))?,
    };
    let calendar = match body.invite_calendar {
        Some(id) => Some(
            cal::calendar(&conn, auth.user.id, id)?
                .ok_or_else(|| bad("Choose one of your calendars."))?
                .id,
        ),
        None => None,
    };
    conn.execute(
        "INSERT INTO mail_settings(user_id, name, address, smtp_host, smtp_port, smtp_security, imap_host, imap_port, username, secret, read_replies, add_invitations, invite_calendar, updated)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)
         ON CONFLICT(user_id) DO UPDATE SET name=excluded.name, address=excluded.address, smtp_host=excluded.smtp_host, smtp_port=excluded.smtp_port,
           smtp_security=excluded.smtp_security, imap_host=excluded.imap_host, imap_port=excluded.imap_port, username=excluded.username, secret=excluded.secret,
           read_replies=excluded.read_replies, add_invitations=excluded.add_invitations, invite_calendar=excluded.invite_calendar, updated=excluded.updated",
        params![auth.user.id, body.name.trim(), address, body.smtp_host.trim(), body.smtp_port, body.smtp_security, imap_host, imap_port, username, secret, body.read_replies, body.add_invitations, calendar, now()],
    )?;
    auth.audit(&conn, "mail-settings-saved", &address);
    ok(json!({ "settings": settings(&conn, auth.user.id)? }))
}

async fn api_delete(AxState(state): AxState<State>, auth: Auth) -> R {
    let conn = state.db.lock();
    conn.execute(
        "DELETE FROM mail_settings WHERE user_id = ?1",
        [auth.user.id],
    )?;
    auth.audit(&conn, "mail-settings-removed", "");
    ok(json!({ "ok": true }))
}

/// Sends a test message to the account's own address and signs in to the
/// incoming server, reporting each step.
async fn api_test(AxState(state): AxState<State>, auth: Auth) -> R {
    let (s, secret) = ready(&state.db.lock(), &state.cfg.data, auth.user.id)?
        .ok_or_else(|| bad("Save the mail settings first."))?;
    let admin = auth.user.is_admin;
    let result = tokio::task::spawn_blocking(move || {
        let calendar = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Davit//EN\r\nMETHOD:PUBLISH\r\nEND:VCALENDAR\r\n".to_string();
        let mail = Mail {
            to: s.address.clone(),
            to_name: s.name.clone(),
            subject: "Davit: your mail settings work".into(),
            text: "This message was sent by Davit to check that it can send invitations from this address. Nothing else needs doing.\n".into(),
            method: "PUBLISH".into(),
            calendar,
        };
        let sent = send(&s, &secret, std::slice::from_ref(&mail)).remove(0).1;
        let received = if s.imap_host.is_empty() {
            None
        } else {
            Some(imap::connect(&s.imap_host, s.imap_port, !admin).and_then(|mut session| {
                session.login(&s.username, &secret)?;
                session.inbox()?;
                session.logout();
                Ok(())
            }))
        };
        (sent, received)
    })
    .await
    .map_err(|e| anyhow::anyhow!(e))?;
    ok(json!({
        "sent": result.0.is_ok(), "sendError": result.0.err(),
        "received": result.1.as_ref().map(Result::is_ok), "receiveError": result.1.and_then(Result::err),
    }))
}

async fn api_check(AxState(state): AxState<State>, auth: Auth) -> R {
    let st = state.clone();
    let id = auth.user.id;
    let done = tokio::task::spawn_blocking(move || check(&st.db, &st.cfg.data, id, Some(3)))
        .await
        .map_err(|e| anyhow::anyhow!(e))?
        .map_err(|why| bad(&why))?;
    ok(json!({ "checked": done }))
}

/// For `calapi`: an error from the mail layer as one for the person.
pub fn as_api(e: &anyhow::Error) -> ApiError {
    bad(&format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("davit-mail-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_password_is_sealed_with_a_key_kept_outside_the_database() {
        let dir = temp();
        let sealed = seal(&dir, "abcd efgh").unwrap();
        assert!(!sealed.contains("abcd"));
        assert_eq!(unseal(&dir, &sealed).unwrap(), "abcd efgh");
        assert_eq!(
            fs::metadata(dir.join("mail.key"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        // Another installation (another key) cannot open it.
        let other = temp();
        assert!(
            unseal(&other, &sealed)
                .unwrap_err()
                .to_string()
                .contains("enter it again")
        );
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(&other).unwrap();
    }

    #[test]
    fn servers_inside_the_network_are_for_the_administrator() {
        assert!(
            check_server("127.0.0.1", 25, false, "starttls")
                .unwrap_err()
                .contains("administrator")
        );
        assert!(check_server("127.0.0.1", 25, true, "starttls").is_ok());
        assert!(check_server("127.0.0.1", 25, true, "none").is_ok());
        assert!(check_server("bad host!", 25, true, "tls").is_err());
        assert!(
            valid_address("ada@example.com")
                && !valid_address("ada")
                && !valid_address("a b@example.com")
        );
        assert!(
            forged("mx.google.com; dmarc=fail (p=REJECT) header.from=example.com")
                && !forged("spf=pass; dkim=pass; dmarc=pass")
        );
    }
}
