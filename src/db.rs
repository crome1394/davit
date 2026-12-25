//! All SQL: schema, upgrades and every query.
//!
//! One rule runs through the card functions: anything that changes an
//! address book goes through `put_card` / `delete_card`, which bump the
//! book's revision (what sync clients compare), keep the previous version in
//! `history`, and move deletions to `trash`.

use std::path::Path;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use crate::contact;
use crate::vcard;

const SCHEMA_VERSION: i64 = 8;

/// Earlier versions of one card kept for the "History" list.
const HISTORY_PER_CARD: i64 = 25;

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(10))?;
    migrate(&conn)?;
    Ok(conn)
}

/// Rolls an open savepoint back if `atomic`'s work unwinds, so a panic can
/// never leave the shared connection inside a half-done transaction.
struct Savepoint<'a> {
    conn: &'a Connection,
    open: bool,
}

impl Drop for Savepoint<'_> {
    fn drop(&mut self) {
        if self.open {
            let _ = self.conn.execute_batch("ROLLBACK TO davit; RELEASE davit");
        }
    }
}

/// Runs `work` so that all of its writes happen or, if it fails, none do.
/// Calls nest: an inner failure undoes only the inner work, and the outer
/// caller decides whether to carry on.
pub fn atomic<T, E: From<rusqlite::Error>>(conn: &Connection, work: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    conn.execute_batch("SAVEPOINT davit")?;
    let mut guard = Savepoint { conn, open: true };
    let value = work()?;
    conn.execute_batch("RELEASE davit")?;
    guard.open = false;
    Ok(value)
}

/// Marks the data folder as in use by a running server, for as long as the
/// returned file is kept. A second server, or a `davit restore`, on the same
/// folder is refused instead of pulling the database out from under the
/// first. Other commands (accounts, backups) are safe beside a running
/// server and do not take it.
pub fn lock_data_dir(data: &Path) -> Result<std::fs::File> {
    let path = data.join("davit.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            bail!("a Davit server is running on {}. Stop it first (systemctl stop davit).", data.display())
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e).with_context(|| format!("locking {}", path.display())),
    }
}

#[cfg(test)]
pub fn open_memory() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    migrate(&conn).unwrap();
    conn
}

/// Upgrades the database in place, one numbered step at a time. Steps only
/// add; they never drop or rewrite contact data.
pub fn migrate(conn: &Connection) -> Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > SCHEMA_VERSION {
        bail!("the database was written by a newer Davit (schema {version}); refusing to open it");
    }
    if version < 1 {
        conn.execute_batch(
            "BEGIN;
            CREATE TABLE users(
                id INTEGER PRIMARY KEY,
                username TEXT NOT NULL UNIQUE,
                display_name TEXT NOT NULL DEFAULT '',
                password_hash TEXT NOT NULL,
                is_admin INTEGER NOT NULL DEFAULT 0,
                totp_secret TEXT,
                totp_enabled INTEGER NOT NULL DEFAULT 0,
                totp_last_step INTEGER NOT NULL DEFAULT 0,
                recovery TEXT NOT NULL DEFAULT '',
                settings TEXT NOT NULL DEFAULT '{}',
                created INTEGER NOT NULL
            );
            CREATE TABLE sessions(
                id INTEGER PRIMARY KEY,
                token_hash TEXT NOT NULL UNIQUE,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                created INTEGER NOT NULL,
                last_seen INTEGER NOT NULL,
                expires INTEGER NOT NULL,
                ip TEXT NOT NULL DEFAULT '',
                agent TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE app_passwords(
                id INTEGER PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                label TEXT NOT NULL,
                token_hash TEXT NOT NULL UNIQUE,
                created INTEGER NOT NULL,
                last_used INTEGER,
                last_ip TEXT NOT NULL DEFAULT '',
                last_agent TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE addressbooks(
                id INTEGER PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                slug TEXT NOT NULL,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                rev INTEGER NOT NULL DEFAULT 1,
                created INTEGER NOT NULL,
                UNIQUE(user_id, slug)
            );
            CREATE TABLE cards(
                id INTEGER PRIMARY KEY,
                book_id INTEGER NOT NULL REFERENCES addressbooks(id) ON DELETE CASCADE,
                href TEXT NOT NULL,
                uid TEXT NOT NULL,
                etag TEXT NOT NULL,
                vcard TEXT NOT NULL,
                is_group INTEGER NOT NULL DEFAULT 0,
                name TEXT NOT NULL DEFAULT '',
                sort_given TEXT NOT NULL DEFAULT '',
                sort_family TEXT NOT NULL DEFAULT '',
                org TEXT NOT NULL DEFAULT '',
                title TEXT NOT NULL DEFAULT '',
                emails TEXT NOT NULL DEFAULT '',
                phones TEXT NOT NULL DEFAULT '',
                labels TEXT NOT NULL DEFAULT '',
                starred INTEGER NOT NULL DEFAULT 0,
                has_photo INTEGER NOT NULL DEFAULT 0,
                search TEXT NOT NULL DEFAULT '',
                rev INTEGER NOT NULL,
                created INTEGER NOT NULL,
                modified INTEGER NOT NULL,
                UNIQUE(book_id, href)
            );
            CREATE INDEX cards_uid ON cards(book_id, uid);
            CREATE INDEX cards_rev ON cards(book_id, rev);
            CREATE TABLE tombstones(
                book_id INTEGER NOT NULL REFERENCES addressbooks(id) ON DELETE CASCADE,
                href TEXT NOT NULL,
                rev INTEGER NOT NULL,
                PRIMARY KEY(book_id, href)
            );
            CREATE TABLE trash(
                id INTEGER PRIMARY KEY,
                book_id INTEGER NOT NULL REFERENCES addressbooks(id) ON DELETE CASCADE,
                href TEXT NOT NULL,
                uid TEXT NOT NULL,
                name TEXT NOT NULL,
                vcard TEXT NOT NULL,
                deleted INTEGER NOT NULL,
                source TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE history(
                id INTEGER PRIMARY KEY,
                book_id INTEGER NOT NULL REFERENCES addressbooks(id) ON DELETE CASCADE,
                uid TEXT NOT NULL,
                name TEXT NOT NULL,
                vcard TEXT NOT NULL,
                saved INTEGER NOT NULL,
                source TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX history_uid ON history(book_id, uid);
            CREATE TABLE labels(
                book_id INTEGER NOT NULL REFERENCES addressbooks(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                PRIMARY KEY(book_id, name)
            );
            CREATE TABLE audit(
                id INTEGER PRIMARY KEY,
                ts INTEGER NOT NULL,
                user_id INTEGER,
                username TEXT NOT NULL DEFAULT '',
                ip TEXT NOT NULL DEFAULT '',
                agent TEXT NOT NULL DEFAULT '',
                action TEXT NOT NULL,
                detail TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
            PRAGMA user_version = 1;
            COMMIT;",
        )?;
    }
    if version < 2 {
        // The contact an account has marked as its owner ("this is me").
        conn.execute_batch(
            "BEGIN;
            ALTER TABLE users ADD COLUMN me_uid TEXT;
            PRAGMA user_version = 2;
            COMMIT;",
        )?;
    }
    if version < 3 {
        // Calendars and events, and a first calendar for every account.
        conn.execute_batch(&format!("BEGIN;{}PRAGMA user_version = 3;COMMIT;", crate::cal::SCHEMA))?;
    }
    if version < 4 {
        // Calendars subscribed to by web address.
        conn.execute_batch(&format!("BEGIN;{}PRAGMA user_version = 4;COMMIT;", crate::subs::SCHEMA))?;
    }
    if version < 5 {
        // Each account's mail settings, for invitations.
        conn.execute_batch(&format!("BEGIN;{}PRAGMA user_version = 5;COMMIT;", crate::mail::SCHEMA))?;
    }
    if version < 6 {
        // More fields for the contact list's columns and filters; filled
        // in just below by `refresh_list_extra`.
        conn.execute_batch(
            "BEGIN;
            ALTER TABLE cards ADD COLUMN extra TEXT NOT NULL DEFAULT '{}';
            PRAGMA user_version = 6;
            COMMIT;",
        )?;
    }
    if version < 7 {
        // Read-only keys for dashboards (`dash`). Kept apart from sync
        // passwords so that neither can ever be taken for the other.
        conn.execute_batch(
            "BEGIN;
            CREATE TABLE dashboard_keys(
                id INTEGER PRIMARY KEY,
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                label TEXT NOT NULL,
                token_hash TEXT NOT NULL UNIQUE,
                timezone TEXT NOT NULL DEFAULT 'UTC',
                created INTEGER NOT NULL,
                last_used INTEGER,
                last_ip TEXT NOT NULL DEFAULT '',
                last_agent TEXT NOT NULL DEFAULT ''
            );
            PRAGMA user_version = 7;
            COMMIT;",
        )?;
    }
    if version < 8 {
        // Calendars at a private address (`feeds`).
        conn.execute_batch(&format!("BEGIN;{}PRAGMA user_version = 8;COMMIT;", crate::feeds::SCHEMA))?;
    }
    refresh_list_extra(conn)?;
    Ok(())
}

/// Recomputes every card's list fields (`cards.extra`) when the kind of
/// fields Davit lists has changed since they were written. Only that index
/// column changes: card text, revisions and entity tags stay as they are, so sync
/// clients see nothing new. All or nothing.
fn refresh_list_extra(conn: &Connection) -> Result<()> {
    let want = contact::LIST_EXTRA_VERSION.to_string();
    if conn.query_row("SELECT value FROM meta WHERE key = 'list_extra_version'", [], |r| r.get::<_, String>(0)).optional()?.as_deref() == Some(want.as_str()) {
        return Ok(());
    }
    atomic(conn, || {
        let cards = conn
            .prepare("SELECT id, vcard FROM cards")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut st = conn.prepare("UPDATE cards SET extra = ?2 WHERE id = ?1")?;
        for (id, text) in cards {
            // A card that cannot be read keeps what it had.
            if let Ok(card) = vcard::parse_one(&text) {
                st.execute(params![id, contact::index(&card).extra])?;
            }
        }
        conn.execute(
            "INSERT INTO meta(key, value) VALUES ('list_extra_version', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [&want],
        )?;
        Ok::<(), anyhow::Error>(())
    })
}

// ---------------------------------------------------------------- users

#[derive(Debug, Clone)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub is_admin: bool,
    pub totp_secret: Option<String>,
    pub totp_enabled: bool,
    pub totp_last_step: i64,
    pub recovery: String,
    pub settings: String,
    /// UID of the contact that is this account's owner, if one is chosen.
    pub me_uid: Option<String>,
}

const USER_COLS: &str =
    "id, username, display_name, password_hash, is_admin, totp_secret, totp_enabled, totp_last_step, recovery, settings, me_uid";

fn user_row(r: &Row) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        password_hash: r.get(3)?,
        is_admin: r.get(4)?,
        totp_secret: r.get(5)?,
        totp_enabled: r.get(6)?,
        totp_last_step: r.get(7)?,
        recovery: r.get(8)?,
        settings: r.get(9)?,
        me_uid: r.get(10)?,
    })
}

pub fn user_by_name(conn: &Connection, username: &str) -> Result<Option<User>> {
    Ok(conn
        .query_row(&format!("SELECT {USER_COLS} FROM users WHERE username = ?1"), [username], user_row)
        .optional()?)
}

pub fn user_by_id(conn: &Connection, id: i64) -> Result<Option<User>> {
    Ok(conn.query_row(&format!("SELECT {USER_COLS} FROM users WHERE id = ?1"), [id], user_row).optional()?)
}

pub fn users(conn: &Connection) -> Result<Vec<User>> {
    let mut st = conn.prepare(&format!("SELECT {USER_COLS} FROM users ORDER BY username"))?;
    let rows = st.query_map([], user_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// User names become part of sync URLs, so they stay simple.
pub fn valid_username(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
        && !name.starts_with('.')
}

/// Creates the account and its first address book. The first account is the
/// administrator.
pub fn create_user(conn: &Connection, username: &str, password_hash: &str, admin: bool) -> Result<i64> {
    if !valid_username(username) {
        bail!("user names use a-z, 0-9, '-', '_' and '.', up to 32 characters");
    }
    let tx = conn.unchecked_transaction()?;
    let first: bool = tx.query_row("SELECT COUNT(*) = 0 FROM users", [], |r| r.get(0))?;
    tx.execute(
        "INSERT INTO users(username, display_name, password_hash, is_admin, created) VALUES (?1, ?1, ?2, ?3, ?4)",
        params![username, password_hash, admin || first, now()],
    )
    .context("that user name is taken")?;
    let id = tx.last_insert_rowid();
    tx.execute(
        "INSERT INTO addressbooks(user_id, slug, name, created) VALUES (?1, 'contacts', 'Contacts', ?2)",
        params![id, now()],
    )?;
    tx.execute("INSERT INTO calendars(user_id, slug, name, created) VALUES (?1, 'calendar', 'Calendar', ?2)", params![id, now()])?;
    tx.commit()?;
    Ok(id)
}

/// One row of the administrator's list of accounts.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub admin: bool,
    pub two_step: bool,
    pub created: i64,
    pub contacts: i64,
    pub sync_passwords: i64,
    /// When a browser or a sync client of the account was last active.
    pub last_active: Option<i64>,
}

pub fn accounts(conn: &Connection) -> Result<Vec<Account>> {
    let mut st = conn.prepare(
        "SELECT u.id, u.username, u.display_name, u.is_admin, u.totp_enabled, u.created,
            (SELECT COUNT(*) FROM cards c JOIN addressbooks b ON b.id = c.book_id WHERE b.user_id = u.id AND c.is_group = 0),
            (SELECT COUNT(*) FROM app_passwords a WHERE a.user_id = u.id),
            MAX(COALESCE((SELECT MAX(last_seen) FROM sessions s WHERE s.user_id = u.id), 0),
                COALESCE((SELECT MAX(last_used) FROM app_passwords a WHERE a.user_id = u.id), 0))
         FROM users u ORDER BY u.id",
    )?;
    let rows = st
        .query_map([], |r| {
            Ok(Account {
                id: r.get(0)?,
                username: r.get(1)?,
                display_name: r.get(2)?,
                admin: r.get(3)?,
                two_step: r.get(4)?,
                created: r.get(5)?,
                contacts: r.get(6)?,
                sync_passwords: r.get(7)?,
                last_active: r.get::<_, i64>(8).map(|t| (t > 0).then_some(t))?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Removes an account and everything it owns: address books, contacts,
/// trash, history, sessions and sync passwords. Nothing of it is
/// recoverable afterwards except from a backup, so callers make one first.
pub fn delete_user(conn: &Connection, id: i64) -> Result<()> {
    conn.execute("DELETE FROM users WHERE id = ?1", [id])?;
    Ok(())
}

pub fn set_password(conn: &Connection, user_id: i64, hash: &str) -> Result<()> {
    conn.execute("UPDATE users SET password_hash = ?2 WHERE id = ?1", params![user_id, hash])?;
    Ok(())
}

pub fn set_totp(conn: &Connection, user_id: i64, secret: Option<&str>, enabled: bool, recovery: &str) -> Result<()> {
    conn.execute(
        "UPDATE users SET totp_secret = ?2, totp_enabled = ?3, recovery = ?4, totp_last_step = 0 WHERE id = ?1",
        params![user_id, secret, enabled, recovery],
    )?;
    Ok(())
}

pub fn set_totp_step(conn: &Connection, user_id: i64, step: i64) -> Result<()> {
    conn.execute("UPDATE users SET totp_last_step = ?2 WHERE id = ?1", params![user_id, step])?;
    Ok(())
}

pub fn set_recovery(conn: &Connection, user_id: i64, recovery: &str) -> Result<()> {
    conn.execute("UPDATE users SET recovery = ?2 WHERE id = ?1", params![user_id, recovery])?;
    Ok(())
}

pub fn set_profile(conn: &Connection, user_id: i64, display_name: &str, settings: &str) -> Result<()> {
    conn.execute(
        "UPDATE users SET display_name = ?2, settings = ?3 WHERE id = ?1",
        params![user_id, display_name, settings],
    )?;
    Ok(())
}

pub fn set_me(conn: &Connection, user_id: i64, uid: Option<&str>) -> Result<()> {
    conn.execute("UPDATE users SET me_uid = ?2 WHERE id = ?1", params![user_id, uid])?;
    Ok(())
}

/// The account's own contact, wherever in its address books it now is:
/// (id, name, etag, has a photo). `None` when none is chosen or the chosen
/// one has been deleted.
pub fn me_card(conn: &Connection, user: &User) -> Result<Option<(i64, String, String, bool)>> {
    let Some(uid) = user.me_uid.as_deref() else { return Ok(None) };
    Ok(conn
        .query_row(
            "SELECT id, name, etag, has_photo FROM cards WHERE uid = ?1 AND is_group = 0
             AND book_id IN (SELECT id FROM addressbooks WHERE user_id = ?2) ORDER BY id LIMIT 1",
            params![uid, user.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?)
}

// ------------------------------------------------------------- sessions

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: i64,
    #[serde(skip)]
    pub user_id: i64,
    pub created: i64,
    pub last_seen: i64,
    #[serde(skip)]
    pub expires: i64,
    pub ip: String,
    pub agent: String,
}

fn session_row(r: &Row) -> rusqlite::Result<Session> {
    Ok(Session {
        id: r.get(0)?,
        user_id: r.get(1)?,
        created: r.get(2)?,
        last_seen: r.get(3)?,
        expires: r.get(4)?,
        ip: r.get(5)?,
        agent: r.get(6)?,
    })
}

pub fn create_session(conn: &Connection, user_id: i64, token_hash: &str, ttl: i64, ip: &str, agent: &str) -> Result<()> {
    let t = now();
    conn.execute(
        "INSERT INTO sessions(token_hash, user_id, created, last_seen, expires, ip, agent) VALUES (?1,?2,?3,?3,?4,?5,?6)",
        params![token_hash, user_id, t, t + ttl, ip, clip(agent)],
    )?;
    Ok(())
}

/// Finds a live session and slides its expiry forward.
pub fn session_by_token(conn: &Connection, token_hash: &str, ttl: i64, ip: &str) -> Result<Option<Session>> {
    let t = now();
    let found = conn
        .query_row(
            "SELECT id, user_id, created, last_seen, expires, ip, agent FROM sessions WHERE token_hash = ?1 AND expires > ?2",
            params![token_hash, t],
            session_row,
        )
        .optional()?;
    if let Some(s) = &found
        && (t - s.last_seen > 300 || s.ip != ip)
    {
        conn.execute(
            "UPDATE sessions SET last_seen = ?2, expires = ?3, ip = ?4 WHERE id = ?1",
            params![s.id, t, t + ttl, ip],
        )?;
    }
    Ok(found)
}

pub fn sessions_for(conn: &Connection, user_id: i64) -> Result<Vec<Session>> {
    let mut st = conn.prepare(
        "SELECT id, user_id, created, last_seen, expires, ip, agent FROM sessions WHERE user_id = ?1 AND expires > ?2 ORDER BY last_seen DESC",
    )?;
    let rows = st.query_map(params![user_id, now()], session_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn delete_session(conn: &Connection, user_id: i64, id: i64) -> Result<()> {
    conn.execute("DELETE FROM sessions WHERE id = ?1 AND user_id = ?2", params![id, user_id])?;
    Ok(())
}

/// Signs the account out everywhere, optionally sparing one session.
pub fn delete_sessions(conn: &Connection, user_id: i64, except: Option<i64>) -> Result<()> {
    conn.execute(
        "DELETE FROM sessions WHERE user_id = ?1 AND id IS NOT ?2",
        params![user_id, except],
    )?;
    Ok(())
}

// -------------------------------------------------------- app passwords

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppPassword {
    pub id: i64,
    pub label: String,
    pub created: i64,
    pub last_used: Option<i64>,
    pub last_ip: String,
    pub last_agent: String,
}

pub fn create_app_password(conn: &Connection, user_id: i64, label: &str, token_hash: &str) -> Result<i64> {
    conn.execute(
        "INSERT INTO app_passwords(user_id, label, token_hash, created) VALUES (?1, ?2, ?3, ?4)",
        params![user_id, label, token_hash, now()],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn app_passwords(conn: &Connection, user_id: i64) -> Result<Vec<AppPassword>> {
    let mut st = conn.prepare(
        "SELECT id, label, created, last_used, last_ip, last_agent FROM app_passwords WHERE user_id = ?1 ORDER BY created",
    )?;
    let rows = st
        .query_map([user_id], |r| {
            Ok(AppPassword {
                id: r.get(0)?,
                label: r.get(1)?,
                created: r.get(2)?,
                last_used: r.get(3)?,
                last_ip: r.get(4)?,
                last_agent: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Checks a sync password. On a match, notes when and from where it was used
/// (at most once a minute, to keep sync requests from writing constantly).
pub fn use_app_password(conn: &Connection, user_id: i64, token_hash: &str, ip: &str, agent: &str) -> Result<Option<i64>> {
    let found: Option<(i64, Option<i64>, String)> = conn
        .query_row(
            "SELECT id, last_used, last_ip FROM app_passwords WHERE user_id = ?1 AND token_hash = ?2",
            params![user_id, token_hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((id, last, last_ip)) = found else { return Ok(None) };
    let t = now();
    if last.is_none_or(|l| t - l > 60) || last_ip != ip {
        conn.execute(
            "UPDATE app_passwords SET last_used = ?2, last_ip = ?3, last_agent = ?4 WHERE id = ?1",
            params![id, t, ip, clip(agent)],
        )?;
    }
    Ok(Some(id))
}

pub fn delete_app_password(conn: &Connection, user_id: i64, id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM app_passwords WHERE id = ?1 AND user_id = ?2", params![id, user_id])? > 0)
}

// ---------------------------------------------------------------- audit

#[derive(Debug, Serialize)]
pub struct AuditRow {
    pub ts: i64,
    pub username: String,
    pub ip: String,
    pub agent: String,
    pub action: String,
    pub detail: String,
}

fn clip(s: &str) -> String {
    s.chars().take(200).collect()
}

pub fn audit(conn: &Connection, user: Option<(i64, &str)>, ip: &str, agent: &str, action: &str, detail: &str) {
    let (id, name) = user.map_or((None, ""), |(i, n)| (Some(i), n));
    let res = conn.execute(
        "INSERT INTO audit(ts, user_id, username, ip, agent, action, detail) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![now(), id, clip(name), ip, clip(agent), action, clip(detail)],
    );
    if let Err(e) = res {
        tracing::error!("could not write the audit log: {e}");
    }
}

/// The account's own entries; an administrator also sees sign-in attempts
/// that named no valid account.
pub fn audit_for(conn: &Connection, user: &User, limit: i64) -> Result<Vec<AuditRow>> {
    let mut st = conn.prepare(
        "SELECT ts, username, ip, agent, action, detail FROM audit
         WHERE user_id = ?1 OR (?2 AND user_id IS NULL) ORDER BY id DESC LIMIT ?3",
    )?;
    let rows = st
        .query_map(params![user.id, user.is_admin, limit], |r| {
            Ok(AuditRow {
                ts: r.get(0)?,
                username: r.get(1)?,
                ip: r.get(2)?,
                agent: r.get(3)?,
                action: r.get(4)?,
                detail: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

// ---------------------------------------------------------------- books

#[derive(Debug, Clone, Serialize)]
pub struct Book {
    pub id: i64,
    #[serde(skip)]
    pub user_id: i64,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub rev: i64,
}

fn book_row(r: &Row) -> rusqlite::Result<Book> {
    Ok(Book {
        id: r.get(0)?,
        user_id: r.get(1)?,
        slug: r.get(2)?,
        name: r.get(3)?,
        description: r.get(4)?,
        rev: r.get(5)?,
    })
}

const BOOK_COLS: &str = "id, user_id, slug, name, description, rev";

pub fn books(conn: &Connection, user_id: i64) -> Result<Vec<Book>> {
    let mut st = conn.prepare(&format!("SELECT {BOOK_COLS} FROM addressbooks WHERE user_id = ?1 ORDER BY id"))?;
    let rows = st.query_map([user_id], book_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn book_by_slug(conn: &Connection, user_id: i64, slug: &str) -> Result<Option<Book>> {
    Ok(conn
        .query_row(
            &format!("SELECT {BOOK_COLS} FROM addressbooks WHERE user_id = ?1 AND slug = ?2"),
            params![user_id, slug],
            book_row,
        )
        .optional()?)
}

/// A book by id, only if it belongs to `user_id`.
pub fn book(conn: &Connection, user_id: i64, id: i64) -> Result<Option<Book>> {
    Ok(conn
        .query_row(
            &format!("SELECT {BOOK_COLS} FROM addressbooks WHERE id = ?1 AND user_id = ?2"),
            params![id, user_id],
            book_row,
        )
        .optional()?)
}

pub fn valid_slug(slug: &str) -> bool {
    (1..=64).contains(&slug.len())
        && slug.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !slug.starts_with('.')
}

/// Turns a display name into a URL part: `Work friends` → `work-friends`.
pub fn slugify(name: &str) -> String {
    let mut s = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('-') && !s.is_empty() {
            s.push('-');
        }
    }
    let s = s.trim_matches('-').chars().take(48).collect::<String>();
    if s.is_empty() { "book".into() } else { s }
}

pub fn create_book(conn: &Connection, user_id: i64, slug: &str, name: &str, description: &str) -> Result<Book> {
    if !valid_slug(slug) {
        bail!("invalid address book name");
    }
    conn.execute(
        "INSERT INTO addressbooks(user_id, slug, name, description, created) VALUES (?1,?2,?3,?4,?5)",
        params![user_id, slug, name, description, now()],
    )
    .context("an address book with that name exists")?;
    Ok(book_by_slug(conn, user_id, slug)?.expect("just inserted"))
}

/// Like `create_book`, picking a free slug from the display name.
pub fn create_book_named(conn: &Connection, user_id: i64, name: &str) -> Result<Book> {
    let base = slugify(name);
    let mut slug = base.clone();
    let mut n = 2;
    while book_by_slug(conn, user_id, &slug)?.is_some() {
        slug = format!("{base}-{n}");
        n += 1;
    }
    create_book(conn, user_id, &slug, name, "")
}

pub fn update_book(conn: &Connection, id: i64, name: Option<&str>, description: Option<&str>) -> Result<()> {
    // The revision moves so clients notice the changed properties.
    conn.execute(
        "UPDATE addressbooks SET name = COALESCE(?2, name), description = COALESCE(?3, description), rev = rev + 1 WHERE id = ?1",
        params![id, name, description],
    )?;
    Ok(())
}

/// Removes an address book. Whatever it holds goes with it for good, the
/// trash included, so it must hold nothing: no contacts and an empty trash.
/// Returns false, and removes nothing, when it is not empty.
pub fn delete_book(conn: &Connection, id: i64) -> Result<bool> {
    if card_count(conn, id)? > 0 || trash_count(conn, id)? > 0 {
        return Ok(false);
    }
    conn.execute("DELETE FROM addressbooks WHERE id = ?1", [id])?;
    Ok(true)
}

pub fn trash_count(conn: &Connection, book_id: i64) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM trash WHERE book_id = ?1", [book_id], |r| r.get(0))?)
}

pub fn card_count(conn: &Connection, book_id: i64) -> Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM cards WHERE book_id = ?1", [book_id], |r| r.get(0))?)
}

fn bump(conn: &Connection, book_id: i64) -> Result<i64> {
    conn.execute("UPDATE addressbooks SET rev = rev + 1 WHERE id = ?1", [book_id])?;
    Ok(conn.query_row("SELECT rev FROM addressbooks WHERE id = ?1", [book_id], |r| r.get(0))?)
}

// ---------------------------------------------------------------- cards

#[derive(Debug, Clone)]
pub struct Card {
    pub id: i64,
    pub book_id: i64,
    pub href: String,
    pub uid: String,
    pub etag: String,
    pub vcard: String,
    pub is_group: bool,
    pub name: String,
    pub modified: i64,
}

const CARD_COLS: &str = "id, book_id, href, uid, etag, vcard, is_group, name, modified";

fn card_row(r: &Row) -> rusqlite::Result<Card> {
    Ok(Card {
        id: r.get(0)?,
        book_id: r.get(1)?,
        href: r.get(2)?,
        uid: r.get(3)?,
        etag: r.get(4)?,
        vcard: r.get(5)?,
        is_group: r.get(6)?,
        name: r.get(7)?,
        modified: r.get(8)?,
    })
}

pub fn card_by_href(conn: &Connection, book_id: i64, href: &str) -> Result<Option<Card>> {
    Ok(conn
        .query_row(
            &format!("SELECT {CARD_COLS} FROM cards WHERE book_id = ?1 AND href = ?2"),
            params![book_id, href],
            card_row,
        )
        .optional()?)
}

pub fn card_by_uid(conn: &Connection, book_id: i64, uid: &str) -> Result<Option<Card>> {
    Ok(conn
        .query_row(
            &format!("SELECT {CARD_COLS} FROM cards WHERE book_id = ?1 AND uid = ?2"),
            params![book_id, uid],
            card_row,
        )
        .optional()?)
}

/// A card by id, only if its book belongs to `user_id`.
pub fn card(conn: &Connection, user_id: i64, id: i64) -> Result<Option<Card>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {CARD_COLS} FROM cards WHERE id = ?1
                 AND book_id IN (SELECT id FROM addressbooks WHERE user_id = ?2)"
            ),
            params![id, user_id],
            card_row,
        )
        .optional()?)
}

pub fn cards(conn: &Connection, book_id: i64) -> Result<Vec<Card>> {
    let mut st = conn.prepare(&format!("SELECT {CARD_COLS} FROM cards WHERE book_id = ?1 ORDER BY id"))?;
    let rows = st.query_map([book_id], card_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn group_cards(conn: &Connection, book_id: i64) -> Result<Vec<Card>> {
    let mut st =
        conn.prepare(&format!("SELECT {CARD_COLS} FROM cards WHERE book_id = ?1 AND is_group = 1 ORDER BY id"))?;
    let rows = st.query_map([book_id], card_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// What a sync client needs to know about a card without its text.
#[derive(Debug, Clone)]
pub struct CardMeta {
    pub href: String,
    pub etag: String,
    pub size: i64,
    pub modified: i64,
}

fn meta_row(r: &Row) -> rusqlite::Result<CardMeta> {
    Ok(CardMeta {
        href: r.get(0)?,
        etag: r.get(1)?,
        size: r.get(2)?,
        modified: r.get(3)?,
    })
}

pub fn card_metas(conn: &Connection, book_id: i64) -> Result<Vec<CardMeta>> {
    let mut st =
        conn.prepare("SELECT href, etag, LENGTH(CAST(vcard AS BLOB)), modified FROM cards WHERE book_id = ?1 ORDER BY id")?;
    let rows = st.query_map([book_id], meta_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Cards changed and hrefs deleted after revision `since`.
pub fn changes_since(conn: &Connection, book_id: i64, since: i64) -> Result<(Vec<CardMeta>, Vec<String>)> {
    let mut st = conn.prepare(
        "SELECT href, etag, LENGTH(CAST(vcard AS BLOB)), modified FROM cards WHERE book_id = ?1 AND rev > ?2 ORDER BY id",
    )?;
    let changed = st.query_map(params![book_id, since], meta_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut st = conn.prepare("SELECT href FROM tombstones WHERE book_id = ?1 AND rev > ?2 ORDER BY rev")?;
    let deleted = st.query_map(params![book_id, since], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    Ok((changed, deleted))
}

/// One entry of a sync answer, in the order the changes happened.
#[derive(Debug)]
pub enum Change {
    Changed(CardMeta),
    Deleted(String),
}

/// Changes after revision `since`, oldest first, at most `limit` of them.
/// The second value is the revision the answer reaches when it was cut
/// short (the client asks again from there), or `None` when it is complete.
pub fn changes_page(conn: &Connection, book_id: i64, since: i64, deletions: bool, limit: Option<usize>) -> Result<(Vec<Change>, Option<i64>)> {
    let mut st = conn.prepare(
        "SELECT href, etag, LENGTH(CAST(vcard AS BLOB)), modified, rev FROM cards WHERE book_id = ?1 AND rev > ?2 ORDER BY rev",
    )?;
    let mut all: Vec<(i64, Change)> = st
        .query_map(params![book_id, since], |r| Ok((r.get(4)?, Change::Changed(meta_row(r)?))))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if deletions {
        let mut st = conn.prepare("SELECT href, rev FROM tombstones WHERE book_id = ?1 AND rev > ?2 ORDER BY rev")?;
        let gone = st.query_map(params![book_id, since], |r| Ok((r.get(1)?, Change::Deleted(r.get(0)?))))?;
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

/// Moves a card to another name or address book in one step. Nothing is
/// lost, so nothing is left in the trash; the old address gets a tombstone
/// so sync clients forget it.
pub fn move_card(conn: &Connection, from_book: i64, from_href: &str, to_book: i64, to_href: &str, source: &str) -> Result<Put, PutError> {
    atomic(conn, || {
        let card = card_by_href(conn, from_book, from_href)?.ok_or_else(|| PutError::Invalid("no such contact".into()))?;
        // The old one goes first: its UID must be free for the new place.
        let trashed = delete_card(conn, from_book, from_href, source)?;
        let put = put_card(conn, to_book, to_href, &card.vcard, source)?;
        if let Some(id) = trashed {
            conn.execute("DELETE FROM trash WHERE id = ?1", [id])?;
        }
        Ok(put)
    })
}

/// One row of the contact list.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub id: i64,
    #[serde(skip)]
    pub uid: String,
    pub etag: String,
    pub name: String,
    pub sort_given: String,
    pub sort_family: String,
    pub org: String,
    pub title: String,
    pub emails: Vec<String>,
    pub phones: Vec<String>,
    pub labels: Vec<String>,
    pub starred: bool,
    pub has_photo: bool,
    pub search: String,
    pub modified: i64,
    /// Fields for optional list columns (`contact::Index::extra`).
    pub extra: serde_json::Value,
}

fn lines(s: &str) -> Vec<String> {
    s.split('\n').filter(|l| !l.is_empty()).map(str::to_string).collect()
}

pub fn summaries(conn: &Connection, book_id: i64) -> Result<Vec<Summary>> {
    let mut st = conn.prepare(
        "SELECT id, uid, etag, name, sort_given, sort_family, org, title, emails, phones, labels, starred, has_photo, search, modified,
         extra FROM cards WHERE book_id = ?1 AND is_group = 0",
    )?;
    let rows = st
        .query_map([book_id], |r| {
            Ok(Summary {
                id: r.get(0)?,
                uid: r.get(1)?,
                etag: r.get(2)?,
                name: r.get(3)?,
                sort_given: r.get(4)?,
                sort_family: r.get(5)?,
                org: r.get(6)?,
                title: r.get(7)?,
                emails: lines(&r.get::<_, String>(8)?),
                phones: lines(&r.get::<_, String>(9)?),
                labels: lines(&r.get::<_, String>(10)?),
                starred: r.get(11)?,
                has_photo: r.get(12)?,
                search: r.get(13)?,
                modified: r.get(14)?,
                // Written by `contact::index`; anything unreadable shows as no extra fields.
                extra: serde_json::from_str(&r.get::<_, String>(15)?).unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Ids of contacts without an embedded photo whose card mentions one, in
/// id order after `after`: the candidates for a photo held as a web link.
pub fn photo_link_candidates(conn: &Connection, book_id: i64, after: i64) -> Result<Vec<i64>> {
    let mut st = conn.prepare(
        "SELECT id FROM cards WHERE book_id = ?1 AND is_group = 0 AND has_photo = 0 AND id > ?2
         AND vcard LIKE '%PHOTO%' ORDER BY id",
    )?;
    let ids = st.query_map(params![book_id, after], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
    Ok(ids)
}

#[derive(Debug)]
pub enum PutError {
    /// Not a readable vCard.
    Invalid(String),
    /// Another card in the book has this UID; holds that card's href.
    UidConflict(String),
    Other(anyhow::Error),
}

impl std::fmt::Display for PutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) => write!(f, "not a valid vCard: {m}"),
            Self::UidConflict(h) => write!(f, "another contact ({h}) has the same UID"),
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
    /// False when the stored text differs from what was sent (a UID had to
    /// be added), so the client must fetch it again.
    pub verbatim: bool,
}

pub fn valid_href(href: &str) -> bool {
    (1..=255).contains(&href.len()) && !href.contains(['/', '\\', '\0']) && href != "." && href != ".."
}

/// Stores a card under `href`, creating or replacing it. The text is kept
/// exactly as given. `source` says who made the change (shown in history).
pub fn put_card(conn: &Connection, book_id: i64, href: &str, text: &str, source: &str) -> Result<Put, PutError> {
    if !valid_href(href) {
        return Err(PutError::Invalid("bad file name".into()));
    }
    let mut card = vcard::parse_one(text).map_err(|e| PutError::Invalid(e.0))?;
    let mut stored = std::borrow::Cow::Borrowed(text);
    let mut verbatim = true;
    if card.uid().is_none() {
        card.props.push(vcard::Prop::new("UID", uuid::Uuid::new_v4().to_string()));
        stored = std::borrow::Cow::Owned(card.to_text());
        verbatim = false;
    }
    let idx = contact::index(&card);
    let etag = vcard::etag(&stored);
    atomic::<Put, PutError>(conn, || {
    let clash: Option<String> = conn
        .query_row(
            "SELECT href FROM cards WHERE book_id = ?1 AND uid = ?2 AND href <> ?3",
            params![book_id, idx.uid, href],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(other) = clash {
        return Err(PutError::UidConflict(other));
    }
    let existing = card_by_href(conn, book_id, href)?;
    if let Some(old) = &existing
        && old.vcard == *stored
    {
        // Saving identical text is not a change: no new revision, no history.
        return Ok(Put { id: old.id, etag: old.etag.clone(), created: false, verbatim });
    }
    let rev = bump(conn, book_id)?;
    let t = now();
    let id = if let Some(old) = &existing {
        remember(conn, book_id, &old.uid, &old.name, &old.vcard, source)?;
        conn.execute(
            "UPDATE cards SET uid=?2, etag=?3, vcard=?4, is_group=?5, name=?6, sort_given=?7, sort_family=?8, org=?9,
             title=?10, emails=?11, phones=?12, labels=?13, starred=?14, has_photo=?15, search=?16, rev=?17, modified=?18,
             extra=?19
             WHERE id=?1",
            params![
                old.id, idx.uid, etag, &*stored, idx.is_group, idx.name, idx.sort_given, idx.sort_family, idx.org,
                idx.title, idx.emails, idx.phones, idx.labels, idx.starred, idx.has_photo, idx.search, rev, t, idx.extra
            ],
        )?;
        old.id
    } else {
        conn.execute(
            "INSERT INTO cards(book_id, href, uid, etag, vcard, is_group, name, sort_given, sort_family, org, title,
             emails, phones, labels, starred, has_photo, search, rev, created, modified, extra)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?19,?20)",
            params![
                book_id, href, idx.uid, etag, &*stored, idx.is_group, idx.name, idx.sort_given, idx.sort_family,
                idx.org, idx.title, idx.emails, idx.phones, idx.labels, idx.starred, idx.has_photo, idx.search, rev, t,
                idx.extra
            ],
        )?;
        conn.last_insert_rowid()
    };
    conn.execute("DELETE FROM tombstones WHERE book_id = ?1 AND href = ?2", params![book_id, href])?;
    Ok(Put { id, etag: etag.clone(), created: existing.is_none(), verbatim })
    })
}

/// Keeps the outgoing version of a card, trimming the list per card.
fn remember(conn: &Connection, book_id: i64, uid: &str, name: &str, text: &str, source: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO history(book_id, uid, name, vcard, saved, source) VALUES (?1,?2,?3,?4,?5,?6)",
        params![book_id, uid, name, text, now(), source],
    )?;
    conn.execute(
        "DELETE FROM history WHERE book_id = ?1 AND uid = ?2 AND id NOT IN
         (SELECT id FROM history WHERE book_id = ?1 AND uid = ?2 ORDER BY id DESC LIMIT ?3)",
        params![book_id, uid, HISTORY_PER_CARD],
    )?;
    Ok(())
}

/// Moves a card to the trash and leaves a tombstone for sync clients.
/// Returns the trash entry's id (for "Undo"), or `None` if there was no
/// such card.
pub fn delete_card(conn: &Connection, book_id: i64, href: &str, source: &str) -> Result<Option<i64>> {
    atomic::<Option<i64>, anyhow::Error>(conn, || {
    let Some(card) = card_by_href(conn, book_id, href)? else { return Ok(None) };
    let rev = bump(conn, book_id)?;
    conn.execute(
        "INSERT INTO trash(book_id, href, uid, name, vcard, deleted, source) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![book_id, href, card.uid, card.name, card.vcard, now(), source],
    )?;
    let trash_id = conn.last_insert_rowid();
    conn.execute("DELETE FROM cards WHERE id = ?1", [card.id])?;
    conn.execute(
        "INSERT INTO tombstones(book_id, href, rev) VALUES (?1,?2,?3)
         ON CONFLICT(book_id, href) DO UPDATE SET rev = excluded.rev",
        params![book_id, href, rev],
    )?;
    Ok(Some(trash_id))
    })
}

// ---------------------------------------------------------------- trash

#[derive(Debug, Serialize)]
pub struct TrashRow {
    pub id: i64,
    pub name: String,
    pub deleted: i64,
    pub source: String,
    #[serde(skip)]
    pub href: String,
    #[serde(skip)]
    pub uid: String,
    #[serde(skip)]
    pub vcard: String,
}

pub fn trash(conn: &Connection, book_id: i64) -> Result<Vec<TrashRow>> {
    let mut st = conn.prepare(
        "SELECT id, name, deleted, source, href, uid, vcard FROM trash WHERE book_id = ?1 ORDER BY deleted DESC, id DESC",
    )?;
    let rows = st
        .query_map([book_id], |r| {
            Ok(TrashRow {
                id: r.get(0)?,
                name: r.get(1)?,
                deleted: r.get(2)?,
                source: r.get(3)?,
                href: r.get(4)?,
                uid: r.get(5)?,
                vcard: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Puts a trashed card back. If its file name or UID has been reused since,
/// it returns under a new name rather than overwriting anything.
pub fn restore_trash(conn: &Connection, book_id: i64, trash_id: i64) -> Result<Option<i64>> {
    let row: Option<(String, String, String)> = conn
        .query_row("SELECT href, uid, vcard FROM trash WHERE id = ?1 AND book_id = ?2", params![trash_id, book_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()?;
    let Some((mut href, uid, mut text)) = row else { return Ok(None) };
    if card_by_href(conn, book_id, &href)?.is_some() {
        href = format!("{}.vcf", uuid::Uuid::new_v4());
    }
    if card_by_uid(conn, book_id, &uid)?.is_some() {
        let mut card = vcard::parse_one(&text).map_err(|e| anyhow::anyhow!(e.0))?;
        card.set_single("UID", Some(uuid::Uuid::new_v4().to_string()));
        text = card.to_text();
    }
    // Back in the book and out of the trash together, or neither.
    atomic(conn, || {
        let put = put_card(conn, book_id, &href, &text, "restored from trash").map_err(|e| anyhow::anyhow!("{e}"))?;
        conn.execute("DELETE FROM trash WHERE id = ?1", [trash_id])?;
        Ok(Some(put.id))
    })
}

pub fn purge_trash(conn: &Connection, book_id: i64, ids: &[i64]) -> Result<usize> {
    atomic(conn, || {
        let mut n = 0;
        for id in ids {
            n += conn.execute("DELETE FROM trash WHERE id = ?1 AND book_id = ?2", params![id, book_id])?;
        }
        forget_history(conn)?;
        Ok(n)
    })
}

/// Earlier versions are kept for contacts that still exist or wait in the
/// trash. Once a contact is deleted for good, its history goes too:
/// "delete forever" must not leave copies behind.
fn forget_history(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM history WHERE
         NOT EXISTS (SELECT 1 FROM cards c WHERE c.book_id = history.book_id AND c.uid = history.uid)
         AND NOT EXISTS (SELECT 1 FROM trash t WHERE t.book_id = history.book_id AND t.uid = history.uid)",
        [],
    )?;
    Ok(())
}

/// Housekeeping: empties trash older than `trash_days`, expired sessions and
/// audit entries older than a year.
pub fn tidy(conn: &Connection, trash_days: i64) -> Result<()> {
    let t = now();
    if trash_days > 0 {
        conn.execute("DELETE FROM trash WHERE deleted < ?1", [t - trash_days * 86400])?;
    }
    forget_history(conn)?;
    crate::cal::tidy(conn, trash_days)?;
    conn.execute("DELETE FROM sessions WHERE expires < ?1", [t])?;
    conn.execute("DELETE FROM audit WHERE ts < ?1", [t - 365 * 86400])?;
    Ok(())
}

// -------------------------------------------------------------- history

#[derive(Debug, Serialize)]
pub struct HistoryRow {
    pub id: i64,
    pub name: String,
    pub saved: i64,
    pub source: String,
    #[serde(skip)]
    pub book_id: i64,
    #[serde(skip)]
    pub uid: String,
    #[serde(skip)]
    pub vcard: String,
}

fn history_row(r: &Row) -> rusqlite::Result<HistoryRow> {
    Ok(HistoryRow {
        id: r.get(0)?,
        name: r.get(1)?,
        saved: r.get(2)?,
        source: r.get(3)?,
        book_id: r.get(4)?,
        uid: r.get(5)?,
        vcard: r.get(6)?,
    })
}

pub fn history(conn: &Connection, book_id: i64, uid: &str) -> Result<Vec<HistoryRow>> {
    let mut st = conn.prepare(
        "SELECT id, name, saved, source, book_id, uid, vcard FROM history WHERE book_id = ?1 AND uid = ?2 ORDER BY id DESC",
    )?;
    let rows = st.query_map(params![book_id, uid], history_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn history_entry(conn: &Connection, user_id: i64, id: i64) -> Result<Option<HistoryRow>> {
    Ok(conn
        .query_row(
            "SELECT id, name, saved, source, book_id, uid, vcard FROM history WHERE id = ?1
             AND book_id IN (SELECT id FROM addressbooks WHERE user_id = ?2)",
            params![id, user_id],
            history_row,
        )
        .optional()?)
}

// --------------------------------------------------------------- labels

/// Labels created in the web UI that no contact carries yet.
pub fn empty_labels(conn: &Connection, book_id: i64) -> Result<Vec<String>> {
    let mut st = conn.prepare("SELECT name FROM labels WHERE book_id = ?1 ORDER BY name")?;
    let rows = st.query_map([book_id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(rows)
}

pub fn add_label(conn: &Connection, book_id: i64, name: &str) -> Result<()> {
    conn.execute("INSERT OR IGNORE INTO labels(book_id, name) VALUES (?1, ?2)", params![book_id, name])?;
    Ok(())
}

pub fn remove_label(conn: &Connection, book_id: i64, name: &str) -> Result<()> {
    conn.execute("DELETE FROM labels WHERE book_id = ?1 AND name = ?2 COLLATE NOCASE", params![book_id, name])?;
    Ok(())
}

// ----------------------------------------------------------------- meta

pub fn meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional()?)
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// A random marker for this database's line of history. Sync tokens carry
/// it, so tokens handed out before a full restore are recognised as stale
/// (the restore gives the database a new marker) and clients compare
/// everything again instead of trusting revision numbers that now mean
/// something else.
pub fn sync_epoch(conn: &Connection) -> Result<String> {
    if let Some(e) = meta(conn, "sync_epoch")? {
        return Ok(e);
    }
    new_sync_epoch(conn)
}

pub fn new_sync_epoch(conn: &Connection) -> Result<String> {
    let epoch = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
    set_meta(conn, "sync_epoch", &epoch)?;
    Ok(epoch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(uid: &str, name: &str) -> String {
        format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nN:{name};;;;\r\nEND:VCARD\r\n")
    }

    fn setup() -> (Connection, i64) {
        let conn = open_memory();
        let user = create_user(&conn, "ada", "hash", false).unwrap();
        let book = books(&conn, user).unwrap().remove(0);
        (conn, book.id)
    }

    #[test]
    fn first_user_is_admin_and_gets_a_book() {
        let (conn, _) = setup();
        let u = user_by_name(&conn, "ada").unwrap().unwrap();
        assert!(u.is_admin);
        let second = create_user(&conn, "bob", "hash", false).unwrap();
        assert!(!user_by_id(&conn, second).unwrap().unwrap().is_admin);
        assert!(create_user(&conn, "Bad Name", "hash", false).is_err());
        assert!(create_user(&conn, "ada", "hash", false).is_err());
    }

    #[test]
    fn put_tracks_revisions_history_and_conflicts() {
        let (conn, book) = setup();
        let rev = |c: &Connection| c.query_row("SELECT rev FROM addressbooks WHERE id=?1", [book], |r| r.get::<_, i64>(0)).unwrap();
        let start = rev(&conn);
        let a = put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        assert!(a.created && a.verbatim);
        assert_eq!(rev(&conn), start + 1);
        // identical text: nothing happens
        let same = put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        assert_eq!((same.created, rev(&conn)), (false, start + 1));
        let b = put_card(&conn, book, "a.vcf", &card("u1", "Ada K"), "test").unwrap();
        assert_ne!(a.etag, b.etag);
        assert_eq!(history(&conn, book, "u1").unwrap().len(), 1);
        assert!(matches!(put_card(&conn, book, "b.vcf", &card("u1", "Dup"), "test"), Err(PutError::UidConflict(h)) if h == "a.vcf"));
        assert!(matches!(put_card(&conn, book, "c.vcf", "nope", "test"), Err(PutError::Invalid(_))));
        assert!(matches!(put_card(&conn, book, "../c.vcf", &card("u9", "x"), "test"), Err(PutError::Invalid(_))));
    }

    #[test]
    fn a_book_with_contacts_in_its_trash_is_not_deleted() {
        let (conn, book) = setup();
        put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        assert!(!delete_book(&conn, book).unwrap(), "holds a contact");
        delete_card(&conn, book, "a.vcf", "test").unwrap();
        assert!(!delete_book(&conn, book).unwrap(), "its trash holds a contact");
        assert_eq!(trash(&conn, book).unwrap().len(), 1);
        let id = trash(&conn, book).unwrap()[0].id;
        purge_trash(&conn, book, &[id]).unwrap();
        assert!(delete_book(&conn, book).unwrap());
    }

    #[test]
    fn atomic_work_is_all_or_nothing_and_nests() {
        let (conn, book) = setup();
        let failed: Result<()> = atomic(&conn, || {
            put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").map_err(|e| anyhow::anyhow!("{e}"))?;
            // An inner failure undoes only itself...
            assert!(put_card(&conn, book, "b.vcf", &card("u1", "Same uid"), "test").is_err());
            assert_eq!(card_count(&conn, book)?, 1);
            // ...and an outer one undoes everything.
            bail!("stop")
        });
        assert!(failed.is_err());
        assert_eq!(card_count(&conn, book).unwrap(), 0);
        assert!(conn.is_autocommit(), "no transaction is left open");
        // Unwinding out of the work leaves nothing open either.
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: Result<()> = atomic(&conn, || {
                put_card(&conn, book, "c.vcf", &card("u3", "Cy"), "test").map_err(|e| anyhow::anyhow!("{e}"))?;
                panic!("boom")
            });
        }));
        assert!(caught.is_err() && conn.is_autocommit());
        assert_eq!(card_count(&conn, book).unwrap(), 0);
    }

    #[test]
    fn history_lasts_as_long_as_the_contact_or_its_trash_entry() {
        let (conn, book) = setup();
        put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        put_card(&conn, book, "a.vcf", &card("u1", "Ada K"), "test").unwrap();
        put_card(&conn, book, "b.vcf", &card("u2", "Bob"), "test").unwrap();
        put_card(&conn, book, "b.vcf", &card("u2", "Bob B"), "test").unwrap();
        delete_card(&conn, book, "a.vcf", "test").unwrap();
        tidy(&conn, 30).unwrap();
        assert_eq!(history(&conn, book, "u1").unwrap().len(), 1, "kept while in the trash");
        let id = trash(&conn, book).unwrap()[0].id;
        purge_trash(&conn, book, &[id]).unwrap();
        assert!(history(&conn, book, "u1").unwrap().is_empty(), "gone with the contact");
        assert_eq!(history(&conn, book, "u2").unwrap().len(), 1, "others untouched");
    }

    #[test]
    fn an_older_database_is_upgraded_in_place() {
        let (conn, book) = setup();
        put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        // Put it back the way version 1 left it.
        conn.execute_batch(
            "DROP TABLE feed_calendars; DROP TABLE feeds; DROP TABLE dashboard_keys; DROP TABLE mail_settings; DROP TABLE sub_events; DROP TABLE subscriptions; DROP TABLE event_history; DROP TABLE event_trash; DROP TABLE event_tombstones; DROP TABLE events; DROP TABLE calendars;
             ALTER TABLE users DROP COLUMN me_uid; ALTER TABLE cards DROP COLUMN extra; PRAGMA user_version = 1;",
        )
        .unwrap();
        migrate(&conn).unwrap();
        let user = user_by_name(&conn, "ada").unwrap().unwrap();
        assert_eq!(user.me_uid, None);
        assert_eq!(card_count(&conn, book).unwrap(), 1, "contacts are untouched");
        // The account that existed before calendars did has one now.
        assert_eq!(crate::cal::calendars(&conn, user.id).unwrap().len(), 1);
        migrate(&conn).unwrap();
    }

    #[test]
    fn a_version_5_database_gains_list_columns_without_touching_cards() {
        let (conn, book) = setup();
        let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ada\r\nN:;Ada;;;\r\nNICKNAME:Countess\r\nBDAY:1815-12-10\r\nADR;TYPE=HOME:;;1 Main St;London;;;UK\r\nEND:VCARD\r\n";
        put_card(&conn, book, "a.vcf", text, "test").unwrap();
        put_card(&conn, book, "b.vcf", &card("u2", "Bob"), "test").unwrap();
        let before = card_by_href(&conn, book, "a.vcf").unwrap().unwrap();
        let rev: i64 = conn.query_row("SELECT rev FROM addressbooks WHERE id = ?1", [book], |r| r.get(0)).unwrap();
        conn.execute_batch("DROP TABLE feed_calendars; DROP TABLE feeds; DROP TABLE dashboard_keys; ALTER TABLE cards DROP COLUMN extra; DELETE FROM meta; PRAGMA user_version = 5;").unwrap();
        migrate(&conn).unwrap();
        let after = card_by_href(&conn, book, "a.vcf").unwrap().unwrap();
        assert_eq!((after.vcard.as_str(), after.etag.as_str()), (text, before.etag.as_str()), "card text and ETag unchanged");
        let rev_after: i64 = conn.query_row("SELECT rev FROM addressbooks WHERE id = ?1", [book], |r| r.get(0)).unwrap();
        assert_eq!(rev_after, rev, "no new revision, so phones see no change");
        let list = summaries(&conn, book).unwrap();
        let ada = list.iter().find(|c| c.name == "Ada").unwrap();
        assert_eq!(ada.extra["nickname"], "Countess");
        assert_eq!(ada.extra["birthday"], "1815-12-10");
        assert_eq!(ada.extra["city"], serde_json::json!(["London"]));
        assert_eq!(ada.extra["address"], serde_json::json!(["1 Main St, London, UK"]));
        let bob = list.iter().find(|c| c.name == "Bob").unwrap();
        assert_eq!(bob.extra, serde_json::json!({ "family": "Bob" }), "only what is filled in is listed");
        migrate(&conn).unwrap();
    }

    #[test]
    fn a_version_6_database_gains_dashboard_keys_without_touching_anything_else() {
        let (conn, book) = setup();
        put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        let user = user_by_name(&conn, "ada").unwrap().unwrap();
        create_app_password(&conn, user.id, "phone", "hash").unwrap();
        let before = card_by_href(&conn, book, "a.vcf").unwrap().unwrap();
        conn.execute_batch("DROP TABLE feed_calendars; DROP TABLE feeds; DROP TABLE dashboard_keys; PRAGMA user_version = 6;").unwrap();
        migrate(&conn).unwrap();
        let after = card_by_href(&conn, book, "a.vcf").unwrap().unwrap();
        assert_eq!((after.vcard, after.etag), (before.vcard, before.etag), "the card is untouched");
        assert_eq!(app_passwords(&conn, user.id).unwrap().len(), 1, "sync passwords are kept");
        let keys: i64 = conn.query_row("SELECT COUNT(*) FROM dashboard_keys", [], |r| r.get(0)).unwrap();
        assert_eq!(keys, 0);
        migrate(&conn).unwrap();
    }

    #[test]
    fn a_version_7_database_gains_feeds_without_touching_calendars() {
        let (conn, _) = setup();
        let user = user_by_name(&conn, "ada").unwrap().unwrap();
        let calendar = crate::cal::calendars(&conn, user.id).unwrap().remove(0);
        let text = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:e\r\nDTSTART:20260314T120000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        crate::cal::put_event(&conn, calendar.id, "e.ics", text, "test").unwrap();
        let before = crate::cal::calendars(&conn, user.id).unwrap().remove(0).rev;
        conn.execute_batch("DROP TABLE feed_calendars; DROP TABLE feeds; PRAGMA user_version = 7;").unwrap();
        migrate(&conn).unwrap();
        assert_eq!(crate::cal::event_by_href(&conn, calendar.id, "e.ics").unwrap().unwrap().ical, text);
        assert_eq!(crate::cal::calendars(&conn, user.id).unwrap().remove(0).rev, before, "phones see no change");
        assert_eq!(conn.query_row("SELECT COUNT(*) FROM feeds", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        migrate(&conn).unwrap();
    }

    #[test]
    fn list_fields_written_by_an_older_davit_are_recomputed_once() {
        let (conn, book) = setup();
        put_card(&conn, book, "a.vcf", "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ada\r\nN:Lovelace;Ada;Byron;;\r\nEND:VCARD\r\n", "test").unwrap();
        let before = card_by_href(&conn, book, "a.vcf").unwrap().unwrap();
        // As an older version left it: fewer fields, older version number.
        conn.execute_batch("UPDATE cards SET extra = '{\"nickname\":\"old\"}'; UPDATE meta SET value = '1' WHERE key = 'list_extra_version';").unwrap();
        migrate(&conn).unwrap();
        let list = summaries(&conn, book).unwrap();
        assert_eq!(list[0].extra["middle"], "Byron");
        assert!(list[0].extra.get("nickname").is_none(), "{}", list[0].extra);
        let after = card_by_href(&conn, book, "a.vcf").unwrap().unwrap();
        assert_eq!((after.vcard, after.etag), (before.vcard, before.etag), "the card itself is untouched");
        // Up to date now: a second start leaves the column alone.
        conn.execute_batch("UPDATE cards SET extra = '{}';").unwrap();
        migrate(&conn).unwrap();
        assert_eq!(summaries(&conn, book).unwrap()[0].extra, serde_json::json!({}));
    }

    #[test]
    fn the_owners_contact_follows_the_contact() {
        let (conn, book) = setup();
        let user = || user_by_name(&conn, "ada").unwrap().unwrap();
        assert!(me_card(&conn, &user()).unwrap().is_none());
        let put = put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        set_me(&conn, user().id, Some("u1")).unwrap();
        assert_eq!(me_card(&conn, &user()).unwrap().unwrap().0, put.id);
        // Another account with a contact of the same UID is not it.
        let bob = create_user(&conn, "bob", "hash", false).unwrap();
        set_me(&conn, bob, Some("u1")).unwrap();
        assert!(me_card(&conn, &user_by_id(&conn, bob).unwrap().unwrap()).unwrap().is_none());
        // Deleted: the link simply stops resolving.
        delete_card(&conn, book, "a.vcf", "test").unwrap();
        assert!(me_card(&conn, &user()).unwrap().is_none());
    }

    #[test]
    fn accounts_are_listed_and_deleted_whole() {
        let (conn, book) = setup();
        put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        let bob = create_user(&conn, "bob", "hash", false).unwrap();
        let bobs = books(&conn, bob).unwrap()[0].id;
        put_card(&conn, bobs, "b.vcf", &card("u2", "Bob"), "test").unwrap();
        delete_card(&conn, bobs, "b.vcf", "test").unwrap();
        put_card(&conn, bobs, "c.vcf", &card("u3", "Cy"), "test").unwrap();
        let list = accounts(&conn).unwrap();
        assert_eq!(list.iter().map(|a| (a.username.as_str(), a.admin, a.contacts)).collect::<Vec<_>>(), vec![("ada", true, 1), ("bob", false, 1)]);
        delete_user(&conn, bob).unwrap();
        assert_eq!(accounts(&conn).unwrap().len(), 1);
        let left: i64 = conn.query_row("SELECT (SELECT COUNT(*) FROM cards) + (SELECT COUNT(*) FROM trash) + (SELECT COUNT(*) FROM tombstones)", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 1, "only the other account's contact remains");
    }

    #[test]
    fn changes_come_in_order_and_in_pages() {
        let (conn, book) = setup();
        for n in 1..=4 {
            put_card(&conn, book, &format!("{n}.vcf"), &card(&format!("u{n}"), "N"), "test").unwrap();
        }
        delete_card(&conn, book, "2.vcf", "test").unwrap();
        let names = |list: &[Change]| {
            list.iter().map(|c| match c { Change::Changed(m) => m.href.clone(), Change::Deleted(h) => format!("-{h}") }).collect::<Vec<_>>()
        };
        let (all, cut) = changes_page(&conn, book, 0, true, None).unwrap();
        assert_eq!((names(&all), cut), (vec!["1.vcf".to_string(), "3.vcf".into(), "4.vcf".into(), "-2.vcf".into()], None));
        // Two at a time: each page continues where the last one stopped.
        let (first, cut) = changes_page(&conn, book, 0, true, Some(2)).unwrap();
        assert_eq!(names(&first), vec!["1.vcf", "3.vcf"]);
        let (second, cut2) = changes_page(&conn, book, cut.unwrap(), true, Some(2)).unwrap();
        assert_eq!((names(&second), cut2), (vec!["4.vcf".to_string(), "-2.vcf".into()], None));
        // A first sync is not told about deletions.
        assert_eq!(changes_page(&conn, book, 0, false, None).unwrap().0.len(), 3);
    }

    #[test]
    fn moving_a_card_keeps_it_whole_and_leaves_no_trash() {
        let (conn, book) = setup();
        put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        put_card(&conn, book, "b.vcf", &card("u2", "Bob"), "test").unwrap();
        move_card(&conn, book, "a.vcf", book, "renamed.vcf", "test").unwrap();
        assert!(card_by_href(&conn, book, "a.vcf").unwrap().is_none());
        assert_eq!(card_by_href(&conn, book, "renamed.vcf").unwrap().unwrap().vcard, card("u1", "Ada"));
        assert!(trash(&conn, book).unwrap().is_empty());
        // A move that cannot finish changes nothing: here the new name is
        // not a valid one, after the old card was already taken out.
        assert!(move_card(&conn, book, "b.vcf", book, "bad/name.vcf", "test").is_err());
        assert!(move_card(&conn, book, "missing.vcf", book, "x.vcf", "test").is_err());
        assert_eq!(card_by_href(&conn, book, "b.vcf").unwrap().unwrap().vcard, card("u2", "Bob"));
        assert_eq!(card_count(&conn, book).unwrap(), 2);
        assert!(trash(&conn, book).unwrap().is_empty());
    }

    #[test]
    fn card_without_uid_gets_one() {
        let (conn, book) = setup();
        let p = put_card(&conn, book, "n.vcf", "BEGIN:VCARD\nVERSION:3.0\nFN:No Uid\nEND:VCARD\n", "test").unwrap();
        assert!(!p.verbatim);
        assert_ne!(card_by_href(&conn, book, "n.vcf").unwrap().unwrap().uid, "");
    }

    #[test]
    fn delete_goes_to_trash_and_restores() {
        let (conn, book) = setup();
        put_card(&conn, book, "a.vcf", &card("u1", "Ada"), "test").unwrap();
        let before = changes_since(&conn, book, 0).unwrap();
        assert_eq!((before.0.len(), before.1.len()), (1, 0));
        assert!(delete_card(&conn, book, "a.vcf", "test").unwrap().is_some());
        assert!(delete_card(&conn, book, "a.vcf", "test").unwrap().is_none());
        let after = changes_since(&conn, book, 0).unwrap();
        assert_eq!((after.0.len(), after.1), (0, vec!["a.vcf".to_string()]));
        let t = trash(&conn, book).unwrap();
        assert_eq!(t.len(), 1);
        // the name was reused meanwhile: restore must not overwrite
        put_card(&conn, book, "a.vcf", &card("u2", "Other"), "test").unwrap();
        let id = restore_trash(&conn, book, t[0].id).unwrap().unwrap();
        assert_eq!(cards(&conn, book).unwrap().len(), 2);
        assert!(cards(&conn, book).unwrap().iter().any(|c| c.id == id && c.name == "Ada"));
        assert!(trash(&conn, book).unwrap().is_empty());
        assert!(changes_since(&conn, book, 0).unwrap().1.is_empty(), "tombstone cleared when the name is reused");
    }

    #[test]
    fn slugs() {
        assert_eq!(slugify("Work friends!"), "work-friends");
        assert_eq!(slugify("¿?"), "book");
        assert!(valid_slug("contacts") && !valid_slug("a/b") && !valid_slug(""));
    }
}
