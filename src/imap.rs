//! Just enough IMAP (RFC 9051) to read replies and invitations: sign in,
//! open the inbox, find new messages that carry a calendar, fetch them
//! without marking them read. Over TLS only (port 993).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// Messages larger than this are not fetched: an invitation is a few KB.
const MAX_MESSAGE: u64 = 2 * 1024 * 1024;

/// What one line of a server's answer holds: text, then any literals
/// (`{n}` followed by n bytes) it announced.
struct Answer {
    lines: Vec<(String, Vec<Vec<u8>>)>,
    status: String,
}

pub struct Session<S: Read + Write> {
    io: BufReader<S>,
    tag: u32,
}

/// `"…"` with the two characters that need it escaped.
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl<S: Read + Write> Session<S> {
    /// Takes over a connected stream and reads the server's greeting.
    pub fn start(stream: S) -> Result<Self, String> {
        let mut s = Self {
            io: BufReader::new(stream),
            tag: 0,
        };
        let greeting = s.line()?;
        if !greeting.starts_with("* OK") && !greeting.starts_with("* PREAUTH") {
            return Err("The mail server did not greet as an IMAP server.".into());
        }
        Ok(s)
    }

    fn line(&mut self) -> Result<String, String> {
        let mut buf = Vec::new();
        let n = self
            .io
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("The mail server stopped answering ({e})."))?;
        if n == 0 {
            return Err("The mail server closed the connection.".into());
        }
        if buf.len() > 64 * 1024 {
            return Err("The mail server sent a line far too long.".into());
        }
        Ok(String::from_utf8_lossy(&buf)
            .trim_end_matches(['\r', '\n'])
            .to_string())
    }

    fn command(&mut self, cmd: &str) -> Result<Answer, String> {
        self.tag += 1;
        let tag = format!("d{}", self.tag);
        let s = self.io.get_mut();
        s.write_all(format!("{tag} {cmd}\r\n").as_bytes())
            .and_then(|()| s.flush())
            .map_err(|e| format!("Could not talk to the mail server ({e})."))?;
        let mut lines = Vec::new();
        loop {
            let mut text = self.line()?;
            if let Some(rest) = text.strip_prefix(&format!("{tag} ")) {
                return Ok(Answer {
                    lines,
                    status: rest.to_string(),
                });
            }
            let mut literals = Vec::new();
            // `… {123}` ends a line that continues with 123 bytes.
            while let Some(n) = text
                .strip_suffix('}')
                .and_then(|t| t.rsplit_once('{'))
                .and_then(|(_, n)| n.parse::<u64>().ok())
            {
                if n > MAX_MESSAGE + 4096 {
                    return Err("The mail server sent more than expected.".into());
                }
                let mut data = vec![0; usize::try_from(n).unwrap_or(0)];
                self.io
                    .read_exact(&mut data)
                    .map_err(|e| format!("The mail server stopped answering ({e})."))?;
                literals.push(data);
                let more = self.line()?;
                text.push_str(&more);
            }
            lines.push((text, literals));
        }
    }

    fn ok(&mut self, cmd: &str) -> Result<Answer, String> {
        let a = self.command(cmd)?;
        if a.status.starts_with("OK") {
            Ok(a)
        } else {
            Err(a
                .status
                .split_once(' ')
                .map_or(a.status.clone(), |(_, why)| why.to_string()))
        }
    }

    pub fn login(&mut self, user: &str, password: &str) -> Result<(), String> {
        self.ok(&format!("LOGIN {} {}", quote(user), quote(password)))
            .map(|_| ())
            .map_err(|why| format!("The mail server refused the sign-in: {why}"))
    }

    /// Opens the inbox read-only; returns its UIDVALIDITY.
    pub fn inbox(&mut self) -> Result<u64, String> {
        let a = self.ok("EXAMINE INBOX")?;
        Ok(a.lines
            .iter()
            .find_map(|(l, _)| {
                l.split("UIDVALIDITY ")
                    .nth(1)
                    .and_then(|r| r.split(']').next())
                    .and_then(|n| n.trim().parse().ok())
            })
            .unwrap_or(0))
    }

    /// UIDs of messages after `after`, or (when `after` is 0) of those
    /// received since `since` (`14-Nov-2026`).
    pub fn search(&mut self, after: u64, since: &str) -> Result<Vec<u64>, String> {
        let a = if after > 0 {
            self.ok(&format!("UID SEARCH UID {}:*", after + 1))?
        } else {
            self.ok(&format!("UID SEARCH SINCE {since}"))?
        };
        let mut out: Vec<u64> = a
            .lines
            .iter()
            .filter(|(l, _)| l.starts_with("* SEARCH"))
            .flat_map(|(l, _)| {
                l[8..]
                    .split_whitespace()
                    .filter_map(|n| n.parse().ok())
                    .collect::<Vec<u64>>()
            })
            .collect();
        // `n:*` always answers with the last message, even an old one.
        out.retain(|u| *u > after);
        out.sort_unstable();
        Ok(out)
    }

    /// Of `uids`, those whose structure shows a calendar part, and which
    /// are small enough to fetch.
    pub fn with_calendar(&mut self, uids: &[u64]) -> Result<Vec<u64>, String> {
        let mut out = Vec::new();
        for chunk in uids.chunks(100) {
            let set = chunk
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let a = self.ok(&format!("UID FETCH {set} (UID RFC822.SIZE BODYSTRUCTURE)"))?;
            for (line, _) in &a.lines {
                let lower = line.to_ascii_lowercase();
                let uid = lower
                    .split("uid ")
                    .nth(1)
                    .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next())
                    .and_then(|n| n.parse::<u64>().ok());
                let size = lower
                    .split("rfc822.size ")
                    .nth(1)
                    .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next())
                    .and_then(|n| n.parse::<u64>().ok())
                    .unwrap_or(0);
                if let Some(uid) = uid
                    && (lower.contains("\"calendar\"") || lower.contains(".ics\""))
                    && size <= MAX_MESSAGE
                {
                    out.push(uid);
                }
            }
        }
        Ok(out)
    }

    /// The whole message, without marking it read.
    pub fn fetch(&mut self, uid: u64) -> Result<Vec<u8>, String> {
        let a = self.ok(&format!("UID FETCH {uid} BODY.PEEK[]"))?;
        a.lines
            .into_iter()
            .find_map(|(_, mut lits)| (!lits.is_empty()).then(|| lits.remove(0)))
            .ok_or_else(|| "The mail server sent no message.".to_string())
    }

    pub fn logout(mut self) {
        let _ = self.command("LOGOUT");
    }
}

/// Connects over TLS, checking the server's certificate against the
/// usual public roots.
pub fn connect(
    host: &str,
    port: u16,
    public_only: bool,
) -> Result<Session<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>, String> {
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|_| format!("The mail server {host} was not found."))?
        .find(|a| !public_only || crate::fetch::is_public(a.ip()))
        .ok_or_else(|| format!("The mail server {host} is not on the public internet."))?;
    let sock = TcpStream::connect_timeout(&addr, Duration::from_secs(20))
        .map_err(|e| format!("Could not reach {host}:{port} ({e})."))?;
    sock.set_read_timeout(Some(Duration::from_secs(60))).ok();
    sock.set_write_timeout(Some(Duration::from_secs(30))).ok();
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.into(),
    };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| format!("{host} is not a server name."))?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    Session::start(rustls::StreamOwned::new(conn, sock))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A stream that plays back a server's side and records what was sent.
    struct Script {
        input: Cursor<Vec<u8>>,
        sent: Vec<u8>,
    }
    impl Read for Script {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(buf)
        }
    }
    impl Write for Script {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.sent.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn signs_in_finds_and_fetches_calendar_messages() {
        let message = "From: sam@example.com\r\nContent-Type: text/calendar; method=REPLY\r\n\r\nBEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n";
        let server = format!(
            "* OK ready\r\nd1 OK signed in\r\n\
             * 3 EXISTS\r\n* OK [UIDVALIDITY 777] ok\r\nd2 OK [READ-ONLY] done\r\n\
             * SEARCH 40 41 42\r\nd3 OK\r\n\
             * 1 FETCH (UID 40 RFC822.SIZE 900 BODYSTRUCTURE (\"text\" \"plain\" NIL NIL NIL \"7bit\" 10 1))\r\n\
             * 2 FETCH (UID 41 RFC822.SIZE 1200 BODYSTRUCTURE ((\"text\" \"plain\") (\"text\" \"calendar\" (\"method\" \"REPLY\")) \"mixed\"))\r\n\
             * 3 FETCH (UID 42 RFC822.SIZE 99999999 BODYSTRUCTURE (\"text\" \"calendar\"))\r\nd4 OK\r\n\
             * 2 FETCH (UID 41 BODY[] {{{}}}\r\n{})\r\nd5 OK\r\nd6 OK bye\r\n",
            message.len(),
            message
        );
        let mut s = Session::start(Script {
            input: Cursor::new(server.into_bytes()),
            sent: Vec::new(),
        })
        .unwrap();
        s.login("ada@example.com", "app \"pass\"").unwrap();
        assert_eq!(s.inbox().unwrap(), 777);
        assert_eq!(s.search(39, "").unwrap(), vec![40, 41, 42]);
        assert_eq!(
            s.with_calendar(&[40, 41, 42]).unwrap(),
            vec![41],
            "plain text and the oversized one are skipped"
        );
        assert_eq!(String::from_utf8(s.fetch(41).unwrap()).unwrap(), message);
        let sent = String::from_utf8(s.io.get_ref().sent.clone()).unwrap();
        assert!(
            sent.contains("d1 LOGIN \"ada@example.com\" \"app \\\"pass\\\"\"\r\n")
                && sent.contains("EXAMINE INBOX")
                && sent.contains("BODY.PEEK[]"),
            "{sent}"
        );
        s.logout();
    }

    #[test]
    fn a_refused_sign_in_says_why() {
        let mut s = Session::start(Script {
            input: Cursor::new(
                b"* OK hi\r\nd1 NO [AUTHENTICATIONFAILED] Invalid credentials\r\n".to_vec(),
            ),
            sent: Vec::new(),
        })
        .unwrap();
        let err = s.login("a", "b").unwrap_err();
        assert!(err.contains("Invalid credentials"), "{err}");
        assert!(
            Session::start(Script {
                input: Cursor::new(b"220 smtp.example.com ESMTP\r\n".to_vec()),
                sent: Vec::new()
            })
            .is_err()
        );
    }
}
