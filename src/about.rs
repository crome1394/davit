//! What the Server tab shows an administrator: how full the server is, and
//! which libraries this build is made of.

use std::path::Path;

use rusqlite::Connection;
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::Config;

const LOCK: &str = include_str!("../Cargo.lock");
const MANIFEST: &str = include_str!("../Cargo.toml");
/// `cargo audit --json` as it stood when this binary was built, or `null`.
const AUDIT: &str = include_str!(concat!(env!("OUT_DIR"), "/audit.json"));

/// Why a listed advisory does or does not matter for Davit. An advisory
/// without a note here has not been looked at yet and should be.
const NOTES: &[(&str, &str)] = &[
    ("RUSTSEC-2026-0374", "Not reachable. Used by the backup encryption library only while Davit is being built, to read its own message files."),
    (
        "RUSTSEC-2026-0543",
        "No known flaw: the date library is no longer maintained. The repeating-event library (rrule) needs it too, so replacing it waits for that one.",
    ),
    ("RUSTSEC-2026-0555", "No known flaw: the time zone half of the date library above, and replaced along with it."),
];

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Library {
    pub name: String,
    pub version: String,
    /// Named in Davit's own manifest, as opposed to pulled in by another.
    pub direct: bool,
}

fn quoted(line: &str, key: &str) -> Option<String> {
    Some(line.strip_prefix(key)?.trim().strip_prefix('=')?.trim().trim_matches('"').to_string())
}

/// Every library in the build, read from the lock file, direct ones first.
pub fn libraries() -> Vec<Library> {
    libraries_from(LOCK, MANIFEST)
}

fn libraries_from(lock: &str, manifest: &str) -> Vec<Library> {
    let direct: Vec<&str> = manifest
        .lines()
        .skip_while(|l| l.trim() != "[dependencies]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter_map(|l| l.split_once('=').map(|(name, _)| name.trim()))
        .filter(|n| !n.is_empty() && !n.starts_with('#'))
        .collect();
    let mut out = Vec::new();
    let mut name = None;
    for line in lock.lines() {
        if let Some(n) = quoted(line, "name") {
            name = Some(n);
        } else if let (Some(version), Some(n)) = (quoted(line, "version"), name.take())
            && n != env!("CARGO_PKG_NAME")
        {
            out.push(Library { direct: direct.contains(&n.as_str()), name: n, version });
        }
    }
    out.sort_by(|a, b| b.direct.cmp(&a.direct).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Known problems in those libraries, as of the build.
pub fn advisories() -> Value {
    advisories_from(AUDIT)
}

fn advisories_from(audit: &str) -> Value {
    let Ok(audit) = serde_json::from_str::<Value>(audit) else { return json!({ "checked": null, "list": [] }) };
    if audit.is_null() {
        return json!({ "checked": null, "list": [] });
    }
    let entry = |kind: &str, item: &Value| {
        let id = item["advisory"]["id"].as_str().unwrap_or("");
        json!({
            "kind": kind,
            "id": id,
            "library": item["package"]["name"],
            "version": item["package"]["version"],
            "title": item["advisory"]["title"],
            "url": item["advisory"]["url"],
            "fixedIn": item["versions"]["patched"],
            "note": NOTES.iter().find(|(known, _)| *known == id).map(|(_, note)| *note),
        })
    };
    let mut list: Vec<Value> = audit["vulnerabilities"]["list"].as_array().into_iter().flatten().map(|v| entry("vulnerability", v)).collect();
    for (kind, items) in audit["warnings"].as_object().into_iter().flatten() {
        list.extend(items.as_array().into_iter().flatten().map(|w| entry(kind, w)));
    }
    json!({ "checked": audit["database"]["last-updated"], "list": list })
}

fn folder_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len())
        .sum()
}

/// A line of `/proc/meminfo` or `/proc/self/status`, in bytes.
fn proc_kb(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with(key))?;
    line[key.len()..].trim().trim_end_matches("kB").trim().parse::<u64>().ok().map(|kb| kb * 1024)
}

/// How much memory answering one whole-address-book request takes, as a
/// multiple of the book's size: the cards, the answer being built, and the
/// answer being sent.
const SYNC_ANSWER_COPIES: u64 = 3;

/// The gauges: each a value against the limit it must stay under.
pub fn status(conn: &Connection, cfg: &Config) -> anyhow::Result<Value> {
    let mut st = conn.prepare(
        "SELECT COUNT(*), COALESCE(SUM(LENGTH(CAST(vcard AS BLOB))), 0), COALESCE(MAX(LENGTH(CAST(vcard AS BLOB))), 0)
         FROM cards GROUP BY book_id",
    )?;
    // SQLite counts in i64; none of these can be negative.
    let size = |r: &rusqlite::Row, i: usize| r.get::<_, i64>(i).map(|n| u64::try_from(n).unwrap_or(0));
    let books = st.query_map([], |r| Ok((size(r, 0)?, size(r, 1)?, size(r, 2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let contacts: u64 = books.iter().map(|b| b.0).sum();
    let largest_book = books.iter().map(|b| b.1).max().unwrap_or(0);
    let largest_card = books.iter().map(|b| b.2).max().unwrap_or(0);

    let database: u64 = ["davit.db", "davit.db-wal"].iter().filter_map(|f| std::fs::metadata(cfg.data.join(f)).ok()).map(|m| m.len()).sum();
    let backups = folder_size(&cfg.backup_dir());
    let disk = nix::sys::statvfs::statvfs(&cfg.data).ok().map(|s| {
        let block = s.fragment_size();
        (s.blocks() * block, s.blocks_available() * block)
    });
    let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let memory = proc_kb(&meminfo, "MemTotal:").zip(proc_kb(&meminfo, "MemAvailable:"));
    let own = proc_kb(&std::fs::read_to_string("/proc/self/status").unwrap_or_default(), "VmRSS:");

    let mut gauges = Vec::new();
    if let Some((total, free)) = disk {
        gauges.push(json!({
            "name": "Disk", "value": total.saturating_sub(free), "limit": total,
            "detail": format!("The database takes {} and the backups {}.", bytes(database), bytes(backups)),
            "advice": "Delete old backups, or give the container a larger disk.",
        }));
    }
    if let Some((total, available)) = memory {
        gauges.push(json!({
            "name": "Memory", "value": total.saturating_sub(available), "limit": total,
            "detail": own.map_or_else(String::new, |o| format!("Davit itself is using {}.", bytes(o))),
            "advice": "Give the container more memory.",
        }));
        // Half the memory is the budget: the rest is for everything else.
        gauges.push(json!({
            "name": "Largest address book in one sync answer", "value": largest_book * SYNC_ANSWER_COPIES, "limit": total / 2,
            "detail": format!(
                "A sync app may ask for a whole address book at once. Answering takes about {SYNC_ANSWER_COPIES} times the book's size ({}) in memory, and half the server's memory is the room for it.",
                bytes(largest_book)
            ),
            "advice": "Give the container more memory, use smaller photos, or split the address book in two.",
        }));
    }
    gauges.push(json!({
        "name": "Largest contact", "value": largest_card, "limit": cfg.max_card,
        "detail": "The most one contact, photo included, may take when a phone uploads it.",
        "advice": "Use a smaller photo for that contact, or raise DAVIT_MAX_CARD_MB in the server settings.",
    }));
    Ok(json!({ "contacts": contacts, "database": database, "backups": backups, "gauges": gauges }))
}

fn bytes(n: u64) -> String {
    if n >= 1 << 30 {
        format!("{:.1} GB", n as f64 / f64::from(1u32 << 30))
    } else if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / f64::from(1u32 << 20))
    } else {
        format!("{} KB", n.div_ceil(1024))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_lock_file() {
        let lock = "version = 4\n\n[[package]]\nname = \"zeta\"\nversion = \"1.2.3\"\nsource = \"x\"\n\n[[package]]\nname = \"alpha\"\nversion = \"0.1.0\"\ndependencies = [\n \"zeta\",\n]\n\n[[package]]\nname = \"davit\"\nversion = \"9.9.9\"\n";
        let manifest = "[package]\nname = \"davit\"\n\n[dependencies]\n# a comment\nzeta = { version = \"1\", features = [\"x\"] }\n\n[dev-dependencies]\nalpha = \"0.1\"\n";
        let libs = libraries_from(lock, manifest);
        assert_eq!(
            libs,
            vec![
                Library { name: "zeta".into(), version: "1.2.3".into(), direct: true },
                Library { name: "alpha".into(), version: "0.1.0".into(), direct: false },
            ]
        );
        // The real files: the server's own framework is a direct dependency.
        assert!(libraries().iter().any(|l| l.name == "axum" && l.direct));
        assert!(libraries().len() > 50);
    }

    #[test]
    fn reads_an_audit_report() {
        assert_eq!(advisories_from("null")["checked"], Value::Null);
        assert_eq!(advisories_from("not json")["list"], json!([]));
        let report = r#"{"database":{"last-updated":"2026-01-02T03:04:05Z"},
            "vulnerabilities":{"list":[{"advisory":{"id":"RUSTSEC-2026-0374","title":"T","url":"https://example.com/a"},
              "package":{"name":"lib-a","version":"1.0.0"},"versions":{"patched":[">=1.0.1"]}}]},
            "warnings":{"unmaintained":[{"kind":"unmaintained","advisory":{"id":"RUSTSEC-0000-0000","title":"U"},"package":{"name":"lib-b","version":"2.0.0"}}]}}"#;
        let a = advisories_from(report);
        assert_eq!(a["checked"], json!("2026-01-02T03:04:05Z"));
        assert_eq!(a["list"].as_array().unwrap().len(), 2);
        assert_eq!((&a["list"][0]["kind"], &a["list"][0]["library"]), (&json!("vulnerability"), &json!("lib-a")));
        assert!(a["list"][0]["note"].as_str().unwrap().contains("Not reachable"));
        assert_eq!((&a["list"][1]["kind"], &a["list"][1]["note"]), (&json!("unmaintained"), &Value::Null));
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!((bytes(1), bytes(1500), bytes(5 << 20), bytes(3 << 30)), ("1 KB".into(), "2 KB".into(), "5.0 MB".into(), "3.0 GB".into()));
        assert_eq!(proc_kb("MemTotal:  262144 kB\nMemAvailable: 1024 kB\n", "MemAvailable:"), Some(1024 * 1024));
    }
}
