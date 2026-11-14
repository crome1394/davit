//! Passwords, sign-in sessions, sync (app) passwords, two-step codes and the
//! wrong-guess limit.
//!
//! Only standard building blocks are used: Argon2id for the account
//! password, SHA-256 for random tokens (which need no slow hash), and
//! HMAC-SHA1 for time-based codes (RFC 6238, what authenticator apps speak).

use std::collections::HashMap;
use std::fmt::Write as _;

use argon2::Argon2;
use argon2::password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash};
use base64::Engine as _;
use hmac::{Hmac, KeyInit, Mac};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const SESSION_COOKIE: &str = "davit_session";

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("the system random source is unavailable");
    buf
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| anyhow::anyhow!("could not hash the password: {e}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}

/// The smallest password accepted for an account.
pub const MIN_PASSWORD: usize = 10;

pub fn sha256_hex(data: &str) -> String {
    let digest = Sha256::digest(data.as_bytes());
    let mut s = String::with_capacity(64);
    for b in digest {
        let _ = write!(s, "{b:02x}");
    }
    s
}

pub fn same(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

/// A session token: 256 random bits. The database stores only its hash.
pub fn new_token() -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for &b in data {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

pub fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in text.chars().filter(|c| !c.is_whitespace() && *c != '=' && *c != '-') {
        let v = BASE32.iter().position(|&x| x as char == c.to_ascii_uppercase())?;
        buf = (buf << 5) | u32::try_from(v).ok()?;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

/// A sync password: 125 random bits shown as `abcde-fghij-klmno-pqrst-uvwxy`.
/// Returns (what the user sees once, what the database stores).
pub fn new_app_password() -> (String, String) {
    let raw = base32_encode(&random_bytes::<16>()).to_ascii_lowercase();
    let raw = &raw[..25];
    let shown = raw.as_bytes().chunks(5).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-");
    (shown, app_password_hash(raw))
}

/// Hash of a sync password as typed (dashes and spaces are optional).
pub fn app_password_hash(typed: &str) -> String {
    let clean: String = typed.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    sha256_hex(&format!("davit-app:{clean}"))
}

// ------------------------------------------------------ two-step codes

const STEP: i64 = 30;

pub fn new_totp_secret() -> String {
    base32_encode(&random_bytes::<20>())
}

fn totp_at(secret: &[u8], step: i64) -> u32 {
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(&step.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let o = (h[19] & 0x0f) as usize;
    let bin = (u32::from(h[o] & 0x7f) << 24) | (u32::from(h[o + 1]) << 16) | (u32::from(h[o + 2]) << 8) | u32::from(h[o + 3]);
    bin % 1_000_000
}

/// Checks a six-digit code, allowing one step of clock drift either way.
/// Returns the step that matched; the caller stores it so the same code
/// cannot be used twice.
pub fn verify_totp(secret: &str, code: &str, now: i64, last_step: i64) -> Option<i64> {
    let secret = base32_decode(secret)?;
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    if code.len() != 6 {
        return None;
    }
    let current = now / STEP;
    (current - 1..=current + 1)
        .filter(|s| *s > last_step)
        .find(|s| same(&format!("{:06}", totp_at(&secret, *s)), &code))
}

/// The link an authenticator app reads from the QR code.
pub fn totp_uri(username: &str, secret: &str) -> String {
    format!("otpauth://totp/Davit:{username}?secret={secret}&issuer=Davit&algorithm=SHA1&digits=6&period=30")
}

/// Ten one-time recovery codes: (shown once, stored hashes one per line).
pub fn new_recovery_codes() -> (Vec<String>, String) {
    let codes: Vec<String> = (0..10)
        .map(|_| {
            let raw = base32_encode(&random_bytes::<8>()).to_ascii_lowercase();
            format!("{}-{}", &raw[..5], &raw[5..10])
        })
        .collect();
    let stored = codes.iter().map(|c| recovery_hash(c)).collect::<Vec<_>>().join("\n");
    (codes, stored)
}

fn recovery_hash(code: &str) -> String {
    let clean: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    sha256_hex(&format!("davit-recovery:{clean}"))
}

/// If `code` is an unused recovery code, returns the stored list without it.
pub fn use_recovery_code(stored: &str, code: &str) -> Option<String> {
    let hash = recovery_hash(code);
    let mut found = false;
    let rest: Vec<&str> = stored
        .lines()
        .filter(|l| {
            let hit = !found && same(l, &hash);
            found |= hit;
            !hit
        })
        .collect();
    found.then(|| rest.join("\n"))
}

// ---------------------------------------------------- wrong-guess limit

/// Slows down password guessing. Five misses are free; after that each miss
/// locks the key (an address or a user name) out for a doubling time, up to
/// an hour. A success clears it.
#[derive(Default)]
pub struct Limiter {
    entries: Mutex<HashMap<String, Entry>>,
}

struct Entry {
    fails: u32,
    until: i64,
    last: i64,
}

const FREE_MISSES: u32 = 5;

impl Limiter {
    /// `Err(seconds)` when the key is locked out.
    pub fn check(&self, key: &str, now: i64) -> Result<(), i64> {
        match self.entries.lock().get(key) {
            Some(e) if e.until > now => Err(e.until - now),
            _ => Ok(()),
        }
    }

    pub fn fail(&self, key: &str, now: i64) {
        let mut map = self.entries.lock();
        // Forget keys that have been quiet for a day; bounds the map.
        map.retain(|_, e| now - e.last < 86400);
        let e = map.entry(key.to_string()).or_insert(Entry { fails: 0, until: 0, last: now });
        e.fails += 1;
        e.last = now;
        if e.fails > FREE_MISSES {
            let wait = 30i64.saturating_mul(1 << (e.fails - FREE_MISSES - 1).min(7)).min(3600);
            e.until = now + wait;
        }
    }

    pub fn clear(&self, key: &str) {
        self.entries.lock().remove(key);
    }
}

/// Reads `name=value` out of a `Cookie` header.
pub fn cookie<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').find_map(|part| {
        let (k, v) = part.trim().split_once('=')?;
        (k == name).then_some(v)
    })
}

/// Decodes `Authorization: Basic …` into (user, password).
pub fn basic(header: &str) -> Option<(String, String)> {
    let (scheme, data) = header.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let (user, pass) = text.split_once(':')?;
    Some((user.to_string(), pass.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords() {
        let h = hash_password("correct horse").unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse", &h));
        assert!(!verify_password("wrong", &h));
        assert!(!verify_password("x", "not a hash"));
    }

    #[test]
    fn base32_round_trip() {
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32_decode("mzxw 6ytb-oi").unwrap(), b"foobar");
        assert!(base32_decode("1").is_none());
    }

    #[test]
    fn totp_matches_rfc_6238() {
        // RFC 6238 appendix B, SHA-1, secret "12345678901234567890".
        let secret = base32_encode(b"12345678901234567890");
        assert_eq!(totp_at(b"12345678901234567890", 59 / 30), 287_082);
        assert_eq!(verify_totp(&secret, "287082", 59, 0), Some(1));
        assert_eq!(verify_totp(&secret, "287 082", 85, 0), Some(1), "one step late is accepted");
        assert_eq!(verify_totp(&secret, "287082", 59, 1), None, "a code cannot be reused");
        assert_eq!(verify_totp(&secret, "000000", 59, 0), None);
    }

    #[test]
    fn app_passwords_ignore_formatting() {
        let (shown, hash) = new_app_password();
        assert_eq!(shown.len(), 29);
        assert_eq!(app_password_hash(&shown), hash);
        assert_eq!(app_password_hash(&shown.replace('-', " ").to_uppercase()), hash);
        assert_ne!(app_password_hash("other"), hash);
    }

    #[test]
    fn recovery_codes_work_once() {
        let (codes, stored) = new_recovery_codes();
        let rest = use_recovery_code(&stored, &codes[3]).unwrap();
        assert_eq!(rest.lines().count(), 9);
        assert!(use_recovery_code(&rest, &codes[3]).is_none());
        assert!(use_recovery_code(&rest, "nope").is_none());
    }

    #[test]
    fn limiter_locks_after_five_misses() {
        let l = Limiter::default();
        for _ in 0..5 {
            l.fail("ip", 100);
            assert!(l.check("ip", 100).is_ok());
        }
        l.fail("ip", 100);
        assert_eq!(l.check("ip", 100), Err(30));
        assert!(l.check("ip", 131).is_ok());
        l.fail("ip", 131);
        assert_eq!(l.check("ip", 131), Err(60));
        l.clear("ip");
        assert!(l.check("ip", 131).is_ok());
    }

    #[test]
    fn headers() {
        assert_eq!(cookie("a=1; davit_session=xyz; b=2", SESSION_COOKIE), Some("xyz"));
        assert_eq!(basic("Basic YWRhOnNlY3JldDp4").unwrap(), ("ada".to_string(), "secret:x".to_string()));
        assert!(basic("Bearer abc").is_none());
    }
}
