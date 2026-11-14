//! Settings, all from `DAVIT_*` environment variables (see
//! `deploy/davit.env.example`). Nothing about a particular installation is
//! compiled in.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

/// An address or range such as `10.0.0.1`, `10.0.0.0/24` or `fd00::/8`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Net {
    addr: IpAddr,
    prefix: u8,
}

/// `::ffff:1.2.3.4` and `1.2.3.4` are the same host.
pub fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        IpAddr::V4(_) => ip,
    }
}

impl Net {
    pub fn parse(s: &str) -> Result<Self> {
        let s = s.trim();
        let (addr, prefix) = match s.split_once('/') {
            Some((a, p)) => (a, Some(p)),
            None => (s, None),
        };
        let addr = canonical(addr.parse().with_context(|| format!("not an IP address: {s}"))?);
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(p) => p.parse::<u8>().ok().filter(|p| *p <= max).with_context(|| format!("bad prefix length: {s}"))?,
            None => max,
        };
        Ok(Self { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let bits = |ip: IpAddr| match ip {
            IpAddr::V4(v) => (u128::from(u32::from(v)), 32u8),
            IpAddr::V6(v) => (u128::from(v), 128u8),
        };
        let (a, width) = bits(self.addr);
        let (b, other) = bits(canonical(ip));
        if width != other {
            return false;
        }
        if self.prefix == 0 {
            return true;
        }
        let shift = u32::from(width - self.prefix);
        (a >> shift) == (b >> shift)
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub addr: SocketAddr,
    pub data: PathBuf,
    /// Host names answered; empty means any.
    pub hosts: Vec<String>,
    /// Reverse proxies whose `X-Forwarded-*` headers are believed.
    pub trusted_proxies: Vec<Net>,
    /// Who may connect at all; empty means anyone who can reach the port.
    pub allow_from: Vec<Net>,
    pub session_days: i64,
    pub trash_days: i64,
    pub max_upload: usize,
    /// Largest single contact a sync client may upload.
    pub max_card: usize,
    /// Hours between automatic backups; 0 turns them off.
    pub backup_every_hours: i64,
    pub backup_keep: usize,
    pub backup_passphrase: Option<String>,
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn number<T: std::str::FromStr>(name: &str, default: T) -> Result<T> {
    match var(name) {
        Some(v) => v.parse().ok().with_context(|| format!("{name} must be a number, got {v:?}")),
        None => Ok(default),
    }
}

fn nets(name: &str) -> Result<Vec<Net>> {
    var(name)
        .map(|v| v.split(',').filter(|s| !s.trim().is_empty()).map(Net::parse).collect::<Result<Vec<_>>>())
        .transpose()
        .with_context(|| format!("in {name}"))
        .map(Option::unwrap_or_default)
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let addr = var("DAVIT_ADDR").unwrap_or_else(|| "127.0.0.1:3040".into());
        let cfg = Self {
            addr: addr.parse().with_context(|| format!("DAVIT_ADDR is not address:port: {addr}"))?,
            data: PathBuf::from(var("DAVIT_DATA").unwrap_or_else(|| "data".into())),
            hosts: var("DAVIT_HOSTS")
                .map(|v| v.split(',').map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty()).collect())
                .unwrap_or_default(),
            trusted_proxies: nets("DAVIT_TRUSTED_PROXIES")?,
            allow_from: nets("DAVIT_ALLOW_FROM")?,
            session_days: number("DAVIT_SESSION_DAYS", 30)?,
            trash_days: number("DAVIT_TRASH_DAYS", 30)?,
            max_upload: number::<usize>("DAVIT_MAX_UPLOAD_MB", 64)? * 1024 * 1024,
            max_card: number::<usize>("DAVIT_MAX_CARD_MB", 10)? * 1024 * 1024,
            backup_every_hours: number("DAVIT_BACKUP_EVERY_HOURS", 24)?,
            backup_keep: number("DAVIT_BACKUP_KEEP", 14)?,
            backup_passphrase: var("DAVIT_BACKUP_PASSPHRASE"),
        };
        if cfg.session_days < 1 {
            bail!("DAVIT_SESSION_DAYS must be at least 1");
        }
        Ok(cfg)
    }

    pub fn db_path(&self) -> PathBuf {
        self.data.join("davit.db")
    }

    pub fn backup_dir(&self) -> PathBuf {
        self.data.join("backups")
    }

    /// Settings for a throwaway instance (tests).
    pub fn for_tests(data: PathBuf) -> Self {
        Self {
            addr: "127.0.0.1:0".parse().unwrap(),
            data,
            hosts: Vec::new(),
            trusted_proxies: Vec::new(),
            allow_from: Vec::new(),
            session_days: 30,
            trash_days: 30,
            max_upload: 64 * 1024 * 1024,
            max_card: 10 * 1024 * 1024,
            backup_every_hours: 0,
            backup_keep: 3,
            backup_passphrase: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        let n = Net::parse("192.0.2.0/24").unwrap();
        assert!(n.contains("192.0.2.9".parse().unwrap()));
        assert!(!n.contains("192.0.3.9".parse().unwrap()));
        assert!(n.contains("::ffff:192.0.2.9".parse().unwrap()));
        assert!(Net::parse("192.0.2.1").unwrap().contains("192.0.2.1".parse().unwrap()));
        assert!(!Net::parse("192.0.2.1").unwrap().contains("192.0.2.2".parse().unwrap()));
        assert!(Net::parse("fd00::/8").unwrap().contains("fd12::1".parse().unwrap()));
        assert!(!Net::parse("fd00::/8").unwrap().contains("10.0.0.1".parse().unwrap()));
        assert!(Net::parse("0.0.0.0/0").unwrap().contains("8.8.8.8".parse().unwrap()));
        assert!(Net::parse("10.0.0.0/33").is_err() && Net::parse("nope").is_err());
    }
}
