//! Backups and restore.
//!
//! A backup is one zip holding two views of the same data:
//!
//! * `davit.db`: a consistent copy of the whole database (accounts,
//!   history, trash, everything), for a full restore with `davit restore`.
//! * `contacts/<user>/<book>/<file>.vcf`: every card as a plain vCard, so a
//!   backup stays useful without Davit.
//! * `calendars/<user>/<calendar>/<file>.ics`: every event the same way.
//!
//! With `DAVIT_BACKUP_PASSPHRASE` set the zip is encrypted in the standard
//! `age` format (`.zip.age`); the `age` command-line tool can open it too.

use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};

use age::secrecy::SecretString;
use anyhow::{Context, Result, bail};
use rusqlite::Connection;
use serde::Serialize;
use zip::write::SimpleFileOptions;

use crate::{State, db};

/// scrypt cost for encrypting: 2^15, about 32 MB of memory. age's default
/// aims at a second of work, which on a small container can ask for more
/// memory than the container has.
const WORK_FACTOR: u8 = 15;
/// The most a backup made elsewhere may ask for when it is restored here.
const MAX_WORK_FACTOR: u8 = 17;

#[derive(Debug, Serialize)]
pub struct Info {
    pub name: String,
    pub size: u64,
    pub created: i64,
    pub encrypted: bool,
}

/// Backup file names are generated here; anything else is refused, so a
/// name from a request can never point outside the backup folder.
pub fn valid_name(name: &str) -> bool {
    let stem = name.strip_suffix(".zip.age").or_else(|| name.strip_suffix(".zip"));
    stem.and_then(|s| s.strip_prefix("davit-"))
        .is_some_and(|s| !s.is_empty() && s.len() <= 40 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

pub fn list(dir: &Path) -> Result<Vec<Info>> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else { return Ok(out) };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !valid_name(&name) {
            continue;
        }
        let meta = e.metadata()?;
        let created = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
        out.push(Info { encrypted: name.ends_with(".age"), name, size: meta.len(), created });
    }
    out.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(out)
}

fn private_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// The files one backup run works with.
struct Run {
    base: String,
    snapshot: PathBuf,
    zip_tmp: PathBuf,
}

impl Run {
    fn begin(dir: &Path, tag: &str) -> Result<Self> {
        fs::create_dir_all(dir)?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let base = format!("davit-{stamp}-{tag}");
        let run = Self { snapshot: dir.join(format!(".{base}.db.tmp")), zip_tmp: dir.join(format!(".{base}.zip.tmp")), base };
        run.clean();
        Ok(run)
    }

    fn clean(&self) {
        let _ = fs::remove_file(&self.snapshot);
        let _ = fs::remove_file(&self.zip_tmp);
    }

    /// A consistent copy of the database, even while the server keeps
    /// running. The only step that needs the live connection.
    fn snapshot(&self, conn: &Connection) -> Result<()> {
        conn.execute("VACUUM INTO ?1", [self.snapshot.to_string_lossy().as_ref()]).context("copying the database")?;
        Ok(())
    }

    /// Builds the backup file from the snapshot alone.
    fn pack(&self, dir: &Path, passphrase: Option<&str>) -> Result<String> {
        let conn = Connection::open_with_flags(&self.snapshot, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut zip = zip::ZipWriter::new(private_file(&self.zip_tmp)?);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
        let manifest = serde_json::json!({
            "app": "davit",
            "version": env!("CARGO_PKG_VERSION"),
            "created": chrono::Utc::now().to_rfc3339(),
            "format": 1,
        });
        zip.start_file("manifest.json", opts)?;
        zip.write_all(serde_json::to_string_pretty(&manifest)?.as_bytes())?;
        for user in db::users(&conn)? {
            for book in db::books(&conn, user.id)? {
                for card in db::cards(&conn, book.id)? {
                    zip.start_file(format!("contacts/{}/{}/{}", user.username, book.slug, entry_name(&card.href)), opts)?;
                    zip.write_all(card.vcard.as_bytes())?;
                }
                // The book's display name, so a restore can recreate it.
                zip.start_file(format!("contacts/{}/{}/.name", user.username, book.slug), opts)?;
                zip.write_all(book.name.as_bytes())?;
            }
        }
        for user in db::users(&conn)? {
            for calendar in crate::cal::calendars(&conn, user.id)? {
                for event in crate::cal::events_between(&conn, calendar.id, None)? {
                    zip.start_file(format!("calendars/{}/{}/{}", user.username, calendar.slug, entry_name(&event.href)), opts)?;
                    zip.write_all(event.ical.as_bytes())?;
                }
                zip.start_file(format!("calendars/{}/{}/.name", user.username, calendar.slug), opts)?;
                zip.write_all(calendar.name.as_bytes())?;
            }
        }
        drop(conn);
        zip.start_file("davit.db", opts)?;
        io::copy(&mut File::open(&self.snapshot)?, &mut zip)?;
        zip.finish()?.sync_all()?;
        if let Some(pass) = passphrase {
            let name = format!("{}.zip.age", self.base);
            let mut recipient = age::scrypt::Recipient::new(SecretString::from(pass.to_owned()));
            recipient.set_work_factor(WORK_FACTOR);
            let enc = age::Encryptor::with_recipients(std::iter::once(&recipient as &dyn age::Recipient))
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let mut out = enc.wrap_output(private_file(&dir.join(&name))?)?;
            io::copy(&mut File::open(&self.zip_tmp)?, &mut out)?;
            out.finish()?.sync_all()?;
            Ok(name)
        } else {
            let name = format!("{}.zip", self.base);
            fs::rename(&self.zip_tmp, dir.join(&name))?;
            Ok(name)
        }
    }
}

/// Writes a backup into `dir` and returns its file name. `tag` goes into
/// the name (`auto`, `manual`, `upgrade`).
pub fn create(conn: &Connection, dir: &Path, passphrase: Option<&str>, tag: &str) -> Result<String> {
    let run = Run::begin(dir, tag)?;
    let result = run.snapshot(conn).and_then(|()| run.pack(dir, passphrase));
    run.clean();
    result
}

/// `create` for the running server: the shared connection is held only
/// while the database is copied (a moment), not while the copy is zipped
/// and encrypted, so sync and the web interface carry on meanwhile.
pub fn create_live(db: &parking_lot::Mutex<Connection>, dir: &Path, passphrase: Option<&str>, tag: &str) -> Result<String> {
    let run = Run::begin(dir, tag)?;
    // Its own statement, so the lock is released before packing starts.
    let copied = run.snapshot(&db.lock());
    let result = copied.and_then(|()| run.pack(dir, passphrase));
    run.clean();
    result
}

/// Card file names inside the zip: `/` cannot occur, and a leading dot is
/// reserved for Davit's own entries.
fn entry_name(href: &str) -> String {
    if href.starts_with('.') { format!("_{href}") } else { href.to_string() }
}

/// How many of the backups taken before upgrades are kept.
const KEEP_UPGRADE: usize = 3;

/// Deletes all but the newest `keep` automatic backups and the newest few
/// taken before upgrades. Backups made by hand, uploaded, or taken before a
/// restore are only ever removed by the user.
pub fn prune(dir: &Path, keep: usize) -> Result<()> {
    let all = list(dir)?;
    for (tag, keep) in [("-auto.", keep.max(1)), ("-upgrade.", KEEP_UPGRADE)] {
        for old in all.iter().filter(|b| b.name.contains(tag)).skip(keep) {
            fs::remove_file(dir.join(&old.name))?;
        }
    }
    Ok(())
}

/// A backup opened for reading, decrypted to a temporary file if needed.
pub struct Opened {
    zip: zip::ZipArchive<File>,
}

pub fn open(mut file: File, encrypted: bool, passphrase: Option<&str>, scratch: &Path) -> Result<Opened> {
    file.rewind()?;
    let plain = if encrypted {
        let Some(pass) = passphrase.filter(|p| !p.is_empty()) else {
            bail!("This backup is encrypted. Enter its passphrase.");
        };
        let mut identity = age::scrypt::Identity::new(SecretString::from(pass.to_owned()));
        identity.set_max_work_factor(MAX_WORK_FACTOR);
        let dec = age::Decryptor::new(io::BufReader::new(file)).map_err(|_| anyhow::anyhow!("Not an age-encrypted file."))?;
        let mut reader = dec
            .decrypt(std::iter::once(&identity as &dyn age::Identity))
            .map_err(|_| anyhow::anyhow!("Wrong passphrase, or the backup is damaged."))?;
        fs::create_dir_all(scratch)?;
        let path = scratch.join(format!(".restore-{}.tmp", uuid::Uuid::new_v4()));
        let mut out = private_file(&path)?;
        // Unlinked at once: the data lives only as long as this handle.
        let mut out_read = File::open(&path)?;
        fs::remove_file(&path)?;
        io::copy(&mut reader, &mut out).context("decrypting the backup")?;
        out.flush()?;
        out_read.rewind()?;
        out_read
    } else {
        file
    };
    let zip = zip::ZipArchive::new(plain).map_err(|_| anyhow::anyhow!("That file is not a Davit backup."))?;
    let opened = Opened { zip };
    if !opened.zip.file_names().flatten().any(|n| n == "manifest.json") {
        bail!("That file is not a Davit backup.");
    }
    Ok(opened)
}

/// Is this a zip (as opposed to an age file)? Looks at the first bytes.
pub fn looks_encrypted(file: &mut File) -> Result<bool> {
    let mut head = [0u8; 4];
    file.rewind()?;
    let n = file.read(&mut head)?;
    file.rewind()?;
    Ok(!(n == 4 && &head[..2] == b"PK"))
}

#[derive(Debug, Default, Serialize)]
pub struct Restored {
    pub books: usize,
    pub restored: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub failed: Vec<String>,
}

/// One address book in a backup: (slug, display name, cards as (file name, text)).
type BookInBackup = (String, String, Vec<(String, String)>);

impl Opened {
    /// The user's cards in the backup, per address book.
    fn contacts_of(&mut self, username: &str) -> Result<Vec<BookInBackup>> {
        let prefix = format!("contacts/{username}/");
        let names: Vec<String> = self.zip.file_names().flatten().map(std::borrow::Cow::into_owned).filter(|n| n.starts_with(&prefix)).collect();
        let mut books: Vec<BookInBackup> = Vec::new();
        for full in names {
            let rest = &full[prefix.len()..];
            let Some((slug, file)) = rest.split_once('/') else { continue };
            if file.is_empty() || file.contains('/') {
                continue;
            }
            let mut text = String::new();
            self.zip.by_name(&full)?.take(64 * 1024 * 1024).read_to_string(&mut text).with_context(|| format!("reading {full}"))?;
            let at = if let Some(i) = books.iter().position(|b| b.0 == slug) { i } else {
                books.push((slug.to_string(), slug.to_string(), Vec::new()));
                books.len() - 1
            };
            if file == ".name" {
                books[at].1 = text;
            } else {
                let href = file.strip_prefix('_').filter(|h| h.starts_with('.')).unwrap_or(file);
                books[at].2.push((href.to_string(), text));
            }
        }
        Ok(books)
    }

    /// Makes the user's address books match the backup. Contacts that are
    /// not in the backup go to the trash (so the restore itself can be
    /// undone); address books the backup does not mention are left alone.
    pub fn restore_contacts(&mut self, conn: &Connection, user: &db::User) -> Result<Restored> {
        let books = self.contacts_of(&user.username)?;
        if books.is_empty() {
            bail!("The backup holds no contacts for {}.", user.username);
        }
        // All of it or none: a fault midway must not leave some address
        // books restored and others not.
        db::atomic(conn, || {
        let mut out = Restored::default();
        for (slug, name, cards) in books {
            if !db::valid_slug(&slug) {
                out.failed.push(format!("address book {slug:?}: invalid name"));
                continue;
            }
            let book = match db::book_by_slug(conn, user.id, &slug)? {
                Some(b) => b,
                None => db::create_book(conn, user.id, &slug, &name, "")?,
            };
            out.books += 1;
            let wanted: std::collections::HashSet<&str> = cards.iter().map(|(h, _)| h.as_str()).collect();
            // First clear what the backup does not have. This also frees
            // UIDs that moved to another file name since the backup.
            for existing in db::card_metas(conn, book.id)? {
                if !wanted.contains(existing.href.as_str()) {
                    db::delete_card(conn, book.id, &existing.href, "restore from backup")?;
                    out.removed += 1;
                }
            }
            for (href, text) in &cards {
                let before = db::card_by_href(conn, book.id, href)?.map(|c| c.etag);
                match db::put_card(conn, book.id, href, text, "restore from backup") {
                    Ok(put) if before.as_deref() == Some(put.etag.as_str()) => out.unchanged += 1,
                    Ok(_) => out.restored += 1,
                    Err(e) => out.failed.push(format!("{href}: {e}")),
                }
            }
        }
        Ok(out)
        })
    }

    /// Writes the backup's database copy to `dest`.
    pub fn extract_db(&mut self, dest: &Path) -> Result<()> {
        let mut entry = self.zip.by_name("davit.db").context("the backup has no database copy")?;
        let mut out = private_file(dest)?;
        io::copy(&mut entry, &mut out)?;
        out.sync_all()?;
        Ok(())
    }
}

/// Runs in the background: an automatic backup when the last one is older
/// than the configured interval, pruning, and database housekeeping.
pub async fn scheduler(state: State) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(900));
    loop {
        tick.tick().await;
        let st = state.clone();
        let res = tokio::task::spawn_blocking(move || -> Result<()> {
            let _guard = st.backup_lock.blocking_lock();
            let dir = st.cfg.backup_dir();
            {
                let conn = st.db.lock();
                db::tidy(&conn, st.cfg.trash_days)?;
                let every = st.cfg.backup_every_hours;
                let last: i64 = db::meta(&conn, "last_auto_backup")?.and_then(|v| v.parse().ok()).unwrap_or(0);
                if every <= 0 || db::now() - last < every * 3600 {
                    // Still tidy up after backups made by an upgrade.
                    return prune(&dir, st.cfg.backup_keep);
                }
            }
            let name = create_live(&st.db, &dir, st.cfg.backup_passphrase.as_deref(), "auto")?;
            db::set_meta(&st.db.lock(), "last_auto_backup", &db::now().to_string())?;
            prune(&dir, st.cfg.backup_keep)?;
            tracing::info!("automatic backup written: {name}");
            Ok(())
        })
        .await;
        match res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::error!("scheduled backup failed: {e:#}"),
            Err(e) => tracing::error!("scheduled backup task failed: {e}"),
        }
    }
}

/// `davit restore <file>`: replaces the whole database with the copy in a
/// backup. The server must be stopped. The current database is kept beside
/// the new one, never deleted.
pub fn restore_database(data: &Path, backup: &Path, passphrase: Option<&str>) -> Result<PathBuf> {
    fs::create_dir_all(data)?;
    // Held to the end: a server cannot start halfway through, and a running
    // one (which would keep writing to the file being replaced) stops this.
    let _lock = db::lock_data_dir(data)?;
    let mut file = File::open(backup).with_context(|| format!("opening {}", backup.display()))?;
    let encrypted = looks_encrypted(&mut file)?;
    let mut opened = open(file, encrypted, passphrase, data)?;
    let incoming = data.join("davit.db.restoring");
    let _ = fs::remove_file(&incoming);
    opened.extract_db(&incoming)?;
    // Refuse a copy this version cannot read, before touching anything.
    {
        let check = Connection::open(&incoming)?;
        let ok: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
        if ok != "ok" {
            let _ = fs::remove_file(&incoming);
            bail!("the database inside the backup is damaged: {ok}");
        }
        db::migrate(&check)?;
        db::new_sync_epoch(&check)?;
    }
    let live = data.join("davit.db");
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let kept = data.join(format!("davit.db.before-restore-{stamp}"));
    if live.exists() {
        // Fold the write-ahead log into the file so the kept copy is whole.
        if let Ok(c) = Connection::open(&live) {
            let _ = c.pragma_update(None, "wal_checkpoint", "TRUNCATE");
        }
        fs::rename(&live, &kept)?;
        for ext in ["-wal", "-shm"] {
            let _ = fs::remove_file(data.join(format!("davit.db{ext}")));
        }
    }
    fs::rename(&incoming, &live)?;
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(uid: &str, name: &str) -> String {
        format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nEND:VCARD\r\n")
    }

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("davit-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn round_trip(passphrase: Option<&str>) {
        let dir = temp();
        let conn = db::open(&dir.join("davit.db")).unwrap();
        let uid = db::create_user(&conn, "ada", "h", false).unwrap();
        let user = db::user_by_id(&conn, uid).unwrap().unwrap();
        let book = db::books(&conn, uid).unwrap()[0].id;
        db::put_card(&conn, book, "a.vcf", &card("a", "Ada"), "t").unwrap();
        db::put_card(&conn, book, "b.vcf", &card("b", "Bob"), "t").unwrap();
        let calendar = crate::cal::calendars(&conn, uid).unwrap()[0].id;
        let lunch = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:e1\r\nDTSTART:20260314T120000Z\r\nSUMMARY:Lunch\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        crate::cal::put_event(&conn, calendar, "e1.ics", lunch, "t").unwrap();
        let backups = dir.join("backups");
        let name = create(&conn, &backups, passphrase, "manual").unwrap();
        assert!(valid_name(&name), "{name}");
        assert_eq!(name.ends_with(".age"), passphrase.is_some());

        // Life goes on: one edited, one deleted, one added.
        db::put_card(&conn, book, "a.vcf", &card("a", "Ada Changed"), "t").unwrap();
        db::delete_card(&conn, book, "b.vcf", "t").unwrap();
        db::put_card(&conn, book, "c.vcf", &card("c", "Carol"), "t").unwrap();

        let mut f = File::open(backups.join(&name)).unwrap();
        let enc = looks_encrypted(&mut f).unwrap();
        assert_eq!(enc, passphrase.is_some());
        if enc {
            assert!(open(File::open(backups.join(&name)).unwrap(), true, Some("wrong"), &dir).is_err());
        }
        let mut opened = open(f, enc, passphrase, &dir).unwrap();
        // Events are in the backup as plain files, exactly as stored.
        let mut kept = String::new();
        opened.zip.by_name("calendars/ada/calendar/e1.ics").unwrap().read_to_string(&mut kept).unwrap();
        assert_eq!(kept, lunch);
        let r = opened.restore_contacts(&conn, &user).unwrap();
        assert_eq!((r.restored, r.removed, r.failed.len()), (2, 1, 0));
        let names: Vec<String> = db::cards(&conn, book).unwrap().into_iter().map(|c| c.name).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"Ada".to_string()) && names.contains(&"Bob".to_string()));
        assert!(db::trash(&conn, book).unwrap().iter().any(|t| t.name == "Carol"), "the removed contact is in the trash");

        // Full restore brings the database back as it was at backup time,
        // but never under a running server.
        drop(conn);
        let running = db::lock_data_dir(&dir).unwrap();
        let refused = restore_database(&dir, &backups.join(&name), passphrase).unwrap_err();
        assert!(refused.to_string().contains("Stop it first"), "{refused}");
        drop(running);
        let kept = restore_database(&dir, &backups.join(&name), passphrase).unwrap();
        assert!(kept.exists());
        let conn = db::open(&dir.join("davit.db")).unwrap();
        assert_eq!(db::cards(&conn, book).unwrap().len(), 2);
        assert_eq!(crate::cal::event_by_href(&conn, calendar, "e1.ics").unwrap().unwrap().ical, lunch);
        assert!(db::trash(&conn, book).unwrap().is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plain_backup_round_trip() {
        round_trip(None);
    }

    #[test]
    fn encrypted_backup_round_trip() {
        round_trip(Some("correct horse battery staple"));
    }

    #[test]
    fn names_and_pruning() {
        assert!(valid_name("davit-20261114-120000-auto.zip") && valid_name("davit-20261114-120000-manual.zip.age"));
        assert!(!valid_name("../davit-x.zip") && !valid_name("davit-.zip") && !valid_name("other.zip") && !valid_name("davit-a/b.zip"));
        let dir = temp();
        for n in [
            "davit-1-auto.zip", "davit-2-auto.zip", "davit-3-auto.zip", "davit-0-manual.zip", "davit-4-upgrade.zip",
            "davit-5-upgrade.zip", "davit-6-upgrade.zip", "davit-7-upgrade.zip",
        ] {
            fs::write(dir.join(n), b"x").unwrap();
        }
        prune(&dir, 2).unwrap();
        let left: Vec<String> = list(&dir).unwrap().into_iter().map(|b| b.name).collect();
        assert_eq!(
            left,
            vec!["davit-7-upgrade.zip", "davit-6-upgrade.zip", "davit-5-upgrade.zip", "davit-3-auto.zip", "davit-2-auto.zip", "davit-0-manual.zip"]
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
