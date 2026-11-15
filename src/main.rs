//! Command line: run the server, manage accounts, back up and restore.

use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};
use davit::config::Config;
use davit::{App, auth, backup, db};

const HELP: &str = "\
Davit: contacts server (CardDAV + web UI)

Usage:
  davit                         run the server
  davit user add <name>         create an account (asks for a password)
  davit user passwd <name>      set an account's password
  davit user reset-2fa <name>   turn off two-step sign-in for an account
  davit user list               list accounts
  davit mail check <name> [--days N]
                                read the last N days (3) of an account's inbox
                                again and say what became of each calendar
                                message
  davit backup                  write a backup now
  davit backup --before-upgrade the same, kept only until newer ones exist
  davit restore <file>          replace the database with a backup's copy
                                (stop the server first; refused otherwise)
  davit --version

Settings come from DAVIT_* environment variables; see davit.env.example.";

/// Reads `DAVIT_*=value` lines from the settings file the service uses
/// (`/etc/davit.env`, or `DAVIT_ENV_FILE`), so commands typed in a shell see
/// the same settings as the server. Variables already set win.
fn load_env_file() {
    let path = std::env::var("DAVIT_ENV_FILE").unwrap_or_else(|_| "/etc/davit.env".into());
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    for line in text.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim();
        if line.starts_with('#') || !(key.starts_with("DAVIT_") || key == "RUST_LOG") || std::env::var_os(key).is_some() {
            continue;
        }
        let value = value.trim().trim_matches('"');
        // Safe: nothing else is running yet; this is the first thing main does.
        unsafe { std::env::set_var(key, value) };
    }
}

/// A command run as root would leave root-owned files in the service's data
/// folder, and the service could then no longer write there.
fn refuse_wrong_owner(cfg: &Config) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let (Ok(data), Ok(me)) = (std::fs::metadata(&cfg.data), std::fs::metadata("/proc/self")) else { return Ok(()) };
    if data.uid() != me.uid() {
        bail!(
            "{} belongs to another user. Run this as that user, for example:\n  runuser -u davit -- davit {}",
            cfg.data.display(),
            std::env::args().skip(1).collect::<Vec<_>>().join(" ")
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    load_env_file();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["serve"] => serve(),
        ["--version" | "-V" | "version"] => {
            println!("davit {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["--help" | "-h" | "help"] => {
            println!("{HELP}");
            Ok(())
        }
        ["user", "add", name] => user_add(name),
        ["user", "passwd", name] => user_passwd(name),
        ["user", "reset-2fa", name] => user_reset_2fa(name),
        ["user", "list"] => user_list(),
        ["mail", "check", name] => mail_check(name, 3),
        ["mail", "check", name, "--days", days] => mail_check(name, days.parse().unwrap_or(3)),
        ["backup"] => backup_now("manual"),
        ["backup", "--before-upgrade"] => backup_now("upgrade"),
        ["restore", file] => restore(file),
        _ => {
            eprintln!("{HELP}");
            std::process::exit(2);
        }
    }
}

fn open_db(cfg: &Config) -> Result<rusqlite::Connection> {
    refuse_wrong_owner(cfg)?;
    make_private_dir(&cfg.data)?;
    db::open(&cfg.db_path())
}

fn make_private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if !dir.exists() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Asks twice on a terminal; reads one line when piped (for scripts).
fn read_new_password() -> Result<String> {
    let password = if std::io::stdin().is_terminal() {
        let first = rpassword::prompt_password("New password: ")?;
        let second = rpassword::prompt_password("Again: ")?;
        if first != second {
            bail!("the two entries differ");
        }
        first
    } else {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        line.trim_end_matches(['\r', '\n']).to_string()
    };
    if password.chars().count() < auth::MIN_PASSWORD {
        bail!("use at least {} characters", auth::MIN_PASSWORD);
    }
    Ok(password)
}

fn user_add(name: &str) -> Result<()> {
    let cfg = Config::from_env()?;
    let conn = open_db(&cfg)?;
    if !db::valid_username(name) {
        bail!("user names use a-z, 0-9, '-', '_' and '.', up to 32 characters");
    }
    if db::user_by_name(&conn, name)?.is_some() {
        bail!("an account named {name} exists");
    }
    let hash = auth::hash_password(&read_new_password()?)?;
    let id = db::create_user(&conn, name, &hash, false)?;
    let admin = db::user_by_id(&conn, id)?.is_some_and(|u| u.is_admin);
    println!("Created account {name}{}.", if admin { " (administrator)" } else { "" });
    Ok(())
}

fn user_passwd(name: &str) -> Result<()> {
    let cfg = Config::from_env()?;
    let conn = open_db(&cfg)?;
    let user = db::user_by_name(&conn, name)?.with_context(|| format!("no account named {name}"))?;
    let hash = auth::hash_password(&read_new_password()?)?;
    db::set_password(&conn, user.id, &hash)?;
    db::delete_sessions(&conn, user.id, None)?;
    db::audit(&conn, Some((user.id, &user.username)), "", "command line", "password-changed", "");
    println!("Password changed; {name} is signed out of every browser.");
    Ok(())
}

fn user_reset_2fa(name: &str) -> Result<()> {
    let cfg = Config::from_env()?;
    let conn = open_db(&cfg)?;
    let user = db::user_by_name(&conn, name)?.with_context(|| format!("no account named {name}"))?;
    db::set_totp(&conn, user.id, None, false, "")?;
    db::audit(&conn, Some((user.id, &user.username)), "", "command line", "two-step-disabled", "");
    println!("Two-step sign-in is off for {name}.");
    Ok(())
}

fn user_list() -> Result<()> {
    let cfg = Config::from_env()?;
    let conn = open_db(&cfg)?;
    for u in db::users(&conn)? {
        let mut notes = Vec::new();
        if u.is_admin {
            notes.push("administrator");
        }
        if u.totp_enabled {
            notes.push("two-step sign-in");
        }
        println!("{}{}", u.username, if notes.is_empty() { String::new() } else { format!("  ({})", notes.join(", ")) });
    }
    Ok(())
}

fn mail_check(name: &str, days: i64) -> Result<()> {
    let cfg = Config::from_env()?;
    let conn = open_db(&cfg)?;
    let user = db::user_by_name(&conn, name)?.with_context(|| format!("no account named {name}"))?;
    let lock = parking_lot::Mutex::new(conn);
    match davit::mail::check(&lock, &cfg.data, user.id, Some(days.clamp(1, 30))) {
        Ok(done) => {
            for note in &done.notes {
                println!("{note}");
            }
            println!("{} replies, {} invitations, {} cancellations applied.", done.replies, done.invitations, done.cancellations);
            Ok(())
        }
        Err(why) => bail!("{why}"),
    }
}

fn backup_now(tag: &str) -> Result<()> {
    let cfg = Config::from_env()?;
    let conn = open_db(&cfg)?;
    let name = backup::create(&conn, &cfg.backup_dir(), cfg.backup_passphrase.as_deref(), tag)?;
    backup::prune(&cfg.backup_dir(), cfg.backup_keep)?;
    println!("{}", cfg.backup_dir().join(name).display());
    Ok(())
}

fn restore(file: &str) -> Result<()> {
    let cfg = Config::from_env()?;
    refuse_wrong_owner(&cfg)?;
    let kept = backup::restore_database(&cfg.data, Path::new(file), cfg.backup_passphrase.as_deref())?;
    println!("Restored. The previous database is kept at {}", kept.display());
    std::io::stdout().flush()?;
    Ok(())
}

#[tokio::main]
async fn serve() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_target(false)
        // Colour codes only on a terminal; the journal gets plain text.
        .with_ansi(std::io::stdout().is_terminal())
        .init();
    let cfg = Config::from_env()?;
    let conn = open_db(&cfg)?;
    // Kept until the process ends.
    let _running = db::lock_data_dir(&cfg.data)?;
    if db::users(&conn)?.is_empty() {
        tracing::warn!("no accounts yet: create one with `davit user add <name>`");
    }
    if !cfg.addr.ip().is_loopback() && cfg.allow_from.is_empty() {
        tracing::warn!(
            "listening on {} with DAVIT_ALLOW_FROM unset: anything that can reach this port can try to sign in",
            cfg.addr
        );
    }
    let addr = cfg.addr;
    let state = App::new(cfg, conn);
    tokio::spawn(backup::scheduler(state.clone()));
    tokio::spawn(davit::subs::scheduler(state.clone()));
    tokio::spawn(davit::mail::scheduler(state.clone()));
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| format!("listening on {addr}"))?;
    tracing::info!("Davit {} listening on http://{addr}", env!("CARGO_PKG_VERSION"));
    davit::serve::run(listener, davit::router(state), davit::serve::Limits::default(), shutdown()).await;
    tracing::info!("stopped");
    Ok(())
}

async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate()).expect("signal handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
