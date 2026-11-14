//! Downloads a contact photo that a card holds only as a web link, so the
//! picture can be stored in the card itself.
//!
//! This is the one place Davit calls out to the internet, and only when the
//! signed-in owner asks for it; a sync or an import never triggers it. A
//! link in a card is untrusted, so the request is fenced in: `https` only,
//! and only to public addresses, checked at the moment of connecting so that
//! neither a redirect nor a host name that resolves inward can reach the
//! local network.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use crate::photo;

/// Largest download accepted, before it is shrunk and re-encoded.
const MAX_BYTES: u64 = 15 * 1024 * 1024;

fn public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        // Carrier-grade NAT, which is also where Tailscale addresses live.
        || (o[0] == 100 && (64..128).contains(&o[1]))
        // Protocol assignments, benchmarking, reserved.
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (18..20).contains(&o[1]))
        || o[0] >= 240)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    let first = ip.segments()[0];
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        // Unique local fc00::/7 and link-local fe80::/10.
        || first & 0xfe00 == 0xfc00
        || first & 0xffc0 == 0xfe80
        // NAT64 and 6to4 wrap an IPv4 address that is not checked here.
        || (first == 0x64 && ip.segments()[1] == 0xff9b)
        || first == 0x2002
        // Documentation.
        || (first == 0x2001 && ip.segments()[1] == 0xdb8))
}

pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => public_v6(v6),
    }
}

/// Resolves names as usual, then drops every address that is not public.
#[derive(Debug)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let all = self.0.resolve(uri, config, timeout)?;
        let mut kept = self.empty();
        for addr in all.iter().filter(|a| is_public(a.ip())) {
            kept.push(*addr);
        }
        if kept.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(kept) }
    }
}

/// Fetches the picture at `url` and returns it re-encoded as a plain JPEG.
/// The error is a sentence for the person who asked.
pub fn picture(url: &str) -> Result<Vec<u8>, String> {
    if !(url.len() >= 8 && url[..8].eq_ignore_ascii_case("https://")) {
        return Err("Only https links are downloaded.".into());
    }
    let config = ureq::Agent::config_builder()
        .https_only(true)
        // A proxy would do the name lookup itself, past the check above.
        .proxy(None)
        .max_redirects(3)
        .timeout_global(Some(Duration::from_secs(20)))
        .build();
    let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), PublicOnly(DefaultResolver::default()));
    let mut response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(code) => format!("The link answered with error {code}; the picture may be gone."),
        ureq::Error::HostNotFound => "The link's address was not found, or is not on the public internet.".to_string(),
        ureq::Error::Timeout(_) => "The link took too long to answer.".to_string(),
        _ => "The link could not be reached.".to_string(),
    })?;
    let bytes = response.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(|e| match e {
        ureq::Error::BodyExceedsLimit(_) => "The picture is too large.".to_string(),
        _ => "The download was cut short.".to_string(),
    })?;
    photo::normalize(&bytes).map_err(|_| "The link does not lead to a picture.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_public_addresses_pass() {
        for inside in [
            "127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.100.1.1", "0.0.0.0", "224.0.0.1",
            "255.255.255.255", "::1", "::", "fe80::1", "fd00::1", "::ffff:10.0.0.1", "::ffff:127.0.0.1", "64:ff9b::a00:1",
        ] {
            assert!(!is_public(inside.parse().unwrap()), "{inside}");
        }
        for outside in ["8.8.8.8", "142.250.0.1", "2607:f8b0::1", "::ffff:8.8.8.8"] {
            assert!(is_public(outside.parse().unwrap()), "{outside}");
        }
    }

    #[test]
    fn refuses_links_that_are_not_https_or_point_inward() {
        assert!(picture("http://example.com/a.jpg").is_err());
        assert!(picture("file:///etc/passwd").is_err());
        assert!(picture("https://127.0.0.1/a.jpg").is_err());
        assert!(picture("https://[::1]/a.jpg").is_err());
        assert!(picture("https://localhost/a.jpg").is_err());
    }

    #[test]
    #[ignore = "needs the internet: cargo test -- --ignored"]
    fn downloads_a_real_picture() {
        let jpeg = picture("https://www.gstatic.com/webp/gallery/1.jpg").unwrap();
        assert_eq!(photo::safe_type(&jpeg), Some("image/jpeg"));
    }
}
